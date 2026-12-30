// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Запись видео на Wayland.
//!
//! Экран отдаёт системный портал ScreenCast: пользователь один раз выбирает монитор, портал даёт
//! поток PipeWire. Поток читает и сжимает отдельный процесс gst-launch-1.0, звук — из PulseAudio.
//!
//! Место окон на Wayland задаёт система, и панель с кнопкой «Стоп» попала бы в кадр. Поэтому окна
//! (выбор области по кадру потока, выбор звука) — отдельные процессы, которых к началу записи уже
//! нет. Останавливают запись той же командой, кнопкой в уведомлении, системным значком записи;
//! через `LIMIT` секунд она заканчивается сама.

#![cfg(target_os = "linux")]

use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use ashpd::zbus;

use crate::record::{mark, new_file, show_in_folder, Area, Outer, FPS, LIMIT};

// ---------- Что установлено ----------

/// Кодировщики и звук, которые нашлись в системе.
struct Codecs {
    video: &'static str,
    audio: Option<&'static str>,
    /// Поток экрана может закончиться сам (остановили системным значком): тогда закрыть файл сразу.
    /// Умеет PipeWire новее 1.2.
    eos: bool,
}

const VIDEO: [(&str, &str); 3] = [
    ("x264enc", "x264enc speed-preset=veryfast tune=zerolatency pass=quant quantizer=21 key-int-max=30 ! video/x-h264,profile=high"),
    ("openh264enc", "openh264enc bitrate=8000000 gop-size=30 ! h264parse"),
    ("vah264enc", "vah264enc ! h264parse"),
];
const AUDIO: [(&str, &str); 4] = [
    ("fdkaacenc", "fdkaacenc bitrate=160000"),
    ("avenc_aac", "avenc_aac bitrate=160000"),
    ("voaacenc", "voaacenc bitrate=160000"),
    ("lamemp3enc", "lamemp3enc bitrate=160"),
];

fn codecs() -> Result<Codecs, String> {
    let list = Command::new("gst-inspect-1.0").stdin(Stdio::null()).stderr(Stdio::null()).output();
    let launch = Command::new("gst-launch-1.0").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status();
    let (Ok(list), Ok(_)) = (list, launch) else { return Err(advice("GStreamer")) };
    let mut c = choose(&String::from_utf8_lossy(&list.stdout))?;
    let about = Command::new("gst-inspect-1.0").arg("pipewiresrc").stderr(Stdio::null()).output();
    c.eos = about.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("on-disconnect"));
    Ok(c)
}

fn choose(list: &str) -> Result<Codecs, String> {
    let have = |name: &str| list.lines().any(|l| l.split(':').nth(1).is_some_and(|n| n.trim() == name));
    for (name, what) in [("pipewiresrc", t!("модуля PipeWire", "the PipeWire module")), ("videoconvert", t!("основных модулей GStreamer", "the basic GStreamer modules")), ("mp4mux", t!("модуля MP4", "the MP4 module")), ("pngenc", t!("модуля PNG", "the PNG module"))] {
        if !have(name) {
            return Err(advice(what));
        }
    }
    let Some(video) = VIDEO.iter().find(|(n, _)| have(n)) else { return Err(advice(t!("кодировщика H.264", "an H.264 encoder"))) };
    let sound = have("pulsesrc") && have("audiomixer");
    Ok(Codecs { video: video.1, audio: AUDIO.iter().find(|(n, _)| sound && have(n)).map(|a| a.1), eos: false })
}

pub fn check() -> Result<(), String> {
    codecs().map(|_| ())
}

fn advice(what: &str) -> String {
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    tf!("Для записи видео на Wayland не хватает {what}. {}", "Recording video on Wayland needs {what}. {}", packages(&os))
}

fn packages(os: &str) -> String {
    let ids: String = os.lines().filter_map(|l| l.strip_prefix("ID=").or(l.strip_prefix("ID_LIKE="))).collect::<Vec<_>>().join(" ").replace('"', "");
    let is = |names: &[&str]| ids.split_whitespace().any(|i| names.contains(&i));
    let cmd = if is(&["debian", "ubuntu"]) {
        "sudo apt install gstreamer1.0-tools gstreamer1.0-pipewire gstreamer1.0-pulseaudio gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav"
    } else if is(&["fedora", "rhel"]) {
        "sudo dnf install gstreamer1 pipewire-gstreamer gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-openh264"
    } else if is(&["arch"]) {
        "sudo pacman -S gstreamer gst-plugin-pipewire gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-libav"
    } else {
        return t!("Установите GStreamer с модулями PipeWire, good, bad и ugly.", "Install GStreamer with the PipeWire, good, bad and ugly plugins.").into();
    };
    tf!("Установите:\n{cmd}", "Install:\n{cmd}")
}

