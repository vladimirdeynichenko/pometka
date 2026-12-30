// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Фоновый режим (`pometka --tray`): значок в трее и горячие клавиши (по умолчанию Print Screen).
//!
//! Клавиша перехватывается низкоуровневым хуком клавиатуры (WH_KEYBOARD_LL) и
//! «съедается», поэтому Windows 11 не открывает «Ножницы», даже если в параметрах
//! включено «Использовать клавишу Print Screen для захвата экрана».
//! На каждое нажатие запускается отдельный процесс `pometka` (оверлей выделения).

#![cfg(windows)]

use std::process::{Child, Command};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::settings::{Hotkey, Settings};

const CLASS: PCWSTR = w!("PometkaTrayWindow");
const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOT: u32 = WM_APP + 2;
const WM_RELOAD: u32 = WM_APP + 3;
const ID_SHOT: usize = 1;
const ID_EXIT: usize = 2;
const ID_LAST: usize = 3;
const ID_SETTINGS: usize = 4;
const ID_TEXT: usize = 5;
const ID_RECORD: usize = 6;
const ID_SCREEN: usize = 7;
const ID_UPDATE: usize = 8;

/// Аргументы запуска в порядке KEYS.
const MODES: [&str; 5] = ["", "--last", "--text", "--record", "--record-screen"];

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// Клавиши снимка, прошлой области, текста, видео области и экрана: код клавиши | модификаторы << 8; 0 — не назначена.
static KEYS: [AtomicU32; 5] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
/// Код нажатой нашей клавиши | (номер в KEYS + 1) << 8, пока её не отпустят.
static ARMED: AtomicU32 = AtomicU32::new(0);
static CHILD: Mutex<Option<Child>> = Mutex::new(None);

