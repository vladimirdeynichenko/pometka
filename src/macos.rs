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

pub fn capture_desktop() -> Result<Desktop, String> {
    unsafe {
        if !CGPreflightScreenCaptureAccess() {
            CGRequestScreenCaptureAccess();
            return Err("Разрешите Pometka запись экрана: Системные настройки → Конфиденциальность и безопасность → \
                        Запись экрана и системного аудио, затем запустите снимок снова."
                .into());
        }
    }
    let ids = CGDisplay::active_displays().map_err(|e| format!("не удалось получить список дисплеев: {e}"))?;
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
    let cg = display.image().ok_or("снимок экрана не удался (CGDisplayCreateImage)")?;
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
    fn libc_kill(pid: i32, sig: i32) -> i32;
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
    hotkey_id: u32,
    _hotkeys: Option<global_hotkey::GlobalHotKeyManager>,
    child: Option<std::process::Child>,
}

impl Tray {
    fn launch(&mut self, delay: bool) {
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
        self.child = cmd.spawn().ok();
    }

    fn poll(&mut self, el: &winit::event_loop::ActiveEventLoop) {
        while let Ok(e) = global_hotkey::GlobalHotKeyEvent::receiver().try_recv() {
            if e.id == self.hotkey_id && e.state == global_hotkey::HotKeyState::Pressed {
                self.launch(false);
            }
        }
        while let Ok(e) = tray_icon::menu::MenuEvent::receiver().try_recv() {
            if e.id == self.shot_id {
                self.launch(true);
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
    let shot = MenuItem::with_id(t.shot_id.clone(), "Снимок экрана   ⌘⇧2", true, None);
    let quit = MenuItem::with_id(t.quit_id.clone(), "Выход", true, None);
    let _ = menu.append_items(&[&shot, &PredefinedMenuItem::separator(), &t.auto_item, &PredefinedMenuItem::separator(), &quit]);
    let n = 44;
    let icon = tray_icon::Icon::from_rgba(crate::icon::render(n), n as u32, n as u32).ok()?;
    tray_icon::TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("Pometka — снимок экрана: ⌘⇧2").with_icon(icon).build().ok()
}

/// `pometka --tray`: значок в строке меню и горячая клавиша ⌘⇧2.
pub fn run() -> Result<(), String> {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

    if tray_running() {
        return Ok(());
    }
    let el = winit::event_loop::EventLoop::builder()
        .with_activation_policy(ActivationPolicy::Accessory) // без значка в Dock
        .build()
        .map_err(|e| e.to_string())?;
    let _ = std::fs::write(pid_file(), std::process::id().to_string());

    let hotkey = HotKey::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::Digit2);
    let manager = global_hotkey::GlobalHotKeyManager::new().ok();
    if let Some(m) = &manager {
        if let Err(e) = m.register(hotkey) {
            eprintln!("pometka: горячая клавиша ⌘⇧2 занята: {e}");
        }
    }
    let mut tray = Tray {
        _icon: None,
        shot_id: tray_icon::menu::MenuId::new("shot"),
        auto_item: tray_icon::menu::CheckMenuItem::with_id("auto", "Запускать при входе в систему", true, autostart_enabled(), None),
        quit_id: tray_icon::menu::MenuId::new("quit"),
        hotkey_id: hotkey.id(),
        _hotkeys: manager,
        child: None,
    };
    let res = el.run_app(&mut tray).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(pid_file());
    res
}