// ---------- Портал ----------

/// Экраны в координатах рабочего стола: x, y, ширина, высота с учётом масштаба.
mod outputs {
    use super::Area;
    use wayland_client::protocol::{wl_output::WlOutput, wl_registry};
    use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1::ZxdgOutputManagerV1, zxdg_output_v1};

    #[derive(Default)]
    struct State {
        manager: Option<ZxdgOutputManagerV1>,
        outputs: Vec<WlOutput>,
        areas: Vec<Area>,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for State {
        fn event(s: &mut Self, reg: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
            let wl_registry::Event::Global { name, interface, version } = e else { return };
            if interface == WlOutput::interface().name {
                s.outputs.push(reg.bind(name, version.min(2), q, ()));
            } else if interface == ZxdgOutputManagerV1::interface().name {
                s.manager = Some(reg.bind(name, version.min(2), q, ()));
            }
        }
    }

    impl Dispatch<zxdg_output_v1::ZxdgOutputV1, usize> for State {
        fn event(s: &mut Self, _: &zxdg_output_v1::ZxdgOutputV1, e: zxdg_output_v1::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
            match e {
                zxdg_output_v1::Event::LogicalPosition { x, y } => s.areas[*i][..2].copy_from_slice(&[x, y]),
                zxdg_output_v1::Event::LogicalSize { width, height } => s.areas[*i][2..].copy_from_slice(&[width, height]),
                _ => {}
            }
        }
    }

    delegate_noop!(State: ignore WlOutput);
    delegate_noop!(State: ignore ZxdgOutputManagerV1);

    /// Пусто, если система не рассказывает о расположении экранов.
    pub fn list() -> Vec<Area> {
        read().unwrap_or_default()
    }

    fn read() -> Option<Vec<Area>> {
        let conn = Connection::connect_to_env().ok()?;
        let mut queue = conn.new_event_queue();
        let q = queue.handle();
        conn.display().get_registry(&q, ());
        let mut s = State::default();
        queue.roundtrip(&mut s).ok()?;
        let m = s.manager.clone()?;
        s.areas = vec![[0; 4]; s.outputs.len()];
        for (i, o) in s.outputs.iter().enumerate() {
            m.get_xdg_output(o, &q, i);
        }
        queue.roundtrip(&mut s).ok()?;
        s.areas.retain(|a| a[2] > 0 && a[3] > 0);
        Some(s.areas)
    }
}

/// Область на снимке всего рабочего стола `of` — экран, на котором её середина,
/// и сама область долями этого экрана. Снимок сделан в одном масштабе для всех экранов.
fn locate(a: Area, of: [i32; 2], outputs: &[Area]) -> Option<(Area, [f64; 4])> {
    let min = |i: usize| outputs.iter().map(|o| o[i]).min();
    let max = |i: usize| outputs.iter().map(|o| o[i] + o[i + 2]).max();
    let (x0, y0, x1, y1) = (min(0)?, min(1)?, max(0)?, max(1)?);
    let (kx, ky) = ((x1 - x0) as f64 / of[0] as f64, (y1 - y0) as f64 / of[1] as f64);
    if (kx / ky - 1.0).abs() > 0.01 {
        return None; // снимок не всего рабочего стола
    }
    let [x, y, w, h] = [a[0] as f64 * kx + x0 as f64, a[1] as f64 * ky + y0 as f64, a[2] as f64 * kx, a[3] as f64 * ky];
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let o = outputs.iter().find(|o| cx >= o[0] as f64 && cx < (o[0] + o[2]) as f64 && cy >= o[1] as f64 && cy < (o[1] + o[3]) as f64)?;
    let (ow, oh) = (o[2] as f64, o[3] as f64);
    // То, что заходит на соседний экран, отрезается: поток показывает только один.
    let (l, t) = ((x - o[0] as f64).max(0.0), (y - o[1] as f64).max(0.0));
    let (r, b) = ((x + w - o[0] as f64).min(ow), (y + h - o[1] as f64).min(oh));
    Some((*o, [l / ow, t / oh, (r - l) / ow, (b - t) / oh]))
}

