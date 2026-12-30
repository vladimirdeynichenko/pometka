// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Linux: снимок экрана и фоновый режим с клавишей Print Screen.
//!
//! X11 — снимок всего корневого окна в физических пикселях (x11rb, без системных
//! библиотек), мониторы из RandR, оверлей выделения поверх всех экранов, как на Windows.
//! Wayland не даёт приложениям читать экран и ставить окна в нужные координаты,
//! поэтому там снимок делает xdg-desktop-portal (GNOME и KDE показывают свой выбор
//! области), а картинка открывается в обычном окне редактора.

#![cfg(target_os = "linux")]

use std::path::PathBuf;

use image::RgbaImage;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, EventMask, GrabMode, ImageFormat, ModMask};
use x11rb::protocol::Event;

use crate::capture::Desktop;

/// Сеанс Wayland (и программа не запущена принудительно через XWayland).
pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var("POMETKA_X11").map_or(true, |v| v.is_empty())
}

pub fn capture_desktop() -> Result<Desktop, String> {
    if is_wayland() {
        capture_portal()
    } else {
        capture_x11()
    }
}

fn capture_x11() -> Result<Desktop, String> {
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| tf!("нет соединения с X-сервером: {e}", "no connection to the X server: {e}"))?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let (w, h) = (screen.width_in_pixels as u32, screen.height_in_pixels as u32);

    let mut monitors: Vec<[i32; 4]> = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.monitors.iter().map(|m| [m.x as i32, m.y as i32, m.x as i32 + m.width as i32, m.y as i32 + m.height as i32]).collect())
        .unwrap_or_default();
    if monitors.is_empty() {
        monitors.push([0, 0, w as i32, h as i32]);
    }
    let cursor = conn
        .query_pointer(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|p| (p.root_x as i32, p.root_y as i32))
        .unwrap_or((w as i32 / 2, h as i32 / 2));

    // Полосами: один ответ на весь рабочий стол 8K может не пролезть в лимит запроса.
    let mut image = RgbaImage::new(w, h);
    let strip = 256u32;
    let mut y = 0;
    while y < h {
        let sh = strip.min(h - y);
        let reply = conn
            .get_image(ImageFormat::Z_PIXMAP, root, 0, y as i16, w as u16, sh as u16, !0)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| tf!("не удалось прочитать экран X11 (XGetImage: {e}); в сеансе Wayland нужен xdg-desktop-portal", "could not read the X11 screen (XGetImage: {e}); a Wayland session needs xdg-desktop-portal"))?;
        let bpp = reply.data.len() / (w * sh) as usize;
        if bpp != 4 {
            return Err(tf!("неподдерживаемый формат экрана: {} байт на пиксель", "unsupported screen format: {} bytes per pixel", bpp));
        }
        for (i, px) in reply.data.chunks_exact(4).enumerate() {
            let (x, yy) = (i as u32 % w, y + i as u32 / w);
            image.put_pixel(x, yy, image::Rgba([px[2], px[1], px[0], 255]));
        }
        y += sh;
    }
    Ok(Desktop { image, origin: (0, 0), monitors, cursor, overlay: true })
}

/// Wayland: снимок через xdg-desktop-portal без диалога (весь экран, дальше своё окно
/// выделения, как на X11). Портал отказал дважды — окно с причиной и выбором, что делать.
/// `POMETKA_PORTAL_DIALOG=1` — сразу системный выбор области и редактор.
fn capture_portal() -> Result<Desktop, String> {
    let dialog = std::env::var_os("POMETKA_PORTAL_DIALOG").is_some();
    let mut shot = portal_shot(dialog);
    if !dialog && matches!(shot, Err(Refusal::Failed(_))) {
        // Отказ бывает разовым: например, предыдущий снимок ещё не закончен.
        std::thread::sleep(std::time::Duration::from_millis(500));
        shot = portal_shot(false);
    }
    let image = match shot {
        Ok(image) => image,
        // Выбор области закрыли — снимок не нужен.
        Err(Refusal::Cancelled) if dialog => std::process::exit(0),
        Err(e) if dialog => return Err(tf!("снимок через xdg-desktop-portal не удался: {}", "the screenshot through xdg-desktop-portal failed: {}", e.text())),
        Err(e) => {
            eprintln!("{}", tf!("pometka: снимок без диалога не удался: {}", "pometka: the screenshot without a dialog failed: {}", e.text()));
            refusal_window(e.text())
        }
    };
    let (w, h) = image.dimensions();
    Ok(Desktop { image, origin: (0, 0), monitors: vec![[0, 0, w as i32, h as i32]], cursor: (w as i32 / 2, h as i32 / 2), overlay: !dialog })
}

