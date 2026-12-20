// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Аннотации и их отрисовка в полном разрешении картинки (tiny-skia + ab_glyph).
//! Все координаты — в пикселях исходного изображения.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use eframe::egui::{pos2, Color32, Pos2, Rect, Vec2};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Crop,
    Brush,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Text,
    Marker,
    Highlight,
    Blur,
    Pixelate,
}

impl Tool {
    pub const ALL: [Tool; 12] = [
        Tool::Select,
        Tool::Crop,
        Tool::Brush,
        Tool::Line,
        Tool::Arrow,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Text,
        Tool::Marker,
        Tool::Highlight,
        Tool::Blur,
        Tool::Pixelate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Выбор",
            Tool::Crop => "Обрезка",
            Tool::Brush => "Кисть",
            Tool::Line => "Линия",
            Tool::Arrow => "Стрелка",
            Tool::Rect => "Рамка",
            Tool::Ellipse => "Эллипс",
            Tool::Text => "Текст",
            Tool::Marker => "Номер",
            Tool::Highlight => "Маркер",
            Tool::Blur => "Размытие",
            Tool::Pixelate => "Пиксели",
        }
    }

    /// Горячие клавиши инструментов.
    pub fn key(self) -> &'static str {
        match self {
            Tool::Select => "P",
            Tool::Crop => "C",
            Tool::Brush => "B",
            Tool::Line => "I",
            Tool::Arrow => "Z",
            Tool::Rect => "R",
            Tool::Ellipse => "E",
            Tool::Text => "T",
            Tool::Marker => "M",
            Tool::Highlight => "G",
            Tool::Blur => "U",
            Tool::Pixelate => "X",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub fn mul(self) -> f32 {
        match self {
            Size::Small => 1.0,
            Size::Medium => 2.0,
            Size::Large => 4.0,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Shape {
    Line { a: Pos2, b: Pos2 },
    Arrow { a: Pos2, b: Pos2 },
    Rect { a: Pos2, b: Pos2, fill: bool },
    Ellipse { a: Pos2, b: Pos2, fill: bool },
    Brush { pts: Vec<Pos2> },
    Highlight { a: Pos2, b: Pos2 },
    Marker { c: Pos2, n: u32 },
    Text { pos: Pos2, text: String },
    Blur { a: Pos2, b: Pos2 },
    Pixelate { a: Pos2, b: Pos2 },
}

#[derive(Clone, Debug)]
pub struct Annotation {
    pub shape: Shape,
    pub color: Color32,
    /// Толщина линии в пикселях картинки.
    pub width: f32,
    /// Кегль текста/номера в пикселях картинки.
    pub font_px: f32,
}

pub fn norm(a: Pos2, b: Pos2) -> Rect {
    Rect::from_two_pos(a, b)
}

impl Annotation {
    /// Примерные границы — для выбора и перемещения.
    pub fn bounds(&self, font: Option<&FontArc>) -> Rect {
        let pad = self.width / 2.0 + 2.0;
        match &self.shape {
            Shape::Line { a, b }
            | Shape::Arrow { a, b }
            | Shape::Rect { a, b, .. }
            | Shape::Ellipse { a, b, .. }
            | Shape::Highlight { a, b }
            | Shape::Blur { a, b }
            | Shape::Pixelate { a, b } => norm(*a, *b).expand(pad + if matches!(self.shape, Shape::Arrow { .. }) { self.width * 3.0 } else { 0.0 }),
            Shape::Brush { pts } => {
                let mut r = Rect::NOTHING;
                for p in pts {
                    r.extend_with(*p);
                }
                r.expand(pad)
            }
            Shape::Marker { c, .. } => Rect::from_center_size(*c, Vec2::splat(marker_radius(self.font_px) * 2.0)),
            Shape::Text { pos, text } => {
                let size = font.map(|f| measure_text(f, text, self.font_px)).unwrap_or(Vec2::new(self.font_px, self.font_px));
                Rect::from_min_size(*pos, size)
            }
        }
    }

    pub fn translate(&mut self, d: Vec2) {
        match &mut self.shape {
            Shape::Line { a, b }
            | Shape::Arrow { a, b }
            | Shape::Rect { a, b, .. }
            | Shape::Ellipse { a, b, .. }
            | Shape::Highlight { a, b }
            | Shape::Blur { a, b }
            | Shape::Pixelate { a, b } => {
                *a += d;
                *b += d;
            }
            Shape::Brush { pts } => pts.iter_mut().for_each(|p| *p += d),
            Shape::Marker { c, .. } => *c += d,
            Shape::Text { pos, .. } => *pos += d,
        }
    }
}

pub fn marker_radius(font_px: f32) -> f32 {
    font_px * 0.75
}

/// Наконечник стрелки: (острие, левое крыло, правое крыло, точка у основания).
pub fn arrow_head(a: Pos2, b: Pos2, width: f32) -> Option<[Pos2; 4]> {
    let d = b - a;
    let len = d.length();
    if len < 1.0 {
        return None;
    }
    let dir = d / len;
    let head = (width * 4.0 + 8.0).min(len * 0.6);
    let n = Vec2::new(-dir.y, dir.x) * head * 0.5;
    let base = b - dir * head;
    Some([b, base + n, base - n, b - dir * head * 0.8])
}

fn paint(c: Color32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.r(), c.g(), c.b(), c.a());
    p.anti_alias = true;
    p
}

fn stroke(w: f32) -> Stroke {
    Stroke { width: w.max(0.5), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }
}

fn sk_rect(r: Rect) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_ltrb(r.min.x, r.min.y, r.max.x, r.max.y)
}

/// Возвращает оригинал с наложенными аннотациями (порядок важен: размытие
/// размывает то, что нарисовано под ним).
pub fn compose(base: &Pixmap, anns: &[Annotation], font: Option<&FontArc>) -> Pixmap {
    let mut pm = base.clone();
    for a in anns {
        draw(&mut pm, a, font);
    }
    pm
}

pub fn draw(pm: &mut Pixmap, a: &Annotation, font: Option<&FontArc>) {
    let id = Transform::identity();
    let p = paint(a.color);
    match &a.shape {
        Shape::Line { a: s, b: e } => {
            let mut pb = PathBuilder::new();
            pb.move_to(s.x, s.y);
            pb.line_to(e.x, e.y);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &p, &stroke(a.width), id, None);
            }
        }
        Shape::Arrow { a: s, b: e } => {
            let Some([tip, l, r, back]) = arrow_head(*s, *e, a.width) else { return };
            let mut pb = PathBuilder::new();
            pb.move_to(s.x, s.y);
            pb.line_to(back.x, back.y);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &p, &stroke(a.width), id, None);
            }
            let mut pb = PathBuilder::new();
            pb.move_to(tip.x, tip.y);
            pb.line_to(l.x, l.y);
            pb.line_to(r.x, r.y);
            pb.close();
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &p, FillRule::Winding, id, None);
                let mut st = stroke(a.width * 0.5);
                st.line_join = LineJoin::Round;
                pm.stroke_path(&path, &p, &st, id, None);
            }
        }
        Shape::Rect { a: s, b: e, fill } | Shape::Ellipse { a: s, b: e, fill } => {
            let Some(r) = sk_rect(norm(*s, *e)) else { return };
            let path = if matches!(a.shape, Shape::Rect { .. }) { Some(PathBuilder::from_rect(r)) } else { PathBuilder::from_oval(r) };
            if let Some(path) = path {
                if *fill {
                    pm.fill_path(&path, &p, FillRule::Winding, id, None);
                } else {
                    let mut st = stroke(a.width);
                    if matches!(a.shape, Shape::Rect { .. }) {
                        st.line_join = LineJoin::Miter;
                        st.line_cap = LineCap::Square;
                    }
                    pm.stroke_path(&path, &p, &st, id, None);
                }
            }
        }
        Shape::Brush { pts } => {
            if pts.len() == 1 {
                if let Some(path) = PathBuilder::from_circle(pts[0].x, pts[0].y, a.width / 2.0) {
                    pm.fill_path(&path, &p, FillRule::Winding, id, None);
                }
                return;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(pts[0].x, pts[0].y);
            // Сглаживание: квадратичные кривые через середины отрезков.
            for w in pts.windows(2).skip(1) {
                let mid = pos2((w[0].x + w[1].x) / 2.0, (w[0].y + w[1].y) / 2.0);
                pb.quad_to(w[0].x, w[0].y, mid.x, mid.y);
            }
            let last = pts[pts.len() - 1];
            pb.line_to(last.x, last.y);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &p, &stroke(a.width), id, None);
            }
        }
        Shape::Highlight { a: s, b: e } => {
            if let Some(r) = sk_rect(norm(*s, *e)) {
                pm.fill_rect(r, &paint(highlight_color(a.color)), id, None);
            }
        }
        Shape::Marker { c, n } => {
            let rad = marker_radius(a.font_px);
            if let Some(path) = PathBuilder::from_circle(c.x, c.y, rad) {
                pm.fill_path(&path, &p, FillRule::Winding, id, None);
            }
            if let Some(f) = font {
                let t = n.to_string();
                let px = a.font_px * 0.9;
                let sz = measure_text(f, &t, px);
                let fg = contrast(a.color);
                draw_text(pm, f, pos2(c.x - sz.x / 2.0, c.y - sz.y / 2.0), &t, px, fg);
            }
        }
        Shape::Text { pos, text } => {
            if let Some(f) = font {
                draw_text(pm, f, *pos, text, a.font_px, a.color);
            }
        }
        Shape::Blur { a: s, b: e } => {
            let r = a.font_px.max(4.0);
            filter_region(pm, norm(*s, *e), |buf, w, h| {
                for _ in 0..3 {
                    box_blur(buf, w, h, r as usize / 2);
                }
            });
        }
        Shape::Pixelate { a: s, b: e } => {
            let block = (a.font_px * 0.6).max(4.0) as usize;
            filter_region(pm, norm(*s, *e), |buf, w, h| pixelate(buf, w, h, block));
        }
    }
}