/// Доли экрана — в точки потока.
fn on_stream([x, y, w, h]: [f64; 4], [sw, sh]: [i32; 2]) -> Area {
    [x * sw as f64, y * sh as f64, w * sw as f64, h * sh as f64].map(|v| v.round() as i32)
}

/// Разрешённый показ экрана: живёт, пока жив объект.
struct Cast {
    portal: Screencast<'static>,
    session: Session<'static, Screencast<'static>>,
    node: u32,
    /// Какой экран выбрал пользователь; нули — портал не сказал.
    screen: Area,
    closed: Arc<AtomicBool>,
}

/// Запомненные разрешения, по строке на экран: «x,y,ширина,высота=ключ», последний выбранный — в конце.
fn token_file() -> Option<PathBuf> {
    crate::settings::config_dir().map(|d| d.join("screencast-token"))
}

fn token_key(screen: Area) -> String {
    screen.map(|v| v.to_string()).join(",") + "="
}

/// Ключ нужного экрана, а без указания — последнего.
fn token_for(text: &str, want: Option<Area>) -> Option<&str> {
    match want.map(token_key) {
        Some(k) => text.lines().find_map(|l| l.strip_prefix(k.as_str())),
        None => text.lines().last().and_then(|l| l.split_once('=')).map(|l| l.1),
    }
}

/// Каждый ключ действует один раз: взамен использованного система даёт новый.
fn token_update(text: &str, used: Option<&str>, screen: Area, new: Option<&str>) -> String {
    let key = token_key(screen);
    let mut out: String = text.lines().filter(|l| !l.starts_with(&key) && used.map_or(true, |u| !l.ends_with(&format!("={u}")))).map(|l| format!("{l}\n")).collect();
    if let Some(n) = new {
        out += &format!("{key}{n}\n");
    }
    out
}

impl Cast {
    /// `want` — экран, на котором выделена область. None — пользователь закрыл системное окно выбора.
    fn open(want: Option<Area>) -> Result<Option<Cast>, String> {
        match pollster::block_on(Self::ask(want)) {
            Ok(c) => Ok(Some(c)),
            Err(ashpd::Error::Response(ResponseError::Cancelled)) => Ok(None),
            Err(ashpd::Error::Response(ResponseError::Other)) => Err(t!("Система не дала записать экран и не объяснила причину", "The system did not allow screen recording and gave no reason").into()),
            Err(ashpd::Error::PortalNotFound(_)) => Err(t!("Портал вашего рабочего стола не умеет показывать экран программам. Нужен xdg-desktop-portal с поддержкой ScreenCast: xdg-desktop-portal-gnome, -kde или -wlr", "Your desktop portal cannot show the screen to programs. You need xdg-desktop-portal with ScreenCast support: xdg-desktop-portal-gnome, -kde or -wlr").into()),
            Err(e) => {
                let e = e.to_string();
                Err(if e.contains("ServiceUnknown") { t!("Не установлен xdg-desktop-portal, без него экран на Wayland не записать", "xdg-desktop-portal is not installed; the screen cannot be recorded on Wayland without it").into() } else { tf!("Система не дала записать экран: {e}", "The system did not allow screen recording: {e}") })
            }
        }
    }

