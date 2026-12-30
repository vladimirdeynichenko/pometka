// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Обновление программы: раз в день спросить у GitHub номер последней версии, предложить её,
//! скачать, сверить контрольную сумму и поставить поверх текущей.
//!
//! Скачивает curl — он есть в Windows 10+, macOS и почти любом Linux (запасной — wget).
//! Кроме самого запроса к GitHub ничего не отправляется. Проверку запускает обычный снимок,
//! а окно появляется, только когда снимок закрыт и видео не пишется.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, RichText, ViewportCommand};

use crate::settings;

const API: &str = "https://api.github.com/repos/vladimirdeynichenko/pometka/releases/latest";
const PAGE: &str = "https://github.com/vladimirdeynichenko/pometka/releases/latest";
const FILES: &str = "https://github.com/vladimirdeynichenko/pometka/releases/download/";
const NOW: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 24 * 3600;
const TEMP: &str = "pometka-update-";

const ASSET: &str = if cfg!(windows) {
    "-Setup.exe"
} else if cfg!(target_os = "macos") {
    "-macos.dmg"
} else if cfg!(target_arch = "x86_64") {
    "-linux-x86_64.tar.gz"
} else {
    "-нет-сборки"
};

// ---------- Последняя версия ----------

#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    notes: String,
    /// Адрес, размер и SHA-256 файла для этой системы.
    file: Option<(String, u64, String)>,
}

fn numbers(v: &str) -> Option<Vec<u32>> {
    v.trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect()
}

