// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Запись выбранной области на видео, не дольше `LIMIT` секунд, по желанию
//! со звуком компьютера и микрофоном.
//!
//! Пишет отдельный процесс `pometka --recorder` с маленькой панелью: сначала выбор звука
//! и кнопка «Начать», потом время, стоп и отмена.
//! Windows — GDI и Media Foundation (H.264 в MP4), Linux на X11 — установленный ffmpeg,
//! Linux на Wayland — портал и GStreamer (wayrec.rs),
//! macOS — системная программа screencapture, а если она отказала сразу — AVFoundation (macrec.rs).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align, Color32, Layout, Pos2, Rect, RichText, ViewportCommand};

use crate::toolicons::{action_button, paint_action, Action};

/// Предел длительности в секундах.
pub const LIMIT: u32 = 60;
pub const FPS: u32 = 30;
const PANEL: egui::Vec2 = egui::vec2(440.0, 44.0);
/// Прибавка на Wayland: там панели и рамки во время записи нет, поэтому область показана
/// на уменьшенном кадре, а рядом написано, как остановить.
const ASK: egui::Vec2 = egui::vec2(0.0, 112.0);

/// Область: x, y, ширина, высота в координатах рабочего стола.
pub type Area = [i32; 4];

/// Можно ли здесь записывать.
pub fn check() -> Result<(), String> {
    engine::check()
}

/// Окно открыто только для выбора области (`--pick-area`): ответ — в stdout.
pub static PICK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Последнее число задания панели: начать со всего экрана вместо области…
pub const WHOLE: i32 = 1;
/// …и не запоминать выбор (отдельная команда записи экрана).
pub const ONCE: i32 = 2;

/// Область прошлого видео на этом экране и был ли вместо неё выбран весь экран.
pub fn remembered(screen: Area) -> Option<(Area, bool)> {
    let m = crate::settings::read("video.ini");
    let get = |k: &str| -> Option<Area> { m.get(k)?.split(',').filter_map(|n| n.parse().ok()).collect::<Vec<i32>>().try_into().ok() };
    let area = get("area")?;
    (get("screen")? == screen && fits(area, screen)).then(|| (area, m.get("whole").is_some_and(|w| w == "1")))
}

fn fits([x, y, w, h]: Area, [mx, my, mw, mh]: Area) -> bool {
    w >= 64 && h >= 64 && x >= mx && y >= my && x + w <= mx + mw && y + h <= my + mh
}

pub fn remember(area: Area, screen: Area, whole: bool) {
    let list = |a: Area| a.map(|v| v.to_string()).join(",");
    if let Err(e) = crate::settings::write("video.ini", &[("area", list(area)), ("screen", list(screen)), ("whole", (whole as u8).to_string())]) {
        eprintln!("pometka: {e}");
    }
}

pub fn spawn(area: Area, monitor: Area, flags: i32) -> Result<(), String> {
    if area[2] < 64 || area[3] < 64 {
        return Err(t!("Для видео нужна область не меньше 64×64", "Video needs an area of at least 64×64").into());
    }
    if PICK.load(std::sync::atomic::Ordering::Relaxed) {
        println!("{}", area.map(|v| v.to_string()).join(","));
        return Ok(());
    }
    check()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let spec = area.iter().chain(&monitor).chain(&[flags]).map(|v| v.to_string()).collect::<Vec<_>>().join(",");
    std::process::Command::new(exe).args(["--recorder", &spec]).env_remove("POMETKA_SCRIPT").spawn().map(|_| ()).map_err(|e| tf!("Запись не запускается: {e}", "Recording does not start: {e}"))
}

// ---------- Остановка той же клавишей ----------

pub fn mark(ext: &str) -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join(format!("pometka-recording.{ext}"))
}

/// Панель записи открыта или запись идёт.
pub fn busy() -> bool {
    // Открытая панель обновляет свой файл каждую секунду (непустой: запись нуля байт
    // в Windows не меняет время файла).
    std::fs::metadata(mark("on")).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |d| d < Duration::from_secs(3)))
}

/// Если панель записи уже открыта — попросить её начать запись, а идущую — закончить.
pub fn stop_running() -> bool {
    busy() && std::fs::write(mark("stop"), b"").is_ok()
}

// ---------- Панель ----------

enum Stage {
    /// Выбор звука, запись ещё не идёт.
    Ready,
    Recording,
    /// Файл дописывается; true — запись отменена.
    Ending(bool),
    Done(Instant),
}

struct Panel {
    area: Area,
    /// Выделенная область и весь экран; None — выбран сразу весь экран, менять нечего.
    swap: Option<[Area; 2]>,
    screen: Area,
    /// Запомнить эту область для следующего видео.
    keep: bool,
    /// Кадр экрана для уменьшенной картинки (Wayland).
    preview: Option<egui::TextureHandle>,
    rec: Option<engine::Rec>,
    border: Option<engine::Border>,
    path: PathBuf,
    stage: Stage,
    at: Pos2,
    frames: u32,
    beat: Instant,
    /// Звук компьютера и микрофон.
    on: [bool; 2],
    /// Только спросить о звуке: пишет другой процесс (Wayland).
    ask: bool,
    /// Сообщение о звуке, пока его показывают.
    note: Option<(String, Instant)>,
    shot: Option<PathBuf>,
    shot_rec: bool,
    flips: Vec<(f32, usize)>,
}

/// Папка видео (создаётся) и имя нового файла в ней.
pub fn new_file() -> (PathBuf, PathBuf) {
    let dir = crate::settings::Settings::load().video_folder();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        crate::fail(&tf!("не создаётся папка видео {}: {e}", "cannot create the video folder {}: {e}", dir.display()));
    }
    let path = dir.join(crate::settings::expand("pometka-%Y-%m-%d_%H-%M-%S").unwrap_or_default() + engine::EXT);
    (dir, path)
}