    async fn ask(want: Option<Area>) -> ashpd::Result<Cast> {
        let saved = token_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let token = token_for(&saved, want);
        let portal = Screencast::new().await?;
        let cursor = match portal.available_cursor_modes().await {
            Ok(m) if m.contains(CursorMode::Embedded) => CursorMode::Embedded,
            _ => CursorMode::Hidden,
        };
        let session = portal.create_session().await?;
        portal.select_sources(&session, cursor, SourceType::Monitor.into(), false, token, PersistMode::ExplicitlyRevoked).await?.response()?;
        let got = portal.start(&session, None).await?.response()?;
        let stream = got.streams().first().ok_or(ashpd::Error::NoResponse)?;
        let node = stream.pipe_wire_node_id();
        let screen = match (stream.position(), stream.size()) {
            (Some((x, y)), Some((w, h))) => [x, y, w, h],
            _ => [0; 4],
        };
        if let Some(f) = token_file() {
            let text = token_update(&saved, token, screen, got.restore_token());
            if let Err(e) = f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&f, text)) {
                eprintln!("{}", tf!("pometka: выбор экрана не запомнен: {e}", "pometka: the screen choice was not remembered: {e}"));
            }
        }
        let closed = Arc::new(AtomicBool::new(false));
        let rule = session_closed()?;
        let (flag, mut gone) = (closed.clone(), Box::pin(zbus::MessageStream::for_match_rule(rule, portal.connection(), None).await?));
        // Остановка системным значком записи закрывает сеанс. Session::receive_closed здесь не годится:
        // он ждёт сигнал без данных, а портал присылает с данными.
        let watch = async move { std::future::poll_fn(|cx| zbus::export::futures_core::Stream::poll_next(gone.as_mut(), cx)).await };
        std::thread::spawn(move || {
            pollster::block_on(watch);
            flag.store(true, Ordering::SeqCst);
        });
        Ok(Cast { portal, session, node, screen, closed })
    }

    /// Источник картинки для gst-launch; каждому процессу — своё соединение с PipeWire.
    fn source(&self, cmd: &mut Command) -> Result<(OwnedFd, String), String> {
        let fd = pollster::block_on(self.portal.open_pipe_wire_remote(&self.session)).map_err(|e| tf!("Нет доступа к потоку экрана: {e}", "No access to the screen stream: {e}"))?;
        let n = fd.as_raw_fd();
        // SAFETY: между fork и exec вызывается только fcntl.
        unsafe {
            cmd.pre_exec(move || if libc::fcntl(n, libc::F_SETFD, 0) < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
        Ok((fd, format!("pipewiresrc fd={n} path={} do-timestamp=true keepalive-time=1000 resend-last=true", self.node)))
    }

    /// Один кадр потока: по нему выбирают область, он же даёт точный размер.
    fn frame(&self) -> Result<PathBuf, String> {
        let path = mark("png");
        let _ = std::fs::remove_file(&path);
        let mut cmd = Command::new("gst-launch-1.0");
        let (_fd, src) = self.source(&mut cmd)?;
        let line = format!("{src} num-buffers=1 ! videoconvert ! videoflip video-direction=auto ! videoconvert ! pngenc compression-level=1 ! filesink");
        let mut child = cmd.arg("-q").args(line.split(' ')).arg(format!("location={}", path.display())).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("gst-launch-1.0: {e}"))?;
        let began = Instant::now();
        while matches!(child.try_wait(), Ok(None)) {
            if began.elapsed() > Duration::from_secs(10) {
                let _ = child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
            return Ok(path);
        }
        Err(tf!("Экран не отдаёт картинку. gst-launch-1.0: {}\n{}", "The screen gives no picture. gst-launch-1.0: {}\n{}", out.status, String::from_utf8_lossy(&out.stderr).trim()))
    }

    fn record(&self, crop: Crop, path: &Path, on: [bool; 2], codecs: &Codecs) -> Result<Outer, String> {
        let mut cmd = Command::new("gst-launch-1.0");
        let (_fd, src) = self.source(&mut cmd)?;
        let src = if codecs.eos { src + " on-disconnect=eos" } else { src };
        let line = pipeline(&src, crop, on, codecs);
        let child = cmd
            .args(["-q", "-e"])
            .args(line.split(' '))
            .arg(format!("location={}", path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| tf!("gst-launch-1.0 не запускается: {e}", "gst-launch-1.0 does not start: {e}"))?;
        Ok(Outer { child, began: Instant::now() })
    }
}

fn session_closed() -> zbus::Result<zbus::MatchRule<'static>> {
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal);
    Ok(rule.interface("org.freedesktop.portal.Session")?.member("Closed")?.build())
}

/// Сколько отрезать: слева, сверху, справа, снизу.
type Crop = [i32; 4];

/// Поля вокруг области для кадра `w`×`h`; размеры области — чётные, их требует H.264.
fn crop([x, y, aw, ah]: Area, [w, h]: [i32; 2]) -> Crop {
    let (x, y) = (x.clamp(0, w - 2), y.clamp(0, h - 2));
    let (aw, ah) = (aw.clamp(2, w - x) & !1, ah.clamp(2, h - y) & !1);
    [x, y, w - x - aw, h - y - ah]
}

