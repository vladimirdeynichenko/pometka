// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Окно редактора: холст, панели инструментов, горячие клавиши, копирование и сохранение.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ab_glyph::FontArc;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Event, FontFamily, FontId, Key, Modifiers, PointerButton, Pos2, Rect, Sense,
    Shape as EShape, Stroke, TextureHandle, TextureOptions, Vec2, ViewportCommand,
};
use tiny_skia::Pixmap;

use crate::model::{self, Annotation, Shape, Size, Tool};
use crate::script::Script;
use crate::settings::{self, Remembered, Settings};

pub const FONT_FAMILY: &str = "annot";

/// Что сделать с выбранной областью.
#[derive(Clone, Copy, PartialEq)]
pub enum Goal {
    /// Снимок с пометками.
    Shot,
    /// Сразу распознать текст и QR-коды и положить их в буфер.
    Text,
    /// Сразу начать запись видео.
    Record,
}

/// Ответ распознавания из отдельного потока.
enum Found {
    Text(Result<String, String>),
    Private(Result<Vec<Rect>, String>),
}

pub struct Options {
    pub goal: Goal,
    /// Шаблон имени из командной строки (формат chrono); None — папка и имя из настроек.
    pub output: Option<String>,
    /// Сразу выделить прошлую область.
    pub last: bool,
    pub early_exit: bool,
    /// Режим как во Flameshot: окно поверх всех мониторов, сначала выделение области.
    pub overlay: Option<Overlay>,
}

pub struct Overlay {
    /// Левый верхний угол рабочего стола и его размер в физических пикселях.
    pub origin: (i32, i32),
    pub size: (u32, u32),
    /// Мониторы в пикселях снимка.
    pub monitors: Vec<Rect>,
    pub cursor: Pos2,
    /// Для тестов: не двигать окно на весь рабочий стол.
    pub keep_window: bool,
    /// Wayland: окно ставит композитор (на весь экран), снимок вписывается в него.
    pub fit: bool,
    pub frames: u32,
    pub focused: bool,
}

impl Overlay {
    fn monitor_at(&self, p: Pos2) -> Option<Rect> {
        self.monitors.iter().copied().find(|m| m.contains(p))
    }

    /// Прямоугольник снимка — в координаты рабочего стола. На Mac окна и запись считают
    /// в пунктах, снимок — в пикселях.
    pub fn desk(&self, r: Rect) -> crate::record::Area {
        #[cfg(target_os = "macos")]
        let k = crate::macos::overlay_points(self.size.0, self.size.1, self.origin).0 / self.size.0 as f32;
        #[cfg(not(target_os = "macos"))]
        let k = 1.0;
        let at = |v: f32, o: i32| (v * k).round() as i32 + o;
        [at(r.min.x, self.origin.0), at(r.min.y, self.origin.1), (r.width() * k).round() as i32, (r.height() * k).round() as i32]
    }

    /// Весь экран под курсором, в координатах рабочего стола.
    pub fn screen(&self) -> crate::record::Area {
        let all = Rect::from_min_size(Pos2::ZERO, vec2(self.size.0 as f32, self.size.1 as f32));
        self.desk(self.monitor_at(self.cursor).or(self.monitors.first().copied()).unwrap_or(all))
    }
}

struct CropEdit {
    /// Какие стороны тянем: левая, верхняя, правая, нижняя (все четыре — перенос).
    edges: [bool; 4],
    start: Pos2,
    orig: Rect,
    changed: bool,
}

#[derive(Clone, Default)]
struct State {
    anns: Vec<Annotation>,
    crop: Option<Rect>,
}

struct TextDraft {
    pos: Pos2,
    text: String,
    color: Color32,
    size: Size,
    font_px: f32,
    /// Место ввода — байтовый индекс в `text`.
    caret: usize,
    /// Правится уже готовая надпись с этим номером.
    edit: Option<usize>,
}

/// Перетаскивание конца линии или угла фигуры: какую координату какой точки (a или b) менять.
#[derive(Clone, Copy)]
struct AnnEdit {
    i: usize,
    x_of_b: bool,
    y_of_b: bool,
    changed: bool,
}

pub struct App {
    base: Pixmap,
    composed: Pixmap,
    font: Option<FontArc>,
    st: State,
    undo: Vec<State>,
    redo: Vec<State>,
    tex: Option<TextureHandle>,
    dirty: bool,
    /// Область текстуры, которую надо дозалить из `composed` (после добавления одной фигуры).
    partial: Option<Rect>,
    /// Аннотация, которую сейчас тащат: на холсте рисуется превью, в текстуре её нет.
    hidden: Option<usize>,

    pub tool: Tool,
    pub color: Color32,
    /// Цвет, отложенный при переключении на маркер и обратно.
    other_color: Color32,
    pub size: Size,
    pub fill: bool,

    draft: Option<Annotation>,
    crop_draft: Option<(Pos2, Pos2)>,
    crop_edit: Option<CropEdit>,
    /// Область до кнопки «Весь экран»: второе нажатие её возвращает.
    before_screen: Option<Rect>,
    overlay: Option<Overlay>,
    /// HWND окна (обновляется каждый кадр) — чтобы прятать оверлей до системных диалогов.
    hwnd: Option<isize>,
    /// Linux: «Сохранить как» открыт в отдельном потоке (портал не должен блокировать окно).
    #[cfg(target_os = "linux")]
    pending_save: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    text: Option<TextDraft>,
    selected: Option<usize>,
    move_last: Option<Pos2>,
    moved: bool,
    ann_edit: Option<AnnEdit>,
    /// Цвет выбранной пометки меняют в палитре: (пометка, длина отмены) — один шаг отмены на всё движение.
    color_run: Option<(usize, usize)>,

    settings: Settings,
    /// Стиль, который уже записан на диск.
    saved: Remembered,
    /// Последний инструмент рисования.
    last_tool: Tool,
    /// Читать и писать настройки (в сценариях проверки — только с POMETKA_CONFIG_DIR).
    persist: bool,
    has_area: bool,
    /// Точка картинки под курсором.
    hover: Option<Pos2>,
    /// Для сценариев: курсор в этой точке картинки.
    pub fake_hover: Option<Pos2>,

    zoom: Option<f32>,
    pan: Vec2,
    /// Пиксели картинки → точки экрана, для перевода координат.
    view: (Pos2, f32),

    toast: Option<(String, Instant)>,
    /// Идёт распознавание.
    reading: Option<std::sync::mpsc::Receiver<Found>>,
    /// Дело сделано: показать сообщение и закрыться в этот момент.
    close_at: Option<Instant>,
    opts: Options,
    res: f32,
    pub script: Option<Script>,
}

pub const PALETTE: [Color32; 8] = [
    Color32::from_rgb(0xe5, 0x1c, 0x23),
    Color32::from_rgb(0xff, 0x8c, 0x00),
    Color32::from_rgb(0xff, 0xd7, 0x00),
    Color32::from_rgb(0x2e, 0xb8, 0x4b),
    Color32::from_rgb(0x00, 0xb7, 0xff),
    Color32::from_rgb(0x8e, 0x44, 0xef),
    Color32::from_rgb(0x10, 0x10, 0x10),
    Color32::from_rgb(0xff, 0xff, 0xff),
];

impl App {
    pub fn new(cc: &eframe::CreationContext, img: image::RgbaImage, mut opts: Options, script: Option<Script>) -> Self {
        let font_bytes = model::load_font_bytes();
        let font = font_bytes.clone().and_then(|b| FontArc::try_from_vec(b).ok());
        let mut fonts = egui::FontDefinitions::default();
        if let Some(b) = font_bytes {
            fonts.font_data.insert(FONT_FAMILY.into(), egui::FontData::from_owned(b));
            fonts.families.insert(FontFamily::Name(FONT_FAMILY.into()), vec![FONT_FAMILY.into()]);
        } else {
            let fallback = fonts.families[&FontFamily::Proportional].clone();
            fonts.families.insert(FontFamily::Name(FONT_FAMILY.into()), fallback);
        }
        cc.egui_ctx.set_fonts(fonts);
        cc.egui_ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);