fn newer(v: &str, than: &str) -> bool {
    matches!((numbers(v), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// Ответ GitHub. `files` — начало адреса, с которого разрешено скачивать.
fn parse(json: &str, files: &str) -> Result<Release, String> {
    let j: serde_json::Value = serde_json::from_str(json).map_err(|e| tf!("непонятный ответ GitHub: {e}", "unexpected answer from GitHub: {e}"))?;
    let version = j["tag_name"].as_str().map(|t| t.trim_start_matches('v').to_string()).filter(|v| numbers(v).is_some());
    let file = j["assets"].as_array().into_iter().flatten().find_map(|a| {
        let url = a["browser_download_url"].as_str().filter(|u| u.starts_with(files) && u.ends_with(ASSET))?;
        let sum = a["digest"].as_str()?.strip_prefix("sha256:").filter(|s| s.len() == 64)?;
        Some((url.to_string(), a["size"].as_u64()?, sum.to_lowercase()))
    });
    Ok(Release { version: version.ok_or(t!("в ответе GitHub нет номера версии", "the answer from GitHub has no version number"))?, notes: j["body"].as_str().unwrap_or_default().into(), file })
}

/// Для проверок: `POMETKA_UPDATE_API` — адрес ответа вместо GitHub, файлы берутся рядом с ним.
fn source() -> (String, String) {
    match std::env::var("POMETKA_UPDATE_API") {
        Ok(a) => (a.clone(), a[..a.rfind('/').map_or(0, |i| i + 1)].to_string()),
        Err(_) => (API.into(), FILES.into()),
    }
}

fn latest() -> Result<Release, String> {
    let (api, files) = source();
    let dir = temp_dir()?;
    let out = dir.join("latest.json");
    let res = fetch(&api, &out, 30, &Job::default()).and_then(|_| std::fs::read_to_string(&out).map_err(|e| e.to_string()));
    let _ = std::fs::remove_dir_all(&dir);
    parse(&res?, &files)
}

// ---------- Скачивание ----------

/// Что делает фоновый поток: его можно остановить, пока идёт скачивание.
#[derive(Default)]
struct Job {
    stop: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Job {
    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(c) = self.child.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
    }
}

/// Команда без чёрного окна консоли в Windows.
fn command(exe: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    c
}

fn curl() -> PathBuf {
    // Полный путь: рядом с программой не должен подхватиться чужой curl.exe.
    match std::env::var_os("SystemRoot") {
        Some(r) if cfg!(windows) => PathBuf::from(r).join("System32").join("curl.exe"),
        _ => "curl".into(),
    }
}

fn fetch(url: &str, to: &Path, seconds: u32, job: &Job) -> Result<(), String> {
    let mut c = command(curl());
    c.args(["-fsSL", "-A", "pometka", "--connect-timeout", "15", "--max-time", &seconds.to_string()]);
    if url.starts_with("https:") {
        c.args(["--proto", "=https"]);
    }
    c.arg("-o").arg(to).arg("--").arg(url);
    let mut started = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
    if started.is_err() && cfg!(target_os = "linux") {
        let mut w = Command::new("wget");
        w.args(["-nv", "-U", "pometka", "-T", "30", "-t", "2", "-O"]).arg(to).arg("--").arg(url);
        started = w.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
    }
    let mut child = started.map_err(|e| if cfg!(target_os = "linux") { t!("для обновления нужен curl или wget", "updating needs curl or wget").to_string() } else { tf!("не запускается curl: {e}", "curl does not start: {e}") })?;
    let mut err = child.stderr.take();
    *job.child.lock().unwrap() = Some(child);
    let status = loop {
        if job.stop.load(Ordering::Relaxed) {
            if let Some(mut c) = job.child.lock().unwrap().take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            return Err(t!("отменено", "cancelled").into());
        }
        if let Some(s) = job.child.lock().unwrap().as_mut().and_then(|c| c.try_wait().transpose()) {
            break s.map_err(|e| e.to_string())?;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if status.success() {
        return Ok(());
    }
    let mut text = Vec::new();
    if let Some(e) = err.as_mut() {
        let _ = std::io::Read::read_to_end(e, &mut text);
    }
    let text = String::from_utf8_lossy(&text);
    Err(tf!("нет связи с GitHub ({})", "no connection to GitHub ({})", text.lines().last().unwrap_or(t!("причина неизвестна", "reason unknown")).trim()))
}

/// Новая папка во временных файлах, доступная только этому пользователю.
fn temp_dir() -> Result<PathBuf, String> {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("{TEMP}{}-{t}", std::process::id()));
    #[allow(unused_mut)]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Убрать скачанное в прошлый раз: в Windows установщик работает уже после выхода программы.
fn clean() {
    for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(3600)));
        if old && e.file_name().to_string_lossy().starts_with(TEMP) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn sha256(p: &Path) -> std::io::Result<String> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    std::io::copy(&mut std::fs::File::open(p)?, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// ---------- Установка ----------

/// Что заменять: программу, поставленную не нашим способом (из пакета, из сборки), не трогаем.
fn place() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let writable = |dir: &Path| {
        let probe = dir.join(format!(".pometka-{}", std::process::id()));
        std::fs::write(&probe, b"").is_ok() && std::fs::remove_file(&probe).is_ok()
    };
    if cfg!(windows) {
        // Установщик сам знает папку и при установке «для всех» спросит права.
        return exe.with_file_name("unins000.exe").exists().then_some(exe);
    }
    if cfg!(target_os = "macos") {
        let app = exe.ancestors().nth(3)?.to_path_buf();
        // Запуск прямо из образа диска или из карантина: менять там нечего.
        let odd = app.starts_with("/Volumes") || app.to_string_lossy().contains("/AppTranslocation/");
        return (app.extension()? == "app" && !odd && writable(app.parent()?)).then_some(app);
    }
    let built = exe.components().any(|c| c.as_os_str() == "target");
    (!built && writable(exe.parent()?)).then_some(exe)
}

#[cfg(not(windows))]
fn run(c: &mut Command) -> Result<(), String> {
    let name = c.get_program().to_string_lossy().into_owned();
    let out = c.stdin(Stdio::null()).output().map_err(|e| format!("{name}: {e}"))?;
    let err = String::from_utf8_lossy(&out.stderr);
    if out.status.success() { Ok(()) } else { Err(format!("{name}: {}", err.lines().last().unwrap_or(t!("ошибка", "error")).trim())) }
}

/// Windows: установщик тихо ставит версию поверх, закрывает и снова запускает значок в трее.
#[cfg(windows)]
fn install(file: &Path, _: &Path, _: &Path) -> Result<(), String> {
    Command::new(file).args(["/SILENT", "/SP-", "/NORESTART"]).spawn().map_err(|e| tf!("не запускается установщик: {e}", "the installer does not start: {e}"))?;
    // Пока программа работает, её файл не заменить.
    std::process::exit(0)
}

#[cfg(target_os = "macos")]
fn install(file: &Path, app: &Path, dir: &Path) -> Result<(), String> {
    let disk = dir.join("disk");
    std::fs::create_dir(&disk).map_err(|e| e.to_string())?;
    run(Command::new("hdiutil").args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"]).arg(&disk).arg(file))?;
    let name = |s: &str| app.with_file_name(format!(".Pometka-{s}.app"));
    let (new, old) = (name("new"), name("old"));
    let _ = std::fs::remove_dir_all(&new);
    let _ = std::fs::remove_dir_all(&old);
    let res = run(Command::new("ditto").arg(disk.join("Pometka.app")).arg(&new))
        .and_then(|_| run(Command::new("codesign").args(["--verify", "--deep", "--strict"]).arg(&new)))
        .and_then(|_| run(Command::new(new.join("Contents/MacOS/pometka")).arg("--version")))
        .and_then(|_| std::fs::rename(app, &old).map_err(|e| tf!("не заменяется {}: {e}", "cannot replace {}: {e}", app.display())))
        .and_then(|_| {
            std::fs::rename(&new, app).map_err(|e| {
                let _ = std::fs::rename(&old, app);
                tf!("не заменяется {}: {e}", "cannot replace {}: {e}", app.display())
            })
        });
    let _ = run(Command::new("hdiutil").args(["detach", "-force"]).arg(&disk));
    let _ = std::fs::remove_dir_all(&new);
    res?;
    let _ = std::fs::remove_dir_all(&old);
    crate::macos::restart_app(app);
    Ok(())
}

#[cfg(target_os = "linux")]
fn install(file: &Path, exe: &Path, dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    run(Command::new("tar").arg("-xzf").arg(file).arg("-C").arg(dir))?;
    let from = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).find(|p| p.join("pometka").is_file()).ok_or(t!("в архиве нет программы", "the archive does not contain the program"))?;
    let new = exe.with_file_name(".pometka-new");
    let res = std::fs::copy(from.join("pometka"), &new)
        .and_then(|_| std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)))
        .map_err(|e| format!("{}: {e}", new.display()))
        // Новая версия может не запуститься в старой системе — тогда остаётся прежняя.
        .and_then(|_| run(Command::new(&new).arg("--version")).map_err(|e| tf!("новая версия здесь не запускается: {e}", "the new version does not run here: {e}")))
        .and_then(|_| std::fs::rename(&new, exe).map_err(|e| format!("{}: {e}", exe.display())));
    if res.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    res?;
    // Пункты меню, которые поставил install.sh.
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")));
    if let Some(menu) = data.map(|d| d.join("applications/pometka.desktop")) {
        let ours = format!("Exec={}", exe.display());
        if std::fs::read_to_string(&menu).is_ok_and(|t| t.contains(&ours)) {
            if let Ok(t) = std::fs::read_to_string(from.join("pometka.desktop")) {
                let _ = std::fs::write(&menu, t.replace("Exec=pometka", &ours));
            }
        }
    }
    crate::linux::restart(exe);
    Ok(())
}

/// Скачать, сверить и поставить. `at` сообщает долю скачанного; 1 — идёт установка.
fn apply(r: &Release, job: &Job, at: impl Fn(f32) + Sync) -> Result<(), String> {
    let to = place().ok_or(t!("эта копия Pometka поставлена не установщиком, обновите её вручную", "this copy of Pometka was not set up by the installer, update it manually"))?;
    let (url, size, sum) = r.file.as_ref().ok_or(t!("в новой версии нет файла для этой системы", "the new version has no file for this system"))?;
    if crate::record::busy() {
        return Err(t!("идёт запись видео, сначала закончите её", "a video is being recorded, finish it first").into());
    }
    let dir = temp_dir()?;
    let file = dir.join(url.rsplit('/').next().unwrap_or("pometka"));
    let done = AtomicBool::new(false);
    let res = std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                at(std::fs::metadata(&file).map_or(0.0, |m| m.len() as f32 / (*size).max(1) as f32).min(0.99));
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let got = fetch(url, &file, 1800, job);
        done.store(true, Ordering::Relaxed);
        got
    })
    .and_then(|_| {
        let same = std::fs::metadata(&file).is_ok_and(|m| m.len() == *size) && sha256(&file).is_ok_and(|s| s == *sum);
        same.then_some(()).ok_or(t!("файл скачался с ошибкой: контрольная сумма не совпала", "the file was damaged during download: the checksum does not match").into())
    })
    .and_then(|_| {
        at(1.0);
        install(&file, &to, &dir)
    });
    let _ = std::fs::remove_dir_all(&dir);
    res
}