/// Описание записи для gst-launch, без имени файла в конце.
fn pipeline(src: &str, [l, t, r, b]: Crop, on: [bool; 2], codecs: &Codecs) -> String {
    const QUEUE: &str = "queue max-size-buffers=0 max-size-bytes=0 max-size-time=5000000000";
    let mut s = format!(
        "{src} ! {QUEUE} ! videoconvert ! videoflip video-direction=auto ! videocrop left={l} top={t} right={r} bottom={b} \
         ! videorate skip-to-first=true ! video/x-raw,framerate={FPS}/1 ! videoconvert ! video/x-raw,format=I420 ! {QUEUE} ! {} ! {QUEUE} ! mux.",
        codecs.video
    );
    if let Some(enc) = codecs.audio {
        const RAW: &str = "audio/x-raw,rate=48000,channels=2";
        let devs: Vec<_> = on.iter().zip(["@DEFAULT_MONITOR@", "@DEFAULT_SOURCE@"]).filter(|(on, _)| **on).map(|(_, d)| d).collect();
        for d in &devs {
            let to = if devs.len() > 1 { "mix.".to_string() } else { format!("{enc} ! {QUEUE} ! mux.") };
            s += &format!(" pulsesrc device={d} do-timestamp=true provide-clock=false ! {QUEUE} ! audioconvert ! audioresample ! audiorate ! {RAW} ! {to}");
        }
        if devs.len() > 1 {
            s += &format!(" audiomixer name=mix latency=500000000 ! audioconvert ! {RAW} ! {enc} ! {QUEUE} ! mux.");
        }
    }
    // Файл пишется кусками: оборвётся запись — уже снятое откроется.
    s + " mp4mux name=mux fragment-duration=1000 fragment-mode=first-moov-then-finalise ! filesink buffer-mode=unbuffered"
}

// ---------- Уведомления ----------

const STOP: u8 = 1;
const DROP: u8 = 2;
const SHOW: u8 = 3;
const GONE: u8 = 4;

/// Уведомление с кнопками; нажатая кнопка попадает в `pressed`.
struct Note {
    id: u32,
    /// GNOME закрывает уведомление только по просьбе того же соединения.
    conn: zbus::Connection,
    pressed: Arc<AtomicU8>,
}

const BUS: &str = "org.freedesktop.Notifications";
const BUS_PATH: &str = "/org/freedesktop/Notifications";

impl Note {
    fn show(title: &str, text: &str, buttons: &[(&str, u8)], quiet: bool) -> Option<Note> {
        let pressed = Arc::new(AtomicU8::new(0));
        let res = pollster::block_on(async {
            let conn = zbus::Connection::session().await?;
            let bus = zbus::Proxy::new(&conn, BUS, BUS_PATH, BUS).await?;
            let mut signals = Box::pin(bus.receive_all_signals().await?);
            let keys: Vec<String> = buttons.iter().map(|b| b.1.to_string()).collect();
            let actions: Vec<&str> = buttons.iter().zip(&keys).flat_map(|(b, k)| [k.as_str(), b.0]).collect();
            let hints: std::collections::HashMap<&str, zbus::zvariant::Value> = [("urgency", zbus::zvariant::Value::U8(if quiet { 0 } else { 1 }))].into();
            let id: u32 = bus.call("Notify", &("Pometka", 0u32, "pometka", title, text, actions, hints, if quiet { 0 } else { -1i32 })).await?;
            let out = pressed.clone();
            std::thread::spawn(move || {
                while let Some(m) = pollster::block_on(std::future::poll_fn(|cx| zbus::export::futures_core::Stream::poll_next(signals.as_mut(), cx))) {
                    let head = m.header();
                    let hit = match head.member().map(|m| m.as_str()) {
                        Some("ActionInvoked") => m.body().deserialize::<(u32, String)>().ok().filter(|a| a.0 == id).and_then(|a| a.1.parse().ok()),
                        Some("NotificationClosed") => m.body().deserialize::<(u32, u32)>().ok().filter(|a| a.0 == id).map(|_| GONE),
                        _ => None,
                    };
                    if let Some(k) = hit {
                        // Закрытие приходит следом за нажатием и не должно его затереть.
                        let _ = out.compare_exchange(0, k, Ordering::SeqCst, Ordering::SeqCst);
                    }
                }
            });
            Ok::<_, zbus::Error>((id, conn))
        });
        match res {
            Ok((id, conn)) => Some(Note { id, conn, pressed }),
            Err(e) => {
                eprintln!("{}", tf!("pometka: уведомление не показано: {e}", "pometka: notification not shown: {e}"));
                None
            }
        }
    }

