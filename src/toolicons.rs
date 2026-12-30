// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Векторные иконки инструментов (рисуются средствами egui, без шрифтов и картинок).

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};

use crate::model::Tool;

/// Кнопка-иконка 32×32. Возвращает true при клике.
pub fn tool_button(ui: &mut egui::Ui, tool: Tool, selected: bool, tip: &str) -> bool {
    let size = Vec2::splat(32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let vis = ui.style().interact_selectable(&resp, selected);
    if selected || resp.hovered() {
        ui.painter().rect_filled(rect, 6.0f32, vis.weak_bg_fill);
    }
    let fg = if selected { ui.visuals().selection.stroke.color } else { vis.fg_stroke.color };
    paint(ui.painter(), rect.shrink(7.0), tool, fg);
    resp.on_hover_text(tip).clicked()
}

fn at(r: Rect, x: f32, y: f32) -> Pos2 {
    pos2(r.min.x + r.width() * x, r.min.y + r.height() * y)
}

pub fn paint(p: &egui::Painter, r: Rect, tool: Tool, c: Color32) {
    let st = Stroke::new(1.8f32, c);
    match tool {
        Tool::Select => {
            // крестовина со стрелками — «двигать»
            let m = r.center();
            p.line_segment([at(r, 0.5, 0.0), at(r, 0.5, 1.0)], st);
            p.line_segment([at(r, 0.0, 0.5), at(r, 1.0, 0.5)], st);
            let h = r.width() * 0.2;
            for (tip, d) in [
                (at(r, 0.5, 0.0), vec2(0.0, 1.0)),
                (at(r, 0.5, 1.0), vec2(0.0, -1.0)),
                (at(r, 0.0, 0.5), vec2(1.0, 0.0)),
                (at(r, 1.0, 0.5), vec2(-1.0, 0.0)),
            ] {
                let n = vec2(-d.y, d.x);
                p.add(Shape::convex_polygon(vec![tip, tip + d * h + n * h * 0.7, tip + d * h - n * h * 0.7], c, Stroke::NONE));
            }
            let _ = m;
        }
        Tool::Crop => {
            p.add(Shape::line(vec![at(r, 0.25, 0.0), at(r, 0.25, 0.75), at(r, 1.0, 0.75)], st));
            p.add(Shape::line(vec![at(r, 0.0, 0.25), at(r, 0.75, 0.25), at(r, 0.75, 1.0)], st));
        }
        Tool::Brush => {
            let pts: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0;
                    at(r, t, 0.55 + 0.3 * (t * std::f32::consts::TAU * 1.2).sin() * (1.0 - t * 0.4))
                })
                .collect();
            p.add(Shape::line(pts, Stroke::new(2.4f32, c)));
        }
        Tool::Line => {
            p.line_segment([at(r, 0.05, 0.95), at(r, 0.95, 0.05)], Stroke::new(2.2f32, c));
        }
        Tool::Arrow => {
            p.line_segment([at(r, 0.05, 0.95), at(r, 0.75, 0.25)], Stroke::new(2.2f32, c));
            p.add(Shape::convex_polygon(vec![at(r, 1.0, 0.0), at(r, 0.45, 0.12), at(r, 0.88, 0.55)], c, Stroke::NONE));
        }
        Tool::Rect => {
            p.rect_stroke(Rect::from_min_max(at(r, 0.0, 0.15), at(r, 1.0, 0.85)), 1.0f32, st);
        }
        Tool::Ellipse => {
            p.add(Shape::ellipse_stroke(r.center(), vec2(r.width() * 0.5, r.height() * 0.38), st));
        }
        Tool::Text => {
            p.text(r.center(), Align2::CENTER_CENTER, "T", FontId::proportional(r.height() * 1.25), c);
        }
        Tool::Marker => {
            p.circle_filled(r.center(), r.width() * 0.5, c);
            let fg = if c.r() as u32 + c.g() as u32 + c.b() as u32 > 380 { Color32::BLACK } else { Color32::WHITE };
            p.text(r.center(), Align2::CENTER_CENTER, "1", FontId::proportional(r.height() * 0.75), fg);
        }
        Tool::Highlight => {
            // жёлтая полоса маркера поверх «строки текста»
            p.rect_filled(Rect::from_min_max(at(r, 0.0, 0.3), at(r, 1.0, 0.7)), 2.0f32, Color32::from_rgba_unmultiplied(255, 215, 0, 140));
            p.line_segment([at(r, 0.1, 0.5), at(r, 0.9, 0.5)], Stroke::new(1.5f32, c));
            p.line_segment([at(r, 0.1, 0.9), at(r, 0.6, 0.9)], Stroke::new(1.5f32, c.gamma_multiply(0.6)));
        }
        Tool::Blur => {
            // мягкая капля: концентрические круги с затуханием
            for i in 0..6 {
                let k = 1.0 - i as f32 / 6.0;
                p.circle_filled(r.center(), r.width() * 0.5 * k, c.gamma_multiply(0.12 + 0.1 * i as f32));
            }
        }
        Tool::Pixelate => {
            let n = 3;
            let s = r.width() / n as f32;
            for y in 0..n {
                for x in 0..n {
                    let a = if (x + y) % 2 == 0 { 1.0 } else { 0.35 };
                    let cell = Rect::from_min_size(pos2(r.min.x + x as f32 * s, r.min.y + y as f32 * s), Vec2::splat(s - 1.0));
                    p.rect_filled(cell, 0.0f32, c.gamma_multiply(a));
                }
            }
        }
    }
}

