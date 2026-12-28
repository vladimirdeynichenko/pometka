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
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("нет соединения с X-сервером: {e}"))?;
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
            .map_err(|e| format!("не удалось прочитать экран X11 (XGetImage: {e}); в сеансе Wayland нужен xdg-desktop-portal"))?;
        let bpp = reply.data.len() / (w * sh) as usize;
        if bpp != 4 {
            return Err(format!("неподдерживаемый формат экрана: {} байт на пиксель", bpp));
        }
        for (i, px) in reply.data.chunks_exact(4).enumerate() {
            let (x, yy) = (i as u32 % w, y + i as u32 / w);
            image.put_pixel(x, yy, image::Rgba([px[2], px[1], px[0], 255]));
        }
        y += sh;
    }
    Ok(Desktop { image, origin: (0, 0), monitors, cursor, overlay: true })
}

/// Wayland: снимок через xdg-desktop-portal. Сначала без диалога (весь экран,
/// дальше своё окно выделения, как на X11); если портал отказал — системный
/// диалог выбора области и сразу редактор. `POMETKA_PORTAL_DIALOG=1` — сразу диалог.
fn capture_portal() -> Result<Desktop, String> {
    if std::env::var_os("POMETKA_PORTAL_DIALOG").is_none() {
        match portal_shot(false) {
            Ok(image) => {
                let (w, h) = image.dimensions();
                return Ok(Desktop {
                    image,
                    origin: (0, 0),
                    monitors: vec![[0, 0, w as i32, h as i32]],
                    cursor: (w as i32 / 2, h as i32 / 2),
                    overlay: true,
                });
            }
            Err(e) => eprintln!("pometka: снимок без диалога не удался ({e}), открываю системный диалог"),
        }
    }
    let image = portal_shot(true)?;
    let (w, h) = image.dimensions();
    Ok(Desktop { image, origin: (0, 0), monitors: vec![[0, 0, w as i32, h as i32]], cursor: (w as i32 / 2, h as i32 / 2), overlay: false })
}

fn portal_shot(interactive: bool) -> Result<image::RgbaImage, String> {
    let uri = pollster::block_on(async {
        let req = ashpd::desktop::screenshot::Screenshot::request().interactive(interactive).modal(interactive).send().await?;
        req.response().map(|r| r.uri().clone())
    })
    .map_err(|e| format!("снимок через xdg-desktop-portal не удался: {e}"))?;
    let path = uri.to_file_path().map_err(|_| format!("портал вернул не файл: {uri}"))?;
    let image = image::open(&path).map_err(|e| format!("не открывается снимок {}: {e}", path.display()))?.to_rgba8();
    // Портал кладёт файл в «Изображения»; снимок уже в памяти — убрать за собой.
    let _ = std::fs::remove_file(&path);
    Ok(image)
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
        .map_err(|e| format!("не запускается процесс буфера обмена: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("нет stdin у процесса буфера обмена")?;
    stdin.write_all(&w.to_le_bytes()).and_then(|_| stdin.write_all(&h.to_le_bytes())).and_then(|_| stdin.write_all(data)).map_err(|e| format!("не передаются данные в буфер обмена: {e}"))?;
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
            eprintln!("pometka: буфер обмена: {e}");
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
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--tray").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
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

/// `pometka --tray`: фоновый процесс, перехватывающий Print Screen (только X11).
pub fn run() -> Result<(), String> {
    if is_wayland() {
        return Err("на Wayland глобальные клавиши задаются в настройках окружения: назначьте на Print Screen команду «pometka» \
                    (GNOME: Параметры → Клавиатура → Комбинации клавиш, KDE: Параметры → Комбинации клавиш)"
            .into());
    }
    if let Ok(pid) = std::fs::read_to_string(pid_file()) {
        if std::path::Path::new(&format!("/proc/{}", pid.trim())).exists() {
            return Ok(()); // уже запущен
        }
    }
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("нет соединения с X-сервером: {e}"))?;
    let root = conn.setup().roots[screen_num].root;
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let map = conn.get_keyboard_mapping(min, max - min + 1).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
    let per = map.keysyms_per_keycode as usize;
    let set = crate::settings::Settings::load();
    // (код клавиши, модификаторы, аргумент запуска)
    let mut keys: Vec<(u8, ModMask, &str)> = Vec::new();
    for (h, arg) in [(&set.hotkey, ""), (&set.repeat, "--last"), (&set.text, "--text"), (&set.record, "--record")] {
        let Some((sym, mods)) = x_key(h) else { continue };
        let n = keys.len();
        keys.extend(map.keysyms.chunks(per.max(1)).enumerate().filter(|(_, syms)| syms.contains(&sym)).map(|(i, _)| (min + i as u8, mods, arg)));
        if keys.len() == n {
            eprintln!("pometka: на клавиатуре нет клавиши {}", h.label());
        }
    }
    if keys.is_empty() {
        return Err("горячие клавиши не назначены или их нет на клавиатуре".into());
    }
    // С учётом Num Lock и Caps Lock; другие сочетания остаются системе.
    for &(code, mods, _) in &keys {
        for m in [ModMask::default(), ModMask::M2, ModMask::LOCK, ModMask::M2 | ModMask::LOCK] {
            conn.grab_key(true, root, mods | m, code, GrabMode::ASYNC, GrabMode::ASYNC).map_err(|e| e.to_string())?;
        }
    }
    conn.change_window_attributes(root, &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::KEY_PRESS))
        .map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;
    let _ = std::fs::write(pid_file(), std::process::id().to_string());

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