pub fn run(spec: &str) {
    // «ask:» — только спросить: область и экран в точках потока, картинка экрана в файле.
    let ask = spec.starts_with("ask:");
    let spec = spec.trim_start_matches("ask:");
    let v: Vec<i32> = spec.split(',').filter_map(|n| n.trim().parse().ok()).collect();
    let flags = v.get(8).copied().unwrap_or(0);
    let Some(&[x, y, w, h, mx, my, mw, mh]) = v.get(..8) else { crate::fail(t!("неверная область записи", "wrong recording area")) };
    #[cfg(target_os = "linux")]
    if !ask && crate::linux::is_wayland() {
        return crate::wayrec::run(Some(([x, y, w, h], [mw, mh])), false, false);
    }
    let set = crate::settings::Settings::load();
    let on = [set.sound, set.mic];
    let _ = new_file(); // папка должна быть доступна до начала записи
    let zone = Rect::from_min_size(pos2(x as f32, y as f32), vec2(w as f32, h as f32));
    let mon = Rect::from_min_size(pos2(mx as f32, my as f32), vec2(mw as f32, mh as f32));

    #[cfg(target_os = "linux")]
    std::env::set_var("WINIT_X11_SCALE_FACTOR", "1");
    let at = place(zone, mon, PANEL);
    let size = if ask { PANEL + ASK } else { PANEL };
    let vp = egui::ViewportBuilder::default()
        .with_title(t!("Pometka — запись", "Pometka — recording"))
        .with_app_id("pometka")
        .with_icon(std::sync::Arc::new(egui::IconData { rgba: crate::icon::render(64), width: 64, height: 64 }))
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_active(false)
        .with_position(at)
        .with_inner_size(size);
    let native = eframe::NativeOptions { viewport: vp, ..Default::default() };
    let res = eframe::run_native(
        "Pometka recorder",
        native,
        Box::new(move |cc| {
            cc.egui_ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
            let _ = std::fs::remove_file(mark("stop"));
            let _ = std::fs::write(mark("on"), b"1");
            let (part, screen) = ([x, y, w, h], [mx, my, mw, mh]);
            let swap = (part != screen).then_some([part, screen]);
            let area = if flags & WHOLE != 0 { screen } else { part };
            let preview = image::open(mark("png")).ok().filter(|_| ask).map(|i| {
                let i = i.thumbnail(480, 270).to_rgba8();
                let size = [i.width() as usize, i.height() as usize];
                cc.egui_ctx.load_texture("frame", egui::ColorImage::from_rgba_unmultiplied(size, i.as_raw()), Default::default())
            });
            let flips = std::env::var("POMETKA_RECORD_FLIP").unwrap_or_default();
            let flips = flips.split(',').filter_map(|s| s.split_once(':')).filter_map(|(t, i)| Some((t.parse().ok()?, i.parse().ok().filter(|i| *i < 2)?))).collect();
            let shot = std::env::var_os("POMETKA_RECORD_SHOT").map(PathBuf::from);
            Ok(Box::new(Panel { area, swap, screen, keep: flags & ONCE == 0, preview, ask, rec: None, border: if ask { None } else { engine::Border::new(area) }, path: PathBuf::new(), stage: Stage::Ready, at, frames: 0, beat: Instant::now(), on, note: None, shot, shot_rec: false, flips }))
        }),
    );
    let _ = std::fs::remove_file(mark("on"));
    if let Err(e) = res {
        crate::fail(&tf!("не удалось открыть окно: {e}", "could not open the window: {e}"));
    }
}

/// Панель под областью, иначе над ней, иначе внутри снизу.
fn place(area: Rect, mon: Rect, size: egui::Vec2) -> Pos2 {
    let gap = 10.0;
    let y = if area.max.y + gap + size.y <= mon.max.y {
        area.max.y + gap
    } else if area.min.y - gap - size.y >= mon.min.y {
        area.min.y - gap - size.y
    } else {
        area.max.y.min(mon.max.y) - gap - size.y
    };
    let x = area.center().x - size.x / 2.0;
    pos2(x.clamp(mon.min.x, (mon.max.x - size.x).max(mon.min.x)), y.max(mon.min.y)).round()
}

impl Panel {
    fn begin(&mut self) {
        if self.ask {
            self.answer(false);
        }
        if self.keep {
            remember(self.swap.map_or(self.area, |s| s[0]), self.screen, self.whole());
        }
        self.path = new_file().1;
        match engine::Rec::start(self.area, &self.path, self.on) {
            Ok(rec) => self.rec = Some(rec),
            Err(e) => {
                let _ = std::fs::remove_file(mark("on"));
                crate::fail(&e);
            }
        }
        self.stage = Stage::Recording;
    }

    /// Wayland: ответ ждёт процесс записи — звук, микрофон, весь ли экран, выбрать ли область заново.
    fn answer(&self, again: bool) -> ! {
        println!("{},{},{},{}", self.on[0] as u8, self.on[1] as u8, self.whole() as u8, again as u8);
        self.leave()
    }

    /// Закрыть панель и выделить другую область.
    fn choose_area(&self) -> ! {
        if self.ask {
            self.answer(true);
        }
        let _ = std::fs::remove_file(mark("on"));
        // Пауза, чтобы панель и рамка не попали в снимок.
        let again = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(["--record", "--new-area", "--delay", "0.3"]).spawn());
        if let Err(e) = again {
            crate::fail(&e.to_string());
        }
        self.leave()
    }

    /// Уменьшенный экран с обведённой областью и подсказка, как остановить.
    fn preview(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(t) = &self.preview {
                let k = (150.0 / t.size_vec2().x).min(90.0 / t.size_vec2().y);
                let (r, _) = ui.allocate_exact_size(t.size_vec2() * k, egui::Sense::hover());
                ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_gray(150));
                let to = |x: i32, y: i32| r.min + vec2(x as f32 / self.screen[2] as f32, y as f32 / self.screen[3] as f32) * r.size();
                let [x, y, w, h] = self.area;
                let part = Rect::from_min_max(to(x, y), to(x + w, y + h));
                ui.painter().rect_stroke(part.shrink(1.0), 1.0f32, egui::Stroke::new(2.0f32, Color32::from_rgb(0xe5, 0x1c, 0x23)));
            }
            ui.vertical(|ui| {
                let [_, _, w, h] = self.area;
                let what = if self.area == self.screen { t!("Весь экран", "Whole screen") } else { t!("Область", "Area") };
                ui.label(format!("{what}  {w}×{h}"));
                ui.label(RichText::new(t!("Остановить: снова запустить запись или нажать значок записи на панели системы", "To stop: run the recording again or click the recording icon on the system panel")).size(12.0).color(Color32::from_gray(170)));
            });
        });
    }

    /// Закрыть панель, ничего не записав.
    fn leave(&self) -> ! {
        let _ = std::fs::remove_file(mark("on"));
        std::process::exit(0);
    }

    fn end(&mut self, cancel: bool) {
        if let (Stage::Recording, Some(rec)) = (&self.stage, &mut self.rec) {
            rec.stop();
            self.stage = Stage::Ending(cancel);
            let _ = std::fs::remove_file(mark("on"));
        }
    }

    /// Писать весь экран вместо выделенной области.
    fn whole(&self) -> bool {
        self.swap.is_some_and(|s| self.area == s[1])
    }

    fn swap_area(&mut self) {
        let Some(s) = self.swap else { return };
        self.area = s[!self.whole() as usize];
        if !self.ask {
            self.border = None; // прежняя рамка убирается до новой
            self.border = engine::Border::new(self.area);
        }
    }

    /// Включить или выключить звук; выбор запоминается.
    fn toggle(&mut self, i: usize) {
        self.on[i] = !self.on[i];
        let mut s = crate::settings::Settings::load();
        [&mut s.sound, &mut s.mic][i].clone_from(&self.on[i]);
        if let Err(e) = s.save() {
            eprintln!("pometka: {e}");
        }
        if let Some(rec) = &mut self.rec {
            rec.set_sound(self.on);
        }
    }

    /// Кнопки звука справа налево; вернёт нажатую.
    fn sound_buttons(&self, ui: &mut egui::Ui) -> Option<usize> {
        let mut flip = None;
        let tip = |what: &str, on: bool| format!("{what}: {}", if on { t!("записывается, нажмите, чтобы выключить", "recorded, click to turn off") } else { t!("не записывается, нажмите, чтобы включить", "not recorded, click to turn on") });
        if action_button(ui, Action::Mic(self.on[1]), self.on[1], true, &tip(t!("Микрофон", "Microphone"), self.on[1])) {
            flip = Some(1);
        }
        if engine::SYSTEM_SOUND && action_button(ui, Action::Sound(self.on[0]), self.on[0], true, &tip(t!("Звук компьютера", "Computer sound"), self.on[0])) {
            flip = Some(0);
        }
        flip
    }
}