/// Действия строки стиля: показываются иконками вместо подписей.
#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    /// Толщина: 0, 1, 2 — S, M, L.
    Size(u8),
    Fill,
    Undo,
    Redo,
    Copy,
    Save,
    SaveAs,
    Open,
    Settings,
    Apply,
    Cancel,
    Pipette,
    Text,
    Hide,
    Record,
    /// Весь экран вместо области.
    Screen,
    /// Выбрать другую область.
    Area,
    Stop,
    /// Звук компьютера: включён или нет.
    Sound(bool),
    Mic(bool),
}

/// Кнопка-иконка 28×28 для действия. Возвращает true при клике.
pub fn action_button(ui: &mut egui::Ui, action: Action, selected: bool, enabled: bool, tip: &str) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), sense);
    let vis = ui.style().interact_selectable(&resp, selected);
    if enabled && (selected || resp.hovered()) {
        ui.painter().rect_filled(rect, 6.0f32, vis.weak_bg_fill);
    }
    let fg = if !enabled {
        ui.visuals().weak_text_color().gamma_multiply(0.6)
    } else if selected {
        ui.visuals().selection.stroke.color
    } else {
        vis.fg_stroke.color
    };
    paint_action(ui.painter(), rect.shrink(6.0), action, fg);
    let resp = resp.on_hover_text(tip);
    enabled && resp.clicked()
}

/// Изогнутая стрелка «отменить»; `mirror` — зеркально, «повторить».
fn curved_arrow(p: &egui::Painter, r: Rect, c: Color32, mirror: bool) {
    let f = |x: f32, y: f32| if mirror { at(r, 1.0 - x, y) } else { at(r, x, y) };
    let mut pts = vec![f(0.3, 0.9)];
    // правая полудуга снизу вверх
    for i in 0..=12 {
        let a = std::f32::consts::FRAC_PI_2 - std::f32::consts::PI * i as f32 / 12.0;
        pts.push(f(0.55 + 0.35 * a.cos(), 0.575 + 0.325 * a.sin()));
    }
    pts.push(f(0.2, 0.25));
    p.add(Shape::line(pts, Stroke::new(1.8f32, c)));
    p.add(Shape::convex_polygon(vec![f(0.0, 0.25), f(0.28, 0.05), f(0.28, 0.45)], c, Stroke::NONE));
}

