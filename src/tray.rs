// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Фоновый режим (`pometka --tray`): значок в трее и клавиша Print Screen.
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
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU, VK_SNAPSHOT};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("PometkaTrayWindow");
const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOT: u32 = WM_APP + 2;
const ID_SHOT: usize = 1;
const ID_EXIT: usize = 2;

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CHILD: Mutex<Option<Child>> = Mutex::new(None);

/// Закрыть уже запущенный фоновый процесс (для установщика и удаления).
pub fn quit() {
    unsafe {
        if let Ok(h) = FindWindowW(CLASS, None) {
            let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn launch(delay: bool) {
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
    let tip: Vec<u16> = "Pometka — снимок по Print Screen".encode_utf16().collect();
    let n = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    nid
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // Alt+PrtScn (снимок окна) не трогаем.
        if k.vkCode == VK_SNAPSHOT.0 as u32 && GetAsyncKeyState(VK_MENU.0 as i32) >= 0 {
            let msg = wp.0 as u32;
            if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                let _ = PostMessageW(HWND(MAIN_HWND.load(Ordering::Relaxed) as *mut _), WM_SHOT, WPARAM(0), LPARAM(0));
            }
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(menu, MF_STRING, ID_SHOT, w!("Снимок экрана\tPrint Screen"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("Выход"));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = DestroyMenu(menu);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SHOT => {
            launch(false);
            LRESULT(0)
        }
        WM_TRAY => {
            match (lp.0 & 0xffff) as u32 {
                WM_LBUTTONUP => launch(true),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wp.0 & 0xffff {
                ID_SHOT => launch(true),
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