    fn pressed(note: &Option<Note>) -> u8 {
        note.as_ref().map_or(0, |n| n.pressed.load(Ordering::SeqCst))
    }

    fn close(self) {
        let _ = pollster::block_on(self.conn.call_method(Some(BUS), BUS_PATH, Some(BUS), "CloseNotification", &self.id));
    }
}

// ---------- Ход записи ----------

/// Окно отдельным процессом; None — его закрыли без ответа.
fn window(args: &[&std::ffi::OsStr]) -> Option<Vec<i32>> {
    let exe = std::env::current_exe().unwrap_or_else(|e| crate::fail(&e.to_string()));
    let out = Command::new(exe).args(args).stderr(Stdio::inherit()).output().unwrap_or_else(|e| crate::fail(&tf!("окно записи не открывается: {e}", "the recording window does not open: {e}")));
    if !out.status.success() {
        std::process::exit(1); // причину окно уже показало
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let v: Vec<i32> = text.trim().split(',').filter_map(|n| n.parse().ok()).collect();
    (!v.is_empty()).then_some(v)
}

/// Записать видео. `from` — область, уже выбранная на снимке, и размер этого снимка;
/// `whole` — весь экран, без выбора области; `fresh` — не предлагать область прошлого видео.
pub fn run(from: Option<(Area, [i32; 2])>, whole: bool, fresh: bool) {
    let codecs = codecs().unwrap_or_else(|e| crate::fail(&e));
    let screens = outputs::list();
    let from = from.and_then(|(a, of)| locate(a, of, &screens));
    let open = || Cast::open(from.map(|f| f.0)).unwrap_or_else(|e| crate::fail(&e));
    // Экран ещё не запомнен — система сейчас спросит. Уведомление не требует щелчка
    // и убирается вместе с системным окном.
    let saved = token_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let hint = token_for(&saved, from.map(|f| f.0)).is_none().then(|| {
        Note::show(t!("Какой экран записывать?", "Which screen to record?"), t!("Выберите его в системном окне и отметьте «Запомнить» или похожий пункт: тогда система больше не спросит.", "Choose it in the system window and tick “Remember” or a similar option: then the system will not ask again."), &[], false)
    });
    let first = open();
    hint.flatten().map(Note::close);
    let Some(mut cast) = first else { return };
    // Экран один или портал назвал именно тот, где выделена область. Положение сравнивается
    // без размера: некоторые порталы дают размер в точках, а не с учётом масштаба.
    let same = |c: &Cast, want: Area| screens.len() == 1 || (c.screen[2] > 0 && c.screen[..2] == want[..2]);
    if from.is_some_and(|f| cast.screen[2] > 0 && !same(&cast, f.0)) {
        // Выбран другой экран: объяснить и спросить ещё раз.
        let _ = pollster::block_on(cast.session.close());
        let note = Note::show(t!("Выбран другой экран", "Another screen was chosen"), t!("Область выделена на другом экране. Выберите в системном окне тот, где она находится.", "The area was selected on another screen. In the system window choose the screen where it is."), &[], false);
        let second = open();
        note.map(Note::close);
        match second {
            Some(c) => cast = c,
            None => return,
        }
    }
    let png = cast.frame().unwrap_or_else(|e| crate::fail(&e));
    let size = image::image_dimensions(&png).map(|(w, h)| [w as i32, h as i32]);
    let size = size.unwrap_or_else(|e| crate::fail(&tf!("не читается кадр экрана: {e}", "cannot read the screen frame: {e}")));
    let full = [0, 0, size[0], size[1]];
    // Области запоминаются в координатах рабочего стола, как на X11.
    let [ox, oy, ..] = cast.screen;
    let (screen, moved) = ([ox, oy, size[0], size[1]], |[x, y, w, h]: Area, k: i32| [x + k * ox, y + k * oy, w, h]);
    let (mut all, mut keep) = (false, !whole);
    // Снова не тот экран или портал его не назвал — область выбирают на самом потоке.
    let mut area = match from.filter(|f| same(&cast, f.0)) {
        Some(f) => Some(on_stream(f.1, size)),
        None if whole => Some(full),
        None if fresh || from.is_some() => None,
        None => crate::record::remembered(screen).map(|(a, w)| {
            all = w;
            moved(a, -1)
        }),
    };
    let (area, on) = loop {
        let Some(part) = area.or_else(|| window(&["--pick-area".as_ref(), png.as_os_str()]).and_then(|v| v.try_into().ok())) else { break (None, vec![]) };
        let spec = part.iter().chain(&full).chain(&[all as i32]).map(|v| v.to_string()).collect::<Vec<_>>().join(",");
        let Some(on) = window(&["--recorder".as_ref(), format!("ask:{spec}").as_ref()]) else { break (None, vec![]) };
        if on.get(3) == Some(&1) {
            // На панели попросили другую область.
            (area, all, keep) = (None, false, true);
            continue;
        }
        all = on.get(2) == Some(&1);
        if keep {
            crate::record::remember(moved(part, 1), screen, all);
        }
        break (Some(if all { full } else { part }), on);
    };
    let _ = std::fs::remove_file(&png);
    let Some(area) = area else { return };
    let mut on = [on.first() == Some(&1), on.get(1) == Some(&1)];
    let mut warn = "";
    if codecs.audio.is_none() && on != [false; 2] {
        (on, warn) = ([false; 2], t!("Видео без звука: в GStreamer нет модуля PulseAudio или кодировщика звука.", "Video without sound: GStreamer has no PulseAudio module or audio encoder."));
    }
    // Окно должно исчезнуть с экрана до первого кадра.
    std::thread::sleep(Duration::from_millis(400));

    let (_, path) = new_file();
    let crop = crop(area, size);
    let _ = std::fs::remove_file(mark("stop"));
    let _ = std::fs::write(mark("on"), b"1");
    // Тихое уведомление GNOME кладёт сразу в список, поверх экрана оно не появляется.
    // Другие окружения показали бы его в кадре.
    let quiet = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("GNOME"));
    let note = quiet.then(|| Note::show(t!("Идёт запись видео", "Recording video"), &tf!("До {LIMIT} секунд", "Up to {LIMIT} seconds"), &[(t!("Остановить", "Stop"), STOP), (t!("Отменить", "Cancel"), DROP)], true)).flatten();
    let start = |on| {
        cast.record(crop, &path, on, &codecs).unwrap_or_else(|e| {
            let _ = std::fs::remove_file(mark("on"));
            crate::fail(&e)
        })
    };
    let mut rec = start(on);
    let mut beat = Instant::now();
    let mut stopped: Option<Instant> = None;
    let mut cancel = false;
    let res = loop {
        std::thread::sleep(Duration::from_millis(50));
        if stopped.is_none() {
            if beat.elapsed() > Duration::from_secs(1) {
                beat = Instant::now();
                let _ = std::fs::write(mark("on"), b"1");
            }
            let button = Note::pressed(&note);
            cancel = button == DROP;
            let asked = std::fs::remove_file(mark("stop")).is_ok();
            if asked || cancel || button == STOP || cast.closed.load(Ordering::SeqCst) || rec.began.elapsed() >= Duration::from_secs(LIMIT as u64) {
                stopped = Some(Instant::now());
                let _ = std::fs::remove_file(mark("on"));
                // SAFETY: процесс ещё не дождались, его номер не занят другим.
                unsafe { libc::kill(rec.child.id() as i32, libc::SIGINT) };
            }
        } else if stopped.is_some_and(|t| t.elapsed() > Duration::from_secs(if cast.closed.load(Ordering::SeqCst) { 4 } else { 10 })) {
            let _ = rec.child.kill(); // не закрылся сам: снятое до этого уже в файле
        }
        match rec.finished(&path, "gst-launch-1.0") {
            // Нет звукового сервера — запись обрывается сразу; тогда пишется без звука.
            Some(Err(e)) if on != [false; 2] && stopped.is_none() && rec.began.elapsed() < Duration::from_secs(5) => {
                eprintln!("pometka: {e}");
                (on, warn) = ([false; 2], t!("Видео без звука: звук недоступен.", "Video without sound: sound is unavailable."));
                rec = start(on);
            }
            Some(r) => break r,
            None => {}
        }
    };
    let _ = std::fs::remove_file(mark("on"));
    if let Some(n) = note {
        n.close();
    }
    let _ = pollster::block_on(cast.session.close());
    if cancel {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if let Err(e) = res {
        let _ = std::fs::remove_file(&path);
        crate::fail(&e);
    }
    eprintln!("{}", tf!("pometka: видео {}", "pometka: video {}", path.display()));
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let text = if warn.is_empty() { name } else { format!("{name}\n{warn}") };
    let note = Note::show(t!("Видео сохранено", "Video saved"), &text, &[(t!("Показать в папке", "Show in folder"), SHOW)], false);
    let began = Instant::now();
    while note.is_some() && began.elapsed() < Duration::from_secs(60) {
        match Note::pressed(&note) {
            0 => std::thread::sleep(Duration::from_millis(100)),
            SHOW => return show_in_folder(&path),
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_to_stream() {
        assert_eq!(crop([10, 20, 301, 201], [1280, 720]), [10, 20, 970, 500]);
        assert_eq!(crop([0, 0, 1366, 768], [1366, 768]), [0, 0, 0, 0]);
        assert_eq!(crop([-5, 700, 5000, 100], [1280, 719]), [0, 700, 0, 1]);
    }

    #[test]
    fn area_finds_its_screen() {
        let two = [[0, 0, 1920, 1080], [1920, 0, 1280, 720]];
        // Снимок вдвое крупнее, область на втором экране, поток в точках этого экрана.
        let (o, part) = locate([4000, 200, 640, 360], [6400, 2160], &two).unwrap();
        assert_eq!(o, two[1]);
        assert_eq!(on_stream(part, [2560, 1440]), [160, 200, 640, 360]);
        // Область на стыке остаётся на экране, где её середина, без чужой части.
        let (o, part) = locate([1800, 0, 200, 100], [3200, 1080], &two).unwrap();
        assert_eq!((o, on_stream(part, [1920, 1080])), (two[0], [1800, 0, 120, 100]));
        // Экран слева от главного: координаты отрицательные.
        let left = [[-1280, 0, 1280, 720], [0, 0, 1280, 720]];
        assert_eq!(locate([10, 10, 100, 100], [2560, 720], &left).unwrap().0, left[0]);
        assert!(locate([0, 0, 9, 9], [1920, 1080], &two).is_none());
        assert!(locate([0, 0, 9, 9], [1920, 1080], &[]).is_none());
    }

    #[test]
    fn tokens_by_screen() {
        let (a, b) = ([0, 0, 1920, 1080], [1920, 0, 1280, 720]);
        let t = token_update("", None, a, Some("one"));
        let t = token_update(&t, None, b, Some("two"));
        assert_eq!((token_for(&t, Some(a)), token_for(&t, Some(b)), token_for(&t, None)), (Some("one"), Some("two"), Some("two")));
        // Использованный ключ заменяется, чужой остаётся; «не запоминать» — ключа нет.
        let t = token_update(&t, Some("one"), a, Some("three"));
        assert_eq!(t, "1920,0,1280,720=two\n0,0,1920,1080=three\n");
        assert_eq!(token_for(&token_update(&t, Some("three"), a, None), Some(a)), None);
        assert_eq!(token_for("", None), None);
    }

    #[test]
    fn picks_what_is_installed() {
        let list = |names: &str| names.split(' ').map(|n| format!("plug:  {n}: Что-то: ещё\n")).collect::<String>();
        let base = "pipewiresrc videoconvert mp4mux pngenc";
        let c = choose(&list(&format!("{base} openh264enc pulsesrc audiomixer lamemp3enc"))).ok().unwrap();
        assert!(c.video.starts_with("openh264enc") && c.audio.unwrap().starts_with("lamemp3enc"));
        assert!(choose(&list(&format!("{base} x264enc avenc_aac"))).ok().unwrap().audio.is_none());
        assert!(choose(&list(base)).err().unwrap().contains("H.264"));
        assert!(choose(&list("x264enc")).err().unwrap().contains("PipeWire"));
        assert!(packages("NAME=x\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n").contains("apt install"));
        assert!(packages("ID=fedora\n").contains("dnf install"));
        assert!(!packages("ID=void\n").contains("sudo"));
    }

    #[test]
    fn sound_branches() {
        let c = Codecs { video: "v", audio: Some("a"), eos: false };
        assert!(!pipeline("src", [0; 4], [false; 2], &c).contains("pulsesrc"));
        let one = pipeline("src", [0; 4], [false, true], &c);
        assert!(one.contains("@DEFAULT_SOURCE@") && !one.contains("MONITOR") && !one.contains("mix"));
        assert_eq!(pipeline("src", [0; 4], [true; 2], &c).matches("! mix.").count(), 2);
    }
}
