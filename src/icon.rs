// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Иконка программы, рисуется кодом: и для exe (build.rs), и для окна.
//! Скруглённый квадрат с градиентом и белой стрелкой-пометкой.

use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder, Pixmap, Point, SpreadMode, Stroke,
    Transform,
};

/// RGBA без предумножения, n×n.
pub fn render(n: usize) -> Vec<u8> {
    let s = n as f32;
    let mut pm = Pixmap::new(n as u32, n as u32).unwrap();
    let id = Transform::identity();

    // фон
    let r = s * 0.22;
    let (x0, y0, x1, y1) = (s * 0.04, s * 0.04, s * 0.96, s * 0.96);
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + r, y0);
    pb.line_to(x1 - r, y0);
    pb.quad_to(x1, y0, x1, y0 + r);
    pb.line_to(x1, y1 - r);
    pb.quad_to(x1, y1, x1 - r, y1);
    pb.line_to(x0 + r, y1);
    pb.quad_to(x0, y1, x0, y1 - r);
    pb.line_to(x0, y0 + r);
    pb.quad_to(x0, y0, x0 + r, y0);
    pb.close();
    let bg = pb.finish().unwrap();
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(s, s),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(255, 94, 58, 255)),
            GradientStop::new(1.0, Color::from_rgba8(196, 24, 92, 255)),
        ],
        SpreadMode::Pad,
        id,
    )
    .unwrap();
    pm.fill_path(&bg, &paint, FillRule::Winding, id, None);

    // стрелка из левого нижнего угла в правый верхний
    let mut white = Paint::default();
    white.anti_alias = true;
    white.set_color_rgba8(255, 255, 255, 255);
    let w = (s * 0.11).max(1.5);
    let (ax, ay, bx, by) = (s * 0.26, s * 0.74, s * 0.66, s * 0.34);
    let mut pb = PathBuilder::new();
    pb.move_to(ax, ay);
    pb.line_to(bx, by);
    let shaft = pb.finish().unwrap();
    let st = Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    pm.stroke_path(&shaft, &white, &st, id, None);
    let mut pb = PathBuilder::new();
    pb.move_to(s * 0.76, s * 0.24);
    pb.line_to(s * 0.40, s * 0.30);
    pb.line_to(s * 0.70, s * 0.60);
    pb.close();
    let head = pb.finish().unwrap();
    pm.fill_path(&head, &white, FillRule::Winding, id, None);

    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}