        let base = model::pixmap_from_rgba(&img);
        let persist = script.is_none() || std::env::var_os("POMETKA_CONFIG_DIR").is_some();
        let settings = if persist { Settings::load() } else { Settings::default() };
        let mut saved = Remembered { color: PALETTE[0], highlight: PALETTE[2], size: Size::Medium, fill: false, tool: Tool::Arrow };
        if persist {
            saved = Remembered::load(saved);
        }
        let mut app = App {
            composed: base.clone(),
            base,
            font,
            st: State::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            tex: None,
            dirty: true,
            partial: None,
            hidden: None,
            tool: if opts.overlay.is_some() { Tool::Crop } else { Tool::Arrow },
            color: saved.color,
            other_color: saved.highlight,
            size: saved.size,
            fill: saved.fill,
            draft: None,
            crop_draft: None,
            crop_edit: None,
            before_screen: None,
            overlay: opts.overlay.take(),
            hwnd: None,
            #[cfg(target_os = "linux")]
            pending_save: None,
            text: None,
            selected: None,
            move_last: None,
            moved: false,
            ann_edit: None,
            color_run: None,
            settings,
            last_tool: saved.tool,
            saved,
            persist,
            has_area: persist && settings::load_area().is_some(),
            hover: None,
            fake_hover: None,
            zoom: None,
            pan: Vec2::ZERO,
            view: (Pos2::ZERO, 1.0),
            toast: None,
            reading: None,
            close_at: None,
            opts,
            res: 1.0,
            script,
        };
        app.reset_res();
        if app.overlay.is_none() {
            app.set_tool(app.last_tool);
            if app.opts.goal == Goal::Text {
                app.read_text();
            }
        } else if app.opts.last {
            app.use_last_area();
        }
        app
    }

    fn reset_res(&mut self) {
        // Толщины и кегли растут с разрешением: на 4K стрелка не должна быть «волоском».
        let base = match self.overlay.as_ref().and_then(|o| o.monitor_at(o.cursor).or(o.monitors.first().copied())) {
            Some(m) => m.height().min(m.width()),
            None => self.base.height().min(self.base.width()) as f32,
        };
        self.res = (base / 1080.0).max(1.0);
    }

    pub fn image_size(&self) -> Vec2 {
        vec2(self.base.width() as f32, self.base.height() as f32)
    }

    pub fn set_image(&mut self, img: image::RgbaImage) {
        self.base = model::pixmap_from_rgba(&img);
        self.composed = self.base.clone();
        self.st = State::default();
        self.undo.clear();
        self.redo.clear();
        self.draft = None;
        self.text = None;
        self.selected = None;
        self.hidden = None;
        self.reading = None;
        self.zoom = None;
        self.pan = Vec2::ZERO;
        self.dirty = true;
        self.reset_res();
    }

    fn font_px(&self, size: Size) -> f32 {
        (14.0 + 10.0 * size.mul()) * self.res
    }

    /// Толщина линии и кегль для фигуры при выбранной толщине.
    fn metrics(&self, shape: &Shape, size: Size) -> (f32, f32) {
        let m = size.mul();
        match shape {
            // Маркер заметно толще кисти, примерно в строку текста.
            Shape::Highlight { .. } => ((14.0 + 8.0 * m) * self.res, self.font_px(size)),
            // Номерок компактнее текста (на «средней» толщине кружок около 36 px).
            Shape::Marker { .. } => (3.0 * m * self.res, (12.0 + 6.0 * m) * self.res),
            _ => (3.0 * m * self.res, self.font_px(size)),
        }
    }

    fn annotation(&self, shape: Shape) -> Annotation {
        let (width, font_px) = self.metrics(&shape, self.size);
        Annotation { shape, color: self.color, size: self.size, width, font_px }
    }

    // ---------- Стиль: выбранной пометки, набираемого текста или следующих пометок ----------

    fn selected_ann(&self) -> Option<&Annotation> {
        self.selected.and_then(|i| self.st.anns.get(i))
    }

    fn cur_color(&self) -> Color32 {
        self.text.as_ref().map(|t| t.color).or(self.selected_ann().map(|a| a.color)).unwrap_or(self.color)
    }

    fn cur_size(&self) -> Size {
        self.text.as_ref().map(|t| t.size).or(self.selected_ann().map(|a| a.size)).unwrap_or(self.size)
    }

    fn cur_fill(&self) -> bool {
        match self.selected_ann().map(|a| &a.shape) {
            Some(Shape::Rect { fill, .. } | Shape::Ellipse { fill, .. }) => *fill,
            _ => self.fill,
        }
    }

    /// `run` — цвет тянут в палитре: все промежуточные значения отменяются одним шагом.
    pub fn set_color(&mut self, c: Color32, run: bool) {
        if let Some(t) = self.text.as_mut() {
            t.color = c;
            if t.edit.is_some() {
                return;
            }
        } else if let Some(i) = self.selected.filter(|i| *i < self.st.anns.len()) {
            if self.st.anns[i].color != c {
                if !run || self.color_run != Some((i, self.undo.len())) {
                    self.push_undo();
                }
                self.color_run = run.then_some((i, self.undo.len()));
                self.st.anns[i].color = c;
                self.dirty = true;
            }
            return;
        }
        self.color = c;
    }

    pub fn set_size(&mut self, s: Size) {
        let px = self.font_px(s);
        if let Some(t) = self.text.as_mut() {
            t.size = s;
            t.font_px = px;
            if t.edit.is_some() {
                return;
            }
        } else if let Some(i) = self.selected.filter(|i| *i < self.st.anns.len()) {
            if self.st.anns[i].size != s {
                self.push_undo();
                let (width, font_px) = self.metrics(&self.st.anns[i].shape, s);
                let a = &mut self.st.anns[i];
                (a.size, a.width, a.font_px) = (s, width, font_px);
                self.dirty = true;
            }
            return;
        }
        self.size = s;
    }

    pub fn toggle_fill(&mut self) {
        if let Some(i) = self.selected.filter(|i| matches!(self.st.anns.get(*i).map(|a| &a.shape), Some(Shape::Rect { .. } | Shape::Ellipse { .. }))) {
            self.push_undo();
            if let Shape::Rect { fill, .. } | Shape::Ellipse { fill, .. } = &mut self.st.anns[i].shape {
                *fill = !*fill;
            }
            self.dirty = true;
        } else {
            self.fill = !self.fill;
        }
    }

    // ---------- Память между запусками ----------

    fn remember(&mut self) {
        let hl = self.tool == Tool::Highlight;
        let (color, highlight) = if hl { (self.other_color, self.color) } else { (self.color, self.other_color) };
        let now = Remembered { color, highlight, size: self.size, fill: self.fill, tool: self.last_tool };
        if self.persist && now != self.saved {
            if let Err(e) = now.save() {
                eprintln!("pometka: {e}");
            }
            self.saved = now;
        }
    }

    fn remember_area(&mut self) {
        if let (true, Some(ov), Some(c)) = (self.persist, &self.overlay, self.st.crop) {
            let area = (ov.origin, [c.min.x, c.min.y, c.width(), c.height()].map(|v| v.round() as i32));
            if let Err(e) = settings::save_area(area) {
                eprintln!("pometka: {e}");
            }
        }
    }

    /// Выделить ту же область, что в прошлом снимке.
    pub fn use_last_area(&mut self) {
        let Some(ov) = &self.overlay else { return };
        let Some((o, [x, y, w, h])) = self.persist.then(settings::load_area).flatten() else {
            self.toast(t!("Прошлой области ещё нет: она запоминается после копирования или сохранения", "No last area yet: it is remembered after you copy or save"));
            return;
        };
        // На Windows начало снимка сдвигается, если монитор добавили слева или сверху.
        // На Mac снимается один экран, область берётся относительно него.
        let (dx, dy) = if cfg!(target_os = "macos") { (0, 0) } else { (o.0 - ov.origin.0, o.1 - ov.origin.1) };
        let r = Rect::from_min_size(pos2((x + dx) as f32, (y + dy) as f32), vec2(w as f32, h as f32));
        let r = r.intersect(Rect::from_min_size(Pos2::ZERO, self.image_size()));
        if r.width() < 4.0 || r.height() < 4.0 {
            self.toast(t!("Прошлая область не помещается на экранах", "The last area does not fit on the current screens"));
            return;
        }
        self.crop_draft = None;
        self.push_undo();
        self.st.crop = Some(r);
        self.area_picked();
    }

    /// Область выбрана: дальше можно двигать её или сразу рисовать.
    fn area_picked(&mut self) {
        match self.opts.goal {
            Goal::Shot => {}
            Goal::Text => return self.read_text(),
            Goal::Record => return self.record(),
        }
        let t = if self.settings.last_tool { self.last_tool } else { Tool::Select };
        self.set_tool(t);
    }

    /// Пипетка: цвет точки под курсором — в буфер обмена и для рисования.
    pub fn pick_color(&mut self) {
        let Some(c) = self.hover.and_then(|p| self.pixel(p)) else { return };
        self.set_color(c, false);
        let hex = hex(c);
        match copy_text(&hex) {
            Ok(()) => self.toast(tf!("Цвет {hex} скопирован и выбран для пометок", "Color {hex} copied and selected for annotations")),
            Err(e) => self.toast(tf!("Цвет {hex} выбран, но не скопирован: {e}", "Color {hex} selected but not copied: {e}")),
        }
    }

    // ---------- Текст, личные данные, видео ----------

    /// Выбранная область без стрелок и подписей, но с размытием и пикселями:
    /// скрытое не должно попасть в распознанный текст.
    fn plain_area(&mut self) -> image::RgbaImage {
        self.commit_text();
        let cover: Vec<Annotation> = self.st.anns.iter().filter(|a| matches!(a.shape, Shape::Blur { .. } | Shape::Pixelate { .. })).cloned().collect();
        if cover.is_empty() {
            return model::pixmap_to_rgba(&self.base, self.st.crop);
        }
        model::pixmap_to_rgba(&model::compose(&self.base, &cover, None), self.st.crop)
    }

    /// Распознавание идёт в отдельном потоке, чтобы окно не замирало.
    fn recognize(&mut self, f: impl FnOnce(image::RgbaImage) -> Found + Send + 'static) {
        if self.reading.is_some() {
            return;
        }
        let img = self.plain_area();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f(img));
        });
        self.reading = Some(rx);
        self.toast(t!("Распознаю текст…", "Recognizing text…"));
    }

    /// Текст и QR-коды из области — в буфер обмена.
    pub fn read_text(&mut self) {
        if self.overlay.is_some() && self.st.crop.is_none() {
            self.opts.goal = Goal::Text;
            return;
        }
        self.recognize(|img| Found::Text(crate::ocr::read_text(&img)));
    }

    /// Найти личные данные и закрыть их пикселями.
    pub fn hide_private(&mut self) {
        if self.overlay.is_some() && self.st.crop.is_none() {
            self.toast(t!("Сначала выделите область", "Select an area first"));
            return;
        }
        self.recognize(|img| Found::Private(crate::ocr::find_private(&img)));
    }

    /// Записать область на видео: пишет отдельный процесс, это окно закрывается.
    pub fn record(&mut self) {
        let Some(ov) = &self.overlay else { return };
        let Some(c) = self.st.crop else {
            self.opts.goal = Goal::Record;
            return;
        };
        let m = ov.monitor_at(c.center()).unwrap_or(Rect::from_min_size(Pos2::ZERO, self.image_size()));
        match crate::record::spawn(ov.desk(c), ov.desk(m), 0) {
            Ok(()) => {
                self.remember_area();
                self.overlay_hide();
                // Спрятанное окно кадров больше не получает — выйти сразу.
                std::process::exit(0);
            }
            Err(e) => self.toast(e),
        }
    }

    pub fn busy(&self) -> bool {
        self.reading.is_some()
    }

    fn poll_found(&mut self, ctx: &egui::Context) {
        if self.close_at.is_some_and(|t| Instant::now() >= t) {
            self.close_at = None;
            self.finish(ctx);
        }
        let Some(rx) = &self.reading else { return };
        let found = match rx.try_recv() {
            Ok(f) => f,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // Сообщение «Распознаю…» держится, пока идёт работа.
                if let Some(t) = self.toast.as_mut() {
                    t.1 = Instant::now();
                }
                ctx.request_repaint_after(Duration::from_millis(30));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Found::Text(Err(t!("Распознавание прервалось", "Recognition was interrupted").into())),
        };
        self.reading = None;
        match found {
            Found::Text(Err(e)) | Found::Private(Err(e)) => self.toast(e),
            Found::Text(Ok(t)) if t.is_empty() => self.toast(t!("Текст и QR-коды не найдены", "No text or QR codes found")),
            Found::Text(Ok(t)) => match copy_text(&t) {
                Ok(()) => {
                    self.toast(tf!("Текст скопирован: {}", "Text copied: {}", brief(&t)));
                    if self.opts.early_exit {
                        self.remember_area();
                        self.close_at = Some(Instant::now() + Duration::from_millis(1200));
                    }
                }
                Err(e) => self.toast(tf!("Текст распознан, но не скопирован: {e}", "Text recognized but not copied: {e}")),
            },
            Found::Private(Ok(v)) if v.is_empty() => self.toast(t!("Почта, телефоны, карты и ключи не найдены. Проверьте снимок сами", "No emails, phone numbers, cards or keys found. Check the screenshot yourself")),
            Found::Private(Ok(v)) => {
                let off = self.st.crop.map_or(Vec2::ZERO, |c| c.min.to_vec2());
                let n = v.len();
                self.push_undo();
                for r in v {
                    let r = r.translate(off);
                    let mut a = self.annotation(Shape::Pixelate { a: r.min, b: r.max });
                    // Крупные клетки: по мелким текст можно восстановить.
                    a.font_px = a.font_px.max(r.height() * 1.2);
                    self.st.anns.push(a);
                }
                self.dirty = true;
                self.toast(tf!("Скрыто мест: {n}. Проверьте снимок: найтись могло не всё", "Places hidden: {n}. Check the screenshot: some may have been missed"));
            }
        }
    }

    /// Цвет точки исходного снимка, без пометок.
    fn pixel(&self, p: Pos2) -> Option<Color32> {
        if p.x < 0.0 || p.y < 0.0 {
            return None;
        }
        let c = self.base.pixel(p.x as u32, p.y as u32)?.demultiply();
        Some(Color32::from_rgb(c.red(), c.green(), c.blue()))
    }

    fn push_undo(&mut self) {
        self.undo.push(self.st.clone());
        self.redo.clear();
    }

    fn commit(&mut self, a: Annotation) {
        self.push_undo();
        if !self.dirty && self.hidden.is_none() && self.tex.is_some() {
            // Добавление в конец: дорисовать одну фигуру и дозалить её область,
            // не пересобирая весь (возможно, многомониторный 4K) снимок.
            model::draw(&mut self.composed, &a, self.font.as_ref());
            let b = a.bounds(self.font.as_ref()).expand(a.width + a.font_px * 0.5 + 4.0);
            self.partial = Some(self.partial.map_or(b, |p| p.union(b)));
        } else {
            self.dirty = true;
        }
        self.st.anns.push(a);
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    // ---------- Действия указателем (общие для мыши и сценария тестов) ----------

    pub fn set_tool(&mut self, t: Tool) {
        self.commit_text();
        self.selected = None;
        // У маркера свой цвет (по умолчанию жёлтый), у остальных — общий.
        if (t == Tool::Highlight) != (self.tool == Tool::Highlight) {
            std::mem::swap(&mut self.color, &mut self.other_color);
        }
        self.tool = t;
        if t.draws() {
            self.last_tool = t;
        }
    }

    /// Какие стороны выделения под точкой (с допуском в 8 точек экрана).
    fn crop_hit(&self, p: Pos2) -> Option<[bool; 4]> {
        let c = self.st.crop?;
        let tol = 8.0 / self.view.1.max(0.01);
        let in_x = p.x >= c.min.x - tol && p.x <= c.max.x + tol;
        let in_y = p.y >= c.min.y - tol && p.y <= c.max.y + tol;
        let e = [
            (p.x - c.min.x).abs() <= tol && in_y,
            (p.y - c.min.y).abs() <= tol && in_x,
            (p.x - c.max.x).abs() <= tol && in_y,
            (p.y - c.max.y).abs() <= tol && in_x,
        ];
        e.iter().any(|b| *b).then_some(e)
    }

    fn start_crop_edit(&mut self, p: Pos2, edges: [bool; 4]) {
        if let Some(orig) = self.st.crop {
            self.push_undo();
            self.crop_edit = Some(CropEdit { edges, start: p, orig, changed: false });
        }
    }

    /// Точки, за которые меняют форму пометки: концы линии или углы фигуры.
    fn ann_handles(&self, i: usize) -> Vec<(Pos2, bool, bool)> {
        match self.st.anns.get(i).map(|a| &a.shape) {
            Some(Shape::Line { a, b } | Shape::Arrow { a, b }) => vec![(*a, false, false), (*b, true, true)],
            Some(Shape::Rect { a, b, .. } | Shape::Ellipse { a, b, .. } | Shape::Blur { a, b } | Shape::Pixelate { a, b }) => {
                vec![(*a, false, false), (pos2(b.x, a.y), true, false), (pos2(a.x, b.y), false, true), (*b, true, true)]
            }
            _ => Vec::new(),
        }
    }

    fn handle_hit(&self, p: Pos2) -> Option<AnnEdit> {
        let i = self.selected?;
        let tol = 8.0 / self.view.1.max(0.01);
        let (_, x_of_b, y_of_b) = self.ann_handles(i).into_iter().filter(|(q, ..)| q.distance(p) <= tol).min_by(|a, b| a.0.distance(p).total_cmp(&b.0.distance(p)))?;
        Some(AnnEdit { i, x_of_b, y_of_b, changed: false })
    }

    /// Верхняя пометка под точкой.
    fn ann_at(&self, p: Pos2) -> Option<usize> {
        self.st.anns.iter().rposition(|a| a.bounds(self.font.as_ref()).contains(p))
    }

    /// Открыть готовую надпись для правки.
    fn edit_text(&mut self, i: usize, p: Pos2) {
        let Some(Annotation { shape: Shape::Text { pos, text }, color, size, font_px, .. }) = self.st.anns.get(i) else { return };
        let caret = self.font.as_ref().map_or(text.len(), |f| model::caret_at(f, text, *font_px, p - *pos));
        self.text = Some(TextDraft { pos: *pos, text: text.clone(), color: *color, size: *size, font_px: *font_px, caret, edit: Some(i) });
        self.selected = None;
        self.hidden = Some(i);
        self.dirty = true;
    }

    pub fn double_click(&mut self, p: Pos2) {
        if self.tool == Tool::Select && self.text.is_none() {
            if let Some(i) = self.selected {
                self.edit_text(i, p);
            }
        }
    }

    pub fn pointer_down(&mut self, p: Pos2) {
        let size = self.image_size();
        let typing = self.text.is_some();
        if let Some(t) = self.text.as_mut() {
            let f = self.font.as_ref();
            let sz = f.map_or(vec2(t.font_px, t.font_px), |f| model::measure_text(f, &t.text, t.font_px));
            if Rect::from_min_size(t.pos, sz.max(vec2(t.font_px * 0.5, t.font_px))).expand(4.0).contains(p) {
                // Щелчок внутри набираемого текста ставит курсор.
                if let Some(f) = f {
                    t.caret = model::caret_at(f, &t.text, t.font_px, p - t.pos);
                }
                return;
            }
            self.commit_text();
        }
        if self.tool == Tool::Select {
            if let Some(h) = self.handle_hit(p) {
                self.push_undo();
                self.hidden = Some(h.i);
                self.dirty = true;
                self.ann_edit = Some(h);
                return;
            }
        }
        if self.overlay.is_some() && !typing {
            if let Some(e) = self.crop_hit(p) {
                self.start_crop_edit(p, e);
                return;
            }
        }
        match self.tool {
            Tool::Select => {
                self.selected = self.ann_at(p);
                if self.selected.is_none() && self.overlay.is_some() && self.st.crop.is_some_and(|c| c.contains(p)) {
                    // Как во Flameshot: без инструмента перетаскивание двигает выделение.
                    self.start_crop_edit(p, [true; 4]);
                    return;
                }
                if let Some(i) = self.selected {
                    self.push_undo();
                    self.move_last = Some(p);
                    self.moved = false;
                    self.hidden = Some(i);
                    self.dirty = true;
                } else if self.overlay.is_some() {
                    // Мимо области и пометок — новое выделение взамен прежнего.
                    let p = p.clamp(Pos2::ZERO, size.to_pos2());
                    self.crop_draft = Some((p, p));
                }
            }
            Tool::Crop => {
                let p = p.clamp(Pos2::ZERO, size.to_pos2());
                self.crop_draft = Some((p, p));
            }
            Tool::Brush => self.draft = Some(self.annotation(Shape::Brush { pts: vec![p] })),
            Tool::Line => self.draft = Some(self.annotation(Shape::Line { a: p, b: p })),
            Tool::Arrow => self.draft = Some(self.annotation(Shape::Arrow { a: p, b: p })),
            Tool::Rect => self.draft = Some(self.annotation(Shape::Rect { a: p, b: p, fill: self.fill })),
            Tool::Ellipse => self.draft = Some(self.annotation(Shape::Ellipse { a: p, b: p, fill: self.fill })),
            Tool::Highlight => self.draft = Some(self.annotation(Shape::Highlight { pts: vec![p] })),
            Tool::Blur => self.draft = Some(self.annotation(Shape::Blur { a: p, b: p })),
            Tool::Pixelate => self.draft = Some(self.annotation(Shape::Pixelate { a: p, b: p })),
            Tool::Marker => {
                let n = self.st.anns.iter().filter(|a| matches!(a.shape, Shape::Marker { .. })).count() as u32 + 1;
                self.commit(self.annotation(Shape::Marker { c: p, n }));
            }
            Tool::Text => {
                match self.ann_at(p).filter(|i| matches!(self.st.anns[*i].shape, Shape::Text { .. })) {
                    Some(i) => self.edit_text(i, p),
                    None => {
                        let font_px = self.font_px(self.size);
                        self.text = Some(TextDraft { pos: p, text: String::new(), color: self.color, size: self.size, font_px, caret: 0, edit: None });
                    }
                }
            }
        }
    }

    pub fn pointer_move(&mut self, p: Pos2, shift: bool) {
        let size = self.image_size();
        if let Some(ce) = self.crop_edit.as_mut() {
            let d = p - ce.start;
            let o = ce.orig;
            let r = if ce.edges == [true; 4] {
                // перенос целиком, не выходя за снимок
                let dx = d.x.clamp(-o.min.x, size.x - o.max.x);
                let dy = d.y.clamp(-o.min.y, size.y - o.max.y);
                o.translate(vec2(dx, dy))
            } else {
                let [l, t, r, b] = ce.edges;
                let a = pos2(if l { o.min.x + d.x } else { o.min.x }, if t { o.min.y + d.y } else { o.min.y });
                let z = pos2(if r { o.max.x + d.x } else { o.max.x }, if b { o.max.y + d.y } else { o.max.y });
                Rect::from_two_pos(a.clamp(Pos2::ZERO, size.to_pos2()), z.clamp(Pos2::ZERO, size.to_pos2()))
            };
            let r = Rect::from_min_max(r.min.round(), r.max.round());
            if r.width() >= 1.0 && r.height() >= 1.0 {
                ce.changed |= Some(r) != self.st.crop;
                self.st.crop = Some(r);
            }
            return;
        }
        if let Some(e) = self.ann_edit.as_mut() {
            let Some(ann) = self.st.anns.get_mut(e.i) else { return };
            match &mut ann.shape {
                Shape::Line { a, b } | Shape::Arrow { a, b } => {
                    let (moving, fixed) = if e.x_of_b { (b, *a) } else { (a, *b) };
                    *moving = if shift { snap_angle(fixed, p) } else { p };
                }
                Shape::Rect { a, b, .. } | Shape::Ellipse { a, b, .. } | Shape::Blur { a, b } | Shape::Pixelate { a, b } => {
                    let fixed = pos2(if e.x_of_b { a.x } else { b.x }, if e.y_of_b { a.y } else { b.y });
                    let p = if shift { square(fixed, p) } else { p };
                    *(if e.x_of_b { &mut b.x } else { &mut a.x }) = p.x;
                    *(if e.y_of_b { &mut b.y } else { &mut a.y }) = p.y;
                }
                _ => {}
            }
            e.changed = true;
            return;
        }
        if let (Some(i), Some(last)) = (self.selected, self.move_last) {
            if let Some(a) = self.st.anns.get_mut(i) {
                a.translate(p - last);
                self.moved |= p != last;
            }
            self.move_last = Some(p);
            return;
        }
        if let Some((a, _)) = self.crop_draft {
            let p = p.clamp(Pos2::ZERO, self.image_size().to_pos2());
            self.crop_draft = Some((a, p));
            return;
        }
        let min_step = 1.0 / self.view.1.max(0.01);
        if let Some(d) = self.draft.as_mut() {
            match &mut d.shape {
                Shape::Brush { pts } => {
                    if pts.last().map_or(true, |l| l.distance(p) >= min_step) {
                        pts.push(p);
                    }
                }
                Shape::Line { a, b } | Shape::Arrow { a, b } => *b = if shift { snap_angle(*a, p) } else { p },
                Shape::Highlight { pts } => {
                    if shift {
                        // Shift — прямая линия (вдоль строки текста).
                        let a = pts[0];
                        *pts = vec![a, snap_angle(a, p)];
                    } else if pts.last().map_or(true, |l| l.distance(p) >= min_step) {
                        pts.push(p);
                    }
                }
                Shape::Rect { a, b, .. } | Shape::Ellipse { a, b, .. } => {
                    *b = if shift { square(*a, p) } else { p }
                }
                Shape::Blur { b, .. } | Shape::Pixelate { b, .. } => *b = p,
                Shape::Marker { .. } | Shape::Text { .. } => {}
            }
        }
    }

    pub fn pointer_up(&mut self) {
        if let Some(ce) = self.crop_edit.take() {
            if !ce.changed {
                self.undo.pop();
            }
            return;
        }
        if let Some(e) = self.ann_edit.take() {
            if !e.changed {
                self.undo.pop();
            }
            self.hidden = None;
            self.dirty = true;
            return;
        }
        if self.move_last.take().is_some() {
            if !self.moved {
                self.undo.pop();
            }
            self.hidden = None;
            self.dirty = true;
            return;
        }
        if let Some((a, b)) = self.crop_draft.take() {
            let r = Rect::from_two_pos(a, b);
            let picked = if r.width() >= 4.0 && r.height() >= 4.0 {
                Some(Rect::from_min_max(r.min.round(), r.max.round()))
            } else if self.st.crop.is_some() {
                // Клик без перетаскивания не сбрасывает уже выбранную область.
                None
            } else {
                // Области ещё нет: клик в оверлее — весь монитор под курсором.
                self.overlay.as_ref().and_then(|o| o.monitor_at(a))
            };
            if let Some(c) = picked {
                self.push_undo();
                self.st.crop = Some(c);
                if self.overlay.is_some() {
                    self.area_picked();
                } else {
                    self.toast(tf!("Обрезка {}×{} — Esc в режиме обрезки сбрасывает", "Cropped to {}×{} — press Esc in crop mode to reset", c.width(), c.height()));
                }
            }
            return;
        }
        if let Some(d) = self.draft.take() {
            let r = d.bounds(None);
            let tiny = match &d.shape {
                Shape::Brush { .. } | Shape::Highlight { .. } => false,
                Shape::Line { a, b } | Shape::Arrow { a, b } => a.distance(*b) < 2.0,
                _ => r.width() - d.width < 2.0 || r.height() - d.width < 2.0,
            };
            if !tiny {
                self.commit(d);
            }
        }
    }

    pub fn type_text(&mut self, s: &str) {
        if let Some(t) = self.text.as_mut() {
            let s = s.replace('\r', "");
            t.text.insert_str(t.caret, &s);
            t.caret += s.len();
        }
    }

    /// Правка набираемого текста: перемещение курсора и удаление.
    pub fn text_key(&mut self, key: Key) {
        let Some(t) = self.text.as_mut() else { return };
        let c = t.caret;
        let prev = t.text[..c].char_indices().next_back().map_or(c, |(i, _)| i);
        let next = t.text[c..].chars().next().map_or(c, |ch| c + ch.len_utf8());
        let home = t.text[..c].rfind('\n').map_or(0, |i| i + 1);
        let end = t.text[c..].find('\n').map_or(t.text.len(), |i| c + i);
        // Позиция в другой строке на том же номере знака.
        let col = t.text[home..c].chars().count();
        let at_col = |s: usize, e: usize| t.text[s..e].char_indices().nth(col).map_or(e, |(i, _)| s + i);
        t.caret = match key {
            Key::ArrowLeft => prev,
            Key::ArrowRight => next,
            Key::Home => home,
            Key::End => end,
            Key::ArrowUp if home > 0 => at_col(t.text[..home - 1].rfind('\n').map_or(0, |i| i + 1), home - 1),
            Key::ArrowDown if end < t.text.len() => at_col(end + 1, t.text[end + 1..].find('\n').map_or(t.text.len(), |i| end + 1 + i)),
            Key::Backspace => {
                t.text.replace_range(prev..c, "");
                prev
            }
            Key::Delete => {
                t.text.replace_range(c..next, "");
                c
            }
            _ => c,
        };
    }

    pub fn commit_text(&mut self) {
        let Some(t) = self.text.take() else { return };
        let empty = t.text.trim().is_empty();
        let shape = Shape::Text { pos: t.pos, text: t.text };
        let (width, font_px) = self.metrics(&shape, t.size);
        let a = Annotation { shape, color: t.color, size: t.size, width, font_px };
        let Some(i) = t.edit else {
            if !empty {
                self.commit(a);
            }
            return;
        };
        self.hidden = None;
        self.dirty = true;
        let Some(old) = self.st.anns.get(i) else { return };
        let same = matches!((&old.shape, &a.shape), (Shape::Text { text: x, .. }, Shape::Text { text: y, .. }) if x == y);
        if same && old.color == a.color && old.size == a.size {
            return;
        }
        self.push_undo();
        if empty {
            // Стёрли весь текст — надпись больше не нужна.
            self.st.anns.remove(i);
        } else {
            self.st.anns[i] = a;
        }
    }

    pub fn undo(&mut self) {
        self.commit_text();
        self.color_run = None;
        if let Some(s) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.st, s));
            self.selected = None;
            self.dirty = true;
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.st, s));
            self.selected = None;
            self.dirty = true;
        }
    }

    fn delete_selected(&mut self) {
        if let Some(i) = self.selected.take() {
            if i < self.st.anns.len() {
                self.push_undo();
                self.st.anns.remove(i);
                self.dirty = true;
            }
        }
    }

    fn select_all(&mut self) {
        self.push_undo();
        self.st.crop = Some(Rect::from_min_size(Pos2::ZERO, self.image_size()));
        if self.overlay.is_some() && self.tool == Tool::Crop {
            self.area_picked();
        }
    }

    /// Экран, на котором стоит выделение (его середина).
    fn crop_screen(&self) -> Option<Rect> {
        self.overlay.as_ref()?.monitor_at(self.st.crop?.center())
    }

    /// Заменить область целым экраном, а повторно — вернуть её.
    pub fn whole_screen(&mut self) {
        let (Some(screen), Some(c)) = (self.crop_screen(), self.st.crop) else { return };
        let to = if c == screen {
            let Some(b) = self.before_screen.take() else { return };
            b
        } else {
            self.before_screen = Some(c);
            screen
        };
        self.push_undo();
        self.st.crop = Some(to);
    }

    fn nudge_crop(&mut self, d: Vec2, resize: bool) {
        let Some(c) = self.st.crop else { return };
        let size = self.image_size();
        let r = if resize {
            Rect::from_min_max(c.min, (c.max + d).max(c.min + vec2(1.0, 1.0)).min(size.to_pos2()))
        } else {
            let dx = d.x.clamp(-c.min.x, size.x - c.max.x);
            let dy = d.y.clamp(-c.min.y, size.y - c.max.y);
            c.translate(vec2(dx, dy))
        };
        if r != c {
            self.push_undo();
            self.st.crop = Some(r);
        }
    }

    fn clear_crop(&mut self) {
        if self.st.crop.is_some() {
            self.push_undo();
            self.st.crop = None;
        }
    }

    // ---------- Результат ----------

    fn recompose(&mut self) {
        let anns: Vec<Annotation> = match self.hidden {
            Some(h) => self.st.anns.iter().enumerate().filter(|(i, _)| *i != h).map(|(_, a)| a.clone()).collect(),
            None => self.st.anns.clone(),
        };
        self.composed = model::compose(&self.base, &anns, self.font.as_ref());
    }

    /// Итоговая картинка в полном разрешении с учётом обрезки.
    pub fn export(&mut self) -> image::RgbaImage {
        self.commit_text();
        if self.dirty || self.hidden.is_some() {
            self.hidden = None;
            self.recompose();
            self.dirty = true; // текстуру тоже обновить
        }
        self.remember_area();
        model::pixmap_to_rgba(&self.composed, self.st.crop)
    }

    pub fn copy(&mut self) -> bool {
        let img = self.export();
        let (w, h) = img.dimensions();
        let res = arboard::Clipboard::new().and_then(|mut c| {
            c.set_image(arboard::ImageData { width: w as usize, height: h as usize, bytes: img.into_raw().into() })
        });
        match res {
            Ok(()) => {
                self.toast(tf!("Скопировано в буфер: {w}×{h}", "Copied to clipboard: {w}×{h}"));
                true
            }
            Err(e) => {
                self.toast(tf!("Не удалось скопировать: {e}", "Could not copy: {e}"));
                false
            }
        }
    }

    pub fn save_to(&mut self, path: &Path) -> bool {
        let img = self.export();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
        let res = if ext == "jpg" || ext == "jpeg" {
            let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
            std::fs::File::create(path).map_err(image::ImageError::IoError).and_then(|f| {
                let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(f), 95);
                enc.encode_image(&rgb)
            })
        } else {
            img.save(path)
        };
        match res {
            Ok(()) => {
                self.toast(tf!("Сохранено: {}", "Saved: {}", path.display()));
                true
            }
            Err(e) => {
                self.toast(tf!("Ошибка сохранения: {e}", "Could not save: {e}"));
                false
            }
        }
    }

    fn default_path(&self) -> PathBuf {
        // `join` с полным путём из -o возвращает сам этот путь.
        let name = self.opts.output.as_deref().and_then(settings::expand).or_else(|| settings::file_name(&self.settings.name));
        self.settings.folder().join(name.unwrap_or_else(|| "pometka.png".into()))
    }

    pub fn quick_save(&mut self) -> bool {
        let p = self.default_path();
        self.save_to(&p)
    }

    #[cfg_attr(target_os = "linux", allow(dead_code))]
    fn save_as(&mut self) -> bool {
        match self.save_dialog().save_file() {
            Some(p) => self.save_to(&p),
            None => false,
        }
    }

    fn save_dialog(&self) -> rfd::FileDialog {
        let def = self.default_path();
        let mut dlg = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .add_filter("JPEG", &["jpg", "jpeg"])
            .add_filter("WebP", &["webp"])
            .set_file_name(def.file_name().and_then(|n| n.to_str()).unwrap_or("screenshot.png"));
        if let Some(d) = def.parent().filter(|d| d.exists()) {
            dlg = dlg.set_directory(d);
        }
        dlg
    }

    /// Linux: результат «Сохранить как» из потока диалога.
    #[cfg(target_os = "linux")]
    fn poll_save(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending_save else { return };
        match rx.try_recv() {
            Ok(res) => {
                self.pending_save = None;
                let ok = res.map(|p| self.save_to(&p)).unwrap_or(false);
                if self.overlay.is_some() && !(ok && self.opts.early_exit) {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                self.after_output(ctx, ok);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pending_save = None,
        }
    }

    fn open_dialog(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter(t!("Изображения", "Images"), &["png", "jpg", "jpeg", "webp", "bmp"]).pick_file() else {
            return;
        };
        match image::open(&p) {
            Ok(img) => self.set_image(img.to_rgba8()),
            Err(e) => self.toast(tf!("Не открывается {}: {e}", "Cannot open {}: {e}", p.display())),
        }
    }

    fn paste_image(&mut self) {
        match arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
            Ok(img) => {
                if let Some(rgba) = image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned()) {
                    self.set_image(rgba);
                    self.toast(t!("Картинка вставлена из буфера", "Image pasted from clipboard"));
                }
            }
            Err(_) => self.toast(t!("В буфере обмена нет картинки", "No image in the clipboard")),
        }
    }

    pub fn set_zoom(&mut self, z: Option<f32>) {
        self.zoom = z;
        self.pan = Vec2::ZERO;
    }

    // ---------- Кадр ----------

    pub fn after_output(&mut self, ctx: &egui::Context, ok: bool) {
        if ok && self.opts.early_exit {
            self.finish(ctx);
        }
    }

    /// Оверлей лежит поверх всех окон и всех мониторов. Перед любой долгой или
    /// модальной операцией (кодирование PNG, системный диалог) его надо убрать,
    /// иначе он перекрывает и диалог, и весь рабочий стол, а сам не отвечает.
    fn overlay_hide(&self) {
        if let (Some(_), Some(h)) = (&self.overlay, self.hwnd) {
            crate::capture::hide_window(h);
        }
    }

    fn overlay_show(&self) {
        if let (Some(_), Some(h)) = (&self.overlay, self.hwnd) {
            crate::capture::show_window(h);
        }
    }

    /// Готово (сохранено или скопировано) — закрыться. Окно оверлея к этому моменту
    /// уже спрятано и кадров больше не получает, поэтому процесс завершается сразу,
    /// а не по ViewportCommand::Close на следующем кадре.
    fn finish(&self, ctx: &egui::Context) {
        if self.overlay.is_some() {
            std::process::exit(0);
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// Копировать (Ctrl+C, кнопка); `close` — закрыться в любом случае (Enter).
    pub fn ui_copy(&mut self, ctx: &egui::Context, close: bool) {
        let closing = close || self.opts.early_exit;
        #[cfg(target_os = "linux")]
        if closing && self.script.is_none() {
            // В X11 и Wayland содержимое буфера отдаёт процесс-владелец: если просто выйти,
            // вставлять будет нечего. Картинку держит отдельный служебный процесс
            // (pometka --hold-clipboard), а Pometka сразу завершается — вместе с процессом
            // исчезает и окно (на Wayland его нельзя ни спрятать, ни надёжно закрыть,
            // не обслуживая цикл событий).
            match crate::linux::spawn_clipboard_holder(&self.export()) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    eprintln!("pometka: {e}");
                    self.toast(t!("Не удалось скопировать в буфер обмена", "Could not copy to the clipboard"));
                }
            }
            return;
        }
        if closing {
            self.overlay_hide();
        }
        let ok = self.copy();
        if ok && closing {
            self.finish(ctx);
        } else if closing {
            self.overlay_show();
        }
    }

    pub fn ui_quick_save(&mut self, ctx: &egui::Context) {
        if self.opts.early_exit {
            self.overlay_hide();
        }
        let ok = self.quick_save();
        if !ok {
            self.overlay_show();
        }
        self.after_output(ctx, ok);
    }

    pub fn ui_save_as(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "linux")]
        {
            if self.pending_save.is_some() {
                return;
            }
            if self.overlay.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
            let dlg = self.save_dialog();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(dlg.save_file());
            });
            self.pending_save = Some(rx);
            ctx.request_repaint();
            return;
        }
        #[allow(unreachable_code)]
        self.overlay_hide();
        let ok = self.save_as();
        if !(ok && self.opts.early_exit) {
            self.overlay_show();
        }
        self.after_output(ctx, ok);
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.text.is_some() {
            let events = ctx.input(|i| i.events.clone());
            for e in events {
                match e {
                    Event::Text(s) => self.type_text(&s),
                    Event::Paste(s) => self.type_text(&s),
                    Event::Key { key: Key::Enter, pressed: true, modifiers, .. } => {
                        if modifiers.command {
                            self.commit_text();
                        } else {
                            self.type_text("\n");
                        }
                    }
                    Event::Key { key: Key::Escape, pressed: true, .. } => self.commit_text(),
                    Event::Key { key, pressed: true, .. } => self.text_key(key),
                    _ => {}
                }
            }
            return;
        }

        let act = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        let shift_cmd = Modifiers::COMMAND | Modifiers::SHIFT;
        if act(shift_cmd, Key::S) {
            self.ui_save_as(ctx);
        } else if act(Modifiers::COMMAND, Key::S) {
            self.ui_quick_save(ctx);
        }
        if act(shift_cmd, Key::Z) || act(Modifiers::COMMAND, Key::Y) {
            self.redo();
        } else if act(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if act(Modifiers::COMMAND, Key::A) {
            self.select_all();
        }
        if self.overlay.is_none() {
            if act(Modifiers::COMMAND, Key::O) {
                self.open_dialog();
            }
            if act(Modifiers::COMMAND, Key::V) || ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Paste(_)))) {
                self.paste_image();
            }
            if act(Modifiers::COMMAND, Key::Num0) {
                self.set_zoom(None);
            }
            if act(Modifiers::COMMAND, Key::Num1) {
                let ppp = ctx.pixels_per_point();
                self.set_zoom(Some(1.0 / ppp));
            }
        } else {
            if act(Modifiers::NONE, Key::L) {
                self.use_last_area();
            }
            if act(Modifiers::NONE, Key::W) {
                self.whole_screen();
            }
            // Стрелки — сдвиг выделения на 1 px, Shift+стрелки — размер.
            for (k, d) in [(Key::ArrowLeft, vec2(-1.0, 0.0)), (Key::ArrowRight, vec2(1.0, 0.0)), (Key::ArrowUp, vec2(0.0, -1.0)), (Key::ArrowDown, vec2(0.0, 1.0))] {
                if act(Modifiers::SHIFT, k) {
                    self.nudge_crop(d, true);
                } else if act(Modifiers::NONE, k) {
                    self.nudge_crop(d, false);
                }
            }
        }
        let copy = ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)) || (i.modifiers.command && i.key_pressed(Key::C)));
        if copy {
            self.ui_copy(ctx, false);
        }
        if act(Modifiers::NONE, Key::Enter) {
            // Enter — копировать в буфер и закрыться.
            self.ui_copy(ctx, true);
        }
        if act(Modifiers::NONE, Key::Delete) || act(Modifiers::NONE, Key::Backspace) {
            self.delete_selected();
        }
        if act(Modifiers::NONE, Key::Escape) {
            if self.draft.take().is_some() || self.crop_draft.take().is_some() {
            } else if self.overlay.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else if self.tool == Tool::Crop && self.st.crop.is_some() {
                self.clear_crop();
            } else if self.selected.take().is_some() {
            } else {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        if ctx.input(|i| i.modifiers.any()) {
            return;
        }
        for t in Tool::ALL {
            let k = Key::from_name(t.key()).unwrap();
            if act(Modifiers::NONE, k) {
                self.set_tool(t);
            }
        }
        if act(Modifiers::NONE, Key::F) {
            self.toggle_fill();
        }
        if act(Modifiers::NONE, Key::K) {
            self.pick_color();
        }
        if act(Modifiers::NONE, Key::O) {
            self.read_text();
        }
        if act(Modifiers::NONE, Key::H) {
            self.hide_private();
        }
        if self.overlay.is_some() && act(Modifiers::NONE, Key::V) {
            self.record();
        }
        for (k, s) in [(Key::Num1, Size::Small), (Key::Num2, Size::Medium), (Key::Num3, Size::Large)] {
            if act(Modifiers::NONE, k) {
                self.set_size(s);
            }
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
        let opts = TextureOptions { magnification: egui::TextureFilter::Nearest, minification: egui::TextureFilter::Linear, ..TextureOptions::LINEAR };
        if !self.dirty && self.tex.is_some() {
            if let Some(r) = self.partial.take() {
                let (w, h) = (self.composed.width() as i64, self.composed.height() as i64);
                let x0 = (r.min.x.floor() as i64).clamp(0, w) as usize;
                let y0 = (r.min.y.floor() as i64).clamp(0, h) as usize;
                let x1 = (r.max.x.ceil() as i64).clamp(0, w) as usize;
                let y1 = (r.max.y.ceil() as i64).clamp(0, h) as usize;
                if x1 > x0 && y1 > y0 {
                    let stride = w as usize * 4;
                    let data = self.composed.data();
                    let mut buf = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
                    for y in y0..y1 {
                        buf.extend_from_slice(&data[y * stride + x0 * 4..y * stride + x1 * 4]);
                    }
                    let img = egui::ColorImage::from_rgba_premultiplied([x1 - x0, y1 - y0], &buf);
                    if let Some(t) = self.tex.as_mut() {
                        t.set_partial([x0, y0], img, opts);
                    }
                }
            }
            return;
        }
        self.recompose();
        self.partial = None;
        let img = egui::ColorImage::from_rgba_premultiplied([self.composed.width() as usize, self.composed.height() as usize], self.composed.data());
        match self.tex.as_mut() {
            Some(t) => t.set(img, opts),
            None => self.tex = Some(ctx.load_texture("image", img, opts)),
        }
        self.dirty = false;
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let isz = self.image_size();
        // Вписать, но не крупнее 1:1 в физических пикселях: на 4K-мониторе
        // снимок 4K показывается пиксель в пиксель.
        let fit = (rect.width() / isz.x).min(rect.height() / isz.y).min(1.0 / ppp);
        let ov_fit = self.overlay.as_ref().is_some_and(|o| o.fit);
        let scale = match &self.overlay {
            Some(_) if ov_fit => (rect.width() / isz.x).min(rect.height() / isz.y),
            Some(_) => 1.0 / ppp,
            None => self.zoom.unwrap_or(fit),
        };
        let mut origin = match &self.overlay {
            Some(_) if ov_fit => rect.center() - isz * scale / 2.0,
            Some(_) => rect.min,
            None => rect.center() - isz * scale / 2.0 + self.pan,
        };
        origin = pos2((origin.x * ppp).round() / ppp, (origin.y * ppp).round() / ppp);
        self.view = (origin, scale);
        let to_screen = |p: Pos2| origin + p.to_vec2() * scale;
        let to_img = |p: Pos2| ((p - origin) / scale).to_pos2();

        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0f32, Color32::from_gray(28));
        if let Some(t) = &self.tex {
            let r = Rect::from_min_size(origin, isz * scale);
            painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }

        // В оверлее колесо меняет толщину (как во Flameshot), иначе — масштаб.
        if self.overlay.is_some() {
            if resp.hovered() {
                let dy = ctx.input(|i| i.raw_scroll_delta.y);
                if dy > 0.0 {
                    self.set_size(match self.cur_size() { Size::Small => Size::Medium, _ => Size::Large });
                } else if dy < 0.0 {
                    self.set_size(match self.cur_size() { Size::Large => Size::Medium, _ => Size::Small });
                }
            }
        } else if let Some(hp) = resp.hover_pos() {
            let (dy, zd) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = zd * (dy * 0.0015).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let ip = to_img(hp);
                let ns = (scale * factor).clamp(0.02, 32.0);
                self.zoom = Some(ns);
                let base_origin = rect.center() - isz * ns / 2.0;
                self.pan = (hp - ip.to_vec2() * ns) - base_origin;
            }
        }
        if self.overlay.is_none() && (resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary)) {
            self.pan += resp.drag_delta();
        }

        let shift = ctx.input(|i| i.modifiers.shift);
        if resp.drag_started_by(PointerButton::Primary) {
            let o = ctx.input(|i| i.pointer.press_origin()).unwrap_or_default();
            self.pointer_down(to_img(o));
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.pointer_move(to_img(p), shift);
            }
        }
        if resp.drag_stopped_by(PointerButton::Primary) {
            self.pointer_up();
        }
        if resp.clicked_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.pointer_down(to_img(p));
                self.pointer_up();
                if resp.double_clicked_by(PointerButton::Primary) {
                    self.double_click(to_img(p));
                }
            }
        }
        self.hover = self.fake_hover.or(resp.hover_pos().map(to_img));
        if resp.hovered() || self.crop_edit.is_some() {
            let hp = resp.hover_pos().map(to_img);
            let edge = if self.overlay.is_some() && self.crop_draft.is_none() { hp.and_then(|p| self.crop_hit(p)) } else { None };
            let edges = self.crop_edit.as_ref().map(|c| c.edges).or(edge);
            let handle = if self.tool == Tool::Select && self.crop_edit.is_none() { self.ann_edit.or(hp.and_then(|p| self.handle_hit(p))) } else { None };
            let edges = if handle.is_some() { None } else { edges };
            let icon = match edges {
                Some([true, true, true, true]) => CursorIcon::Grabbing,
                Some([l, t, r, b]) if (l && t) || (r && b) => CursorIcon::ResizeNwSe,
                Some([l, t, r, b]) if (r && t) || (l && b) => CursorIcon::ResizeNeSw,
                Some([l, _, r, _]) if l || r => CursorIcon::ResizeHorizontal,
                Some(_) => CursorIcon::ResizeVertical,
                None if handle.is_some() => CursorIcon::Move,
                None if self.crop_draft.is_some() => CursorIcon::Crosshair,
                None => match self.tool {
                    Tool::Select if self.overlay.is_some() && hp.is_some_and(|p| self.st.crop.is_some_and(|c| c.contains(p))) => CursorIcon::Grab,
                    Tool::Select if self.overlay.is_some() && !hp.is_some_and(|p| self.st.anns.iter().any(|a| a.bounds(self.font.as_ref()).contains(p))) => CursorIcon::Crosshair,
                    Tool::Select => CursorIcon::Default,
                    Tool::Text => CursorIcon::Text,
                    _ => CursorIcon::Crosshair,
                },
            };
            ctx.set_cursor_icon(icon);
        }

        let s = scale;
        if let Some(h) = self.hidden.filter(|_| self.text.is_none()).and_then(|h| self.st.anns.get(h)) {
            preview(&painter, h, to_screen, s);
        }
        if let Some(d) = &self.draft {
            preview(&painter, d, to_screen, s);
        }
        if let Some(i) = self.selected {
            if let Some(a) = self.st.anns.get(i) {
                let b = a.bounds(self.font.as_ref());
                let blue = Color32::from_rgb(80, 160, 255);
                painter.rect_stroke(Rect::from_min_max(to_screen(b.min), to_screen(b.max)), 2.0, Stroke::new(1.5f32, blue));
                for (p, ..) in self.ann_handles(i) {
                    painter.circle(to_screen(p), 4.5, Color32::WHITE, Stroke::new(1.5f32, blue));
                }
            }
        }
        if let Some(t) = &self.text {
            let font = FontId::new(t.font_px * s, FontFamily::Name(FONT_FAMILY.into()));
            let galley = painter.layout_no_wrap(t.text.clone(), font.clone(), t.color);
            let caret = galley.pos_from_ccursor(egui::text::CCursor::new(t.text[..t.caret].chars().count()));
            let p = to_screen(t.pos);
            let h = font.size * 1.25;
            let frame = Rect::from_min_size(p, vec2(galley.size().x.max(h * 0.5), galley.size().y.max(h))).expand(4.0);
            painter.rect_stroke(frame, 2.0f32, Stroke::new(1.0f32, Color32::from_white_alpha(160)));
            let (caret_x, caret_y) = (p.x + caret.min.x, p.y + caret.min.y);
            painter.galley(p, galley, t.color);
            painter.line_segment([pos2(caret_x + 1.0, caret_y), pos2(caret_x + 1.0, caret_y + h * 0.9)], Stroke::new(1.5f32, t.color));
        }

        let crop = self.crop_draft.map(|(a, b)| Rect::from_two_pos(a, b)).or(self.st.crop);
        if let (Some(ov), None) = (&self.overlay, crop) {
            // Ещё ничего не выделено: всё притушено, монитор под курсором подсвечен.
            let img_r = Rect::from_min_max(to_screen(Pos2::ZERO), to_screen(isz.to_pos2()));
            painter.rect_filled(img_r, 0.0f32, Color32::from_black_alpha(110));
            let hp = resp.hover_pos().map(to_img).unwrap_or(ov.cursor);
            if let Some(m) = ov.monitor_at(hp).or(ov.monitor_at(ov.cursor)) {
                let sm = Rect::from_min_max(to_screen(m.min), to_screen(m.max));
                painter.rect_stroke(sm.shrink(1.0), 0.0f32, Stroke::new(2.0f32, Color32::from_rgb(80, 160, 255)));
                let last = if self.has_area { t!("  ·  L — прошлая область", "  ·  L — last area") } else { "" };
                let hint = match self.opts.goal {
                    Goal::Shot => tf!("Выделите область мышью  ·  клик — весь этот монитор  ·  Ctrl+A — все экраны{last}  ·  O — текст  ·  V — видео  ·  Esc — выход", "Drag to select an area  ·  click — this whole monitor  ·  Ctrl+A — all screens{last}  ·  O — text  ·  V — video  ·  Esc — exit"),
                    Goal::Text => tf!("Выделите текст или QR-код: он сразу попадёт в буфер обмена{last}  ·  Esc — выход", "Select text or a QR code: it goes straight to the clipboard{last}  ·  Esc — exit"),
                    Goal::Record => tf!("Выделите область мышью  ·  клик — весь этот экран  ·  дальше звук и «Начать», до {} секунд{last}  ·  Esc — выход", "Drag to select an area  ·  click — this whole screen  ·  then sound and “Start”, up to {} seconds{last}  ·  Esc — exit", crate::record::LIMIT),
                };
                let g = painter.layout_no_wrap(hint, FontId::proportional(16.0), Color32::WHITE);
                let r = Rect::from_center_size(sm.center(), g.size() + vec2(24.0, 16.0));
                painter.rect_filled(r, 8.0f32, Color32::from_black_alpha(190));
                painter.galley(r.min + vec2(12.0, 8.0), g, Color32::WHITE);
            }
        }
        if let Some(c) = crop {
            let sc = Rect::from_min_max(to_screen(c.min), to_screen(c.max));
            let img_r = Rect::from_min_max(to_screen(Pos2::ZERO), to_screen(isz.to_pos2()));
            let shade = Color32::from_black_alpha(150);
            for r in [
                Rect::from_min_max(img_r.min, pos2(img_r.max.x, sc.min.y)),
                Rect::from_min_max(pos2(img_r.min.x, sc.max.y), img_r.max),
                Rect::from_min_max(pos2(img_r.min.x, sc.min.y), pos2(sc.min.x, sc.max.y)),
                Rect::from_min_max(pos2(sc.max.x, sc.min.y), pos2(img_r.max.x, sc.max.y)),
            ] {
                if r.is_positive() {
                    painter.rect_filled(r, 0.0f32, shade);
                }
            }
            painter.rect_stroke(sc, 0.0f32, Stroke::new(1.0f32, Color32::WHITE));
            if self.overlay.is_some() && self.crop_draft.is_none() {
                let hs = 4.0;
                for p in [sc.left_top(), sc.center_top(), sc.right_top(), sc.left_center(), sc.right_center(), sc.left_bottom(), sc.center_bottom(), sc.right_bottom()] {
                    let h = Rect::from_center_size(p, vec2(hs * 2.0, hs * 2.0));
                    painter.rect_filled(h, 1.0f32, Color32::WHITE);
                    painter.rect_stroke(h, 1.0f32, Stroke::new(1.0f32, Color32::from_rgb(80, 160, 255)));
                }
            }
            painter.text(
                sc.left_top() + vec2(4.0, -4.0),
                Align2::LEFT_BOTTOM,
                format!("{} × {}", c.width().round(), c.height().round()),
                FontId::proportional(13.0),
                Color32::WHITE,
            );
        }

        // Лупа — пока выбирают область или тянут её край.
        let resizing = self.crop_edit.as_ref().is_some_and(|c| c.edges != [true; 4]);
        if self.overlay.is_some() && (self.crop_draft.is_some() || resizing || (self.tool == Tool::Crop && self.st.crop.is_none())) {
            if let Some(ip) = self.hover {
                self.magnifier(&ctx, ip, to_screen(ip));
            }
        }
    }

    /// Увеличенный кусок снимка у курсора, координаты и цвет точки.
    fn magnifier(&self, ctx: &egui::Context, ip: Pos2, at: Pos2) {
        let (Some(tex), Some(ov)) = (&self.tex, &self.overlay) else { return };
        let isz = self.image_size();
        let ip = ip.clamp(Pos2::ZERO, isz.to_pos2() - vec2(1.0, 1.0)).floor();
        let (cells, cell) = (15.0f32, 9.0f32);
        let side = cells * cell;
        let size = vec2(side, side + 40.0);
        let (origin, scale) = self.view;
        let m = ov.monitor_at(ip).unwrap_or(Rect::from_min_size(Pos2::ZERO, isz));
        let m = Rect::from_min_max(origin + m.min.to_vec2() * scale, origin + m.max.to_vec2() * scale);
        // Справа снизу от курсора, у края экрана — с другой стороны.
        let gap = 22.0;
        let x = if at.x + gap + size.x > m.max.x { at.x - gap - size.x } else { at.x + gap };
        let y = if at.y + gap + size.y > m.max.y { at.y - gap - size.y } else { at.y + gap };
        let r = Rect::from_min_size(pos2(x, y), size);
        let lens = Rect::from_min_size(r.min, Vec2::splat(side));

        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("magnifier")));
        p.rect_filled(r.expand(1.0), 4.0f32, Color32::from_gray(24));
        let half = (cells - 1.0) / 2.0;
        let src = Rect::from_min_size(ip - Vec2::splat(half), Vec2::splat(cells));
        let vis = src.intersect(Rect::from_min_size(Pos2::ZERO, isz));
        let dst = Rect::from_min_max(lens.min + (vis.min - src.min) * cell, lens.min + (vis.max - src.min) * cell);
        let uv = Rect::from_min_max(pos2(vis.min.x / isz.x, vis.min.y / isz.y), pos2(vis.max.x / isz.x, vis.max.y / isz.y));
        p.image(tex.id(), dst, uv, Color32::WHITE);
        let mid = Rect::from_min_size(lens.min + Vec2::splat(half * cell), Vec2::splat(cell));
        let line = Color32::from_rgba_unmultiplied(80, 160, 255, 90);
        for b in [
            Rect::from_min_max(pos2(lens.min.x, mid.min.y), pos2(mid.min.x, mid.max.y)),
            Rect::from_min_max(pos2(mid.max.x, mid.min.y), pos2(lens.max.x, mid.max.y)),
            Rect::from_min_max(pos2(mid.min.x, lens.min.y), pos2(mid.max.x, mid.min.y)),
            Rect::from_min_max(pos2(mid.min.x, mid.max.y), pos2(mid.max.x, lens.max.y)),
        ] {
            p.rect_filled(b, 0.0f32, line);
        }
        p.rect_stroke(mid.expand(1.0), 0.0f32, Stroke::new(1.0f32, Color32::BLACK));
        p.rect_stroke(mid, 0.0f32, Stroke::new(1.0f32, Color32::WHITE));
        p.rect_stroke(r.expand(1.0), 4.0f32, Stroke::new(1.0f32, Color32::from_gray(110)));

        let c = self.pixel(ip).unwrap_or(Color32::BLACK);
        let font = FontId::proportional(12.0);
        let sw = Rect::from_min_size(pos2(r.min.x + 6.0, lens.max.y + 6.0), Vec2::splat(12.0));
        p.rect_filled(sw, 2.0f32, c);
        p.rect_stroke(sw, 2.0f32, Stroke::new(1.0f32, Color32::from_gray(140)));
        p.text(sw.right_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, hex(c), font.clone(), Color32::WHITE);
        let key = p.text(pos2(r.max.x - 6.0, r.max.y - 11.0), Align2::RIGHT_CENTER, "K", font.clone(), Color32::from_gray(200));
        let icon = Rect::from_center_size(key.left_center() - vec2(12.0, 0.0), Vec2::splat(12.0));
        crate::toolicons::paint_action(&p, icon, crate::toolicons::Action::Pipette, Color32::from_gray(200));
        p.text(pos2(r.min.x + 6.0, r.max.y - 11.0), Align2::LEFT_CENTER, format!("{}, {}", ip.x, ip.y), font, Color32::from_gray(170));
    }

    fn tool_button(&mut self, ui: &mut egui::Ui, t: Tool) {
        let label = if self.overlay.is_some() && t == Tool::Crop { t!("Область", "Area") } else if self.overlay.is_some() && t == Tool::Select { t!("Двигать", "Move") } else { t.label() };
        if crate::toolicons::tool_button(ui, t, self.tool == t, &format!("{label} ({})", t.key())) {
            self.set_tool(t);
        }
    }

    fn style_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        for c in PALETTE {
            let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
            ui.painter().rect_filled(r, 4.0f32, c);
            if self.cur_color() == c {
                ui.painter().rect_stroke(r.expand(2.0), 5.0f32, Stroke::new(2.0f32, Color32::WHITE));
            }
            if resp.clicked() {
                self.set_color(c, false);
            }
        }
        let mut own = self.cur_color();
        if ui.color_edit_button_srgba(&mut own).on_hover_text(t!("Свой цвет. K — взять цвет под курсором", "Custom color. K — pick the color under the cursor")).changed() {
            self.set_color(own, true);
        }
        ui.separator();
        use crate::toolicons::{action_button, Action};
        ui.spacing_mut().item_spacing.x = 2.0;
        for (n, s, l) in [(0, Size::Small, t!("Тонкая", "Thin")), (1, Size::Medium, t!("Средняя", "Medium")), (2, Size::Large, t!("Толстая", "Thick"))] {
            if action_button(ui, Action::Size(n), self.cur_size() == s, true, &tf!("{l} линия, кегль текста — {} или колесо мыши", "{l} line, text size — {} or mouse wheel", n + 1)) {
                self.set_size(s);
            }
        }
        if action_button(ui, Action::Fill, self.cur_fill(), true, t!("Заливка фигур — F", "Fill shapes — F")) {
            self.toggle_fill();
        }
        ui.separator();
        if action_button(ui, Action::Undo, false, !self.undo.is_empty(), t!("Отменить — Ctrl+Z", "Undo — Ctrl+Z")) {
            self.undo();
        }
        if action_button(ui, Action::Redo, false, !self.redo.is_empty(), t!("Повторить — Ctrl+Y", "Redo — Ctrl+Y")) {
            self.redo();
        }
        ui.separator();
        let free = !self.busy();
        if action_button(ui, Action::Text, false, free, t!("Скопировать текст и QR-коды из области — O", "Copy text and QR codes from the area — O")) {
            self.read_text();
        }
        if action_button(ui, Action::Hide, false, free, t!("Скрыть почту, телефоны, карты и ключи — H", "Hide emails, phone numbers, cards and keys — H")) {
            self.hide_private();
        }
        if let Some(screen) = self.crop_screen() {
            let whole = self.st.crop == Some(screen);
            let tip = if whole && self.before_screen.is_some() { t!("Вернуть прежнюю область — W", "Restore the previous area — W") } else { t!("Выделить весь этот экран — W", "Select this whole screen — W") };
            if action_button(ui, Action::Screen, whole, !whole || self.before_screen.is_some(), tip) {
                self.whole_screen();
            }
        }
        if self.overlay.is_some() && action_button(ui, Action::Record, false, true, &tf!("Записать область на видео, до {} секунд — V", "Record the area as video, up to {} seconds — V", crate::record::LIMIT)) {
            self.record();
        }
        ui.separator();
        if action_button(ui, Action::Copy, false, true, t!("Копировать — Ctrl+C, Enter копирует и закрывает", "Copy — Ctrl+C, Enter copies and closes")) {
            self.ui_copy(ctx, false);
        }
        let to = match &self.opts.output {
            Some(_) => t!("Сохранить — Ctrl+S", "Save — Ctrl+S").into(),
            None => tf!("Сохранить в {} — Ctrl+S", "Save to {} — Ctrl+S", self.settings.folder().display()),
        };
        if action_button(ui, Action::Save, false, true, &to) {
            self.ui_quick_save(ctx);
        }
        if action_button(ui, Action::SaveAs, false, true, t!("Сохранить как… — Ctrl+Shift+S", "Save as… — Ctrl+Shift+S")) {
            self.ui_save_as(ctx);
        }
        if action_button(ui, Action::Open, false, true, t!("Открыть картинку — Ctrl+O; Ctrl+V — вставить из буфера", "Open an image — Ctrl+O; Ctrl+V — paste from clipboard")) {
            self.open_dialog();
        }
        if self.overlay.is_none() && action_button(ui, Action::Settings, false, true, t!("Настройки: папка, имя файла, горячие клавиши", "Settings: folder, file name, hotkeys")) {
            if let Err(e) = settings::open_window() {
                self.toast(tf!("Не открываются настройки: {e}", "Cannot open settings: {e}"));
            }
        }
    }

    /// Панели рядом с выделением, в пределах его монитора (как во Flameshot).
    fn overlay_toolbar(&mut self, ctx: &egui::Context) {
        let Some(ov) = &self.overlay else { return };
        let ppp = ctx.pixels_per_point();
        let (origin, scale) = self.view;
        let to_screen = |p: Pos2| origin + p.to_vec2() * scale;
        let Some(c) = self.crop_draft.is_none().then_some(self.st.crop).flatten() else { return };
        let sc = Rect::from_min_max(to_screen(c.min), to_screen(c.max));
        let mon = ov
            .monitor_at(c.center())
            .or_else(|| ov.monitors.iter().copied().max_by_key(|m| (m.intersect(c).area().max(0.0)) as i64))
            .unwrap_or(Rect::from_min_size(Pos2::ZERO, self.image_size()));
        let sm = Rect::from_min_max(to_screen(mon.min), to_screen(mon.max)).shrink(6.0);
        let _ = ppp;
        let gap = 8.0;
        let size_of = |id: &str, def: Vec2| ctx.memory(|m| m.area_rect(egui::Id::new(id))).map_or(def, |r| r.size());

        // Строка стиля и действий: под выделением, иначе над ним, иначе внутри снизу.
        let max_w = sm.width();
        let ssz = size_of("ov_style", vec2(max_w.min(920.0), 40.0));
        let mut sp = pos2(sc.center().x - ssz.x / 2.0, sc.max.y + gap);
        if sp.y + ssz.y > sm.max.y {
            sp.y = if sc.min.y - gap - ssz.y >= sm.min.y { sc.min.y - gap - ssz.y } else { sc.max.y - gap - ssz.y };
        }
        sp.x = sp.x.clamp(sm.min.x, (sm.max.x - ssz.x).max(sm.min.x));
        sp.y = sp.y.clamp(sm.min.y, (sm.max.y - ssz.y).max(sm.min.y));
        let style_r = Rect::from_min_size(sp, ssz);

        // Колонка инструментов: справа от выделения, иначе слева, иначе внутри.
        // Не заходит на строку стиля: если по высоте места мало, кнопки
        // раскладываются в несколько столбцов.
        let n = Tool::ALL.len();
        let (cell, spacing) = (32.0, 2.0);
        let pad = ctx.style().spacing.menu_margin.sum() + vec2(2.0, 2.0);
        let col_w = |cols: usize| cols as f32 * (cell + spacing) - spacing + pad.x;
        let col_h = |rows: usize| rows as f32 * (cell + spacing) - spacing + pad.y;
        let place_x = |w: f32| {
            let mut x = sc.max.x + gap;
            if x + w > sm.max.x {
                x = if sc.min.x - gap - w >= sm.min.x { sc.min.x - gap - w } else { sc.max.x - gap - w };
            }
            x.clamp(sm.min.x, (sm.max.x - w).max(sm.min.x))
        };
        let x1 = place_x(col_w(1));
        let (lo, hi) = if x1 < style_r.max.x && x1 + col_w(1) > style_r.min.x {
            if style_r.center().y > sc.center().y { (sm.min.y, style_r.min.y - gap) } else { (style_r.max.y + gap, sm.max.y) }
        } else {
            (sm.min.y, sm.max.y)
        };
        let fit_rows = (((hi - lo - pad.y + spacing) / (cell + spacing)).floor() as usize).clamp(1, n);
        let cols = n.div_ceil(fit_rows);
        let rows = n.div_ceil(cols);
        let (tw, th) = (col_w(cols), col_h(rows));
        let tp = pos2(place_x(tw), sc.min.y.clamp(lo, (hi - th).max(lo)));
        egui::Area::new(egui::Id::new("ov_tools")).fixed_pos(tp).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(spacing, spacing);
                ui.horizontal_top(|ui| {
                    for chunk in Tool::ALL.chunks(rows) {
                        ui.vertical(|ui| {
                            for &t in chunk {
                                self.tool_button(ui, t);
                            }
                        });
                    }
                });
            });
        });

        egui::Area::new(egui::Id::new("ov_style")).fixed_pos(sp).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(max_w - 20.0);
                ui.horizontal_wrapped(|ui| self.style_row(ui, ctx));
            });
        });
    }

    fn toolbar(&mut self, ctx: &egui::Context) {
        if self.overlay.is_some() {
            if self.opts.goal == Goal::Shot {
                self.overlay_toolbar(ctx);
            }
            self.toast_area(ctx);
            return;
        }
        egui::Area::new("tools".into()).anchor(Align2::CENTER_TOP, vec2(0.0, 10.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                ui.horizontal(|ui| {
                    for t in Tool::ALL {
                        self.tool_button(ui, t);
                    }
                });
            });
        });
        egui::Area::new("style".into()).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -10.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    self.style_row(ui, ctx);
                });
            });
        });
        self.toast_area(ctx);
    }

    fn toast_area(&mut self, ctx: &egui::Context) {
        if let Some((msg, t)) = &self.toast {
            // Длинные сообщения висят дольше, чтобы их успели прочитать.
            if t.elapsed() < Duration::from_millis((msg.chars().count() as u64 * 70).max(2500)) {
                let area = egui::Area::new("toast".into()).interactable(false).order(egui::Order::Tooltip);
                let area = match self.overlay.as_ref().and_then(|o| o.monitor_at(o.cursor)) {
                    Some(m) => {
                        let (origin, scale) = self.view;
                        area.pivot(Align2::CENTER_BOTTOM).fixed_pos(origin + vec2(m.center().x, m.max.y) * scale - vec2(0.0, 60.0))
                    }
                    None => area.anchor(Align2::CENTER_BOTTOM, vec2(0.0, -64.0)),
                };
                area.show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        // Короткое — одной строкой, длинное — шириной в абзац.
                        if msg.chars().count() > 90 {
                            ui.set_width(560.0);
                            ui.label(msg.as_str());
                        } else {
                            ui.add(egui::Label::new(msg.as_str()).extend());
                        }
                    });
                });
                ctx.request_repaint_after(Duration::from_millis(200));
            } else {
                self.toast = None;
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.hwnd.is_none() {
            self.hwnd = window_handle(frame);
        }
        if let Some(ov) = self.overlay.as_mut() {
            // Окно без рамки точно на весь рабочий стол в физических пикселях. Повторяем
            // несколько кадров: при переходе на монитор с другим DPI winit сам меняет размер.
            if ov.frames < 90 && !ov.keep_window {
                ov.frames += 1;
                if let Some(hwnd) = window_handle(frame) {
                    let placed = crate::capture::place_window(hwnd, ov.origin.0, ov.origin.1, ov.size.0 as i32, ov.size.1 as i32);
                    if placed && !ov.focused && ov.frames > 3 {
                        crate::capture::focus_window(hwnd);
                        ctx.send_viewport_cmd(ViewportCommand::Focus);
                        ov.focused = true;
                    }
                }
                ctx.request_repaint();
            }
        }
        #[cfg(target_os = "linux")]
        self.poll_save(ctx);
        self.poll_found(ctx);
        crate::script::tick(self, ctx);
        self.handle_keys(ctx);
        self.update_texture(ctx);
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| self.canvas(ui));
        if self.dirty || self.partial.is_some() {
            self.update_texture(ctx);
            ctx.request_repaint();
        }
        self.toolbar(ctx);
        if !ctx.input(|i| i.pointer.any_down()) {
            self.remember();
        }
    }
}