enum Refusal {
    /// Пользователь или система ответили «нет».
    Cancelled,
    Failed(String),
}

impl Refusal {
    fn text(&self) -> &str {
        match self {
            Refusal::Cancelled => t!("доступ к снимку экрана отклонён", "access to the screenshot was denied"),
            Refusal::Failed(e) => e,
        }
    }
}

fn portal_shot(interactive: bool) -> Result<RgbaImage, Refusal> {
    use ashpd::desktop::ResponseError;
    let uri = pollster::block_on(async {
        let req = ashpd::desktop::screenshot::Screenshot::request().interactive(interactive).modal(interactive).send().await?;
        req.response().map(|r| r.uri().clone())
    })
    .map_err(|e| match e {
        ashpd::Error::Response(ResponseError::Cancelled) => Refusal::Cancelled,
        ashpd::Error::Response(ResponseError::Other) => Refusal::Failed(t!("система отказала без объяснения", "the system refused without an explanation").into()),
        ashpd::Error::PortalNotFound(_) => Refusal::Failed(t!("не найден xdg-desktop-portal для вашего рабочего стола", "no xdg-desktop-portal found for your desktop").into()),
        e => {
            let e = e.to_string();
            Refusal::Failed(if e.contains("ServiceUnknown") { t!("не установлен xdg-desktop-portal", "xdg-desktop-portal is not installed").into() } else { e })
        }
    })?;
    let path = uri.to_file_path().map_err(|_| Refusal::Failed(tf!("портал вернул не файл: {uri}", "the portal returned something that is not a file: {uri}")))?;
    let image = image::open(&path).map_err(|e| Refusal::Failed(tf!("не открывается снимок {}: {e}", "cannot open the screenshot {}: {e}", path.display())))?.to_rgba8();
    // Портал кладёт файл в «Изображения»; снимок уже в памяти — убрать за собой.
    let _ = std::fs::remove_file(&path);
    Ok(image)
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    Close,
    /// Забыть прежний ответ системы о снимках и спросить снова.
    Ask,
    /// Системный выбор области.
    Dialog,
}

/// Объяснить, почему нет снимка, и продолжить так, как выберут: программа запускается заново.
fn refusal_window(why: &str) -> ! {
    use eframe::egui::{self, Key, RichText, ViewportCommand};
    use std::os::unix::process::CommandExt;
    let next = std::rc::Rc::new(std::cell::Cell::new(Next::Close));
    let (out, why) = (next.clone(), why.to_string());
    let vp = egui::ViewportBuilder::default()
        .with_title("Pometka")
        .with_app_id("pometka")
        .with_icon(std::sync::Arc::new(egui::IconData { rgba: crate::icon::render(64), width: 64, height: 64 }))
        .with_inner_size([500.0, 190.0])
        .with_resizable(false);
    // Проверка без мыши: какую кнопку «нажать».
    let test = std::env::var("POMETKA_REFUSAL_TEST").ok();
    let mut frames = 0;
    let res = eframe::run_simple_native("Pometka refusal", eframe::NativeOptions { viewport: vp, ..Default::default() }, move |ctx, _| {
        frames += 1;
        let mut pick = ctx.input(|i| i.key_pressed(Key::Escape)).then_some(Next::Close);
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(18.0)).show(ctx, |ui| {
            ui.label(RichText::new(t!("Система не разрешила снимок экрана", "The system did not allow the screenshot")).size(18.0).strong());
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(tf!("Причина: {why}", "Reason: {why}")).color(egui::Color32::from_rgb(0xff, 0xb0, 0x40))).truncate()).on_hover_text(&why);
            ui.add_space(6.0);
            ui.label(RichText::new(t!("Можно спросить разрешение ещё раз: система покажет запрос, в нём нужно разрешить снимки. Или выбрать область средствами системы — снимок откроется в Pometka.", "You can ask for permission again: the system will show a request where you need to allow screenshots. Or select the area with the system tool — the screenshot will open in Pometka.")).size(14.0));
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                    for (text, n) in [(t!("Спросить разрешение", "Ask for permission"), Next::Ask), (t!("Выбрать область системой", "Select with system tool"), Next::Dialog), (t!("Закрыть", "Close"), Next::Close)] {
                        if ui.button(text).clicked() {
                            pick = Some(n);
                        }
                    }
                });
            });
        });
        if let (Some(t), 40) = (&test, frames) {
            pick = Some(match t.as_str() {
                "ask" => Next::Ask,
                "dialog" => Next::Dialog,
                _ => Next::Close,
            });
        }
        if let Some(n) = pick {
            out.set(n);
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if test.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    });
    if let Err(e) = res {
        crate::fail(&tf!("не удалось открыть окно: {e}", "could not open the window: {e}"));
    }
    let next = next.get();
    if next == Next::Close {
        std::process::exit(0);
    }
    if next == Next::Ask {
        if let Err(e) = forget_answer() {
            eprintln!("{}", tf!("pometka: прежний ответ системы не сброшен: {e}", "pometka: the previous system answer was not reset: {e}"));
        }
    }
    // Окно должно исчезнуть с экрана до снимка.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let exe = std::env::current_exe().unwrap_or_else(|_| "pometka".into());
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1)).env_remove("POMETKA_REFUSAL_TEST");
    if next == Next::Dialog {
        cmd.env("POMETKA_PORTAL_DIALOG", "1");
    }
    crate::fail(&tf!("не удалось продолжить: {}", "could not continue: {}", cmd.exec()))
}

