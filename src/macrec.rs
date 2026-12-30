// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Запасная запись экрана на Mac через AVFoundation — когда screencapture
//! отказывается записывать видео (так бывает, например, на macOS 13 с Intel).

use std::ffi::{c_char, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_graphics::display::CGDisplay;
use objc2::encode::{Encode, Encoding};
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}

type Id = *mut AnyObject;

/// Чем закончилась запись: пустая строка — успешно. Пишет делегат из чужого потока.
static DONE: Mutex<Option<String>> = Mutex::new(None);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point(pub f64, pub f64);
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Size(pub f64, pub f64);
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CgRect(pub Point, pub Size);
unsafe impl Encode for CgRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CmTime {
    value: i64,
    scale: i32,
    flags: u32,
    epoch: i64,
}
unsafe impl Encode for CmTime {
    const ENCODING: Encoding = Encoding::Struct("?", &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING]);
}

unsafe fn text(s: &str) -> Id {
    let c = CString::new(s).unwrap_or_default();
    msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()]
}

unsafe fn error(e: Id) -> String {
    if e.is_null() {
        return t!("неизвестная ошибка", "unknown error").into();
    }
    let s: Id = msg_send![e, localizedDescription];
    let p: *const c_char = if s.is_null() { std::ptr::null() } else { msg_send![s, UTF8String] };
    let code: isize = msg_send![e, code];
    if p.is_null() { tf!("код {code}", "code {code}") } else { tf!("{} (код {code})", "{} (code {code})", CStr::from_ptr(p).to_string_lossy()) }
}

extern "C" fn finished(_: Id, _: Sel, _output: Id, _url: Id, _from: Id, err: Id) {
    let res = if err.is_null() { String::new() } else { unsafe { error(err) } };
    if let Ok(mut d) = DONE.lock() {
        *d = Some(res);
    }
}

fn delegate_class() -> Option<&'static AnyClass> {
    const NAME: &str = "PometkaRecordingDelegate";
    if let Some(c) = AnyClass::get(NAME) {
        return Some(c);
    }
    let mut b = ClassBuilder::new(NAME, class!(NSObject))?;
    if let Some(p) = AnyProtocol::get("AVCaptureFileOutputRecordingDelegate") {
        b.add_protocol(p);
    }
    unsafe {
        b.add_method(sel!(captureOutput:didFinishRecordingToOutputFileAtURL:fromConnections:error:), finished as extern "C" fn(Id, Sel, Id, Id, Id, Id));
    }
    Some(b.register())
}

/// Объекты намеренно не освобождаются: процесс записи живёт до конца одного видео.
pub struct Own {
    session: Id,
    output: Id,
    pub began: Instant,
    stopped: Option<Instant>,
    /// Запуск сеанса закончился: система может долго думать или ждать ответа на запрос.
    ready: Arc<AtomicBool>,
    recording: bool,
}