impl eframe::App for Panel {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frames += 1;
        if self.frames < 30 {
            engine::dress(frame, self.at, PANEL * ctx.pixels_per_point());
        }
        if self.beat.elapsed() > Duration::from_secs(1) && matches!(self.stage, Stage::Ready | Stage::Recording) {
            self.beat = Instant::now();
            let _ = std::fs::write(mark("on"), b"1");
        }
        if std::fs::remove_file(mark("stop")).is_ok() {
            if matches!(self.stage, Stage::Ready) {
                self.begin();
            } else {
                self.end(false);
            }
        }
        // Окно закрывают — сначала дописать файл.
        if ctx.input(|i| i.viewport().close_requested()) && !matches!(self.stage, Stage::Ready | Stage::Done(_)) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.end(false);
        }
        if !matches!(self.stage, Stage::Done(_)) {
            if let Some(res) = self.rec.as_mut().and_then(|r| r.finished()) {
                self.border = None;
                let _ = std::fs::remove_file(mark("on"));
                if matches!(self.stage, Stage::Ending(true)) {
                    let _ = std::fs::remove_file(&self.path);
                    std::process::exit(0);
                }
                if let Err(e) = res {
                    let _ = std::fs::remove_file(&self.path);
                    crate::fail(&e);
                }
                eprintln!("{}", tf!("pometka: видео {}", "pometka: video {}", self.path.display()));
                self.stage = Stage::Done(Instant::now());
            }
        }

        if let Some((i, text)) = self.rec.as_mut().and_then(|r| r.trouble()) {
            self.on[i] = false;
            if !engine::LIVE_SOUND {
                self.on = [false; 2]; // ffmpeg перезапущен совсем без звука
            }
            self.note = Some((text, Instant::now()));
        }
        self.note.take_if(|n| n.1.elapsed() > Duration::from_secs(4));

        if self.ask {
            egui::TopBottomPanel::bottom("stop").show_separator_line(false).exact_height(ASK.y).show(ctx, |ui| self.preview(ui));
        }
        let frame = egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(10.0, 8.0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui.horizontal_centered(|ui| match &self.stage {
                Stage::Ready => {
                    let (mut start, mut leave) = (false, false);
                    let mut flip = None;
                    let (mut swap, mut other) = (false, false);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        leave = action_button(ui, Action::Cancel, false, true, t!("Закрыть без записи (Esc)", "Close without recording (Esc)"));
                        start = start_button(ui);
                        ui.add_space(4.0);
                        flip = self.sound_buttons(ui);
                        if self.swap.is_some() {
                            let tip = if self.whole() { t!("Записать выделенную область", "Record the selected area") } else { t!("Записать весь экран", "Record the whole screen") };
                            swap = action_button(ui, Action::Screen, self.whole(), true, tip);
                        }
                        other = action_button(ui, Action::Area, false, true, t!("Выбрать другую область", "Select another area"));
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let what = match [self.on[0] && engine::SYSTEM_SOUND, self.on[1]] {
                                [true, true] => t!("Звук и микрофон", "Sound and mic"),
                                [true, false] => t!("Звук компьютера", "Computer sound"),
                                [false, true] => t!("Микрофон", "Microphone"),
                                _ => t!("Без звука", "No sound"),
                            };
                            ui.label(RichText::new(what).color(Color32::from_gray(190)));
                        });
                    });
                    if let Some(i) = flip {
                        self.toggle(i);
                    }
                    if other {
                        self.choose_area();
                    }
                    if swap {
                        self.swap_area();
                    }
                    if leave || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.leave();
                    }
                    if start || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.begin();
                    }
                }
                Stage::Recording => {
                    let t = self.rec.as_ref().map_or(Duration::ZERO, |r| r.elapsed());
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                    paint_action(ui.painter(), r, Action::Record, Color32::from_gray(200));
                    let clock = |s: u32| format!("{}:{:02}", s / 60, s % 60);
                    ui.label(RichText::new(clock((t.as_secs() as u32).min(LIMIT))).monospace().size(15.0).strong());
                    let note = self.note.as_ref().map(|n| n.0.clone());
                    if let Some(n) = &note {
                        ui.label(RichText::new(n).color(Color32::from_rgb(0xff, 0xb0, 0x40)));
                    }
                    if note.is_none() {
                        ui.add(egui::ProgressBar::new(t.as_secs_f32() / LIMIT as f32).desired_width(88.0).desired_height(5.0).fill(Color32::from_rgb(0xe5, 0x1c, 0x23)));
                        ui.label(RichText::new(clock(LIMIT)).monospace().color(Color32::from_gray(150)));
                    }
                    let mut act = None;
                    let mut flip = None;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if action_button(ui, Action::Cancel, false, true, t!("Отменить и удалить запись", "Cancel and delete the recording")) {
                            act = Some(true);
                        }
                        if action_button(ui, Action::Stop, false, true, t!("Остановить и сохранить", "Stop and save")) {
                            act = Some(false);
                        }
                        if engine::LIVE_SOUND {
                            flip = self.sound_buttons(ui);
                        } else {
                            // Звук выбран до начала: показать, что пишется.
                            for (on, icon, tip) in [(self.on[1], Action::Mic(true), t!("Микрофон записывается", "Microphone is being recorded")), (self.on[0] && engine::SYSTEM_SOUND, Action::Sound(true), t!("Звук компьютера записывается", "Computer sound is being recorded"))] {
                                if on {
                                    let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
                                    paint_action(ui.painter(), r.shrink(6.0), icon, Color32::from_gray(200));
                                    resp.on_hover_text(tip);
                                }
                            }
                        }
                    });
                    if let Some(i) = flip {
                        self.toggle(i);
                    }
                    if let Some(cancel) = act {
                        self.end(cancel);
                    }
                }
                Stage::Ending(_) => {
                    ui.spinner();
                    ui.label(t!("Сохраняю видео…", "Saving the video…"));
                }
                Stage::Done(_) => {
                    let mut close = false;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close |= action_button(ui, Action::Cancel, false, true, t!("Закрыть", "Close"));
                        if action_button(ui, Action::Open, false, true, t!("Показать видео в папке", "Show the video in its folder")) {
                            reveal(&self.path);
                            close = true;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let name = self.path.file_name().unwrap_or_default().to_string_lossy();
                            ui.add(egui::Label::new(tf!("Готово: {name}", "Done: {name}")).truncate()).on_hover_text(self.path.display().to_string());
                        });
                    });
                    if close {
                        std::process::exit(0);
                    }
                }
            });
        });
        if let Stage::Done(t) = &mut self.stage {
            // Пока курсор на панели, она не исчезает.
            if ctx.input(|i| i.pointer.has_pointer()) {
                *t = Instant::now();
            } else if t.elapsed() > Duration::from_secs(6) {
                std::process::exit(0);
            }
        }
        self.test_shot(ctx);
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