// ---------- Когда проверять ----------

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn remember(checked: u64, skip: &str) {
    let _ = settings::write("update.ini", &[("checked", checked.to_string()), ("skip", skip.to_string())]);
}

fn skipped() -> String {
    settings::read("update.ini").remove("skip").unwrap_or_default()
}

fn due(checked: Option<u64>, now: u64) -> bool {
    // Время в будущем — часы переводили.
    checked.map_or(true, |c| c > now || now - c >= DAY)
}

/// Обычный снимок сделан: если сегодня ещё не проверяли, запустить проверку отдельным процессом.
/// Он держит трубу к этому процессу и покажет окно, только когда снимок закроют.
pub fn after_shot() {
    let last = settings::read("update.ini").get("checked").and_then(|v| v.parse().ok());
    if cfg!(debug_assertions) || std::env::var_os("POMETKA_SCRIPT").is_some() || !due(last, unix_now()) || !settings::Settings::load().updates {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let child = Command::new(exe).args(["--check-update", "--when-idle"]).env_remove("POMETKA_APP").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Ok(c) = child {
        std::mem::forget(c.stdin);
    }
}

/// `--check-update --when-idle`: молча проверить и дождаться, пока снимок закроют.
fn wait_for_offer() -> Option<Release> {
    let skip = skipped();
    remember(unix_now(), &skip);
    clean();
    let r = match latest() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("pometka: {e}");
            remember(unix_now().saturating_sub(DAY - 3600), &skip); // ещё раз через час
            return None;
        }
    };
    if !newer(&r.version, NOW) || r.version == skip {
        return None;
    }
    let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new());
    loop {
        std::thread::sleep(Duration::from_secs(2));
        if !crate::record::busy() {
            return Some(r);
        }
    }
}