fn window_handle(frame: &eframe::Frame) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        RawWindowHandle::AppKit(h) => Some(h.ns_view.as_ptr() as isize),
        _ => None,
    }
}

pub fn copy_text(s: &str) -> Result<(), String> {
    // Проверка без замены того, что лежит в буфере обмена.
    if let Some(p) = std::env::var_os("POMETKA_CLIP_FILE") {
        return std::fs::write(p, s).map_err(|e| e.to_string());
    }
    #[cfg(target_os = "linux")]
    return crate::linux::spawn_text_holder(s);
    #[cfg(not(target_os = "linux"))]
    arboard::Clipboard::new().and_then(|mut b| b.set_text(s)).map_err(|e| e.to_string())
}

/// Начало текста для сообщения.
fn brief(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= 60 { one } else { one.chars().take(60).collect::<String>() + "…" }
}

fn hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

fn snap_angle(a: Pos2, p: Pos2) -> Pos2 {
    let d = p - a;
    let step = std::f32::consts::PI / 12.0; // 15°
    let ang = (d.y.atan2(d.x) / step).round() * step;
    a + vec2(ang.cos(), ang.sin()) * d.length()
}

fn square(a: Pos2, p: Pos2) -> Pos2 {
    let d = p - a;
    let m = d.x.abs().max(d.y.abs());
    a + vec2(m * d.x.signum(), m * d.y.signum())
}