impl Panel {
    /// Проверка без мыши: кадр своей панели (`POMETKA_RECORD_SHOT`), переключение звука (`POMETKA_RECORD_FLIP`).
    fn test_shot(&mut self, ctx: &egui::Context) {
        // Переключить звук на ходу: «секунда:источник,…».
        if let Some((at, i)) = self.flips.first().copied() {
            if self.rec.as_ref().is_some_and(|r| r.elapsed().as_secs_f32() > at) {
                self.flips.remove(0);
                self.toggle(i);
            }
        }
        let Some(p) = &self.shot else { return };
        // Кадр до начала, потом кадр идущей записи с добавкой «-rec» в имени.
        let recording = matches!(self.stage, Stage::Recording);
        if self.frames == 15 || (recording && !self.shot_rec && self.rec.as_ref().is_some_and(|r| r.elapsed().as_secs() >= 1)) {
            self.shot_rec = recording;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot);
        }
        let img = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some(img) = img {
            let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            if let Some(i) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, raw) {
                let _ = i.save(if recording { p.with_extension("rec.png") } else { p.clone() });
            }
        }
    }
}

/// Красная кнопка «Начать».
fn start_button(ui: &mut egui::Ui) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(92.0, 28.0), egui::Sense::click());
    let red = if resp.hovered() { Color32::from_rgb(0xf2, 0x3a, 0x40) } else { Color32::from_rgb(0xd8, 0x1a, 0x21) };
    ui.painter().rect_filled(r, 6.0f32, red);
    ui.painter().circle_filled(pos2(r.min.x + 16.0, r.center().y), 5.0, Color32::WHITE);
    ui.painter().text(pos2(r.min.x + 28.0, r.center().y), egui::Align2::LEFT_CENTER, t!("Начать", "Start"), egui::FontId::proportional(14.0), Color32::WHITE);
    resp.on_hover_text(tf!("Начать запись, до {LIMIT} секунд (Enter)", "Start recording, up to {LIMIT} seconds (Enter)")).clicked()
}

/// Показать файл в проводнике.
#[cfg(target_os = "linux")]
pub fn show_in_folder(p: &Path) {
    reveal(p);
}

fn reveal(p: &Path) {
    use std::process::Command;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Проводнику нужны кавычки только вокруг пути.
        let _ = Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-R").arg(p).spawn();
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn();
}

/// Запись внешней программой: ffmpeg на Linux, screencapture на Mac.
#[cfg(not(windows))]
pub struct Outer {
    pub child: std::process::Child,
    pub began: Instant,
}

#[cfg(not(windows))]
impl Outer {
    pub fn finished(&mut self, path: &Path, who: &str) -> Option<Result<(), String>> {
        use std::io::Read;
        match self.child.try_wait() {
            Ok(None) => None,
            Err(e) => Some(Err(format!("{who}: {e}"))),
            // Код возврата при остановке бывает разным; главное — непустой файл.
            Ok(Some(_)) if std::fs::metadata(path).is_ok_and(|m| m.len() > 0) => Some(Ok(())),
            Ok(Some(code)) => {
                let mut s = String::new();
                if let Some(e) = self.child.stderr.as_mut() {
                    let _ = e.read_to_string(&mut s);
                }
                Some(Err(tf!("Видео не записалось. {who}: {code}\n{}", "The video was not recorded. {who}: {code}\n{}", s.trim())))
            }
        }
    }
}

// ---------- Windows ----------

#[cfg(windows)]
mod engine {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::core::{w, Result as WinResult, HSTRING};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::UI::WindowsAndMessaging::*;

    use crate::sound::{Mixer, RATE};

    pub const EXT: &str = ".mp4";
    pub const SYSTEM_SOUND: bool = true;
    pub const LIVE_SOUND: bool = true;

    pub fn check() -> Result<(), String> {
        Ok(())
    }

    /// Общее у панели и потока записи.
    #[derive(Default)]
    struct Shared {
        on: [AtomicBool; 2],
        trouble: Mutex<Option<(usize, String)>>,
    }

    pub struct Rec {
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
        began: Arc<OnceLock<Instant>>,
        rx: Receiver<Result<(), String>>,
    }