impl Own {
    /// Область — в пунктах, начало в левом верхнем углу главного экрана.
    pub fn start([x, y, w, h]: [i32; 4], path: &Path, mic: bool, fps: i32) -> Result<Own, String> {
        let (cx, cy) = (x as f64 + w as f64 / 2.0, y as f64 + h as f64 / 2.0);
        let ids = CGDisplay::active_displays().map_err(|e| tf!("нет списка дисплеев: {e}", "no list of displays: {e}"))?;
        let id = ids.iter().copied().find(|&id| {
            let b = CGDisplay::new(id).bounds();
            cx >= b.origin.x && cy >= b.origin.y && cx < b.origin.x + b.size.width && cy < b.origin.y + b.size.height
        });
        let id = id.unwrap_or(CGDisplay::main().id);
        let b = CGDisplay::new(id).bounds();
        // AVFoundation считает от левого нижнего угла своего экрана.
        let crop = CgRect(Point(x as f64 - b.origin.x, b.origin.y + b.size.height - (y + h) as f64), Size(w as f64, h as f64));
        *DONE.lock().map_err(|e| e.to_string())? = None;
        let _ = std::fs::remove_file(path);

        unsafe {
            let session: Id = msg_send![class!(AVCaptureSession), new];
            let screen: Id = msg_send![class!(AVCaptureScreenInput), alloc];
            let screen: Id = msg_send![screen, initWithDisplayID: id];
            if session.is_null() || screen.is_null() {
                return Err(t!("AVFoundation не даёт доступ к экрану", "AVFoundation gives no access to the screen").into());
            }
            let _: () = msg_send![screen, setCropRect: crop];
            let _: () = msg_send![screen, setCapturesCursor: Bool::YES];
            let _: () = msg_send![screen, setMinFrameDuration: CmTime { value: 1, scale: fps, flags: 1, epoch: 0 }];
            let can: Bool = msg_send![session, canAddInput: screen];
            if !can.as_bool() {
                return Err(t!("AVFoundation не принимает экран как источник", "AVFoundation does not accept the screen as a source").into());
            }
            let _: () = msg_send![session, addInput: screen];

            if mic {
                let dev: Id = msg_send![class!(AVCaptureDevice), defaultDeviceWithMediaType: text("soun")];
                if dev.is_null() {
                    return Err(t!("микрофон не найден", "no microphone found").into());
                }
                let mut err: Id = std::ptr::null_mut();
                let input: Id = msg_send![class!(AVCaptureDeviceInput), deviceInputWithDevice: dev, error: &mut err];
                if input.is_null() {
                    return Err(tf!("микрофон: {}", "microphone: {}", error(err)));
                }
                let can: Bool = msg_send![session, canAddInput: input];
                if can.as_bool() {
                    let _: () = msg_send![session, addInput: input];
                }
            }

            let output: Id = msg_send![class!(AVCaptureMovieFileOutput), new];
            // Без деления на фрагменты: иначе в записи без звука теряется хвост.
            let _: () = msg_send![output, setMovieFragmentInterval: CmTime { value: 0, scale: 0, flags: 0, epoch: 0 }];
            let can: Bool = msg_send![session, canAddOutput: output];
            if !can.as_bool() {
                return Err(t!("AVFoundation не может писать видео в файл", "AVFoundation cannot write video to a file").into());
            }
            let _: () = msg_send![session, addOutput: output];
            // Запуск блокирует поток, а панель должна жить.
            let ready = Arc::new(AtomicBool::new(false));
            let (r, s) = (ready.clone(), session as usize);
            std::thread::spawn(move || {
                let _: () = msg_send![s as Id, startRunning];
                r.store(true, Ordering::Release);
            });
            Ok(Own { session, output, began: Instant::now(), stopped: None, ready, recording: false })
        }
    }

    /// Сеанс запущен — начать писать в файл.
    fn begin(&mut self, path: &Path) -> Result<(), String> {
        unsafe {
            let running: Bool = msg_send![self.session, isRunning];
            let link: Id = msg_send![self.output, connectionWithMediaType: text("vide")];
            if !running.as_bool() || link.is_null() {
                return Err(t!("запись не запускается", "recording does not start").into());
            }
            let class = delegate_class().ok_or(t!("нет класса для записи", "no class for recording"))?;
            let delegate: Id = msg_send![class, new];
            let url: Id = msg_send![class!(NSURL), fileURLWithPath: text(&path.to_string_lossy())];
            let _: () = msg_send![self.output, startRecordingToOutputFileURL: url, recordingDelegate: delegate];
        }
        self.recording = true;
        self.began = Instant::now();
        Ok(())
    }

    pub fn stop(&mut self) {
        if self.stopped.is_none() {
            self.stopped = Some(Instant::now());
            if self.recording {
                // Остановка внутри ждёт главный поток: из него самого она зависает.
                let o = self.output as usize;
                std::thread::spawn(move || unsafe {
                    let _: () = msg_send![o as Id, stopRecording];
                });
            }
        }
    }

    pub fn finished(&mut self, path: &Path) -> Option<Result<(), String>> {
        if !self.recording {
            if self.stopped.is_some() {
                return Some(Err(t!("остановлено раньше, чем началась запись", "stopped before the recording began").into()));
            }
            if self.ready.load(Ordering::Acquire) {
                return self.begin(path).err().map(Err);
            }
            let slow = self.began.elapsed() > Duration::from_secs(15);
            return slow.then(|| Err(t!("система не ответила за 15 секунд. Проверьте, что Pometka разрешена запись экрана", "the system did not respond within 15 seconds. Check that Pometka is allowed to record the screen").into()));
        }
        let told = DONE.lock().ok().and_then(|mut d| d.take());
        let res = match told {
            Some(e) => e,
            None => {
                // Делегата могли не позвать: судить по самому файлу.
                if self.stopped?.elapsed() < Duration::from_secs(10) {
                    return None;
                }
                t!("запись не закрыла файл", "the recording did not close the file").into()
            }
        };
        let s = self.session as usize;
        std::thread::spawn(move || unsafe {
            let _: () = msg_send![s as Id, stopRunning];
        });
        // Ошибка бывает и у целого файла, например когда закончилось место.
        if std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
            return Some(Ok(()));
        }
        Some(Err(if res.is_empty() { t!("AVFoundation не создала файл", "AVFoundation did not create the file").into() } else { res }))
    }
}