/// `pometka --update`: обновиться без окна.
pub fn console() -> Result<(), String> {
    let r = latest()?;
    if !newer(&r.version, NOW) {
        println!("{}", tf!("pometka {NOW} — последняя версия", "pometka {NOW} is the latest version"));
        return Ok(());
    }
    println!("pometka {NOW} → {}", r.version);
    apply(&r, &Job::default(), |_| {})?;
    println!("{}", tf!("Готово.", "Done."));
    Ok(())
}

// ---------- Окно ----------

#[derive(Clone)]
enum State {
    Checking,
    Latest,
    Offer(Release),
    Loading(f32),
    Done(String),
    /// Причина и можно ли обновить вручную со страницы.
    Failed(String),
}

struct Window {
    state: Arc<Mutex<State>>,
    job: Arc<Job>,
    worker: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
    can: bool,
    /// Снимок своего окна в файл и выход — для проверки (`POMETKA_UPDATE_SHOT`).
    shot: Option<PathBuf>,
    frames: u32,
}

impl Window {
    fn work(&self, ctx: &egui::Context, f: impl FnOnce(&Job, &(dyn Fn(State) + Sync)) + Send + 'static) {
        let (state, job, ctx) = (self.state.clone(), self.job.clone(), ctx.clone());
        *self.worker.lock().unwrap() = Some(std::thread::spawn(move || {
            f(&job, &|s| {
                *state.lock().unwrap() = s;
                ctx.request_repaint();
            })
        }));
    }

    fn check(&self, ctx: &egui::Context) {
        self.work(ctx, |_, set| {
            clean();
            set(match latest() {
                Ok(r) if newer(&r.version, NOW) => State::Offer(r),
                Ok(_) => State::Latest,
                Err(e) => State::Failed(e),
            });
        });
    }

    fn install(&self, ctx: &egui::Context, r: Release) {
        *self.state.lock().unwrap() = State::Loading(0.0);
        self.work(ctx, move |job, set| {
            let res = apply(&r, job, |p| set(State::Loading(p)));
            set(match res {
                Ok(()) => State::Done(r.version),
                Err(e) => State::Failed(e),
            });
        });
    }
}

fn open_page() {
    #[cfg(windows)]
    let c = command("explorer.exe").arg(PAGE).spawn();
    #[cfg(target_os = "macos")]
    let c = command("open").arg(PAGE).spawn();
    #[cfg(target_os = "linux")]
    let c = command("xdg-open").arg(PAGE).spawn();
    if let Err(e) = c {
        eprintln!("{}", tf!("pometka: страница не открылась: {e}", "pometka: the page did not open: {e}"));
    }
}

