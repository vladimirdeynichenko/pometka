// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! macOS: снимок экрана, окно выделения поверх строки меню и фоновый режим
//! (значок в строке меню, горячая клавиша ⌘⇧2, автозапуск при входе).
//!
//! Снимается дисплей под курсором — в пикселях Retina (физическое разрешение).
//! Окно на macOS не может растянуться на несколько дисплеев, поэтому выделение
//! работает в пределах одного экрана: Ctrl+A / клик — весь этот экран.
//! Нужно разрешение «Запись экрана» (Системные настройки → Конфиденциальность
//! и безопасность); без него система отдаёт только обои рабочего стола.

#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use core_graphics::display::CGDisplay;
use core_graphics::event::CGEvent;
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use image::RgbaImage;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use crate::capture::Desktop;
use crate::macrec::{CgRect, Point, Size};
use crate::settings::{Hotkey, Settings};

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// Точка в координатах дисплеев (пункты, начало — левый верхний угол главного экрана).
fn cursor_points() -> Option<(f64, f64)> {
    let src = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
    let p = CGEvent::new(src).ok()?.location();
    Some((p.x, p.y))
}

/// Разрешена ли запись экрана; если нет — система покажет свой запрос.
pub fn screen_access() -> Result<(), String> {
    unsafe {
        if !CGPreflightScreenCaptureAccess() {
            CGRequestScreenCaptureAccess();
            return Err(t!("Разрешите Pometka запись экрана: Системные настройки → Конфиденциальность и безопасность → \
                        Запись экрана и системного аудио, затем попробуйте снова.", "Allow Pometka to record the screen: System Settings › Privacy & Security › Screen & System Audio Recording, then try again.")
                .into());
        }
    }
    Ok(())
}

pub fn capture_desktop() -> Result<Desktop, String> {
    screen_access()?;
    let ids = CGDisplay::active_displays().map_err(|e| tf!("не удалось получить список дисплеев: {e}", "could not get the list of displays: {e}"))?;
    let cur = cursor_points();
    let display = ids
        .iter()
        .map(|&id| CGDisplay::new(id))
        .find(|d| {
            let b = d.bounds();
            cur.is_some_and(|(x, y)| x >= b.origin.x && y >= b.origin.y && x < b.origin.x + b.size.width && y < b.origin.y + b.size.height)
        })
        .unwrap_or_else(CGDisplay::main);
    let bounds = display.bounds();
    let cg = display.image().ok_or(t!("снимок экрана не удался (CGDisplayCreateImage)", "the screenshot failed (CGDisplayCreateImage)"))?;
    let (w, h) = (cg.width() as u32, cg.height() as u32);
    let bpr = cg.bytes_per_row();
    let data = cg.data();
    let bytes = data.bytes();
    // BGRA, строки с выравниванием.
    let mut image = RgbaImage::new(w, h);
    for y in 0..h as usize {
        let row = &bytes[y * bpr..y * bpr + w as usize * 4];
        for (x, px) in row.chunks_exact(4).enumerate() {
            image.put_pixel(x as u32, y as u32, image::Rgba([px[2], px[1], px[0], 255]));
        }
    }
    let scale = w as f64 / bounds.size.width;
    let cursor = cur
        .map(|(x, y)| (((x - bounds.origin.x) * scale) as i32, ((y - bounds.origin.y) * scale) as i32))
        .unwrap_or((w as i32 / 2, h as i32 / 2));
    Ok(Desktop {
        image,
        // Положение окна задаётся в пунктах (их ждёт winit на macOS).
        origin: (bounds.origin.x as i32, bounds.origin.y as i32),
        monitors: vec![[0, 0, w as i32, h as i32]],
        cursor,
        overlay: true,
    })
}

/// Размер дисплея под окном оверлея в пунктах — для ViewportBuilder.
pub fn overlay_points(desk_w: u32, desk_h: u32, origin: (i32, i32)) -> (f32, f32) {
    let ids = CGDisplay::active_displays().unwrap_or_default();
    for id in ids {
        let b = CGDisplay::new(id).bounds();
        if b.origin.x as i32 == origin.0 && b.origin.y as i32 == origin.1 {
            return (b.size.width as f32, b.size.height as f32);
        }
    }
    (desk_w as f32 / 2.0, desk_h as f32 / 2.0)
}

unsafe fn ns_window(view: isize) -> *mut AnyObject {
    let view = view as *mut AnyObject;
    if view.is_null() {
        return std::ptr::null_mut();
    }
    msg_send![view, window]
}