    impl Rec {
        pub fn start(area: Area, path: &Path, on: [bool; 2]) -> Result<Rec, String> {
            let (tx, rx) = channel();
            let shared = Arc::new(Shared { on: on.map(AtomicBool::new), ..Default::default() });
            let sh = shared.clone();
            let (stop, began) = (Arc::new(AtomicBool::new(false)), Arc::new(OnceLock::new()));
            let (s, b, p) = (stop.clone(), began.clone(), path.to_path_buf());
            std::thread::spawn(move || {
                let res = unsafe { write(area, &p, &s, &b, &sh) };
                let _ = tx.send(res.map_err(|e| tf!("Видео не записалось: {}", "The video was not recorded: {}", e.message())));
            });
            Ok(Rec { shared, stop, began, rx })
        }

        pub fn set_sound(&mut self, on: [bool; 2]) {
            for (a, v) in self.shared.on.iter().zip(on) {
                a.store(v, Ordering::Relaxed);
            }
        }

        /// Источник звука, который не удалось включить, и что об этом сказать.
        pub fn trouble(&mut self) -> Option<(usize, String)> {
            self.shared.trouble.lock().ok()?.take()
        }

        pub fn stop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }

        pub fn elapsed(&self) -> Duration {
            self.began.get().map_or(Duration::ZERO, |t| t.elapsed())
        }

