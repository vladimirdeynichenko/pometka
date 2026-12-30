// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Настройки (папка, имя файла, горячие клавиши), запомненный стиль пометок,
//! последняя область и окно «Настройки» (`pometka --settings`).
//!
//! Хранятся тремя текстовыми файлами «ключ=значение», чтобы окно настроек,
//! редактор и снимок не затирали данные друг друга:
//! `settings.ini` — выбор пользователя, `state.ini` — цвет, толщина и инструмент,
//! `area.ini` — последняя область. `POMETKA_CONFIG_DIR` подменяет папку (для проверок).

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText};

use crate::model::{Size, Tool};
use crate::toolicons::{action_button, Action};

pub const DEFAULT_NAME: &str = "pometka-%Y-%m-%d_%H-%M-%S.png";

pub fn config_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = env("POMETKA_CONFIG_DIR") {
        return Some(d);
    }
    if cfg!(windows) {
        env("APPDATA").map(|d| d.join("Pometka"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|d| d.join("Library/Application Support/Pometka"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|d| d.join(".config"))).map(|d| d.join("pometka"))
    }
}

pub fn read(file: &str) -> HashMap<String, String> {
    let text = config_dir().and_then(|d| std::fs::read_to_string(d.join(file)).ok()).unwrap_or_default();
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

pub fn write(file: &str, items: &[(&str, String)]) -> Result<(), String> {
    let dir = config_dir().ok_or(t!("не найдена папка настроек", "settings folder not found"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text: String = items.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    // Через временный файл: другой процесс не прочитает наполовину записанное.
    let tmp = dir.join(format!("{file}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, dir.join(file))).map_err(|e| format!("{}: {e}", dir.display()))
}

// ---------- Горячие клавиши ----------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// ⌘ на Mac, Super на Linux. На Windows не предлагается: система открыла бы «Пуск».
    pub meta: bool,
    /// Пусто — клавиша не назначена.
    pub key: String,
}

impl Hotkey {
    fn new(meta: bool, shift: bool, key: &str) -> Self {
        Hotkey { meta, shift, key: key.into(), ..Default::default() }
    }

    pub fn is_set(&self) -> bool {
        !self.key.is_empty()
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut h = Hotkey::default();
        if s.is_empty() || s == "none" {
            return Some(h);
        }
        for part in s.split('+') {
            match part {
                "Ctrl" => h.ctrl = true,
                "Shift" => h.shift = true,
                "Alt" => h.alt = true,
                "Meta" => h.meta = true,
                k if key_names().iter().any(|n| n == k) => h.key = k.into(),
                _ => return None,
            }
        }
        h.is_set().then_some(h)
    }

    /// Запись для файла настроек: `Ctrl+Shift+S`.
    pub fn store(&self) -> String {
        if !self.is_set() {
            return "none".into();
        }
        let mut v = Vec::new();
        for (on, n) in [(self.ctrl, "Ctrl"), (self.shift, "Shift"), (self.alt, "Alt"), (self.meta, "Meta")] {
            if on {
                v.push(n);
            }
        }
        v.push(&self.key);
        v.join("+")
    }

    /// Подпись для меню и окна настроек.
    pub fn label(&self) -> String {
        if !self.is_set() {
            return t!("не назначена", "not set").into();
        }
        let mac = cfg!(target_os = "macos");
        let mut s = String::new();
        for (on, m, o) in [(self.ctrl, "⌃", "Ctrl+"), (self.alt, "⌥", "Alt+"), (self.meta, "⌘", "Super+"), (self.shift, "⇧", "Shift+")] {
            if on {
                s.push_str(if mac { m } else { o });
            }
        }
        s + key_label(&self.key)
    }

    /// Буква или цифра без Ctrl, Alt или ⌘ перехватывалась бы при обычном наборе текста.
    fn problem(&self) -> Option<&'static str> {
        (self.key.len() == 1 && !self.ctrl && !self.alt && !self.meta).then_some(t!("К букве или цифре добавьте Ctrl или Alt", "Add Ctrl or Alt to a letter or digit"))
    }
}

fn key_label(k: &str) -> &str {
    if k == "PrintScreen" { "Print Screen" } else { k }
}

fn key_names() -> Vec<String> {
    let mut v = vec!["PrintScreen".to_string(), "Insert".to_string()];
    v.extend((1..=12).map(|n| format!("F{n}")));
    v.extend(('0'..='9').chain('A'..='Z').map(String::from));
    v
}

// ---------- Настройки ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Пусто — «Изображения/Screenshots».
    pub folder: String,
    pub name: String,
    pub hotkey: Hotkey,
    pub repeat: Hotkey,
    pub text: Hotkey,
    pub record: Hotkey,
    /// Видео всего экрана; по умолчанию не назначена, чтобы не занимать лишнее сочетание.
    pub record_screen: Hotkey,
    /// Что слышно в видео: звук компьютера и микрофон.
    pub sound: bool,
    pub mic: bool,
    /// Папка видео; пусто — «Видео/Screencasts».
    pub video_folder: String,
    /// После выбора области сразу включать последний инструмент рисования.
    pub last_tool: bool,
    /// Раз в день узнавать у GitHub о новой версии.
    pub updates: bool,
    /// Язык интерфейса: «ru», «en» или пусто — как в системе.
    pub lang: String,
}

impl Default for Settings {
    fn default() -> Self {
        let mac = cfg!(target_os = "macos");
        Settings {
            folder: String::new(),
            name: DEFAULT_NAME.into(),
            hotkey: if mac { Hotkey::new(true, true, "2") } else { Hotkey::new(false, false, "PrintScreen") },
            repeat: if mac { Hotkey::new(true, true, "1") } else { Hotkey::new(false, true, "PrintScreen") },
            text: if mac { Hotkey::new(true, true, "7") } else { Hotkey { ctrl: true, ..Hotkey::new(false, true, "PrintScreen") } },
            record: if mac { Hotkey::new(true, true, "8") } else { Hotkey { ctrl: true, alt: true, ..Hotkey::new(false, false, "PrintScreen") } },
            record_screen: Hotkey::default(),
            sound: !cfg!(target_os = "macos"),
            mic: false,
            video_folder: String::new(),
            last_tool: false,
            updates: true,
            lang: String::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let m = read("settings.ini");
        let d = Settings::default();
        let key = |k: &str, def: Hotkey| m.get(k).and_then(|v| Hotkey::parse(v)).unwrap_or(def);
        let mut s = Settings {
            folder: m.get("folder").cloned().unwrap_or_default(),
            name: m.get("name").filter(|n| file_name(n).is_some()).cloned().unwrap_or(d.name),
            hotkey: key("hotkey", d.hotkey),
            repeat: key("repeat", d.repeat),
            text: key("text", d.text),
            record: key("record", d.record),
            record_screen: key("record_screen", d.record_screen),
            sound: m.get("sound").map_or(d.sound, |v| v == "1"),
            mic: m.get("mic").is_some_and(|v| v == "1"),
            video_folder: m.get("video_folder").cloned().unwrap_or_default(),
            last_tool: m.get("last_tool").is_some_and(|v| v == "1"),
            updates: m.get("updates").map_or(d.updates, |v| v == "1"),
            lang: m.get("lang").cloned().unwrap_or_default(),
        };
        // Клавиши новых функций не отбирают то, что назначено в прежней версии.
        if !m.contains_key("text") && (s.text == s.hotkey || s.text == s.repeat) {
            s.text = Hotkey::default();
        }
        if !m.contains_key("record") && [&s.hotkey, &s.repeat, &s.text].contains(&&s.record) {
            s.record = Hotkey::default();
        }
        s
    }

    pub fn save(&self) -> Result<(), String> {
        write(
            "settings.ini",
            &[
                ("folder", self.folder.trim().to_string()),
                ("name", self.name.trim().to_string()),
                ("hotkey", self.hotkey.store()),
                ("repeat", self.repeat.store()),
                ("text", self.text.store()),
                ("record", self.record.store()),
                ("record_screen", self.record_screen.store()),
                ("sound", (self.sound as u8).to_string()),
                ("mic", (self.mic as u8).to_string()),
                ("video_folder", self.video_folder.trim().to_string()),
                ("last_tool", (self.last_tool as u8).to_string()),
                ("updates", (self.updates as u8).to_string()),
                ("lang", self.lang.clone()),
            ],
        )
    }

    pub fn folder(&self) -> PathBuf {
        match self.folder.trim() {
            "" => crate::capture::pictures_dir().join("Screenshots"),
            f => PathBuf::from(f),
        }
    }

    pub fn video_folder(&self) -> PathBuf {
        match self.video_folder.trim() {
            "" => crate::capture::videos_dir().join("Screencasts"),
            f => PathBuf::from(f),
        }
    }

    fn problem(&self) -> Option<String> {
        if file_name(&self.name).is_none() {
            return Some(t!("В имени файла ошибка: проверьте знаки после %", "The file name is wrong: check the characters after %").into());
        }
        if [&self.folder, &self.video_folder].iter().any(|f| !f.trim().is_empty() && !PathBuf::from(f.trim()).is_absolute()) {
            return Some(t!("Укажите полный путь к папке", "Enter the full path to the folder").into());
        }
        let keys = [&self.hotkey, &self.repeat, &self.text, &self.record, &self.record_screen];
        if let Some(p) = keys.iter().find_map(|k| k.problem()) {
            return Some(p.into());
        }
        let twice = (1..keys.len()).any(|i| keys[i].is_set() && keys[..i].contains(&keys[i]));
        twice.then(|| t!("Одно сочетание назначено дважды: нужны разные клавиши", "The same hotkey is used twice: choose different keys").into())
    }
}

/// Подставить дату в шаблон (strftime). None — шаблон пустой или с ошибкой:
/// chrono на таком паникует при печати, поэтому он проверяется заранее.
pub fn expand(template: &str) -> Option<String> {
    use chrono::format::{Item, StrftimeItems};
    if template.trim().is_empty() || StrftimeItems::new(template).any(|i| matches!(i, Item::Error)) {
        return None;
    }
    Some(chrono::Local::now().format(template.trim()).to_string())
}

/// Имя файла по шаблону из настроек: без запрещённых знаков, с расширением картинки.
pub fn file_name(template: &str) -> Option<String> {
    let mut s: String = expand(template)?.chars().map(|c| if "<>:\"|?*".contains(c) || c.is_control() { '-' } else { c }).collect();
    s = s.trim_start_matches(['/', '\\']).to_string();
    if s.is_empty() || s.ends_with(['/', '\\']) || s.split(['/', '\\']).any(|p| p == "..") {
        return None;
    }
    let low = s.to_lowercase();
    if ![".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| low.ends_with(e)) {
        s.push_str(".png");
    }
    Some(s)
}

// ---------- Запомненный стиль ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Remembered {
    pub color: Color32,
    /// Цвет маркера (хранится отдельно от общего).
    pub highlight: Color32,
    pub size: Size,
    pub fill: bool,
    pub tool: Tool,
}

impl Remembered {
    pub fn load(def: Remembered) -> Self {
        let m = read("state.ini");
        let color = |k: &str, d: Color32| m.get(k).and_then(|v| Color32::from_hex(v).ok()).unwrap_or(d);
        Remembered {
            color: color("color", def.color),
            highlight: color("highlight", def.highlight),
            size: m.get("size").and_then(|v| Size::ALL.into_iter().find(|s| format!("{s:?}") == *v)).unwrap_or(def.size),
            fill: m.get("fill").map_or(def.fill, |v| v == "1"),
            tool: m.get("tool").and_then(|v| Tool::ALL.into_iter().find(|t| t.draws() && format!("{t:?}") == *v)).unwrap_or(def.tool),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        write(
            "state.ini",
            &[
                ("color", self.color.to_hex()),
                ("highlight", self.highlight.to_hex()),
                ("size", format!("{:?}", self.size)),
                ("fill", (self.fill as u8).to_string()),
                ("tool", format!("{:?}", self.tool)),
            ],
        )
    }
}

/// Последняя область: начало рабочего стола и прямоугольник (x, y, ширина, высота) в снимке.
pub type Area = ((i32, i32), [i32; 4]);

pub fn load_area() -> Option<Area> {
    let m = read("area.ini");
    let v: Vec<i32> = ["ox", "oy", "x", "y", "w", "h"].iter().filter_map(|k| m.get(*k)?.parse().ok()).collect();
    (v.len() == 6).then(|| ((v[0], v[1]), [v[2], v[3], v[4], v[5]]))
}

pub fn save_area(((ox, oy), [x, y, w, h]): Area) -> Result<(), String> {
    let s = |v: i32| v.to_string();
    write("area.ini", &[("ox", s(ox)), ("oy", s(oy)), ("x", s(x)), ("y", s(y)), ("w", s(w)), ("h", s(h))])
}

// ---------- Окно настроек ----------

/// Открыть окно настроек отдельным процессом.
pub fn open_window() -> Result<(), String> {
    open_self("--settings")
}

/// Запустить программу ещё раз с этим аргументом.
pub fn open_self(arg: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe).arg(arg).env_remove("POMETKA_APP").spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Сохранить снимок своего окна в файл, когда оно отрисуется; true — готово.
pub fn save_shot(ctx: &egui::Context, p: &std::path::Path) -> bool {
    let img = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
    let Some(img) = img else {
        if ctx.cumulative_pass_nr() % 10 == 9 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        return false;
    };
    let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, raw).is_some_and(|i| i.save(p).is_ok())
}

pub struct Window {
    s: Settings,
    /// Файл со снимком окна и выход — для проверки без мыши (`POMETKA_SETTINGS_SHOT`).
    shot: Option<PathBuf>,
    error: Option<String>,
}

impl Window {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        cc.egui_ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
        Window { s: Settings::load(), shot: std::env::var_os("POMETKA_SETTINGS_SHOT").map(PathBuf::from), error: None }
    }
}

fn wayland_keys() -> &'static str {
    t!("На Wayland клавиши назначаются в настройках системы. Скопируйте команду и добавьте свою комбинацию:\n\
    GNOME: Параметры › Клавиатура › Комбинации клавиш › Дополнительные комбинации\n\
    KDE: Параметры системы › Клавиатура › Комбинации клавиш › Добавить › Команда\n\
    Повторное нажатие клавиши видео начинает запись, ещё одно — останавливает.", "On Wayland hotkeys are set in the system settings. Copy a command and add your keys:\n\
    GNOME: Settings › Keyboard › View and Customize Shortcuts › Custom Shortcuts\n\
    KDE: System Settings › Keyboard › Shortcuts › Add New › Command\n\
    Pressing the video hotkey again starts the recording, once more stops it.")
}