pub fn highlight_color(c: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 110)
}

pub fn contrast(c: Color32) -> Color32 {
    let l = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
    if l > 150.0 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

pub fn line_height(font: &FontArc, px: f32) -> f32 {
    let s = font.as_scaled(PxScale::from(px));
    s.height() + s.line_gap()
}

pub fn measure_text(font: &FontArc, text: &str, px: f32) -> Vec2 {
    let s = font.as_scaled(PxScale::from(px));
    let mut w = 0.0f32;
    let mut lines = 0;
    for line in text.split('\n') {
        lines += 1;
        let mut x = 0.0;
        let mut prev = None;
        for ch in line.chars() {
            let id = s.glyph_id(ch);
            if let Some(p) = prev {
                x += s.kern(p, id);
            }
            x += s.h_advance(id);
            prev = Some(id);
        }
        w = w.max(x);
    }
    Vec2::new(w, s.height() + (lines - 1) as f32 * line_height(font, px))
}

/// Текст, левый верхний угол в `pos`.
pub fn draw_text(pm: &mut Pixmap, font: &FontArc, pos: Pos2, text: &str, px: f32, color: Color32) {
    let scale = PxScale::from(px);
    let s = font.as_scaled(scale);
    let lh = line_height(font, px);
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let data = pm.data_mut();
    for (i, line) in text.split('\n').enumerate() {
        let baseline = pos.y + s.ascent() + i as f32 * lh;
        let mut x = pos.x;
        let mut prev = None;
        for ch in line.chars() {
            let id = s.glyph_id(ch);
            if let Some(p) = prev {
                x += s.kern(p, id);
            }
            let g = id.with_scale_and_position(scale, ab_glyph::point(x, baseline));
            x += s.h_advance(id);
            prev = Some(id);
            let Some(og) = font.outline_glyph(g) else { continue };
            let bb = og.px_bounds();
            og.draw(|gx, gy, cov| {
                let (px_, py_) = (bb.min.x as i32 + gx as i32, bb.min.y as i32 + gy as i32);
                if px_ < 0 || py_ < 0 || px_ >= pw || py_ >= ph {
                    return;
                }
                let i = ((py_ * pw + px_) * 4) as usize;
                let sa = cov.clamp(0.0, 1.0) * color.a() as f32 / 255.0;
                let src = [color.r() as f32 * sa, color.g() as f32 * sa, color.b() as f32 * sa, 255.0 * sa];
                for k in 0..4 {
                    let d = data[i + k] as f32;
                    data[i + k] = (src[k] + d * (1.0 - sa)).round().clamp(0.0, 255.0) as u8;
                }
            });
        }
    }
}

/// Вырезает область (премультиплицированный RGBA), применяет фильтр, возвращает назад.
fn filter_region(pm: &mut Pixmap, r: Rect, f: impl FnOnce(&mut [u8], usize, usize)) {
    let x0 = r.min.x.round().max(0.0) as usize;
    let y0 = r.min.y.round().max(0.0) as usize;
    let x1 = (r.max.x.round() as i64).clamp(0, pm.width() as i64) as usize;
    let y1 = (r.max.y.round() as i64).clamp(0, pm.height() as i64) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (w, h, pw) = (x1 - x0, y1 - y0, pm.width() as usize);
    let data = pm.data_mut();
    let mut buf = vec![0u8; w * h * 4];
    for y in 0..h {
        let s = ((y0 + y) * pw + x0) * 4;
        buf[y * w * 4..(y + 1) * w * 4].copy_from_slice(&data[s..s + w * 4]);
    }
    f(&mut buf, w, h);
    for y in 0..h {
        let s = ((y0 + y) * pw + x0) * 4;
        data[s..s + w * 4].copy_from_slice(&buf[y * w * 4..(y + 1) * w * 4]);
    }
}

fn box_blur(buf: &mut [u8], w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    let mut tmp = vec![0u8; buf.len()];
    // по строкам
    for y in 0..h {
        for c in 0..4 {
            let mut acc = 0u32;
            let px = |x: isize| buf[(y * w + x.clamp(0, w as isize - 1) as usize) * 4 + c] as u32;
            for x in -(r as isize)..=(r as isize) {
                acc += px(x);
            }
            for x in 0..w {
                tmp[(y * w + x) * 4 + c] = (acc / (2 * r as u32 + 1)) as u8;
                acc += px(x as isize + r as isize + 1);
                acc -= px(x as isize - r as isize);
            }
        }
    }
    // по столбцам
    for x in 0..w {
        for c in 0..4 {
            let mut acc = 0u32;
            let px = |y: isize| tmp[(y.clamp(0, h as isize - 1) as usize * w + x) * 4 + c] as u32;
            for y in -(r as isize)..=(r as isize) {
                acc += px(y);
            }
            for y in 0..h {
                buf[(y * w + x) * 4 + c] = (acc / (2 * r as u32 + 1)) as u8;
                acc += px(y as isize + r as isize + 1);
                acc -= px(y as isize - r as isize);
            }
        }
    }
}

fn pixelate(buf: &mut [u8], w: usize, h: usize, block: usize) {
    for by in (0..h).step_by(block) {
        for bx in (0..w).step_by(block) {
            let (ex, ey) = ((bx + block).min(w), (by + block).min(h));
            let mut sum = [0u32; 4];
            let n = ((ex - bx) * (ey - by)) as u32;
            for y in by..ey {
                for x in bx..ex {
                    for c in 0..4 {
                        sum[c] += buf[(y * w + x) * 4 + c] as u32;
                    }
                }
            }
            for y in by..ey {
                for x in bx..ex {
                    for c in 0..4 {
                        buf[(y * w + x) * 4 + c] = (sum[c] / n) as u8;
                    }
                }
            }
        }
    }
}

/// Загрузка системного шрифта для текста (кириллица есть во всех вариантах).
pub fn load_font_bytes() -> Option<Vec<u8>> {
    let candidates = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    ];
    candidates.iter().find_map(|p| std::fs::read(p).ok())
}