        pub fn finished(&mut self) -> Option<Result<(), String>> {
            use std::sync::mpsc::TryRecvError;
            match self.rx.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(t!("Запись прервалась", "The recording was interrupted").into())),
            }
        }
    }

    /// Панель — на место в физических пикселях и вне записи.
    pub fn dress(frame: &eframe::Frame, at: Pos2, size: egui::Vec2) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(h) = frame.window_handle() else { return };
        let RawWindowHandle::Win32(h) = h.as_raw() else { return };
        unsafe {
            let h = HWND(h.hwnd.get() as *mut _);
            let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            // `at` рассчитан для масштаба 100 %: сдвинуть, чтобы крупная панель осталась по центру и на экране.
            let extra = size - PANEL;
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(windows::Win32::Foundation::POINT { x: at.x as i32, y: at.y as i32 }, MONITOR_DEFAULTTONEAREST), &mut mi);
            let m = mi.rcMonitor;
            let x = ((at.x - extra.x / 2.0) as i32).min(m.right - size.x as i32).max(m.left);
            let y = (at.y as i32).min(m.bottom - size.y as i32).max(m.top);
            let _ = SetWindowPos(h, HWND_TOPMOST, x, y, size.x as i32, size.y as i32, SWP_NOACTIVATE);
        }
    }

    /// Рамка вокруг области, пока жива эта структура.
    pub struct Border(Arc<AtomicBool>);

    impl Border {
        pub fn new(area: Area) -> Option<Border> {
            let off = Arc::new(AtomicBool::new(false));
            let o = off.clone();
            std::thread::spawn(move || unsafe { border(area, &o) });
            Some(Border(off))
        }
    }

    impl Drop for Border {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    unsafe extern "system" fn plain(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, wp, lp)
    }

    /// Красная рамка снаружи области: видно, что записывается. Мышь проходит сквозь неё.
    unsafe fn border([x, y, w, h]: Area, off: &AtomicBool) {
        const T: i32 = 3;
        let class = w!("PometkaRecordFrame");
        let wc = WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: class, hbrBackground: CreateSolidBrush(COLORREF(0x231ce5)), ..Default::default() };
        RegisterClassW(&wc);
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        let Ok(win) = CreateWindowExW(ex, class, w!(""), WS_POPUP, x - T, y - T, w + 2 * T, h + 2 * T, None, None, None, None) else { return };
        let _ = SetLayeredWindowAttributes(win, COLORREF(0), 255, LWA_ALPHA);
        let _ = SetWindowDisplayAffinity(win, WDA_EXCLUDEFROMCAPTURE);
        let ring = CreateRectRgn(0, 0, w + 2 * T, h + 2 * T);
        let hole = CreateRectRgn(T, T, w + T, h + T);
        CombineRgn(ring, ring, hole, RGN_DIFF);
        let _ = DeleteObject(hole);
        SetWindowRgn(win, ring, true); // область теперь принадлежит окну
        let _ = ShowWindow(win, SW_SHOWNOACTIVATE);
        while !off.load(Ordering::Relaxed) {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = DestroyWindow(win);
    }

    /// Размер кадра: чётный и не больше, чем принимает кодировщик H.264.
    pub(super) fn frame_size(w: i32, h: i32) -> (i32, i32) {
        let k = (4096.0 / w as f64).min(2304.0 / h as f64).min(1.0);
        (((w as f64 * k) as i32) & !1, ((h as f64 * k) as i32) & !1)
    }

    /// BGRA → NV12, BT.709 с ограниченным диапазоном.
    pub(super) fn to_nv12(src: &[u8], w: usize, h: usize, dst: &mut [u8]) {
        let (luma, chroma) = dst.split_at_mut(w * h);
        for (s, d) in src.chunks_exact(4).zip(luma.iter_mut()) {
            *d = (16 + ((47 * s[2] as u32 + 157 * s[1] as u32 + 16 * s[0] as u32 + 128) >> 8)) as u8;
        }
        for (rows, out) in src.chunks_exact(w * 8).zip(chroma.chunks_exact_mut(w)) {
            let (top, low) = rows.split_at(w * 4);
            for ((a, b), uv) in top.chunks_exact(8).zip(low.chunks_exact(8)).zip(out.chunks_exact_mut(2)) {
                let sum = |c: usize| a[c] as i32 + a[c + 4] as i32 + b[c] as i32 + b[c + 4] as i32;
                let (b, g, r) = (sum(0), sum(1), sum(2));
                uv[0] = (128 + ((-26 * r - 86 * g + 112 * b + 512) >> 10)) as u8;
                uv[1] = (128 + ((112 * r - 102 * g - 10 * b + 512) >> 10)) as u8;
            }
        }
    }

    unsafe fn writer(path: &Path, w: u32, h: u32, hardware: bool, sound: bool) -> WinResult<(IMFSinkWriter, u32, Option<u32>)> {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(windows::core::Error::empty)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hardware as u32)?;
        let sink = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs)?;
        let media = |sub: &windows::core::GUID| -> WinResult<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            t.SetUINT64(&MF_MT_FRAME_RATE, (FPS as u64) << 32 | 1)?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            Ok(t)
        };
        let out = media(&MFVideoFormat_H264)?;
        let rate = (w as u64 * h as u64 * FPS as u64 / 12).clamp(1_500_000, 20_000_000) as u32;
        out.SetUINT32(&MF_MT_AVG_BITRATE, rate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let i = sink.AddStream(&out)?;
        sink.SetInputMediaType(i, &media(&MFVideoFormat_NV12)?, None)?;
        let audio = if sound {
            let media = |sub: &windows::core::GUID, bytes: u32| -> WinResult<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes)?;
                Ok(t)
            };
            let a = sink.AddStream(&media(&MFAudioFormat_AAC, 20_000)?)?; // 160 кбит/с
            let pcm = media(&MFAudioFormat_PCM, RATE as u32 * 4)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            sink.SetInputMediaType(a, &pcm, None)?;
            Some(a)
        } else {
            None
        };
        sink.BeginWriting()?;
        Ok((sink, i, audio))
    }

    unsafe fn sample(data: &[u8], time: i64, len: i64) -> WinResult<IMFSample> {
        let buf = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut p = std::ptr::null_mut();
        buf.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        buf.Unlock()?;
        buf.SetCurrentLength(data.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buf)?;
        s.SetSampleTime(time)?;
        s.SetSampleDuration(len)?;
        Ok(s)
    }

    unsafe fn write(area: Area, path: &Path, stop: &AtomicBool, began: &OnceLock<Instant>, shared: &Shared) -> WinResult<()> {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let (w, h) = frame_size(area[2], area[3]);
        // Видеокарта разгружает процессор; если она не справилась, кодирует Windows.
        // Без кодировщика AAC (Windows N) видео пишется без звука.
        let (sink, stream, audio) = [(true, true), (false, true), (true, false)]
            .into_iter()
            .find_map(|(hw, snd)| writer(path, w as u32, h as u32, hw, snd).ok())
            .map_or_else(|| writer(path, w as u32, h as u32, false, false), Ok)?;
        let mut grab = Grab::new(area, w, h)?;
        let size = (w * h) as usize * 3 / 2;
        let t0 = *began.get_or_init(Instant::now);
        let mut mixer = Mixer::new();
        let mut hear = |end: Option<Duration>| -> WinResult<()> {
            let on = [0, 1].map(|i| shared.on[i].load(Ordering::Relaxed));
            let failed = |i: usize, e: windows::core::Error| {
                eprintln!("{}", tf!("pometka: звук: {e}", "pometka: sound: {e}"));
                shared.on[i].store(false, Ordering::Relaxed);
                if let Ok(mut t) = shared.trouble.lock() {
                    *t = Some((i, if i == 1 { t!("Микрофон недоступен", "Microphone unavailable").into() } else { t!("Звук недоступен", "Sound unavailable").into() }));
                }
            };
            let Some(audio) = audio else {
                if let Some(i) = on.iter().position(|v| *v) {
                    failed(i, windows::core::Error::empty());
                }
                return Ok(());
            };
            let (from, pcm) = mixer.pull(on, end, failed);
            if pcm.is_empty() {
                return Ok(());
            }
            let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
            let time = |f: i64| f * 10_000_000 / RATE;
            sink.WriteSample(audio, &sample(&bytes, time(from), time(pcm.len() as i64 / 2))?)
        };
        let mut nv12 = vec![0u8; size];
        let mut length = Duration::ZERO;
        let step = Duration::from_secs(1) / FPS;
        let mut next = t0;
        while !stop.load(Ordering::Relaxed) {
            let t = t0.elapsed();
            if t + step > Duration::from_secs(LIMIT as u64) {
                break;
            }
            to_nv12(grab.frame(t), w as usize, h as usize, &mut nv12);
            sink.WriteSample(stream, &sample(&nv12, (t.as_nanos() / 100) as i64, (step.as_nanos() / 100) as i64)?)?;
            length = t + step;
            hear(None)?;
            next += step;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now; // не успеваем — пропустить, а не догонять
            }
        }
        std::thread::sleep(Mixer::tail());
        hear(Some(length))?;
        sink.Finalize()?;
        drop(sink);
        let _ = MFShutdown();
        Ok(())
    }

    /// Чтение области экрана вместе с курсором в одну и ту же память.
    struct Grab {
        area: Area,
        w: i32,
        h: i32,
        screen: HDC,
        mem: HDC,
        bits: *mut u8,
        /// Проверка без чтения экрана: рисованные кадры.
        test: bool,
    }

    impl Grab {
        unsafe fn new(area: Area, w: i32, h: i32) -> WinResult<Grab> {
            let test = std::env::var_os("POMETKA_RECORD_TEST").is_some();
            let screen = if test { HDC::default() } else { GetDC(None) };
            let mem = CreateCompatibleDC(screen);
            let bi = BITMAPINFO {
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
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(mem, bmp);
            SetStretchBltMode(mem, HALFTONE);
            Ok(Grab { area, w, h, screen, mem, bits: bits as *mut u8, test })
        }

        /// Если экран сейчас не читается (блокировка, запрос прав), остаётся прошлый кадр.
        unsafe fn frame(&mut self, t: Duration) -> &[u8] {
            let [x, y, aw, ah] = self.area;
            let (w, h) = (self.w, self.h);
            if self.test {
                let _ = PatBlt(self.mem, 0, 0, w, h, WHITENESS);
                let _ = PatBlt(self.mem, (t.as_millis() as i32 / 10) % w, 0, 40, h, BLACKNESS);
            } else if aw - w <= 1 && ah - h <= 1 {
                let _ = BitBlt(self.mem, 0, 0, w, h, self.screen, x, y, SRCCOPY);
            } else {
                let _ = StretchBlt(self.mem, 0, 0, w, h, self.screen, x, y, aw, ah, SRCCOPY);
            }
            if !self.test {
                self.cursor();
            }
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, (w * h) as usize * 4)
        }

        unsafe fn cursor(&self) {
            let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
            if GetCursorInfo(&mut ci).is_err() || ci.flags != CURSOR_SHOWING {
                return;
            }
            let mut ii = ICONINFO::default();
            if GetIconInfo(ci.hCursor, &mut ii).is_err() {
                return;
            }
            let _ = DeleteObject(ii.hbmMask);
            let _ = DeleteObject(ii.hbmColor);
            let [x, y, aw, ah] = self.area;
            let cx = (ci.ptScreenPos.x - x) * self.w / aw - ii.xHotspot as i32;
            let cy = (ci.ptScreenPos.y - y) * self.h / ah - ii.yHotspot as i32;
            let _ = DrawIconEx(self.mem, cx, cy, ci.hCursor, 0, 0, 0, None, DI_NORMAL);
        }
    }
}

// ---------- Linux ----------

