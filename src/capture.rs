// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Захват экрана и работа с окном оверлея (Windows; Linux и macOS — в linux.rs и macos.rs).
//!
//! Процесс заранее объявляется Per-Monitor-DPI-aware v2: тогда все координаты
//! и снимок — в физических пикселях (иначе Windows отдаёт картинку, уменьшенную
//! под масштаб 150 %/200 %, и 4K превращается в мыло).

use image::RgbaImage;

/// Снимок всего рабочего стола (все мониторы).
pub struct Desktop {
    pub image: RgbaImage,
    /// Левый верхний угол виртуального экрана в физических пикселях (может быть отрицательным).
    pub origin: (i32, i32),
    /// Прямоугольники мониторов [l, t, r, b] относительно `origin`.
    pub monitors: Vec<[i32; 4]>,
    /// Курсор относительно `origin`.
    pub cursor: (i32, i32),
    /// Показывать выделение области поверх экрана (иначе — обычное окно редактора,
    /// например на Wayland, где область уже выбрана системным диалогом).
    pub overlay: bool,
}

/// Должна вызываться до создания окна.
#[cfg(windows)]
pub fn make_dpi_aware() {
    use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    unsafe {
        if let Err(e) = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) {
            eprintln!("pometka: SetProcessDpiAwarenessContext: {e}");
        }
    }
}

/// Диагностика без снимка экрана: режим DPI, виртуальный экран и мониторы.
#[cfg(windows)]
pub fn diag() -> String {
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    use windows::Win32::UI::HiDpi::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn collect(m: HMONITOR, _dc: HDC, r: *mut RECT, data: LPARAM) -> BOOL {
        let v = &mut *(data.0 as *mut Vec<(HMONITOR, RECT)>);
        v.push((m, *r));
        BOOL(1)
    }
    unsafe {
        let aw = GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext());
        let mut out = format!(
            "awareness={} virtual=({}, {}) {}x{}
",
            aw.0,
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN)
        );
        let mut v: Vec<(HMONITOR, RECT)> = Vec::new();
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut v as *mut _ as isize));
        for (m, r) in v {
            let (mut dx, mut dy) = (0u32, 0u32);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            out += &format!("monitor ({}, {})-({}, {}) {}x{} dpi={}
", r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top, dx);
        }
        out
    }
}

#[cfg(not(windows))]
pub fn make_dpi_aware() {}

/// GDI BitBlt прямоугольника экрана (физические пиксели) в RGBA.
#[cfg(windows)]
fn grab(left: i32, top: i32, w: i32, h: i32) -> Result<RgbaImage, String> {
    use windows::Win32::Graphics::Gdi::*;
    if w <= 0 || h <= 0 {
        return Err(t!("пустая область экрана", "the screen area is empty").into());
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        let ok = BitBlt(mem, 0, 0, w, h, screen, left, top, SRCCOPY | CAPTUREBLT);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        ok.map_err(|e| format!("BitBlt: {e}"))?;
        if lines == 0 {
            return Err(t!("GetDIBits вернул 0 строк", "GetDIBits returned 0 lines").into());
        }
        for p in buf.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        RgbaImage::from_raw(w as u32, h as u32, buf).ok_or_else(|| t!("буфер", "buffer").into())
    }
}

#[cfg(windows)]
pub fn capture_desktop() -> Result<Desktop, String> {
    use windows::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };

    unsafe extern "system" fn collect(_m: HMONITOR, _dc: HDC, r: *mut RECT, data: LPARAM) -> BOOL {
        let v = &mut *(data.0 as *mut Vec<RECT>);
        v.push(*r);
        BOOL(1)
    }

    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let mut rects: Vec<RECT> = Vec::new();
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut rects as *mut _ as isize));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let image = grab(x, y, w, h)?;
        let monitors = rects.iter().map(|r| [r.left - x, r.top - y, r.right - x, r.bottom - y]).collect();
        Ok(Desktop { image, origin: (x, y), monitors, cursor: (pt.x - x, pt.y - y), overlay: true })
    }
}

