// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Сценарий для автоматической проверки без мыши и без захвата реального экрана.
//!
//! `POMETKA_SCRIPT="кадр.png|шаги"`; шаги через «;», координаты — в пикселях картинки:
//! `tool=Arrow`, `color=#ff0000`, `size=l`, `fill=1`, `drag=x,y,x,y[,x,y…]`, `click=x,y`,
//! `type=текст` (`\n` — перевод строки), `undo`, `redo`, `copy`, `checkclip`, `save=путь`,
//! `dblclick=x,y`, `press=…`/`release`, `hover=x,y` (лупа), `pick` (пипетка), `last` (прошлая область),
//! `text` (распознать), `hide` (скрыть личное), `record` (видео), `screen` (весь экран), `cliptext`, `togglefill`, `key=Home` (клавиша в наборе текста),
//! `zoom=1` (1:1 в физ. пикселях) / `zoom=fit`, `wait=сек`, `shot` (кадр своего окна).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, Color32, ViewportCommand};

use crate::app::App;
use crate::model::{Size, Tool};

pub struct Script {
    out: PathBuf,
    steps: VecDeque<String>,
    until: Option<Instant>,
    shooting: bool,
}

impl Script {
    pub fn from_env() -> Option<Self> {
        let spec = std::env::var("POMETKA_SCRIPT").ok().filter(|s| !s.is_empty())?;
        let (out, steps) = spec.split_once('|').unwrap_or((spec.as_str(), "wait=1;shot"));
        Some(Script {
            out: out.into(),
            steps: steps.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            until: None,
            shooting: false,
        })
    }
}

fn nums(v: &str) -> Vec<f32> {
    v.split(',').filter_map(|n| n.trim().parse().ok()).collect()
}

pub fn tick(app: &mut App, ctx: &egui::Context) {
    if app.script.is_none() {
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(16));
    let shot = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        })
    });
    let sc = app.script.as_mut().unwrap();
    if let Some(img) = shot {
        let [w, h] = img.size;
        let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
        if let Some(rgba) = image::RgbaImage::from_raw(w as u32, h as u32, raw) {
            let _ = rgba.save(&sc.out);
            eprintln!("script: кадр окна {w}×{h} → {}", sc.out.display());
        }
        sc.shooting = false;
        return;
    }
    if app.busy() {
        return;
    }
    let sc = app.script.as_mut().unwrap();
    if sc.shooting || sc.until.is_some_and(|t| Instant::now() < t) {
        return;
    }
    sc.until = None;
    let Some(step) = sc.steps.pop_front() else {
        ctx.send_viewport_cmd(ViewportCommand::Close);
        return;
    };
    let (k, v) = step.split_once('=').map(|(a, b)| (a, b.to_string())).unwrap_or((step.as_str(), String::new()));
    let k = k.to_string();
    eprintln!("script: {step}");
    match k.as_str() {
        "wait" => app.script.as_mut().unwrap().until = Some(Instant::now() + Duration::from_secs_f32(v.parse().unwrap_or(1.0))),
        "shot" => {
            let sc = app.script.as_mut().unwrap();
            if !v.is_empty() {
                sc.out = v.into();
            }
            sc.shooting = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot);
        }
        "tool" => {
            if let Some(t) = Tool::ALL.into_iter().find(|t| format!("{t:?}").eq_ignore_ascii_case(&v)) {
                app.set_tool(t);
            }
        }
        "color" => {
            if let Ok(c) = Color32::from_hex(&v) {
                app.set_color(c, false);
            }
        }
        "size" => {
            app.set_size(match v.as_str() {
                "s" => Size::Small,
                "l" => Size::Large,
                _ => Size::Medium,
            })
        }
        "fill" => app.fill = v == "1",
        "togglefill" => app.toggle_fill(),
        "last" => app.use_last_area(),
        "pick" => app.pick_color(),
        "text" => app.read_text(),
        "hide" => app.hide_private(),
        "record" => app.record(),
        "screen" => app.whole_screen(),
        "cliptext" => match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(t) => eprintln!("script: в буфере текст: {t}"),
            Err(e) => eprintln!("script: в буфере нет текста: {e}"),
        },
        "hover" | "press" | "dblclick" => {
            let n = nums(&v);
            if n.len() >= 2 {
                let p = pos2(n[0], n[1]);
                match k.as_str() {
                    "hover" => app.fake_hover = Some(p),
                    // нажать и вести, не отпуская: press=x,y,x,y
                    "press" => {
                        app.pointer_down(p);
                        for q in n[2..].chunks_exact(2) {
                            app.pointer_move(pos2(q[0], q[1]), false);
                        }
                    }
                    _ => {
                        for _ in 0..2 {
                            app.pointer_down(p);
                            app.pointer_up();
                        }
                        app.double_click(p);
                    }
                }
            }
        }
        "release" => app.pointer_up(),
        "key" => {
            if let Some(key) = egui::Key::from_name(&v) {
                app.text_key(key);
            }
        }
        "drag" => {
            let n = nums(&v);
            if n.len() >= 4 {
                app.pointer_down(pos2(n[0], n[1]));
                for p in n[2..].chunks_exact(2) {
                    app.pointer_move(pos2(p[0], p[1]), false);
                }
                app.pointer_up();
            }
        }
        "click" => {
            let n = nums(&v);
            if n.len() >= 2 {
                app.pointer_down(pos2(n[0], n[1]));
                app.pointer_up();
            }
        }
        "type" => app.type_text(&v.replace("\\n", "\n")),
        "commit" => app.commit_text(),
        "undo" => app.undo(),
        "redo" => app.redo(),
        "copy" => {
            app.copy();
        }
        "checkclip" => match arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
            Ok(img) => eprintln!("script: в буфере картинка {}×{}", img.width, img.height),
            Err(e) => eprintln!("script: в буфере нет картинки: {e}"),
        },
        "saveas" => app.ui_save_as(ctx),
        "quicksave" => {
            app.ui_quick_save(ctx);
        }
        "stats" => {
            // Только размер и средняя яркость снимка — без сохранения содержимого.
            let img = app.export();
            let n = (img.width() * img.height()).max(1) as f64;
            let sum: f64 = img.pixels().map(|p| (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0).sum();
            eprintln!("script: картинка {}×{}, средняя яркость {:.1}", img.width(), img.height(), sum / n);
        }
        "save" => {
            app.save_to(std::path::Path::new(&v));
        }
        "zoom" => {
            let ppp = ctx.pixels_per_point();
            app.set_zoom(if v == "fit" { None } else { v.parse::<f32>().ok().map(|z| z / ppp) });
        }
        "size_win" => {
            let n = nums(&v);
            if n.len() == 2 {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(n[0], n[1])));
            }
        }
        other => eprintln!("script: неизвестный шаг {other}"),
    }
}