/// Уровень окна выше строки меню и Dock, на всех рабочих столах (Spaces).
pub fn place_window(view: isize) -> bool {
    unsafe {
        let win = ns_window(view);
        if win.is_null() {
            return false;
        }
        const SCREEN_SAVER_LEVEL: isize = 1000;
        // canJoinAllSpaces | stationary | fullScreenAuxiliary
        let behavior: usize = (1 << 0) | (1 << 4) | (1 << 8);
        let _: () = msg_send![win, setLevel: SCREEN_SAVER_LEVEL];
        let _: () = msg_send![win, setCollectionBehavior: behavior];
        let _: () = msg_send![win, setHasShadow: false];
    }
    true
}

pub fn focus_window(view: isize) {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
        let win = ns_window(view);
        if !win.is_null() {
            let nil: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![win, makeKeyAndOrderFront: nil];
        }
    }
}

pub fn hide_window(view: isize) {
    unsafe {
        let win = ns_window(view);
        if !win.is_null() {
            let nil: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![win, orderOut: nil];
        }
    }
}

pub fn show_window(view: isize) {
    unsafe {
        let win = ns_window(view);
        if !win.is_null() {
            let _: () = msg_send![win, orderFrontRegardless];
        }
    }
    focus_window(view);
}

/// Красная рамка толщиной `t` снаружи области: четыре узких окна, которые пропускают щелчки.
/// Координаты — пункты от левого верхнего угла главного экрана. Только из главного потока.
pub fn show_frame([x, y, w, h]: [i32; 4], t: i32) -> Vec<isize> {
    // Cocoa считает снизу вверх от нижнего края главного экрана.
    let top = CGDisplay::main().bounds().size.height;
    let sides = [(x - t, y - t, w + 2 * t, t), (x - t, y + h, w + 2 * t, t), (x - t, y, t, h), (x + w, y, t, h)];
    sides
        .into_iter()
        .filter_map(|(x, y, w, h)| unsafe {
            let rect = CgRect(Point(x as f64, top - (y + h) as f64), Size(w as f64, h as f64));
            let win: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            // без заголовка, с буфером
            let win: *mut AnyObject = msg_send![win, initWithContentRect: rect, styleMask: 0usize, backing: 2usize, defer: false];
            if win.is_null() {
                return None;
            }
            let red: *mut AnyObject = msg_send![class!(NSColor), colorWithSRGBRed: 0.9f64, green: 0.11f64, blue: 0.14f64, alpha: 1.0f64];
            let _: () = msg_send![win, setReleasedWhenClosed: false];
            let _: () = msg_send![win, setHasShadow: false];
            let _: () = msg_send![win, setBackgroundColor: red];
            let _: () = msg_send![win, setIgnoresMouseEvents: true];
            let _: () = msg_send![win, setLevel: 25isize]; // выше обычных окон и строки меню
            let _: () = msg_send![win, orderFrontRegardless];
            Some(win as isize)
        })
        .collect()
}

pub fn hide_frame(wins: &[isize]) {
    for win in wins {
        unsafe {
            let win = *win as *mut AnyObject;
            let nil: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![win, orderOut: nil];
            let _: () = msg_send![win, release];
        }
    }
}

// ---------- Фоновый режим ----------

fn pid_file() -> PathBuf {
    std::env::temp_dir().join("pometka-tray.pid")
}

fn tray_running() -> bool {
    std::fs::read_to_string(pid_file())
        .ok()
        .and_then(|p| p.trim().parse::<i32>().ok())
        .is_some_and(|pid| pid != std::process::id() as i32 && unsafe { libc_kill(pid, 0) } == 0)
}

extern "C" {
    #[link_name = "kill"]
    pub fn libc_kill(pid: i32, sig: i32) -> i32;
}

/// Программу открыли из Finder, Launchpad или Dock (без аргументов): если значок
/// в строке меню ещё не запущен — запустить его, иначе сделать снимок.
pub fn launched_as_app() -> bool {
    std::env::var_os("POMETKA_APP").is_some() && std::env::args_os().len() == 1 && !tray_running()
}

pub fn quit() {
    if let Some(pid) = std::fs::read_to_string(pid_file()).ok().and_then(|p| p.trim().parse::<i32>().ok()) {
        unsafe {
            libc_kill(pid, 15);
        }
        let _ = std::fs::remove_file(pid_file());
    }
}

/// Окно настроек сохранило новые клавиши — перезапустить фоновый процесс, если он работает.
pub fn reload() {
    if !stop_tray() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--tray").env_remove("POMETKA_APP").spawn();
    }
}

