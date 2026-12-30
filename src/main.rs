// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Pometka — снимки экрана с выделением области и пометками.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;

mod app;
mod capture;
mod icon;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macrec;
mod model;
mod ocr;
mod record;
mod script;
mod settings;
mod sound;
mod toolicons;
#[cfg(windows)]
mod tray;
mod update;
mod wayrec;

use std::io::Read;

use eframe::egui::{pos2, Rect};

const HELP: &str = "\
Pometka — снимки экрана с выделением области и пометками

Без аргументов: снимок всех мониторов и выделение области поверх экрана
(тянуть мышью — область, клик — весь монитор, Ctrl+A — все экраны).
На Wayland снимок даёт система: при первом запуске она может спросить разрешение.
На macOS снимается экран под курсором (нужно разрешение «Запись экрана»).

  -f, --filename ФАЙЛ        открыть картинку в окне редактора (\"-\" — читать из stdin)
  -o, --output-filename ШАБЛОН  имя для Ctrl+S (strftime), по умолчанию
                             pometka-%Y-%m-%d_%H-%M-%S.png в «Изображения/Screenshots»
      --last                 снимок с уже выделенной прошлой областью
      --text                 выделить область и скопировать из неё текст и QR-коды;
                             вместе с -f — распознать картинку из файла
      --record               записать область на видео (до 60 секунд): панель с прошлой
                             областью и звуком, а в первый раз — выделение;
                             повторный запуск начинает запись, ещё один — останавливает
      --new-area             вместе с --record — выделить новую область
      --record-screen        то же, но без выделения: записать весь экран — тот, где
                             курсор, а на Wayland выбранный в системном окне
      --settings             окно настроек: папки, имя файла, горячие клавиши, язык
      --check-update         окно обновления: есть ли новая версия, и поставить её
      --update               то же без окна, из терминала
      --delay СЕК            задержка перед снимком
      --fullscreen           открыть файл на весь экран
      --early-exit           закрыться после копирования или сохранения
      --tray                 фоновый режим: Windows — значок в трее и Print Screen;
                             macOS — значок в строке меню и ⌘⇧2; Linux (X11) —
                             Print Screen; на Wayland назначьте клавишу команде
                             pometka в настройках окружения
      --quit-tray            закрыть фоновый режим
      --demo ШxВ             тестовая картинка вместо снимка (для проверки)
      --demo-overlay ШxВ     тестовый «рабочий стол» из двух мониторов в обычном окне
  -V, --version              показать версию
  -h, --help
";

const HELP_EN: &str = "\
Pometka — screenshots with area selection and annotations

Without arguments: a screenshot of all monitors and area selection on top of the screen
(drag — an area, click — a whole monitor, Ctrl+A — all screens).
On Wayland the system takes the screenshot: the first time it may ask for permission.
On macOS the screen under the cursor is captured (needs the Screen Recording permission).

  -f, --filename FILE        open an image in the editor window (\"-\" reads from stdin)
  -o, --output-filename TEMPLATE  name for Ctrl+S (strftime), by default
                             pometka-%Y-%m-%d_%H-%M-%S.png in Pictures/Screenshots
      --last                 screenshot with the last area already selected
      --text                 select an area and copy the text and QR codes in it;
                             with -f — recognize an image from a file
      --record               record an area as video (up to 60 seconds): a panel with the
                             last area and sound, the first time — a selection;
                             run again to start the recording, once more to stop it
      --new-area             with --record — select a new area
      --record-screen        the same without a selection: record the whole screen, the one
                             with the cursor, or on Wayland the one chosen in the system window
      --settings             settings window: folders, file name, hotkeys, language
      --check-update         update window: is there a new version, and install it
      --update               the same without a window, from the terminal
      --delay SEC            delay before the screenshot
      --fullscreen           open the file full screen
      --early-exit           close after copying or saving
      --tray                 background mode: Windows — tray icon and Print Screen;
                             macOS — menu bar icon and ⌘⇧2; Linux (X11) —
                             Print Screen; on Wayland assign a hotkey to the
                             pometka command in the desktop settings
      --quit-tray            close the background mode
      --demo WxH             test image instead of a screenshot (for checks)
      --demo-overlay WxH     test “desktop” of two monitors in an ordinary window
  -V, --version              show the version
  -h, --help
";

fn demo_image(w: u32, h: u32) -> image::RgbaImage {
    image::RgbaImage::from_fn(w, h, |x, y| {
        let cell = ((x / 64) + (y / 64)) % 2 == 0;
        let r = (x * 255 / w.max(1)) as u8;
        let g = (y * 255 / h.max(1)) as u8;
        let b = if cell { 200 } else { 120 };
        // тонкая сетка через каждые 8 пикселей — видно, мылится ли 1:1
        if x % 8 == 0 || y % 8 == 0 {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([r, g, b, 255])
        }
    })
}

fn icon_png(n: usize) -> Vec<u8> {
    let img = image::RgbaImage::from_raw(n as u32, n as u32, icon::render(n)).expect("значок");
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("PNG");
    png
}

/// Значок macOS: контейнер ICNS из PNG-кадров.
fn icns() -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, n) in [(b"ic11", 32), (b"ic12", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)] {
        let png = icon_png(n);
        body.extend_from_slice(kind);
        body.extend_from_slice(&((png.len() + 8) as u32).to_be_bytes());
        body.extend_from_slice(&png);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn parse_size(spec: &str) -> (u32, u32) {
    spec.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or((3840, 2160))
}

fn fail(msg: &str) -> ! {
    eprintln!("pometka: {msg}");
    #[cfg(not(debug_assertions))]
    {
        rfd::MessageDialog::new().set_title("Pometka").set_description(msg).set_level(rfd::MessageLevel::Error).show();
    }
    std::process::exit(1)
}

fn main() {
    i18n::set(&settings::Settings::load().lang);
    let mut args = pico_args::Arguments::from_env();
    if args.contains(["-h", "--help"]) {
        print!("{}", if i18n::en() { HELP_EN } else { HELP });
        return;
    }
    if args.contains(["-V", "--version"]) {
        println!("pometka {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    // Linux: служебный процесс, который держит скопированную картинку в буфере.
    #[cfg(target_os = "linux")]
    if args.contains("--hold-clipboard") {
        std::process::exit(linux::hold_clipboard());
    }
    #[cfg(windows)]
    use tray as background;
    #[cfg(target_os = "linux")]
    use linux as background;
    #[cfg(target_os = "macos")]
    use macos as background;
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        if args.contains("--quit-tray") {
            background::quit();
            return;
        }
        // macOS: открыли Pometka.app из Finder или Dock — значок в строке меню
        // (повторное открытие, когда значок уже есть, делает снимок).
        #[cfg(target_os = "macos")]
        let as_app = macos::launched_as_app();
        #[cfg(not(target_os = "macos"))]
        let as_app = false;
        if as_app || args.contains("--tray") {
            if let Err(e) = background::run() {
                fail(&tf!("фоновый режим: {e}", "background mode: {e}"));
            }
            return;
        }
    }
    // Служебное: значок программы в PNG (пакет Linux, README) или ICNS (Pometka.app).
    if let Ok(Some(p)) = args.opt_value_from_str::<_, String>("--write-icon") {
        let res = if p.ends_with(".icns") { std::fs::write(&p, icns()) } else { std::fs::write(&p, icon_png(256)) };
        res.unwrap_or_else(|e| fail(&format!("{p}: {e}")));
        return;
    }
    if args.contains("--settings") {
        settings_window();
        return;
    }
    if args.contains("--check-update") {
        update::window(args.contains("--when-idle")).unwrap_or_else(|e| fail(&e));
        return;
    }
    if args.contains("--update") {
        if let Err(e) = update::console() {
            eprintln!("pometka: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Ok(Some(spec)) = args.opt_value_from_str::<_, String>("--recorder") {
        capture::make_dpi_aware();
        record::run(&spec);
        return;
    }
    let last = args.contains("--last");
    let whole = args.contains("--record-screen");
    let fresh = args.contains("--new-area");
    let pick: Option<String> = args.opt_value_from_str("--pick-area").unwrap_or(None);
    let goal = if pick.is_some() {
        record::PICK.store(true, std::sync::atomic::Ordering::Relaxed);
        app::Goal::Record
    } else if whole || args.contains("--record") {
        // Запись уже идёт — та же клавиша её останавливает.
        if record::stop_running() {
            return;
        }
        record::check().unwrap_or_else(|e| fail(&e));
        // Wayland: область выбирают на кадре того потока, который пишется.
        #[cfg(target_os = "linux")]
        if linux::is_wayland() {
            return wayrec::run(None, whole, fresh);
        }
        app::Goal::Record
    } else if args.contains("--text") {
        app::Goal::Text
    } else {
        app::Goal::Shot
    };
    let file: Option<String> = args.opt_value_from_str(["-f", "--filename"]).unwrap_or(None);
    let output: Option<String> = args.opt_value_from_str(["-o", "--output-filename"]).unwrap_or(None);
    let delay: Option<f32> = args.opt_value_from_str("--delay").unwrap_or(None);
    let fullscreen = args.contains("--fullscreen");
    let mut early_exit = args.contains("--early-exit");
    let demo: Option<String> = args.opt_value_from_str("--demo").unwrap_or(None);
    let demo_overlay: Option<String> = args.opt_value_from_str("--demo-overlay").unwrap_or(None);

    capture::make_dpi_aware();
    #[cfg(windows)]
    if args.contains("--diag") {
        let d = capture::diag();
        print!("{d}");
        let _ = std::fs::write(std::env::temp_dir().join("pometka-diag.txt"), d);
        return;
    }

    let mut overlay: Option<app::Overlay> = None;
    let img = if let Some(spec) = demo {
        let (w, h) = parse_size(&spec);
        demo_image(w, h)
    } else if let Some(spec) = demo_overlay {
        let (w, h) = parse_size(&spec);
        let half = (w / 2) as f32;
        overlay = Some(app::Overlay {
            origin: (0, 0),
            size: (w, h),
            monitors: vec![
                Rect::from_min_max(pos2(0.0, 0.0), pos2(half, h as f32)),
                Rect::from_min_max(pos2(half, 0.0), pos2(w as f32, h as f32)),
            ],
            cursor: pos2(half * 1.5, h as f32 / 2.0),
            keep_window: std::env::var_os("POMETKA_DEMO_PLACE").is_none(),
            fit: std::env::var_os("POMETKA_DEMO_FIT").is_some(),
            frames: 0,
            focused: false,
        });
        // Для скриншотов README: подложить готовую картинку вместо тестовой сетки.
        match std::env::var_os("POMETKA_DEMO_IMAGE") {
            Some(p) => image::open(p).map(|i| i.to_rgba8()).unwrap_or_else(|_| demo_image(w, h)),
            None => demo_image(w, h),
        }
    } else if let Some(p) = &pick {
        // Кадр записываемого экрана: окно на весь экран, как при снимке.
        let img = image::open(p).unwrap_or_else(|e| fail(&tf!("не открывается кадр экрана: {e}", "cannot open the screen frame: {e}"))).to_rgba8();
        let (w, h) = img.dimensions();
        overlay = Some(app::Overlay {
            origin: (0, 0),
            size: (w, h),
            monitors: vec![Rect::from_min_size(pos2(0.0, 0.0), eframe::egui::vec2(w as f32, h as f32))],
            cursor: pos2(w as f32 / 2.0, h as f32 / 2.0),
            keep_window: false,
            fit: true,
            frames: 0,
            focused: false,
        });
        img
    } else if let Some(f) = &file {
        let loaded = if f == "-" {
            let mut buf = Vec::new();
            std::io::stdin().read_to_end(&mut buf).map_err(|e| e.to_string()).and_then(|_| image::load_from_memory(&buf).map_err(|e| e.to_string()))
        } else {
            image::open(f).map_err(|e| e.to_string())
        };
        loaded.unwrap_or_else(|e| fail(&tf!("не удалось открыть {f}: {e}", "could not open {f}: {e}"))).to_rgba8()
    } else {
        if let Some(d) = delay {
            std::thread::sleep(std::time::Duration::from_secs_f32(d));
        }
        let desk = capture::capture_desktop().unwrap_or_else(|e| fail(&e));
        update::after_shot();
        let (w, h) = desk.image.dimensions();
        early_exit = true;
        if !desk.overlay {
            // Wayland, системный диалог: область уже выбрана — сразу редактор.
            desk.image
        } else {
        overlay = Some(app::Overlay {
            origin: desk.origin,
            size: (w, h),
            monitors: desk.monitors.iter().map(|m| Rect::from_min_max(pos2(m[0] as f32, m[1] as f32), pos2(m[2] as f32, m[3] as f32))).collect(),
            cursor: pos2(desk.cursor.0 as f32, desk.cursor.1 as f32),
            keep_window: false,
            fit: cfg!(target_os = "linux") && desk.monitors.len() == 1 && wayland(),
            frames: 0,
            focused: false,
        });
        desk.image
        }
    };

    // Записать весь экран: выделять нечего, сразу панель записи.
    if let (true, Some(ov)) = (whole, &overlay) {
        let screen = ov.screen();
        record::spawn(screen, screen, record::ONCE).unwrap_or_else(|e| fail(&e));
        return;
    }
    // Область прошлого видео на том же экране — сразу панель с ней.
    if let (app::Goal::Record, false, None, Some(ov)) = (&goal, fresh, &pick, &overlay) {
        let last = ov.monitors.iter().map(|m| ov.desk(*m)).find_map(|m| Some((record::remembered(m)?, m)));
        if let Some(((area, all), screen)) = last {
            record::spawn(area, screen, if all { record::WHOLE } else { 0 }).unwrap_or_else(|e| fail(&e));
            return;
        }
    }

    let (w, h) = img.dimensions();
    let mut vp = eframe::egui::ViewportBuilder::default()
        .with_title(format!("Pometka — {w}×{h}"))
        .with_app_id("pometka")
        .with_icon(std::sync::Arc::new(eframe::egui::IconData { rgba: icon::render(64), width: 64, height: 64 }));
    match &overlay {
        Some(ov) if ov.fit && !ov.keep_window => {
            // Wayland: положение окна задаёт композитор — окно без рамки на весь экран.
            vp = vp.with_decorations(false).with_fullscreen(true);
        }
        #[cfg(target_os = "linux")]
        Some(ov) if !ov.keep_window => {
            // X11: окно без рамки сразу на весь рабочий стол. Масштаб winit = 1,
            // чтобы логические координаты совпали с физическими пикселями снимка.
            std::env::set_var("WINIT_X11_SCALE_FACTOR", "1");
            vp = vp
                .with_decorations(false)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_position([ov.origin.0 as f32, ov.origin.1 as f32])
                .with_inner_size([w as f32, h as f32]);
        }
        #[cfg(target_os = "macos")]
        Some(ov) if !ov.keep_window => {
            // Окно без рамки точно на дисплей (координаты в пунктах); уровень окна
            // выше строки меню выставляется на первом кадре (capture::place_window).
            let (pw, ph) = macos::overlay_points(w, h, ov.origin);
            vp = vp
                .with_decorations(false)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_position([ov.origin.0 as f32, ov.origin.1 as f32])
                .with_inner_size([pw, ph]);
        }
        #[cfg(windows)]
        Some(ov) if !ov.keep_window => {
            // Точное положение и размер (в физических пикселях) выставляются через Win32
            // на первом кадре, пока окно ещё не показано.
            let _ = ov;
            vp = vp
                .with_decorations(false)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_position([0.0, 0.0])
                .with_inner_size([w as f32 / 2.0, h as f32 / 2.0]);
        }
        Some(_) => {
            vp = vp.with_inner_size([w as f32 / 1.5, h as f32 / 1.5]).with_resizable(false);
        }
        None => {
            vp = vp.with_min_inner_size([480.0, 320.0]);
            vp = if fullscreen { vp.with_fullscreen(true) } else { vp.with_inner_size([1280.0, 800.0]) };
        }
    }

    let opts = app::Options {
        goal,
        output,
        last,
        early_exit,
        overlay,
    };
    let script = script::Script::from_env();
    let native = eframe::NativeOptions { viewport: vp, ..Default::default() };
    if let Err(e) = eframe::run_native("Pometka", native, Box::new(move |cc| Ok(Box::new(app::App::new(cc, img, opts, script))))) {
        fail(&tf!("не удалось открыть окно: {e}", "could not open the window: {e}"));
    }
}

fn settings_title() -> &'static str {
    t!("Pometka — настройки", "Pometka — Settings")
}

fn settings_window() {
    capture::make_dpi_aware();
    let vp = eframe::egui::ViewportBuilder::default()
        .with_title(settings_title())
        .with_app_id("pometka")
        .with_icon(std::sync::Arc::new(eframe::egui::IconData { rgba: icon::render(64), width: 64, height: 64 }))
        .with_inner_size([540.0, if wayland() { 665.0 } else { 575.0 }])
        .with_resizable(false);
    let native = eframe::NativeOptions { viewport: vp, ..Default::default() };
    if let Err(e) = eframe::run_native("Pometka settings", native, Box::new(|cc| Ok(Box::new(settings::Window::new(cc))))) {
        fail(&tf!("не удалось открыть окно: {e}", "could not open the window: {e}"));
    }
}

/// Сеанс Wayland (на других системах — нет).
fn wayland() -> bool {
    #[cfg(target_os = "linux")]
    return linux::is_wayland();
    #[cfg(not(target_os = "linux"))]
    false
}