/// Удалить сохранённый ответ портала о снимках — только свой: записанный на Pometka
/// или без имени программы (так система помечает запуск не из меню).
fn forget_answer() -> Result<(), String> {
    use ashpd::zbus;
    type Answers = std::collections::HashMap<String, Vec<String>>;
    const NAME: &str = "org.freedesktop.impl.portal.PermissionStore";
    pollster::block_on(async {
        let conn = zbus::Connection::session().await?;
        let store = zbus::Proxy::new(&conn, NAME, "/org/freedesktop/impl/portal/PermissionStore", NAME).await?;
        let (apps, _): (Answers, zbus::zvariant::OwnedValue) = store.call("Lookup", &("screenshot", "screenshot")).await?;
        for app in apps.keys().filter(|a| a.is_empty() || a.to_lowercase().contains("pometka")) {
            store.call::<_, _, ()>("DeletePermission", &("screenshot", "screenshot", app)).await?;
        }
        Ok(())
    })
    .map_err(|e: zbus::Error| e.to_string())
}

/// Уведомление рабочего стола.
fn notify(title: &str, text: &str) {
    use ashpd::zbus;
    const NAME: &str = "org.freedesktop.Notifications";
    let res = pollster::block_on(async {
        let conn = zbus::Connection::session().await?;
        let hints: std::collections::HashMap<&str, zbus::zvariant::Value> = Default::default();
        let args = ("Pometka", 0u32, "pometka", title, text, Vec::<&str>::new(), hints, 15_000i32);
        conn.call_method(Some(NAME), "/org/freedesktop/Notifications", Some(NAME), "Notify", &args).await
    });
    if let Err(e) = res {
        eprintln!("{}", tf!("pometka: уведомление не показано: {e}", "pometka: notification not shown: {e}"));
    }
}

/// Запустить `pometka --hold-clipboard` и передать ему картинку через stdin
/// (ширина и высота — u32 LE, затем RGBA). Возвращается, когда данные переданы.
pub fn spawn_clipboard_holder(img: &RgbaImage) -> Result<(), String> {
    let (w, h) = img.dimensions();
    spawn_holder(w, h, img.as_raw())
}

/// То же для текста: размеры нулевые, дальше UTF-8.
pub fn spawn_text_holder(text: &str) -> Result<(), String> {
    spawn_holder(0, 0, text.as_bytes())
}

fn spawn_holder(w: u32, h: u32, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .arg("--hold-clipboard")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| tf!("не запускается процесс буфера обмена: {e}", "the clipboard process does not start: {e}"))?;
    let mut stdin = child.stdin.take().ok_or(t!("нет stdin у процесса буфера обмена", "the clipboard process has no stdin"))?;
    stdin.write_all(&w.to_le_bytes()).and_then(|_| stdin.write_all(&h.to_le_bytes())).and_then(|_| stdin.write_all(data)).map_err(|e| tf!("не передаются данные в буфер обмена: {e}", "cannot pass data to the clipboard: {e}"))?;
    Ok(())
}