/// Программу заменили новой версией — перезапустить значок в строке меню, если он был.
pub fn restart_app(app: &std::path::Path) {
    if stop_tray() {
        let _ = std::process::Command::new("open").arg("-n").arg(app).status();
    }
}

/// Закрыть фоновый процесс и дождаться этого; false — он не работал.
fn stop_tray() -> bool {
    if !tray_running() {
        return false;
    }
    let pid = std::fs::read_to_string(pid_file()).ok().and_then(|p| p.trim().parse::<i32>().ok());
    quit();
    for _ in 0..40 {
        if !pid.is_some_and(|p| unsafe { libc_kill(p, 0) } == 0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    true
}

fn mac_key(h: &Hotkey) -> Option<global_hotkey::hotkey::HotKey> {
    if !h.is_set() {
        return None;
    }
    let mut s = String::new();
    for (on, n) in [(h.ctrl, "control+"), (h.shift, "shift+"), (h.alt, "alt+"), (h.meta, "super+")] {
        if on {
            s.push_str(n);
        }
    }
    s.push_str(&h.key);
    s.parse().ok()
}

const AGENT_ID: &str = "io.github.vladimirdeynichenko.pometka";

fn agent_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/LaunchAgents").join(format!("{AGENT_ID}.plist")))
}

fn autostart_enabled() -> bool {
    agent_path().is_some_and(|p| p.exists())
}

fn set_autostart(on: bool) -> std::io::Result<()> {
    let Some(path) = agent_path() else { return Ok(()) };
    if !on {
        return std::fs::remove_file(path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) });
    }
    let exe = std::env::current_exe()?;
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{AGENT_ID}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>--tray</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#,
        exe.display()
    );
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, plist)
}

struct Tray {
    _icon: Option<tray_icon::TrayIcon>,
    shot_id: tray_icon::menu::MenuId,
    auto_item: tray_icon::menu::CheckMenuItem,
    quit_id: tray_icon::menu::MenuId,
    last_id: tray_icon::menu::MenuId,
    settings_id: tray_icon::menu::MenuId,
    settings: Settings,
    hotkey_id: Option<u32>,
    repeat_id: Option<u32>,
    text_id: Option<u32>,
    record_id: Option<u32>,
    screen_id: Option<u32>,
    _hotkeys: Option<global_hotkey::GlobalHotKeyManager>,
    child: Option<std::process::Child>,
}

impl Tray {
    fn launch(&mut self, delay: bool, arg: &str) {
        if let Some(c) = self.child.as_mut() {
            if matches!(c.try_wait(), Ok(None)) {
                return; // снимок уже открыт
            }
        }
        let Ok(exe) = std::env::current_exe() else { return };
        let mut cmd = std::process::Command::new(exe);
        cmd.env_remove("POMETKA_APP");
        if let Ok(a) = std::env::var("POMETKA_TRAY_ARGS") {
            cmd.args(a.split_whitespace());
        } else if delay {
            // Из меню: дать меню закрыться, чтобы оно не попало в снимок.
            cmd.args(["--delay", "0.3"]);
        }
        if !arg.is_empty() {
            cmd.arg(arg);
        }
        self.child = cmd.spawn().ok();
    }

    fn poll(&mut self, el: &winit::event_loop::ActiveEventLoop) {
        while let Ok(e) = global_hotkey::GlobalHotKeyEvent::receiver().try_recv() {
            let keys = [(self.hotkey_id, ""), (self.repeat_id, "--last"), (self.text_id, "--text"), (self.record_id, "--record"), (self.screen_id, "--record-screen")];
            if let (Some((_, arg)), global_hotkey::HotKeyState::Pressed) = (keys.into_iter().find(|(id, _)| *id == Some(e.id)), e.state) {
                self.launch(false, arg);
            }
        }
        while let Ok(e) = tray_icon::menu::MenuEvent::receiver().try_recv() {
            if e.id == self.shot_id {
                self.launch(true, "");
            } else if e.id == self.last_id {
                self.launch(true, "--last");
            } else if e.id == "text" {
                self.launch(true, "--text");
            } else if e.id == "record" {
                self.launch(true, "--record");
            } else if e.id == "record_screen" {
                self.launch(true, "--record-screen");
            } else if e.id == "update" {
                let _ = crate::settings::open_self("--check-update");
            } else if e.id == self.settings_id {
                let _ = crate::settings::open_window();
            } else if e.id == *self.auto_item.id() {
                let on = !autostart_enabled();
                let _ = set_autostart(on);
                self.auto_item.set_checked(autostart_enabled());
            } else if e.id == self.quit_id {
                let _ = std::fs::remove_file(pid_file());
                el.exit();
            }
        }
        // Щелчок по значку тоже открывает меню; отдельной обработки не нужно.
        while tray_icon::TrayIconEvent::receiver().try_recv().is_ok() {}
    }
}