pub fn paint_action(p: &egui::Painter, r: Rect, action: Action, c: Color32) {
    let st = Stroke::new(1.6f32, c);
    match action {
        Action::Size(n) => {
            p.circle_filled(r.center(), [2.0, 3.5, 5.5][n.min(2) as usize], c);
        }
        Action::Fill => {
            let b = Rect::from_min_max(at(r, 0.05, 0.05), at(r, 0.95, 0.95));
            p.rect_filled(b, 2.0f32, c.gamma_multiply(0.45));
            p.rect_stroke(b, 2.0f32, st);
        }
        Action::Undo => curved_arrow(p, r, c, false),
        Action::Redo => curved_arrow(p, r, c, true),
        Action::Copy => {
            p.rect_stroke(Rect::from_min_max(at(r, 0.3, 0.0), at(r, 1.0, 0.7)), 2.0f32, st);
            p.add(Shape::line(vec![at(r, 0.15, 0.3), at(r, 0.0, 0.3), at(r, 0.0, 1.0), at(r, 0.7, 1.0), at(r, 0.7, 0.85)], st));
        }
        Action::Save => {
            // стрелка вниз в лоток — «сохранить сразу»
            p.line_segment([at(r, 0.5, 0.0), at(r, 0.5, 0.55)], Stroke::new(1.8f32, c));
            p.add(Shape::convex_polygon(vec![at(r, 0.5, 0.72), at(r, 0.22, 0.4), at(r, 0.78, 0.4)], c, Stroke::NONE));
            p.add(Shape::line(vec![at(r, 0.0, 0.6), at(r, 0.0, 1.0), at(r, 1.0, 1.0), at(r, 1.0, 0.6)], st));
        }
        Action::SaveAs => {
            // дискета
            p.add(Shape::closed_line(
                vec![at(r, 0.0, 0.0), at(r, 0.78, 0.0), at(r, 1.0, 0.22), at(r, 1.0, 1.0), at(r, 0.0, 1.0)],
                st,
            ));
            p.rect_stroke(Rect::from_min_max(at(r, 0.22, 0.0), at(r, 0.7, 0.3)), 0.0f32, st);
            p.rect_filled(Rect::from_min_max(at(r, 0.2, 0.55), at(r, 0.8, 1.0)), 1.0f32, c);
        }
        Action::Settings => {
            // три ползунка
            for (y, x) in [(0.12, 0.7), (0.5, 0.3), (0.88, 0.6)] {
                p.line_segment([at(r, 0.0, y), at(r, 1.0, y)], st);
                p.circle_filled(at(r, x, y), 2.8, c);
            }
        }
        Action::Apply => {
            p.add(Shape::line(vec![at(r, 0.05, 0.55), at(r, 0.38, 0.88), at(r, 0.97, 0.15)], Stroke::new(2.2f32, c)));
        }
        Action::Cancel => {
            p.line_segment([at(r, 0.12, 0.12), at(r, 0.88, 0.88)], Stroke::new(2.0f32, c));
            p.line_segment([at(r, 0.88, 0.12), at(r, 0.12, 0.88)], Stroke::new(2.0f32, c));
        }
        Action::Pipette => {
            // наискосок: груша сверху справа, воротник, трубка с кончиком
            p.line_segment([at(r, 0.7, 0.3), at(r, 0.86, 0.14)], Stroke::new(r.width() * 0.3, c));
            p.circle_filled(at(r, 0.86, 0.14), r.width() * 0.15, c);
            p.line_segment([at(r, 0.45, 0.25), at(r, 0.75, 0.55)], Stroke::new(1.8f32, c));
            p.add(Shape::closed_line(vec![at(r, 0.5, 0.36), at(r, 0.64, 0.5), at(r, 0.2, 0.94), at(r, 0.04, 0.96), at(r, 0.06, 0.8)], Stroke::new(1.2f32, c)));
        }
        Action::Text => {
            // уголки рамки вокруг буквы
            for (x, y, dx, dy) in [(0.0, 0.0, 0.25, 0.25), (1.0, 0.0, -0.25, 0.25), (0.0, 1.0, 0.25, -0.25), (1.0, 1.0, -0.25, -0.25)] {
                p.add(Shape::line(vec![at(r, x + dx, y), at(r, x, y), at(r, x, y + dy)], st));
            }
            p.line_segment([at(r, 0.27, 0.28), at(r, 0.73, 0.28)], Stroke::new(1.8f32, c));
            p.line_segment([at(r, 0.5, 0.28), at(r, 0.5, 0.78)], Stroke::new(1.8f32, c));
        }
        Action::Hide => {
            // перечёркнутый глаз
            let lid = |s: f32| (0..=10).map(|i| i as f32 / 10.0).map(|t| at(r, t, 0.5 + s * 0.34 * (t * std::f32::consts::PI).sin())).collect::<Vec<_>>();
            p.add(Shape::line(lid(-1.0), st));
            p.add(Shape::line(lid(1.0), st));
            p.circle_filled(r.center(), r.width() * 0.15, c);
            p.line_segment([at(r, 0.1, 0.95), at(r, 0.9, 0.05)], Stroke::new(1.8f32, c));
        }
        Action::Area => {
            // пунктирная рамка
            for (x, y) in [(0.0, 0.0), (0.4, 0.0), (0.8, 0.0), (0.0, 1.0), (0.4, 1.0), (0.8, 1.0)] {
                p.line_segment([at(r, x, y), at(r, x + 0.2, y)], st);
                p.line_segment([at(r, y, x), at(r, y, x + 0.2)], st);
            }
        }
        Action::Screen => {
            // монитор на подставке
            p.rect_stroke(Rect::from_min_max(at(r, 0.0, 0.06), at(r, 1.0, 0.74)), 2.0f32, st);
            p.line_segment([at(r, 0.5, 0.74), at(r, 0.5, 0.98)], st);
            p.line_segment([at(r, 0.25, 0.98), at(r, 0.75, 0.98)], st);
        }
        Action::Record => {
            p.circle_stroke(r.center(), r.width() * 0.5, st);
            p.circle_filled(r.center(), r.width() * 0.27, Color32::from_rgb(0xe5, 0x1c, 0x23));
        }
        Action::Sound(on) => {
            // динамик с волнами
            p.rect_filled(Rect::from_min_max(at(r, 0.0, 0.34), at(r, 0.2, 0.66)), 0.0f32, c);
            p.add(Shape::convex_polygon(vec![at(r, 0.15, 0.34), at(r, 0.45, 0.08), at(r, 0.45, 0.92), at(r, 0.15, 0.66)], c, Stroke::NONE));
            if on {
                for k in [0.2, 0.42] {
                    let arc = (0..=8).map(|i| (i as f32 / 8.0 - 0.5) * 1.7).map(|a| at(r, 0.5 + k * a.cos(), 0.5 + k * a.sin())).collect();
                    p.add(Shape::line(arc, st));
                }
            } else {
                p.line_segment([at(r, 0.62, 0.34), at(r, 0.94, 0.66)], st);
                p.line_segment([at(r, 0.94, 0.34), at(r, 0.62, 0.66)], st);
            }
        }
        Action::Mic(on) => {
            p.rect_filled(Rect::from_min_max(at(r, 0.35, 0.0), at(r, 0.65, 0.58)), r.width() * 0.15, c);
            let cup = (0..=10).map(|i| std::f32::consts::PI * i as f32 / 10.0).map(|a| at(r, 0.5 + 0.32 * a.cos(), 0.44 + 0.32 * a.sin())).collect();
            p.add(Shape::line(cup, st));
            p.line_segment([at(r, 0.5, 0.76), at(r, 0.5, 1.0)], st);
            p.line_segment([at(r, 0.3, 1.0), at(r, 0.7, 1.0)], st);
            if !on {
                p.line_segment([at(r, 0.08, 0.94), at(r, 0.92, 0.06)], Stroke::new(1.8f32, c));
            }
        }
        Action::Stop => {
            p.rect_filled(Rect::from_min_max(at(r, 0.1, 0.1), at(r, 0.9, 0.9)), 2.0f32, c);
        }
        Action::Open => {
            // папка
            p.add(Shape::closed_line(
                vec![
                    at(r, 0.0, 0.1),
                    at(r, 0.38, 0.1),
                    at(r, 0.5, 0.25),
                    at(r, 1.0, 0.25),
                    at(r, 1.0, 0.95),
                    at(r, 0.0, 0.95),
                ],
                st,
            ));
            p.line_segment([at(r, 0.0, 0.4), at(r, 1.0, 0.4)], st);
        }
    }
}