/// `pometka --hold-clipboard`: прочитать картинку из stdin, положить в буфер обмена
/// и ждать, пока его не займёт другая программа. Код возврата процесса.
pub fn hold_clipboard() -> i32 {
    use arboard::SetExtLinux;
    use std::io::Read;
    let mut buf = Vec::new();
    if std::io::stdin().read_to_end(&mut buf).is_err() || buf.len() < 8 {
        return 1;
    }
    let w = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
    let h = u32::from_le_bytes(buf[4..8].try_into().unwrap()) as usize;
    buf.drain(..8);
    let res = if (w, h) == (0, 0) {
        let text = String::from_utf8_lossy(&buf).into_owned();
        arboard::Clipboard::new().and_then(|mut c| c.set().wait().text(text))
    } else if buf.len() == w * h * 4 {
        let data = arboard::ImageData { width: w, height: h, bytes: buf.into() };
        arboard::Clipboard::new().and_then(|mut c| c.set().wait().image(data))
    } else {
        return 1;
    };
    match res {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{}", tf!("pometka: буфер обмена: {e}", "pometka: clipboard: {e}"));
            1
        }
    }
}

/// Папка пользователя по XDG (`~/.config/user-dirs.dirs`), например `XDG_PICTURES_DIR`.
pub fn user_dir(key: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let text = std::fs::read_to_string(cfg.join("user-dirs.dirs")).ok()?;
    let line = text.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))?;
    let v = line.trim_matches('"').replace("$HOME", &home.to_string_lossy());
    Some(PathBuf::from(v))
}

fn pid_file() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("pometka-tray.pid")
}

/// `pometka --quit-tray`: завершить фоновый процесс.
pub fn quit() {
    if let Ok(pid) = std::fs::read_to_string(pid_file()) {
        let _ = std::process::Command::new("kill").arg(pid.trim()).status();
        let _ = std::fs::remove_file(pid_file());
    }
}

/// Окно настроек сохранило новые клавиши — перезапустить фоновый процесс, если он работает.
pub fn reload() {
    if let Ok(exe) = std::env::current_exe() {
        restart(&exe);
    }
}