/// «Что нового» без разметки: (заголовок ли, текст). Дальше списка файлов не читаем.
/// Описание на двух языках: сначала русское, потом раздел «### In English».
fn plain(notes: &str, en: bool) -> Vec<(bool, String)> {
    const ENGLISH: &str = "### In English";
    let skip = if en { notes.lines().position(|l| l.trim_end() == ENGLISH).map_or(0, |i| i + 1) } else { 0 };
    let end = ["### Файлы", "### Files", ENGLISH];
    let link = regex_lite::Regex::new(r"\[([^\]]+)\]\([^)]+\)").unwrap();
    notes
        .lines()
        .skip(skip)
        .skip_while(|l| l.trim().is_empty())
        .take_while(|l| l.trim_end() != "---" && !end.iter().any(|e| l.starts_with(e)))
        .map(|l| {
            let t = link.replace_all(l.trim_end(), "$1").replace("**", "").replace('`', "");
            let head = t.starts_with('#');
            let t = t.trim_start_matches('#');
            let t = if head { t.trim() } else { t };
            (head, t.strip_prefix("- ").map_or(t.to_string(), |r| format!("•  {r}")))
        })
        .collect()
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.frames == 0 && matches!(*self.state.lock().unwrap(), State::Checking) {
            self.check(ctx);
        }
        self.frames += 1;
        let state = self.state.lock().unwrap().clone();
        if let Some(p) = &self.shot {
            if !matches!(state, State::Checking) && settings::save_shot(ctx, p) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !matches!(state, State::Loading(_));
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(18.0)).show(ctx, |ui| {
            ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
            let title = |ui: &mut egui::Ui, t: &str| {
                ui.label(RichText::new(t).size(18.0).strong());
                ui.add_space(6.0);
            };
            match state {
                State::Checking => {
                    title(ui, t!("Проверяю обновления", "Checking for updates"));
                    ui.spinner();
                }
                State::Latest => {
                    title(ui, t!("У вас последняя версия", "You have the latest version"));
                    ui.label(format!("Pometka {NOW}"));
                    ui.add_space(12.0);
                    close |= ui.button(t!("Закрыть", "Close")).clicked();
                }
                State::Offer(r) => {
                    title(ui, &tf!("Вышла Pometka {}", "Pometka {} is available", r.version));
                    let how = if self.can { t!("Настройки и снимки сохранятся.", "Settings and screenshots will be kept.") } else { t!("Эту копию можно обновить только вручную.", "This copy can only be updated manually.") };
                    ui.label(RichText::new(tf!("У вас {NOW}. {how}", "You have {NOW}. {how}")).color(Color32::from_gray(160)));
                    ui.add_space(8.0);
                    let rest = ui.available_height() - 48.0;
                    egui::ScrollArea::vertical().max_height(rest).auto_shrink(false).show(ui, |ui| {
                        for (head, t) in plain(&r.notes, crate::i18n::en()) {
                            if head { ui.strong(t) } else { ui.label(t) };
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let main = egui::Button::new(RichText::new(if self.can { t!("Обновить", "Update") } else { t!("Открыть страницу", "Open the page") }).color(Color32::WHITE)).fill(Color32::from_rgb(0xe1, 0x1d, 0x48));
                        if ui.add(main).clicked() {
                            if self.can {
                                self.install(ctx, r.clone());
                            } else {
                                open_page();
                                close = true;
                            }
                        }
                        close |= ui.button(t!("Позже", "Later")).on_hover_text(t!("Напомнить завтра", "Remind me tomorrow")).clicked();
                        if ui.button(t!("Пропустить эту версию", "Skip this version")).on_hover_text(t!("Не напоминать до следующей версии", "Do not remind me until the next version")).clicked() {
                            remember(unix_now(), &r.version);
                            close = true;
                        }
                    });
                }
                State::Loading(p) => {
                    title(ui, if p < 1.0 { t!("Скачиваю обновление", "Downloading the update") } else { t!("Устанавливаю", "Installing") });
                    ui.add(egui::ProgressBar::new(p).show_percentage());
                }
                State::Done(v) => {
                    title(ui, &tf!("Pometka обновлена до {v}", "Pometka updated to {v}"));
                    if cfg!(target_os = "macos") {
                        ui.label(t!("При следующем снимке macOS может снова спросить разрешение «Запись экрана». Если Pometka в списке уже есть, выключите и включите её.", "At the next screenshot macOS may ask for the Screen Recording permission again. If Pometka is already in the list, turn it off and on."));
                    }
                    ui.add_space(12.0);
                    close |= ui.button(t!("Закрыть", "Close")).clicked();
                }
                State::Failed(e) => {
                    title(ui, t!("Не получилось обновить", "Could not update"));
                    ui.label(e);
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button(t!("Скачать вручную", "Download manually")).clicked() {
                            open_page();
                            close = true;
                        }
                        close |= ui.button(t!("Закрыть", "Close")).clicked();
                    });
                }
            }
        });
        if close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