#[cfg(target_os = "linux")]
mod engine {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub const EXT: &str = ".mp4";
    pub const SYSTEM_SOUND: bool = true;
    pub const LIVE_SOUND: bool = false;

    pub fn check() -> Result<(), String> {
        if crate::linux::is_wayland() {
            return crate::wayrec::check();
        }
        Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|_| ()).map_err(|_| t!("Для записи видео установите ffmpeg, например: sudo apt install ffmpeg", "To record video, install ffmpeg, for example: sudo apt install ffmpeg").into())
    }

    pub struct Rec {
        run: Outer,
        path: PathBuf,
        area: Area,
        on: [bool; 2],
        trouble: Option<(usize, String)>,
    }

    impl Rec {
        pub fn start(area: Area, path: &Path, on: [bool; 2]) -> Result<Rec, String> {
            Ok(Rec { run: Self::ffmpeg(area, path, on)?, path: path.into(), area, on, trouble: None })
        }

        fn ffmpeg([x, y, w, h]: Area, path: &Path, on: [bool; 2]) -> Result<Outer, String> {
            let list = Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).output().map_err(|e| e.to_string())?;
            let list = String::from_utf8_lossy(&list.stdout).into_owned();
            // В Fedora ffmpeg собран без libx264.
            let codec: &[&str] = if list.contains("libx264") {
                &["libx264", "-preset", "veryfast", "-crf", "23"]
            } else if list.contains("libopenh264") {
                &["libopenh264", "-b:v", "6M"]
            } else {
                &["mpeg4", "-q:v", "4"]
            };
            // Звук отдают PulseAudio и PipeWire: выход компьютера и микрофон.
            let mut sound: Vec<&str> = Vec::new();
            for (_, dev) in on.iter().zip(["@DEFAULT_MONITOR@", "@DEFAULT_SOURCE@"]).filter(|(on, _)| **on) {
                sound.extend(["-thread_queue_size", "1024", "-f", "pulse", "-i", dev]);
            }
            match on {
                [true, true] => sound.extend(["-filter_complex", "[1:a][2:a]amix=inputs=2:normalize=0[a]", "-map", "0:v", "-map", "[a]"]),
                [false, false] => {}
                _ => sound.extend(["-map", "0:v", "-map", "1:a"]),
            }
            let child = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "x11grab", "-framerate", &FPS.to_string()])
                .args(["-video_size", &format!("{}x{}", w & !1, h & !1), "-grab_x", &x.to_string(), "-grab_y", &y.to_string()])
                .args(["-i", &std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into())])
                .args(sound)
                .args(["-t", &LIMIT.to_string(), "-c:v"])
                .args(codec)
                .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
                .arg(path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| tf!("ffmpeg не запускается: {e}", "ffmpeg does not start: {e}"))?;
            Ok(Outer { child, began: Instant::now() })
        }

        /// ffmpeg выбирает звук при запуске: на ходу его не сменить.
        pub fn set_sound(&mut self, _: [bool; 2]) {}

        pub fn trouble(&mut self) -> Option<(usize, String)> {
            self.trouble.take()
        }

        pub fn stop(&mut self) {
            if let Some(i) = self.run.child.stdin.as_mut() {
                let _ = i.write_all(b"q").and_then(|_| i.flush());
            }
        }

        pub fn elapsed(&self) -> Duration {
            self.run.began.elapsed()
        }

        pub fn finished(&mut self) -> Option<Result<(), String>> {
            let mut r = self.run.finished(&self.path, "ffmpeg");
            // Нет звукового сервера — ffmpeg сразу выходит; тогда видео пишется без звука.
            if matches!(r, Some(Err(_))) && self.on != [false; 2] && self.elapsed() < Duration::from_secs(5) {
                let bad = if self.on[0] { 0 } else { 1 };
                self.on = [false; 2];
                if let Ok(run) = Self::ffmpeg(self.area, &self.path, self.on) {
                    self.run = run;
                    self.trouble = Some((bad, t!("Звук недоступен", "Sound unavailable").into()));
                    r = None;
                }
            }
            r
        }
    }

    pub fn dress(_: &eframe::Frame, _: Pos2, _: egui::Vec2) {}

    /// Красная рамка снаружи области: четыре узких окна. Исчезают вместе с соединением.
    pub struct Border(#[allow(dead_code)] x11rb::rust_connection::RustConnection);

    impl Border {
        pub fn new([x, y, w, h]: Area) -> Option<Border> {
            use x11rb::connection::Connection;
            use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass};
            const T: i32 = 3;
            let (conn, n) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots[n].root;
            let aux = CreateWindowAux::new().override_redirect(1).background_pixel(0xe51c23);
            for (x, y, w, h) in [(x - T, y - T, w + 2 * T, T), (x - T, y + h, w + 2 * T, T), (x - T, y, T, h), (x + w, y, T, h)] {
                let id = conn.generate_id().ok()?;
                conn.create_window(0, id, root, x as i16, y as i16, w as u16, h as u16, 0, WindowClass::INPUT_OUTPUT, 0, &aux).ok()?;
                conn.map_window(id).ok()?;
            }
            conn.flush().ok()?;
            Some(Border(conn))
        }
    }
}

// ---------- macOS ----------

#[cfg(target_os = "macos")]
mod engine {
    use super::*;
    use std::process::{Command, Stdio};

    pub const EXT: &str = ".mov";
    /// screencapture умеет только микрофон.
    pub const SYSTEM_SOUND: bool = false;
    pub const LIVE_SOUND: bool = false;

    pub fn check() -> Result<(), String> {
        crate::macos::screen_access()
    }

    /// Красная рамка снаружи области: четыре узких окна.
    pub struct Border(Vec<isize>);

    impl Border {
        pub fn new(area: Area) -> Option<Border> {
            Some(Border(crate::macos::show_frame(area, 3)))
        }
    }

    impl Drop for Border {
        fn drop(&mut self) {
            crate::macos::hide_frame(&self.0);
        }
    }

    pub struct Rec {
        run: Outer,
        /// Запасная запись и ошибка screencapture, из-за которой она понадобилась.
        own: Option<(crate::macrec::Own, String)>,
        area: Area,
        path: PathBuf,
        mic: bool,
        /// Когда попросили остановиться и послан ли после этого сигнал.
        stopped: Option<(Instant, bool)>,
        /// Когда программа вышла, не оставив файла.
        gone: Option<Instant>,
    }