/// Превью незавершённой/перемещаемой фигуры средствами egui (быстро, без перерисовки 4K-текстуры).
fn preview(painter: &egui::Painter, a: &Annotation, to: impl Fn(Pos2) -> Pos2, s: f32) {
    let st = Stroke::new((a.width * s).max(1.0), a.color);
    match &a.shape {
        Shape::Line { a: p, b } => {
            painter.line_segment([to(*p), to(*b)], st);
        }
        Shape::Arrow { a: p, b } => {
            if let Some(o) = model::arrow_outline(*p, *b, a.width) {
                // Контур невыпуклый (выемка у наконечника): древко и наконечник по отдельности.
                let o: Vec<Pos2> = o.into_iter().map(&to).collect();
                painter.add(EShape::convex_polygon(vec![o[0], o[1], o[5], o[6]], a.color, Stroke::NONE));
                painter.add(EShape::convex_polygon(vec![o[1], o[2], o[3]], a.color, Stroke::NONE));
                painter.add(EShape::convex_polygon(vec![o[3], o[4], o[5]], a.color, Stroke::NONE));
                painter.add(EShape::convex_polygon(vec![o[1], o[3], o[5]], a.color, Stroke::NONE));
                painter.circle_filled(to(*p), model::arrow_tail_radius(a.width) * s, a.color);
            }
        }
        Shape::Rect { a: p, b, fill } => {
            let r = Rect::from_two_pos(to(*p), to(*b));
            if *fill {
                painter.rect_filled(r, 0.0f32, a.color);
            } else {
                painter.rect_stroke(r, 0.0f32, st);
            }
        }
        Shape::Ellipse { a: p, b, fill } => {
            let r = Rect::from_two_pos(to(*p), to(*b));
            if *fill {
                painter.add(EShape::ellipse_filled(r.center(), r.size() / 2.0, a.color));
            } else {
                painter.add(EShape::ellipse_stroke(r.center(), r.size() / 2.0, st));
            }
        }
        Shape::Brush { pts } => {
            let v: Vec<Pos2> = pts.iter().map(|p| to(*p)).collect();
            if v.len() == 1 {
                painter.circle_filled(v[0], st.width / 2.0, a.color);
            } else {
                painter.add(EShape::line(v, st));
            }
        }
        Shape::Highlight { pts } => {
            let v: Vec<Pos2> = pts.iter().map(|p| to(*p)).collect();
            let c = model::highlight_color(a.color);
            if v.len() == 1 {
                painter.circle_filled(v[0], a.width * s / 2.0, c);
            } else {
                painter.add(EShape::line(v, Stroke::new(a.width * s, c)));
            }
        }
        Shape::Blur { a: p, b } | Shape::Pixelate { a: p, b } => {
            let r = Rect::from_two_pos(to(*p), to(*b));
            painter.rect_filled(r, 0.0f32, Color32::from_gray(128).gamma_multiply(0.5));
            painter.rect_stroke(r, 0.0f32, Stroke::new(1.0f32, Color32::WHITE));
        }
        Shape::Marker { c, n } => {
            let rad = model::marker_radius(a.font_px) * s;
            painter.circle_filled(to(*c), rad, a.color);
            let font = FontId::new(a.font_px * 0.9 * s, FontFamily::Name(FONT_FAMILY.into()));
            let bold = a.font_px * 0.9 * s * model::MARKER_BOLD;
            for k in 0..9 {
                let off = if k == 0 { Vec2::ZERO } else { Vec2::angled(k as f32 * std::f32::consts::TAU / 8.0) * bold };
                painter.text(to(*c) + off, Align2::CENTER_CENTER, n.to_string(), font.clone(), model::contrast(a.color));
            }
        }
        Shape::Text { pos, text } => {
            painter.text(to(*pos), Align2::LEFT_TOP, text, FontId::new(a.font_px * s, FontFamily::Name(FONT_FAMILY.into())), a.color);
        }
    }
}