/// `pometka --check-update`: окно обновления.
pub fn window(when_idle: bool) -> Result<(), String> {
    let state = if when_idle {
        match wait_for_offer() {
            Some(r) => State::Offer(r),
            None => return Ok(()),
        }
    } else {
        State::Checking
    };
    crate::capture::make_dpi_aware();
    let vp = egui::ViewportBuilder::default()
        .with_title(t!("Pometka — обновление", "Pometka — Update"))
        .with_app_id("pometka")
        .with_icon(Arc::new(egui::IconData { rgba: crate::icon::render(64), width: 64, height: 64 }))
        .with_inner_size([520.0, 400.0])
        // Само появилось — не перехватывать набор текста в другой программе.
        .with_active(!when_idle)
        .with_resizable(false);
    let (job, worker) = (Arc::new(Job::default()), Arc::new(Mutex::new(None)));
    let win = Window { state: Arc::new(Mutex::new(state)), job: job.clone(), worker: worker.clone(), can: place().is_some(), shot: std::env::var_os("POMETKA_UPDATE_SHOT").map(PathBuf::from), frames: 0 };
    let native = eframe::NativeOptions { viewport: vp, ..Default::default() };
    let res = eframe::run_native(
        "Pometka update",
        native,
        Box::new(|cc| {
            cc.egui_ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
            Ok(Box::new(win))
        }),
    );
    // Окно закрыли: скачивание остановить, а начатую установку довести до конца.
    job.cancel();
    let last = worker.lock().unwrap().take();
    if let Some(w) = last {
        let _ = w.join();
    }
    res.map_err(|e| tf!("не удалось открыть окно: {e}", "could not open the window: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.10.0", "0.9.9") && newer("v1.0", "0.9.9") && newer("0.7.1", "0.7.0"));
        assert!(!newer("0.7.0", "0.7.0") && !newer("0.6.9", "0.7.0") && !newer("0.8.0-beta", "0.7.0") && !newer("", "0.7.0"));
        assert!(numbers(NOW).is_some());
    }

    #[test]
    fn checks_once_a_day() {
        assert!(due(None, 5) && due(Some(10), 5) && due(Some(0), DAY));
        assert!(!due(Some(10), DAY));
    }

    #[test]
    fn github_answer() {
        let sum = "a".repeat(64);
        let json = |url: &str, digest: &str| format!(r#"{{"tag_name":"v0.8.0","body":"Новое","assets":[{{"browser_download_url":"{url}","size":7,"digest":"{digest}"}}]}}"#);
        let good = format!("{FILES}v0.8.0/pometka-0.8.0{ASSET}");
        let r = parse(&json(&good, &format!("sha256:{sum}")), FILES).unwrap();
        assert_eq!((r.version.as_str(), r.file), ("0.8.0", Some((good.clone(), 7, sum.clone()))));
        // Чужой адрес и файл без контрольной суммы не берём.
        for (url, digest) in [(format!("https://example.com/x{ASSET}"), format!("sha256:{sum}")), (good, "".into())] {
            assert_eq!(parse(&json(&url, &digest), FILES).unwrap().file, None);
        }
        assert!(parse("{}", FILES).is_err() && parse("не json", FILES).is_err());
    }

    #[test]
    fn notes_without_markup() {
        let t = plain("**Видео.** См. [0.6.2](https://x)\n### Linux\n- Кнопка `V`\n### Файлы\nнет", false);
        assert_eq!(t, [(false, "Видео. См. 0.6.2".into()), (true, "Linux".into()), (false, "•  Кнопка V".into())]);
    }

    #[test]
    fn notes_in_two_languages() {
        let both = "По-русски\n### Файлы\nсписок\n### In English\n\nIn English\n### Linux\n- `V` button\n### Files\nlist";
        assert_eq!(plain(both, false), [(false, "По-русски".into())]);
        assert_eq!(plain(both, true), [(false, "In English".into()), (true, "Linux".into()), (false, "•  V button".into())]);
        // Без английской части показывается что есть.
        assert_eq!(plain("По-русски\n### In English\nIn English", false), [(false, "По-русски".into())]);
        assert_eq!(plain("По-русски", true), [(false, "По-русски".into())]);
    }
}