fn note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).color(Color32::from_gray(160)))
}

fn folder_row(ui: &mut egui::Ui, value: &mut String, now: PathBuf, default: PathBuf) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.add(egui::TextEdit::singleline(value).hint_text(default.display().to_string()).desired_width(460.0));
        if action_button(ui, Action::Open, false, true, t!("Выбрать папку", "Choose a folder")) {
            let mut dlg = rfd::FileDialog::new();
            if now.exists() {
                dlg = dlg.set_directory(now);
            }
            if let Some(p) = dlg.pick_folder() {
                *value = p.display().to_string();
            }
        }
    });
}

fn hotkey_row(ui: &mut egui::Ui, label: &str, h: &mut Hotkey) {
    let id = label;
    ui.label(label);
    ui.horizontal(|ui| {
        let mac = cfg!(target_os = "macos");
        ui.add_enabled_ui(h.is_set(), |ui| {
            ui.checkbox(&mut h.ctrl, if mac { "Control" } else { "Ctrl" });
            ui.checkbox(&mut h.alt, if mac { "Option" } else { "Alt" });
            ui.checkbox(&mut h.shift, "Shift");
            if !cfg!(windows) {
                ui.checkbox(&mut h.meta, if mac { "Command" } else { "Super" });
            }
        });
        egui::ComboBox::from_id_salt(id).selected_text(if h.is_set() { key_label(&h.key).to_string() } else { t!("Не назначена", "Not set").into() }).show_ui(ui, |ui| {
            if ui.selectable_label(!h.is_set(), t!("Не назначена", "Not set")).clicked() {
                *h = Hotkey::default();
            }
            for k in key_names() {
                if ui.selectable_label(h.key == k, key_label(&k)).clicked() {
                    h.key = k;
                }
            }
        });
    });
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(p) = &self.shot {
            if save_shot(ctx, p) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !ctx.memory(|m| m.any_popup_open()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(18.0)).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            let s = &mut self.s;

            ui.strong(t!("Папка снимков (Ctrl+S)", "Screenshots folder (Ctrl+S)"));
            let now = s.folder();
            folder_row(ui, &mut s.folder, now, Settings::default().folder());
            ui.add_space(4.0);

            ui.strong(t!("Папка видео", "Video folder"));
            let now = s.video_folder();
            folder_row(ui, &mut s.video_folder, now, Settings::default().video_folder());
            ui.horizontal(|ui| {
                ui.label(t!("Записывать", "Record"));
                if !cfg!(target_os = "macos") {
                    ui.checkbox(&mut s.sound, t!("звук компьютера", "computer sound"));
                }
                ui.checkbox(&mut s.mic, t!("микрофон", "microphone"));
            });
            ui.add_space(4.0);

            ui.strong(t!("Имя файла снимка", "Screenshot file name"));
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(460.0));
                if action_button(ui, Action::Undo, false, s.name != DEFAULT_NAME, t!("Вернуть имя по умолчанию", "Restore the default name")) {
                    s.name = DEFAULT_NAME.into();
                }
            });
            match file_name(&s.name) {
                Some(n) => note(ui, &tf!("Получится: {n}", "Result: {n}")),
                None => ui.colored_label(ui.visuals().error_fg_color, t!("Проверьте знаки после %", "Check the characters after %")),
            };
            note(ui, t!("%Y год, %m месяц, %d день, %H час, %M минута, %S секунда", "%Y year, %m month, %d day, %H hour, %M minute, %S second"));
            ui.add_space(8.0);

            #[cfg(target_os = "linux")]
            let wayland = crate::linux::is_wayland();
            #[cfg(not(target_os = "linux"))]
            let wayland = false;
            ui.strong(t!("Горячие клавиши", "Hotkeys"));
            if wayland {
                note(ui, wayland_keys());
                egui::Grid::new("commands").num_columns(3).spacing([14.0, 2.0]).show(ui, |ui| {
                    for (label, arg) in [(t!("Снимок", "Screenshot"), ""), (t!("Прошлая область", "Last area"), " --last"), (t!("Текст и QR", "Text and QR"), " --text"), (t!("Видео области", "Area video"), " --record"), (t!("Видео экрана", "Screen video"), " --record-screen")] {
                        ui.label(label);
                        ui.monospace(format!("pometka{arg}"));
                        // Система ищет программу не там, где терминал, поэтому копируется полный путь.
                        let exe = std::env::current_exe().map_or("pometka".into(), |e| e.display().to_string());
                        let exe = if exe.contains(' ') { format!("\"{exe}\"") } else { exe };
                        if action_button(ui, Action::Copy, false, true, &tf!("Скопировать команду {exe}{arg}", "Copy the command {exe}{arg}")) {
                            self.error = crate::app::copy_text(&format!("{exe}{arg}")).err();
                        }
                        ui.end_row();
                    }
                });
            } else {
                egui::Grid::new("keys").num_columns(2).spacing([14.0, 7.0]).show(ui, |ui| {
                    for (label, h) in [(t!("Снимок", "Screenshot"), &mut s.hotkey), (t!("Прошлая область", "Last area"), &mut s.repeat), (t!("Текст и QR", "Text and QR"), &mut s.text), (t!("Видео области", "Area video"), &mut s.record), (t!("Видео экрана", "Screen video"), &mut s.record_screen)] {
                        hotkey_row(ui, label, h);
                        ui.end_row();
                    }
                });
            }
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.strong(t!("Язык", "Language"));
                let names = [("", t!("Как в системе", "System default")), ("ru", "Русский"), ("en", "English")];
                let now = names.iter().find(|n| n.0 == s.lang).unwrap_or(&names[0]).1;
                egui::ComboBox::from_id_salt("lang").selected_text(now).width(150.0).show_ui(ui, |ui| {
                    for (code, name) in names {
                        if ui.selectable_label(now == name, name).clicked() {
                            s.lang = code.into();
                            // Это окно — сразу, остальная программа — после сохранения.
                            crate::i18n::set(code);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Title(crate::settings_title().into()));
                        }
                    }
                });
            });
            ui.add_space(4.0);

            ui.checkbox(&mut s.last_tool, t!("После выбора области сразу включать последний инструмент", "Turn on the last used tool right after selecting an area"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut s.updates, t!("Раз в день проверять, нет ли новой версии", "Check for a new version once a day")).on_hover_text(t!("Pometka спрашивает у GitHub номер последней версии и ничего о вас не отправляет", "Pometka asks GitHub for the latest version number and sends nothing about you"));
                if ui.button(t!("Проверить сейчас", "Check now")).clicked() {
                    self.error = open_self("--check-update").err();
                }
            });
            ui.add_space(10.0);

            let problem = s.problem();
            ui.horizontal(|ui| {
                let ok = problem.is_none();
                if action_button(ui, Action::Apply, ok, ok, t!("Сохранить настройки", "Save settings")) {
                    match s.save() {
                        Ok(()) => {
                            reload_background();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Err(e) => self.error = Some(tf!("Не удалось сохранить настройки: {e}", "Could not save settings: {e}")),
                    }
                }
                if action_button(ui, Action::Cancel, false, true, t!("Закрыть без сохранения — Esc", "Close without saving — Esc")) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                // Справа от кнопок, а не под ними: на низком экране низ окна может не поместиться.
                if let Some(e) = problem.as_ref().or(self.error.as_ref()) {
                    ui.add(egui::Label::new(RichText::new(e).color(ui.visuals().error_fg_color)).wrap());
                }
            });
        });
    }
}