/// Перезапустить фоновый процесс, если он работает.
pub fn restart(exe: &std::path::Path) {
    let Ok(pid) = std::fs::read_to_string(pid_file()) else { return };
    let proc = PathBuf::from(format!("/proc/{}", pid.trim()));
    if !proc.exists() {
        return;
    }
    quit();
    // Клавиши освобождаются вместе с процессом.
    for _ in 0..40 {
        if !proc.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let _ = std::process::Command::new(exe).arg("--tray").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

/// Код символа X11 и модификаторы сочетания.
fn x_key(h: &crate::settings::Hotkey) -> Option<(u32, ModMask)> {
    let sym = match h.key.as_str() {
        "" => return None,
        "PrintScreen" => 0xff61,
        "Insert" => 0xff63,
        k if k.len() == 1 => k.to_ascii_lowercase().as_bytes()[0] as u32,
        k => 0xffbd + k[1..].parse::<u32>().ok()?, // F1 = 0xffbe
    };
    let mut m = ModMask::default();
    for (on, bit) in [(h.ctrl, ModMask::CONTROL), (h.shift, ModMask::SHIFT), (h.alt, ModMask::M1), (h.meta, ModMask::M4)] {
        if on {
            m |= bit;
        }
    }
    Some((sym, m))
}

/// Занять клавиши. Если какую-то держит система или другая программа, сказать об этом
/// и пробовать дальше: клавиша заработает, как только её освободят.
fn hold_keys(conn: &x11rb::rust_connection::RustConnection, root: u32, mut want: Vec<(u8, ModMask, String)>) {
    // С учётом Num Lock и Caps Lock; другие сочетания остаются системе.
    let locks = [ModMask::default(), ModMask::M2, ModMask::LOCK, ModMask::M2 | ModMask::LOCK];
    for attempt in 0.. {
        want.retain(|&(code, mods, _)| {
            let taken = locks.iter().filter(|m| {
                let got = conn.grab_key(true, root, mods | **m, code, GrabMode::ASYNC, GrabMode::ASYNC).map(|c| c.check());
                !matches!(got, Ok(Ok(())))
            });
            taken.count() > 0
        });
        if want.is_empty() {
            return;
        }
        // Сразу после входа или перезапуска клавишу ещё может отпускать прежний владелец.
        if attempt == 2 {
            let mut names: Vec<&str> = want.iter().map(|w| w.2.as_str()).collect();
            names.dedup();
            let names = names.join(", ");
            eprintln!("{}", tf!("pometka: клавиши заняты другой программой: {names}", "pometka: keys taken by another program: {names}"));
            notify(
                &tf!("Клавиша занята: {names}", "Hotkey taken: {names}"),
                t!("Её держит система или другая программа, поэтому вместо Pometka откроется она. Освободите клавишу в настройках клавиатуры системы — Pometka подхватит её сама. Или выберите другую в настройках Pometka.", "The system or another program holds it, so that one opens instead of Pometka. Free the key in the system keyboard settings and Pometka will pick it up by itself. Or choose another one in Pometka settings."),
            );
        }
        std::thread::sleep(std::time::Duration::from_secs(if attempt < 3 { 2 } else { 10 }));
    }
}

/// `pometka --tray`: фоновый процесс, перехватывающий Print Screen (только X11).
pub fn run() -> Result<(), String> {
    if is_wayland() {
        return Err(t!("на Wayland глобальные клавиши задаются в настройках окружения: назначьте на Print Screen команду «pometka» \
                    (GNOME: Параметры → Клавиатура → Комбинации клавиш, KDE: Параметры → Комбинации клавиш)", "on Wayland global hotkeys are set in the desktop settings: assign the command “pometka” to Print Screen \
                    (GNOME: Settings → Keyboard → View and Customize Shortcuts, KDE: System Settings → Keyboard → Shortcuts)")
            .into());
    }
    if let Ok(pid) = std::fs::read_to_string(pid_file()) {
        if std::path::Path::new(&format!("/proc/{}", pid.trim())).exists() {
            return Ok(()); // уже запущен
        }
    }
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| tf!("нет соединения с X-сервером: {e}", "no connection to the X server: {e}"))?;
    let root = conn.setup().roots[screen_num].root;
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let map = conn.get_keyboard_mapping(min, max - min + 1).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
    let per = map.keysyms_per_keycode as usize;
    let set = crate::settings::Settings::load();
    // (код клавиши, модификаторы, аргумент запуска)
    let mut keys: Vec<(u8, ModMask, &str)> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for (h, arg) in [(&set.hotkey, ""), (&set.repeat, "--last"), (&set.text, "--text"), (&set.record, "--record"), (&set.record_screen, "--record-screen")] {
        let Some((sym, mods)) = x_key(h) else { continue };
        let n = keys.len();
        keys.extend(map.keysyms.chunks(per.max(1)).enumerate().filter(|(_, syms)| syms.contains(&sym)).map(|(i, _)| (min + i as u8, mods, arg)));
        if keys.len() == n {
            eprintln!("{}", tf!("pometka: на клавиатуре нет клавиши {}", "pometka: the keyboard has no key {}", h.label()));
        }
        names.resize(keys.len(), h.label());
    }
    if keys.is_empty() {
        return Err(t!("горячие клавиши не назначены или их нет на клавиатуре", "the hotkeys are not set or the keyboard does not have these keys").into());
    }
    conn.change_window_attributes(root, &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::KEY_PRESS))
        .map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;
    let _ = std::fs::write(pid_file(), std::process::id().to_string());
    let conn = std::sync::Arc::new(conn);
    let want: Vec<_> = keys.iter().zip(names).map(|(k, n)| (k.0, k.1, n)).collect();
    let c = conn.clone();
    std::thread::spawn(move || hold_keys(&c, root, want));

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut children: Vec<std::process::Child> = Vec::new();
    loop {
        let ev = conn.wait_for_event().map_err(|e| e.to_string())?;
        if let Event::KeyPress(e) = ev {
            let state = u16::from(e.state) & u16::from(ModMask::CONTROL | ModMask::SHIFT | ModMask::M1 | ModMask::M4);
            let Some(&(_, _, arg)) = keys.iter().find(|(c, m, _)| *c == e.detail && u16::from(*m) == state) else { continue };
            children.retain_mut(|c| matches!(c.try_wait(), Ok(None)));
            let mut cmd = std::process::Command::new(&exe);
            if let Ok(a) = std::env::var("POMETKA_TRAY_ARGS") {
                cmd.args(a.split_whitespace());
            }
            if !arg.is_empty() {
                cmd.arg(arg);
            }
            if let Ok(c) = cmd.spawn() {
                children.push(c);
            }
        }
    }
}