    impl Rec {
        /// Предел времени отсчитывает сама Pometka: с ключом `-V` запись,
        /// остановленная раньше срока, может пропасть.
        pub fn start(area: Area, path: &Path, on: [bool; 2]) -> Result<Rec, String> {
            let [x, y, w, h] = area;
            // Проверка запасной записи: вместо screencapture программа, которая сразу выходит с ошибкой.
            let tool = if std::env::var_os("POMETKA_TEST_OWN").is_some() { "/usr/bin/false" } else { "/usr/sbin/screencapture" };
            let child = Command::new(tool)
                .args(on[1].then_some("-g"))
                .args(["-v", "-C", "-x", &format!("-R{x},{y},{w},{h}")])
                .arg(path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| tf!("screencapture не запускается: {e}", "screencapture does not start: {e}"))?;
            Ok(Rec { run: Outer { child, began: Instant::now() }, own: None, area, path: path.into(), mic: on[1], stopped: None, gone: None })
        }

        /// Микрофон выбирается при запуске screencapture.
        pub fn set_sound(&mut self, _: [bool; 2]) {}

        pub fn trouble(&mut self) -> Option<(usize, String)> {
            None
        }

        /// screencapture заканчивает запись по любой клавише.
        pub fn stop(&mut self) {
            use std::io::Write;
            if self.stopped.is_some() {
                return;
            }
            self.stopped = Some((Instant::now(), false));
            if let Some((own, _)) = &mut self.own {
                own.stop();
                return;
            }
            if let Some(i) = self.run.child.stdin.as_mut() {
                let _ = i.write_all(b"\n").and_then(|_| i.flush());
            }
        }

        pub fn elapsed(&self) -> Duration {
            self.own.as_ref().map_or(self.run.began, |o| o.0.began).elapsed()
        }

        pub fn finished(&mut self) -> Option<Result<(), String>> {
            if self.elapsed() >= Duration::from_secs(LIMIT as u64) {
                self.stop();
            }
            if let Some((own, first)) = &mut self.own {
                return own.finished(&self.path).map(|r| r.map_err(|e| format!("{first}\nAVFoundation: {e}")));
            }
            let ended = matches!(self.run.child.try_wait(), Ok(Some(_)));
            // Клавиша не помогла — Ctrl+C.
            if let Some((t, false)) = self.stopped {
                if !ended && t.elapsed() > Duration::from_secs(4) {
                    self.stopped = Some((t, true));
                    unsafe {
                        crate::macos::libc_kill(self.run.child.id() as i32, 2);
                    }
                }
            }
            // Файл может появиться чуть позже выхода программы.
            let empty = std::fs::metadata(&self.path).map_or(true, |m| m.len() == 0);
            let wait = Duration::from_millis(if self.stopped.is_some() { 3000 } else { 500 });
            if ended && empty && self.gone.get_or_insert_with(Instant::now).elapsed() < wait {
                return None;
            }
            let mut res = self.run.finished(&self.path, "screencapture")?;
            // Отказала, не дождавшись остановки: записать самим.
            if let (Err(first), None) = (&res, self.stopped) {
                let first = first.trim().to_string();
                eprintln!("{}", tf!("pometka: {first}\npometka: записываю через AVFoundation", "pometka: {first}\npometka: recording through AVFoundation"));
                match crate::macrec::Own::start(self.area, &self.path, self.mic, FPS as i32) {
                    Ok(own) => {
                        self.own = Some((own, first));
                        return None;
                    }
                    Err(e) => res = Err(format!("{first}\nAVFoundation: {e}")),
                }
            }
            Some(res.map_err(|e| if self.mic { tf!("{}\nПроверьте, что Pometka разрешён микрофон, или выключите его на панели.", "{}\nCheck that Pometka is allowed to use the microphone, or turn it off on the panel.", e.trim()) } else { e.trim().into() }))
        }
    }

    pub fn dress(_: &eframe::Frame, _: Pos2, _: egui::Vec2) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_place() {
        let mon = Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0));
        let at = |x: f32, y: f32, w: f32, h: f32| place(Rect::from_min_size(pos2(x, y), vec2(w, h)), mon, PANEL);
        assert_eq!(at(100.0, 100.0, 800.0, 400.0), pos2(500.0 - PANEL.x / 2.0, 510.0));
        assert_eq!(at(0.0, 600.0, 100.0, 470.0), pos2(0.0, 546.0));
        assert_eq!(at(0.0, 0.0, 1920.0, 1080.0), pos2(960.0 - PANEL.x / 2.0, 1026.0));
    }

    /// Настоящая запись экрана: запускается отдельно, на машине для проверок.
    /// `POMETKA_TEST_MIC=1` — с микрофоном, `POMETKA_TEST_MOV` — куда записать.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "записывает экран"]
    fn really_records() {
        let path = std::env::var_os("POMETKA_TEST_MOV").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("pometka-test.mov"));
        let _ = std::fs::remove_file(&path);
        let mic = std::env::var_os("POMETKA_TEST_MIC").is_some();
        eprintln!("разрешение на запись экрана: {:?}", crate::macos::screen_access());
        let mut rec = engine::Rec::start([100, 100, 400, 300], &path, [false, mic]).unwrap();
        let t = Instant::now();
        let mut stop = false;
        let res = loop {
            if let Some(r) = rec.finished() {
                break r;
            }
            if !stop && t.elapsed() > Duration::from_secs(8) {
                stop = true;
                rec.stop();
            }
            assert!(t.elapsed() < Duration::from_secs(40), "запись не останавливается");
            std::thread::sleep(Duration::from_millis(100));
        };
        eprintln!("закончилось через {:?}: {res:?}", t.elapsed());
        res.unwrap();
        assert!(stop, "запись прервалась до остановки");
        assert!(std::fs::metadata(&path).unwrap().len() > 1000);
    }

    #[cfg(windows)]
    #[test]
    fn colors_and_size() {
        use super::engine::{frame_size, to_nv12};
        assert_eq!(frame_size(801, 601), (800, 600));
        let (w, h) = frame_size(7680, 2160);
        assert!(w == 4096 && h <= 1152 && h % 2 == 0);
        for (bgra, want) in [([255u8, 255, 255, 0], [235u8, 128, 128]), ([0, 0, 0, 0], [16, 128, 128]), ([0, 0, 255, 0], [63, 102, 240])] {
            let mut out = [0u8; 6];
            to_nv12(&bgra.repeat(4), 2, 2, &mut out);
            for (a, b) in [out[0], out[4], out[5]].iter().zip(want) {
                assert!(a.abs_diff(b) <= 1, "{out:?} {want:?}");
            }
        }
    }
}