/// Сообщить фоновому процессу (если он запущен), что клавиши или язык изменились.
fn reload_background() {
    #[cfg(windows)]
    crate::tray::reload();
    #[cfg(target_os = "linux")]
    crate::linux::reload();
    #[cfg(target_os = "macos")]
    crate::macos::reload();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_round_trip() {
        for s in ["PrintScreen", "Shift+PrintScreen", "Ctrl+Shift+Alt+S", "Meta+F5", "none"] {
            assert_eq!(Hotkey::parse(s).unwrap().store(), s);
        }
        assert!(Hotkey::parse("Ctrl").is_none());
        assert!(Hotkey::parse("Ctrl+Ы").is_none());
        assert!(Hotkey::parse("Shift+S").unwrap().problem().is_some());
        assert!(Hotkey::parse("Alt+S").unwrap().problem().is_none());
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name("снимок").as_deref(), Some("снимок.png"));
        assert_eq!(file_name("a:b?.JPG").as_deref(), Some("a-b-.JPG"));
        assert_eq!(file_name("/x/y.webp").as_deref(), Some("x/y.webp"));
        for bad in ["", "  ", "%Q", "100%", "../x.png", "x/"] {
            assert_eq!(file_name(bad), None, "{bad}");
        }
        assert!(!file_name(DEFAULT_NAME).unwrap().contains('%'));
    }

    #[test]
    fn default_keys_are_valid() {
        assert_eq!(Settings::default().problem(), None);
    }
}