pub fn pixmap_from_rgba(img: &image::RgbaImage) -> Pixmap {
    let mut pm = Pixmap::new(img.width(), img.height()).expect("размер картинки");
    for (d, s) in pm.pixels_mut().iter_mut().zip(img.pixels()) {
        *d = tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
    }
    pm
}

/// Обрезка и перевод в обычный (не премультиплицированный) RGBA.
pub fn pixmap_to_rgba(pm: &Pixmap, crop: Option<Rect>) -> image::RgbaImage {
    let full = Rect::from_min_size(Pos2::ZERO, Vec2::new(pm.width() as f32, pm.height() as f32));
    let r = crop.map(|c| c.intersect(full)).filter(|c| c.width() >= 1.0 && c.height() >= 1.0).unwrap_or(full);
    let (x0, y0) = (r.min.x.round() as u32, r.min.y.round() as u32);
    let (x1, y1) = ((r.max.x.round() as u32).min(pm.width()), (r.max.y.round() as u32).min(pm.height()));
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = image::RgbaImage::new(w, h);
    let pw = pm.width();
    let px = pm.pixels();
    for y in 0..h {
        for x in 0..w {
            let c = px[((y0 + y) * pw + x0 + x) as usize].demultiply();
            out.put_pixel(x, y, image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]));
        }
    }
    out
}