impl winit::application::ApplicationHandler for Tray {
    fn resumed(&mut self, _el: &winit::event_loop::ActiveEventLoop) {}

    fn new_events(&mut self, el: &winit::event_loop::ActiveEventLoop, cause: winit::event::StartCause) {
        if matches!(cause, winit::event::StartCause::Init) && self._icon.is_none() {
            self._icon = build_icon(self);
        }
        self.poll(el);
        el.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100)));
    }

    fn window_event(&mut self, _: &winit::event_loop::ActiveEventLoop, _: winit::window::WindowId, _: winit::event::WindowEvent) {}
}

fn build_icon(t: &Tray) -> Option<tray_icon::TrayIcon> {
    use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
    let menu = Menu::new();
    let title = |text: &str, h: &Hotkey| if h.is_set() { format!("{text}   {}", h.label()) } else { text.to_string() };
    let shot = MenuItem::with_id(t.shot_id.clone(), title(t!("Снимок экрана", "Take Screenshot"), &t.settings.hotkey), true, None);
    let last = MenuItem::with_id(t.last_id.clone(), title(t!("Снимок прошлой области", "Screenshot of Last Area"), &t.settings.repeat), true, None);
    let text = MenuItem::with_id("text", title(t!("Скопировать текст или QR-код", "Copy Text or QR Code"), &t.settings.text), true, None);
    let record = MenuItem::with_id("record", title(t!("Записать область на видео", "Record Area as Video"), &t.settings.record), true, None);
    let screen = MenuItem::with_id("record_screen", title(t!("Записать весь экран на видео", "Record Whole Screen as Video"), &t.settings.record_screen), true, None);
    let set = MenuItem::with_id(t.settings_id.clone(), t!("Настройки…", "Settings…"), true, None);
    let update = MenuItem::with_id("update", t!("Проверить обновления", "Check for Updates"), true, None);
    let quit = MenuItem::with_id(t.quit_id.clone(), t!("Выход", "Quit"), true, None);
    let _ = menu.append_items(&[&shot, &last, &text, &record, &screen, &PredefinedMenuItem::separator(), &set, &update, &t.auto_item, &PredefinedMenuItem::separator(), &quit]);
    let n = 44;
    let icon = tray_icon::Icon::from_rgba(crate::icon::render(n), n as u32, n as u32).ok()?;
    tray_icon::TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip(title("Pometka", &t.settings.hotkey)).with_icon(icon).build().ok()
}

/// `pometka --tray`: значок в строке меню и горячая клавиша ⌘⇧2.
pub fn run() -> Result<(), String> {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

    if tray_running() {
        return Ok(());
    }
    let el = winit::event_loop::EventLoop::builder()
        .with_activation_policy(ActivationPolicy::Accessory) // без значка в Dock
        .build()
        .map_err(|e| e.to_string())?;
    let _ = std::fs::write(pid_file(), std::process::id().to_string());

    let settings = Settings::load();
    let manager = global_hotkey::GlobalHotKeyManager::new().ok();
    let register = |h: &Hotkey| {
        let key = mac_key(h)?;
        if let Err(e) = manager.as_ref()?.register(key) {
            eprintln!("{}", tf!("pometka: горячая клавиша {} занята: {e}", "pometka: hotkey {} is taken: {e}", h.label()));
        }
        Some(key.id())
    };
    let (hotkey_id, repeat_id) = (register(&settings.hotkey), register(&settings.repeat));
    let (text_id, record_id) = (register(&settings.text), register(&settings.record));
    let screen_id = register(&settings.record_screen);
    let mut tray = Tray {
        _icon: None,
        shot_id: tray_icon::menu::MenuId::new("shot"),
        auto_item: tray_icon::menu::CheckMenuItem::with_id("auto", t!("Запускать при входе в систему", "Start at Login"), true, autostart_enabled(), None),
        quit_id: tray_icon::menu::MenuId::new("quit"),
        last_id: tray_icon::menu::MenuId::new("last"),
        settings_id: tray_icon::menu::MenuId::new("settings"),
        settings,
        hotkey_id,
        repeat_id,
        text_id,
        record_id,
        screen_id,
        _hotkeys: manager,
        child: None,
    };
    let res = el.run_app(&mut tray).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(pid_file());
    res
}