/// Закрыть уже запущенный фоновый процесс (для установщика и удаления).
pub fn quit() {
    unsafe {
        if let Ok(h) = FindWindowW(CLASS, None) {
            let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Окно настроек сохранило новые клавиши или язык — перечитать их.
pub fn reload() {
    unsafe {
        if let Ok(h) = FindWindowW(CLASS, None) {
            let _ = PostMessageW(h, WM_RELOAD, WPARAM(0), LPARAM(0));
        }
    }
}

fn pack(h: &Hotkey) -> u32 {
    let vk = match h.key.as_str() {
        "" => return 0,
        "PrintScreen" => 0x2c,
        "Insert" => 0x2d,
        k if k.len() == 1 => k.as_bytes()[0] as u32, // A–Z и 0–9 совпадают с кодами клавиш
        k => k[1..].parse::<u32>().map_or(0, |n| 0x6f + n), // F1 = 0x70
    };
    vk | (h.ctrl as u32) << 8 | (h.shift as u32) << 9 | (h.alt as u32) << 10
}

fn load_keys() {
    let s = Settings::load();
    crate::i18n::set(&s.lang);
    for (k, h) in KEYS.iter().zip([&s.hotkey, &s.repeat, &s.text, &s.record, &s.record_screen]) {
        k.store(pack(h), Ordering::Relaxed);
    }
}

fn launch(delay: bool, mode: usize) {
    let mut child = CHILD.lock().unwrap();
    // Повторное нажатие, пока окно снимка видно, закрывает его — аварийный выход,
    // если окно поверх всех мониторов перестало отвечать. Если окно уже спрятано
    // (процесс дописывает файл или буфер), его не трогаем и сразу делаем новый снимок.
    if let Some(c) = child.as_mut() {
        if matches!(c.try_wait(), Ok(None)) && has_visible_window(c.id()) {
            let _ = c.kill();
            let _ = c.wait();
            *child = None;
            return;
        }
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = Command::new(exe);
    if let Ok(test_args) = std::env::var("POMETKA_TRAY_ARGS") {
        // Для проверки без снимка реального экрана.
        cmd.args(test_args.split_whitespace());
    } else if delay {
        cmd.args(["--delay", "0.2"]);
    }
    if let Some(m) = MODES.get(mode).filter(|m| !m.is_empty()) {
        cmd.arg(m);
    }
    *child = cmd.spawn().ok();
}

/// Есть ли у процесса видимое окно верхнего уровня.
fn has_visible_window(pid: u32) -> bool {
    unsafe extern "system" fn check(h: HWND, data: LPARAM) -> windows::Win32::Foundation::BOOL {
        let st = &mut *(data.0 as *mut (u32, bool));
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        // Служебное окно winit тоже «видимое», но без заголовка — его не считаем.
        if p == st.0 && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
            st.1 = true;
            return windows::Win32::Foundation::BOOL(0);
        }
        windows::Win32::Foundation::BOOL(1)
    }
    let mut st = (pid, false);
    unsafe {
        let _ = EnumWindows(Some(check), LPARAM(&mut st as *mut _ as isize));
    }
    st.1
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        ..Default::default()
    };
    unsafe {
        if let Ok(m) = GetModuleHandleW(None) {
            nid.hIcon = LoadIconW(m, PCWSTR(1 as _)).unwrap_or_default();
        }
    }
    let key = Settings::load().hotkey;
    let tip = if key.is_set() { tf!("Pometka — снимок: {}", "Pometka — screenshot: {}", key.label()) } else { "Pometka".into() };
    let tip: Vec<u16> = tip.encode_utf16().collect();
    let n = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    nid
}

/// Наша ли это клавиша с нажатыми сейчас модификаторами: код | (номер в KEYS + 1) << 8, иначе 0.
unsafe fn find_key(vk: u32) -> u32 {
    if vk == 0 || !KEYS.iter().any(|k| k.load(Ordering::Relaxed) & 0xff == vk) {
        return 0;
    }
    let down = |v: u16| GetAsyncKeyState(v as i32) < 0;
    if down(VK_LWIN.0) || down(VK_RWIN.0) {
        return 0;
    }
    let now = vk | (down(VK_CONTROL.0) as u32) << 8 | (down(VK_SHIFT.0) as u32) << 9 | (down(VK_MENU.0) as u32) << 10;
    KEYS.iter().position(|k| k.load(Ordering::Relaxed) == now).map_or(0, |i| vk | (i as u32 + 1) << 8)
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let msg = wp.0 as u32;
        let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        // Снимок — на отпускании; модификаторы могли отпустить раньше, поэтому
        // сочетание запоминается на нажатии (а если его не было — проверяется сейчас).
        let armed = ARMED.load(Ordering::Relaxed);
        let hit = if armed != 0 && armed & 0xff == k.vkCode { armed } else { find_key(k.vkCode) };
        if hit != 0 {
            ARMED.store(if up { 0 } else { hit }, Ordering::Relaxed);
            if up {
                let _ = PostMessageW(HWND(MAIN_HWND.load(Ordering::Relaxed) as *mut _), WM_SHOT, WPARAM((hit >> 8) as usize - 1), LPARAM(0));
            }
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let s = Settings::load();
    let item = |id: usize, text: &str, key: &Hotkey| {
        let text = if key.is_set() { format!("{text}\t{}", key.label()) } else { text.to_string() };
        let _ = AppendMenuW(menu, MF_STRING, id, &windows::core::HSTRING::from(text));
    };
    item(ID_SHOT, t!("Снимок экрана", "Take screenshot"), &s.hotkey);
    item(ID_LAST, t!("Снимок прошлой области", "Screenshot of last area"), &s.repeat);
    item(ID_TEXT, t!("Скопировать текст или QR-код", "Copy text or QR code"), &s.text);
    item(ID_RECORD, t!("Записать область на видео", "Record area as video"), &s.record);
    item(ID_SCREEN, t!("Записать весь экран на видео", "Record whole screen as video"), &s.record_screen);
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    item(ID_SETTINGS, t!("Настройки…", "Settings…"), &Hotkey::default());
    item(ID_UPDATE, t!("Проверить обновления", "Check for updates"), &Hotkey::default());
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    item(ID_EXIT, t!("Выход", "Exit"), &Hotkey::default());
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = DestroyMenu(menu);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SHOT => {
            launch(false, wp.0);
            LRESULT(0)
        }
        WM_RELOAD => {
            load_keys();
            let _ = Shell_NotifyIconW(NIM_MODIFY, &icon_data(hwnd));
            LRESULT(0)
        }
        WM_TRAY => {
            match (lp.0 & 0xffff) as u32 {
                WM_LBUTTONUP => launch(true, 0),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wp.0 & 0xffff {
                ID_SHOT => launch(true, 0),
                ID_LAST => launch(true, 1),
                ID_TEXT => launch(true, 2),
                ID_RECORD => launch(true, 3),
                ID_SCREEN => launch(true, 4),
                ID_SETTINGS => {
                    let _ = crate::settings::open_window();
                }
                ID_UPDATE => {
                    let _ = crate::settings::open_self("--check-update");
                }
                ID_EXIT => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
            PostQuitMessage(0);
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            // Проводник перезапустился — вернуть значок.
            let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn run() -> Result<(), String> {
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("Local\\PometkaTray")).map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(()); // уже запущен
        }
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&wc);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Pometka"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, hinst, None)
            .map_err(|e| e.to_string())?;
        MAIN_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
        load_keys();
        let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd));
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), hinst, 0).map_err(|e| e.to_string())?;

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
    }
    Ok(())
}