#[cfg(target_os = "linux")]
pub fn capture_desktop() -> Result<Desktop, String> {
    crate::linux::capture_desktop()
}

#[cfg(target_os = "macos")]
pub fn capture_desktop() -> Result<Desktop, String> {
    crate::macos::capture_desktop()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn capture_desktop() -> Result<Desktop, String> {
    Err(t!("захват экрана на этой системе не поддерживается; передайте файл: pometka -f файл.png", "screen capture is not supported on this system; pass a file: pometka -f file.png").into())
}

/// Ставит окно поверх всех точно на прямоугольник в физических пикселях.
/// Возвращает true, если окно уже там (тогда ничего не делает).
#[cfg(windows)]
pub fn place_window(hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> bool {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetWindowPos, HWND_TOPMOST, SWP_NOOWNERZORDER};
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        if r.left == x && r.top == y && r.right - r.left == w && r.bottom - r.top == h {
            return true;
        }
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOOWNERZORDER);
        false
    }
}

/// Сделать окно активным с клавиатурным фокусом. Процесс, запущенный из трея,
/// Windows не пускает на передний план напрямую, поэтому временно присоединяемся
/// к потоку ввода текущего активного окна.
#[cfg(windows)]
pub fn focus_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow};
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        let me = GetCurrentThreadId();
        let fg = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let attached = fg != 0 && fg != me && AttachThreadInput(me, fg, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        if attached {
            let _ = AttachThreadInput(me, fg, false);
        }
    }
}

/// Спрятать окно сразу, не дожидаясь следующего кадра egui.
#[cfg(windows)]
pub fn hide_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, ShowWindow, HWND_NOTOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE};
    unsafe {
        let h = HWND(hwnd as *mut _);
        let _ = SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = ShowWindow(h, SW_HIDE);
    }
}

#[cfg(windows)]
pub fn show_window(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_SHOW};
    unsafe {
        let h = HWND(hwnd as *mut _);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
    focus_window(hwnd);
}

#[cfg(target_os = "macos")]
pub fn place_window(hwnd: isize, _x: i32, _y: i32, _w: i32, _h: i32) -> bool {
    crate::macos::place_window(hwnd)
}

#[cfg(target_os = "macos")]
pub use crate::macos::{focus_window, hide_window, show_window};

#[cfg(not(any(windows, target_os = "macos")))]
pub fn place_window(_hwnd: isize, _x: i32, _y: i32, _w: i32, _h: i32) -> bool {
    true
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn focus_window(_hwnd: isize) {}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn hide_window(_hwnd: isize) {}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn show_window(_hwnd: isize) {}

/// Папка «Изображения» пользователя (с учётом переноса в OneDrive).
pub fn pictures_dir() -> std::path::PathBuf {
    #[cfg(windows)]
    let own = known_folder(&windows::Win32::UI::Shell::FOLDERID_Pictures);
    #[cfg(target_os = "linux")]
    let own = crate::linux::user_dir("XDG_PICTURES_DIR");
    #[cfg(not(any(windows, target_os = "linux")))]
    let own = None;
    own.unwrap_or_else(|| home_dir("Pictures"))
}

/// Папка «Видео» пользователя (на Mac — «Фильмы»).
pub fn videos_dir() -> std::path::PathBuf {
    #[cfg(windows)]
    let own = known_folder(&windows::Win32::UI::Shell::FOLDERID_Videos);
    #[cfg(target_os = "linux")]
    let own = crate::linux::user_dir("XDG_VIDEOS_DIR");
    #[cfg(not(any(windows, target_os = "linux")))]
    let own = None;
    own.unwrap_or_else(|| home_dir(if cfg!(target_os = "macos") { "Movies" } else { "Videos" }))
}

#[cfg(windows)]
fn known_folder(id: &windows::core::GUID) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        (!s.is_empty()).then(|| s.into())
    }
}

fn home_dir(name: &str) -> std::path::PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| std::path::PathBuf::from(h).join(name))
        .unwrap_or_else(|| ".".into())
}
