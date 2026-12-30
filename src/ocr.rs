// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Захват текста и QR-кодов, поиск личных данных на снимке. Всё локально, без сети.
//!
//! Распознаёт сама система: Windows.Media.Ocr, на Mac — Vision, на Linux —
//! установленная программа Tesseract. Здесь же — сборка слов в строки, чтение
//! QR-кодов (rqrr) и поиск почты, телефонов, номеров карт и ключей.

use eframe::egui::{pos2, vec2, Rect};
use image::RgbaImage;

/// Слово и его место в пикселях распознанной картинки.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: Rect,
    /// Система сама видит пробел перед словом. На Mac рамки слов стоят почти вплотную,
    /// и по расстоянию между ними пробел не определить.
    pub spaced: bool,
}

fn is_cyr(c: char) -> bool {
    ('\u{400}'..='\u{4ff}').contains(&c)
}

// ---------- Текст и QR ----------

/// Текст с картинки построчно; содержимое QR-кодов — отдельными строками в конце.
/// Пустая строка — ничего не нашлось.
pub fn read_text(img: &RgbaImage) -> Result<String, String> {
    let codes = read_qr(img);
    // QR-коды закрашиваются, чтобы их точки не читались как буквы.
    let mut clean = img.clone();
    for (_, r) in &codes {
        fill(&mut clean, *r);
    }
    let mut text = match words(&clean) {
        Ok(w) => layout(&rows(w)),
        Err(e) if codes.is_empty() => return Err(e),
        Err(e) => {
            eprintln!("pometka: {e}");
            String::new()
        }
    };
    for (c, _) in codes {
        if !text.contains(&c) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&c);
        }
    }
    Ok(text)
}

fn fill(img: &mut RgbaImage, r: Rect) {
    let (w, h) = img.dimensions();
    let (x0, y0) = (r.min.x.max(0.0) as u32, r.min.y.max(0.0) as u32);
    let color = *img.get_pixel(x0.min(w - 1), y0.min(h - 1));
    for y in y0..(r.max.y.max(0.0) as u32).min(h) {
        for x in x0..(r.max.x.max(0.0) as u32).min(w) {
            img.put_pixel(x, y, color);
        }
    }
}

/// QR-коды: содержимое и место (с белым полем вокруг).
fn read_qr(img: &RgbaImage) -> Vec<(String, Rect)> {
    let (w, h) = img.dimensions();
    if w < 21 || h < 21 {
        return Vec::new();
    }
    let mut out: Vec<(String, Rect)> = Vec::new();
    // Второй проход — для светлых кодов на тёмном фоне.
    for invert in [false, true] {
        let mut prep = rqrr::PreparedImage::prepare_from_greyscale(w as usize, h as usize, |x, y| {
            let p = img.get_pixel(x as u32, y as u32);
            let l = ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8;
            if invert { 255 - l } else { l }
        });
        for g in prep.detect_grids() {
            let Ok((_, text)) = g.decode() else { continue };
            let text = text.trim().to_string();
            if text.is_empty() || out.iter().any(|(t, _)| *t == text) {
                continue;
            }
            let mut r = Rect::NOTHING;
            for p in g.bounds {
                r.extend_with(pos2(p.x as f32, p.y as f32));
            }
            out.push((text, r.expand(3.0)));
        }
    }
    out
}

/// Распознать слова. Windows иногда пропускает целые строки (например, `API_KEY=…`
/// с подчёркиванием), поэтому найденное закрашивается, подчёркивания убираются
/// и остаток распознаётся ещё раз.
fn words(img: &RgbaImage) -> Result<Vec<Word>, String> {
    // Мелкие картинки увеличиваются: так буквы читаются надёжнее.
    // Windows не принимает картинки больше 10000 точек по стороне.
    let max = img.width().max(img.height()) as f32;
    let k = if max <= 2000.0 { 2.0 } else { (9900.0 / max).min(1.0) };
    let mut found = pass(img, k)?;
    if !cfg!(windows) {
        return Ok(found);
    }
    let lows = underscores(img);
    let mut rest = img.clone();
    for w in found.iter().map(|w| w.rect).chain(lows.iter().map(|l| l.0)) {
        fill(&mut rest, w.expand(2.0));
    }
    found.extend(pass(&rest, k)?);
    for (_, place) in lows {
        let c = place.center_bottom() - vec2(0.0, 1.0);
        let inside = found.iter().any(|w| w.rect.shrink2(vec2(2.0, 0.0)).expand2(vec2(0.0, 3.0)).contains(c));
        let near = found.iter().any(|w| w.rect.expand2(vec2(place.height() * 0.5, 0.0)).intersects(place));
        if near && !inside {
            found.push(Word { text: "_".into(), rect: place, spaced: false });
        }
    }
    Ok(found)
}

/// Подчёркивания между буквами: сама черта и место знака высотой в строку.
fn underscores(img: &RgbaImage) -> Vec<(Rect, Rect)> {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let gray: Vec<i32> = img.pixels().map(|p| (p[0] as i32 * 299 + p[1] as i32 * 587 + p[2] as i32 * 114) / 1000).collect();
    let at = |x: i32, y: i32| gray[(y * w + x) as usize];
    let mut out: Vec<(Rect, Rect)> = Vec::new();
    for y in 6..h - 4 {
        let mut x = 0;
        while x < w {
            // Отрезок одного цвета.
            let x0 = x;
            while x < w && (at(x, y) - at(x0, y)).abs() < 24 {
                x += 1;
            }
            let len = x - x0;
            if !(6..=80).contains(&len) {
                continue;
            }
            let (mid, ink) = (x0 + len / 2, at(x0 + len / 2, y));
            let bg = at(mid, y - 2);
            let is_ink = |x: i32, y: i32| x >= 0 && x < w && y >= 0 && y < h && (at(x, y) - bg).abs() > 60;
            // Черта отдельная, а не низ буквы «L» или «E».
            let solid = |x: i32| x >= 0 && x < w && (at(x, y) - bg).abs() * 10 > (ink - bg).abs() * 9;
            if is_ink(x0 - 2, y) || is_ink(x + 1, y) || solid(x0 - 1) || solid(x) {
                continue;
            }
            // Края загибаются вверх — это дуга буквы «c» или «o».
            if is_ink(x0 - 1, y - 1) || is_ink(x, y - 1) {
                continue;
            }
            // Верхний край черты: над ней фон, сама она заметна.
            if (ink - bg).abs() < 60 || is_ink(mid, y - 1) && (at(mid, y - 1) - bg).abs() > (ink - bg).abs() - 24 {
                continue;
            }
            let thick = (0..=len / 3 + 1).find(|t| !is_ink(mid, y + t));
            let Some(thick) = thick else { continue };
            // Над чертой пусто: иначе это буква, «=» или подчёркнутая ссылка.
            let top = (y - len).max(0);
            if (top..y - 1).any(|yy| (x0 + 1..x - 1).any(|xx| is_ink(xx, yy))) {
                continue;
            }
            // Рядом буквы, и ни одна не опускается заметно ниже черты (иначе это дефис).
            let side = |from: i32, to: i32| {
                let ys: Vec<i32> = ((y - 3 * len).max(0)..(y + len).min(h)).filter(|&yy| (from..to).any(|xx| is_ink(xx, yy))).collect();
                (ys.first().copied(), ys.last().copied())
            };
            let near = [side(x0 - len - 2, x0 - 1), side(x + 1, x + len + 2)];
            let Some(high) = near.iter().filter_map(|s| s.0).min() else { continue };
            let low = near.iter().filter_map(|s| s.1).max().unwrap_or(y);
            if low > y + thick || y - high < len / 2 {
                continue;
            }
            let bar = Rect::from_min_max(pos2(x0 as f32, y as f32), pos2(x as f32, (y + thick) as f32));
            if !out.iter().any(|(b, _)| b.expand(2.0).intersects(bar)) {
                out.push((bar, Rect::from_min_max(pos2(x0 as f32, high as f32), bar.max)));
            }
        }
    }
    out
}

fn pass(img: &RgbaImage, k: f32) -> Result<Vec<Word>, String> {
    let (w, h) = img.dimensions();
    if w < 4 || h < 4 {
        return Ok(Vec::new());
    }
    // Поля нужны, чтобы буквы у самого края области не терялись.
    let pad = 24u32;
    let small;
    let src = if k == 1.0 {
        img
    } else {
        small = image::imageops::resize(img, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1), image::imageops::FilterType::CatmullRom);
        &small
    };
    let mut big = RgbaImage::from_pixel(src.width() + 2 * pad, src.height() + 2 * pad, *src.get_pixel(0, 0));
    image::imageops::replace(&mut big, src, pad as i64, pad as i64);
    for p in big.pixels_mut() {
        p[3] = 255;
    }
    let mut res = engine::recognize(&big)?;
    for w in &mut res {
        let f = |p: eframe::egui::Pos2| ((p - vec2(pad as f32, pad as f32)).to_vec2() / k).to_pos2();
        w.rect = Rect::from_min_max(f(w.rect.min), f(w.rect.max));
    }
    Ok(res)
}

// ---------- Слова → строки ----------

/// Слова по строкам сверху вниз, в строке слева направо.
fn rows(mut words: Vec<Word>) -> Vec<Vec<Word>> {
    words.retain(|w| !w.text.trim().is_empty());
    // Сначала высокие слова: они задают строку, а точки и тире к ней примыкают.
    words.sort_by(|a, b| b.rect.height().total_cmp(&a.rect.height()));
    let mut rows: Vec<(Rect, Vec<Word>)> = Vec::new();
    for w in words {
        let cy = w.rect.center().y;
        let near = |r: &Rect| (r.center().y - cy).abs();
        let hit = rows
            .iter_mut()
            .filter(|(r, _)| near(r) < r.height() * 0.5 && w.rect.height() > 0.0)
            .min_by(|a, b| near(&a.0).total_cmp(&near(&b.0)));
        match hit {
            Some((_, v)) => v.push(w),
            None => rows.push((w.rect, vec![w])),
        }
    }
    rows.sort_by(|a, b| a.0.center().y.total_cmp(&b.0.center().y));
    rows.into_iter()
        .map(|(_, mut v)| {
            v.sort_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x));
            v
        })
        .collect()
}

fn height(row: &[Word]) -> f32 {
    row.iter().map(|w| w.rect.height()).fold(1.0, f32::max)
}

/// Что стоит между соседними словами строки. `space` — обычный пробел этой строки:
/// в моноширинном шрифте у точки и двоеточия широкие поля, это ещё не пробел.
fn gap(a: &Word, b: &Word, h: f32, space: Option<f32>) -> &'static str {
    let g = b.rect.min.x - a.rect.max.x;
    let sign = |c: char| ".,:;!?()[]'\"".contains(c);
    let mark = a.text.ends_with(sign) || b.text.starts_with(sign);
    if g > h * 2.5 {
        "\t"
    } else if b.spaced {
        " "
    } else if g < h * 0.2 || a.text == "_" || b.text == "_" || (mark && space.is_some_and(|s| g < s * 0.62)) {
        ""
    } else {
        " "
    }
}

/// Слова соприкасаются буквами или цифрами, а не знаками.
fn letters(a: &Word, b: &Word) -> bool {
    a.text.ends_with(char::is_alphanumeric) && b.text.starts_with(char::is_alphanumeric)
}

/// Пробелы между словами строки в долях её высоты.
fn spaces(row: &[Word]) -> impl Iterator<Item = f32> + '_ {
    let h = height(row);
    row.windows(2).filter(|w| letters(&w[0], &w[1])).map(move |w| (w[1].rect.min.x - w[0].rect.max.x) / h).filter(|k| (0.2..1.2).contains(k))
}

/// Обычный пробел всего текста — для строк, где его не по чему определить.
fn common_space(rows: &[Vec<Word>]) -> Option<f32> {
    let mut v: Vec<f32> = rows.iter().flat_map(|r| spaces(r)).collect();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

fn layout(rows: &[Vec<Word>]) -> String {
    let mut out = String::new();
    let common = common_space(rows);
    let mut prev: Option<(f32, f32)> = None; // низ и высота прошлой строки
    for row in rows {
        let h = height(row);
        let top = row.iter().map(|w| w.rect.min.y).fold(f32::MAX, f32::min);
        if let Some((bottom, ph)) = prev {
            out.push_str(if top - bottom > ph.max(h) * 1.5 { "\n\n" } else { "\n" });
        }
        out.push_str(&join(row, common).0);
        prev = Some((row.iter().map(|w| w.rect.max.y).fold(0.0, f32::max), h));
    }
    out
}

/// Строка целиком и для каждого слова — его байты в ней.
fn join(row: &[Word], common: Option<f32>) -> (String, Vec<std::ops::Range<usize>>) {
    let h = height(row);
    let space = spaces(row).reduce(f32::min).or(common).map(|k| k * h);
    let mut s = String::new();
    let mut spans = Vec::new();
    for (i, w) in row.iter().enumerate() {
        if i > 0 {
            s.push_str(gap(&row[i - 1], w, h, space));
        }
        let from = s.len();
        s.push_str(&w.text);
        spans.push(from..s.len());
    }
    (s, spans)
}

// ---------- Русский и английский вместе ----------

/// Windows распознаёт одним языком за раз: русский читает латиницу с ошибками
/// (`1et`, `c01s`), английский портит кириллицу. Берём кириллицу из `cyr`,
/// остальное — из `lat`.
#[cfg_attr(not(windows), allow(dead_code))]
fn merge(cyr: Vec<Word>, lat: Vec<Word>) -> Vec<Word> {
    // Русские буквы, неотличимые на вид от латинских.
    let twin = |c: char| "АВЕЅІЈКМНОРСТУХаеосрухіѕј".contains(c);
    let sure = |w: &Word| w.text.chars().any(|c| is_cyr(c) && !twin(c));
    let is_lat = |w: &Word| w.text.chars().any(|c| c.is_ascii_alphabetic());
    let same = |a: &Rect, b: &Rect| {
        let i = a.intersect(*b);
        i.is_positive() && i.area() > 0.5 * a.area().min(b.area())
    };
    let on_line = |a: &Rect, b: &Rect| (a.center().y - b.center().y).abs() < a.height().max(b.height()) * 0.5;

    let mut used = vec![false; lat.len()];
    let mut out = Vec::new();
    for w in &cyr {
        let hits: Vec<usize> = (0..lat.len()).filter(|&i| same(&w.rect, &lat[i].rect)).collect();
        let has_cyr = w.text.chars().any(is_cyr);
        let digits = !hits.is_empty() && hits.iter().all(|&i| lat[i].text.chars().all(|c| c.is_ascii_digit()));
        let keep = if hits.is_empty() {
            true
        } else if !has_cyr {
            // Английский разрезал слово на части — целое надёжнее.
            hits.len() > 1 && w.text.is_ascii()
        } else if w.text.chars().filter(|c| c.is_ascii_alphabetic()).count() > 2 {
            false // «аппа.smirnova»: адреса и имена не бывают из двух алфавитов
        } else if w.text.chars().count() == 1 && digits {
            false // «з» и «О» вместо 3 и 0
        } else {
            // «сор» или «cop»: решают соседи по строке.
            sure(w) || cyr.iter().any(|n| sure(n) && on_line(&w.rect, &n.rect)) || !cyr.iter().any(|n| is_lat(n) && on_line(&w.rect, &n.rect))
        };
        for &i in &hits {
            if !keep && !used[i] {
                out.push(lat[i].clone());
            }
            used[i] = true;
        }
        if keep {
            out.push(w.clone());
        }
    }
    out.extend(lat.into_iter().zip(used).filter(|(_, u)| !u).map(|(w, _)| w));
    out
}

// ---------- Личные данные ----------

/// Места на картинке, где найдены почта, телефон, номер карты, пароль или ключ.
pub fn find_private(img: &RgbaImage) -> Result<Vec<Rect>, String> {
    let mut out = Vec::new();
    let rows = rows(words(img)?);
    let common = common_space(&rows);
    for row in rows {
        let (s, spans) = join(&row, common);
        for m in private_spans(&s) {
            // Слова закрываются целиком: лучше скрыть лишнее, чем оставить кусок.
            let mut r = Rect::NOTHING;
            for (w, sp) in row.iter().zip(&spans) {
                if sp.start < m.end && m.start < sp.end {
                    r = r.union(w.rect);
                }
            }
            if r.is_positive() {
                out.push(r.expand2(vec2(r.height() * 0.2, r.height() * 0.15)));
            }
        }
    }
    Ok(out)
}

fn private_spans(s: &str) -> Vec<std::ops::Range<usize>> {
    use regex_lite::Regex;
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let find = |re: &str| Regex::new(re).expect("шаблон").find_iter(s).map(|m| m.range()).collect::<Vec<_>>();

    // Почта; распознавание иногда вставляет пробелы вокруг @.
    out.extend(find(r"[A-Za-z0-9А-яЁё._%+\-]+ ?@ ?[A-Za-z0-9А-яЁё\-]+(?:\.[A-Za-z0-9А-яЁё\-]+)*"));

    // Карты и телефоны: длинные группы цифр.
    for r in find(r"\+?\(?[0-9][0-9 ()\-–—.]{7,}[0-9]") {
        let t = &s[r.clone()];
        let digits: Vec<u32> = t.chars().filter_map(|c| c.to_digit(10)).collect();
        let date = Regex::new(r"^(?:[0-9]{4}[-.][0-9]{2}[-.][0-9]{2}|[0-9]{2}\.[0-9]{2}\.[0-9]{4})").expect("шаблон").is_match(t);
        let groups4 = Regex::new(r"^[0-9]{4}(?:[ \-][0-9]{4}){3}$").expect("шаблон").is_match(t);
        let card = groups4 || ((13..=19).contains(&digits.len()) && luhn(&digits));
        let phone = (10..=15).contains(&digits.len()) && !date && (t.starts_with('+') || t.contains('(') || t.contains(['-', '–', '—', ' ']) || (digits.len() == 11 && matches!(digits[0], 7 | 8)));
        if card || phone {
            out.push(r);
        }
    }

    // Ключи с известным началом и просто длинные случайные строки.
    out.extend(find(
        r"(?:sk-|sk_live_|sk_test_|rk_live_|ghp_|gho_|ghs_|ghu_|github_pat_|glpat-|xox[abprs]-|AKIA|ASIA|AIza|ya29\.|eyJ)[A-Za-z0-9_\-./+=]{10,}",
    ));
    out.extend(find(r"[A-Za-z0-9_\-+/=]{32,}").into_iter().filter(|r| {
        let t = &s[r.clone()];
        t.chars().any(|c| c.is_ascii_digit()) && t.chars().any(|c| c.is_ascii_alphabetic())
    }));

    // «пароль: …», «token=…», «Bearer …» — значение до конца строки: распознавание
    // может разрезать его пробелом.
    // regex-lite не различает регистр только у латиницы.
    let named = Regex::new(
        r"(?i)(?:[Пп]ароль|ПАРОЛЬ|[Тт]окен|ТОКЕН|[Кк]люч|КЛЮЧ|password|passwd|pwd|passphrase|secret|token|api[ _\-]?key|access[ _\-]?key|private[ _\-]?key)[A-Za-z0-9_]*[\x22']? ?[:=] ?([^\t]+)|bearer (\S{8,})|key[-=:] ?(\S*[0-9]\S*)",
    )
    .expect("шаблон");
    for c in named.captures_iter(s) {
        // Последнее — «=», прочитанное как дефис.
        if let Some(m) = c.get(1).or(c.get(2)).or(c.get(3).filter(|m| m.len() > 5)) {
            out.push(m.range());
        }
    }

    // Пересекающиеся находки — одним местом.
    out.sort_by_key(|r| r.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for r in out {
        match merged.last_mut() {
            Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// Контрольная сумма номера карты.
fn luhn(d: &[u32]) -> bool {
    let sum: u32 = d.iter().rev().enumerate().map(|(i, &v)| if i % 2 == 0 { v } else if v > 4 { v * 2 - 9 } else { v * 2 }).sum();
    sum % 10 == 0 && d.iter().any(|&v| v != 0)
}

// ---------- Windows ----------

#[cfg(windows)]
mod engine {
    use super::*;
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    pub fn recognize(img: &RgbaImage) -> Result<Vec<Word>, String> {
        run(img).map_err(|e| tf!("Windows не распознала текст: {}", "Windows could not recognize the text: {}", e.message()))?.ok_or_else(|| {
            t!("В Windows нет распознавания текста. Добавьте русский язык: Параметры › Время и язык › Язык и регион", "Windows has no text recognition. Add your language: Settings › Time & language › Language & region").into()
        })
    }

    fn run(img: &RgbaImage) -> windows::core::Result<Option<Vec<Word>>> {
        let tags: Vec<String> = OcrEngine::AvailableRecognizerLanguages()?.into_iter().filter_map(|l| Some(l.LanguageTag().ok()?.to_string_lossy())).collect();
        let cyr = ["ru", "uk", "be", "bg", "sr-Cyrl"];
        let pick = |want: &[&str]| want.iter().find_map(|p| tags.iter().find(|t| t.starts_with(p)));
        let first = pick(&cyr);
        let second = pick(&["en"]).or_else(|| tags.iter().find(|t| !cyr.iter().any(|c| t.starts_with(c))));

        let mut bgra = img.as_raw().clone();
        bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let bmp = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, img.width() as i32, img.height() as i32)?;

        let read = |tag: &String| -> windows::core::Result<Vec<Word>> {
            let engine = OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(tag.as_str()))?)?;
            let mut out = Vec::new();
            for line in engine.RecognizeAsync(&bmp)?.get()?.Lines()? {
                for w in line.Words()? {
                    let r = w.BoundingRect()?;
                    out.push(Word { text: w.Text()?.to_string_lossy(), rect: Rect::from_min_size(pos2(r.X, r.Y), vec2(r.Width, r.Height)), spaced: false });
                }
            }
            Ok(out)
        };
        Ok(match (first, second) {
            (Some(a), Some(b)) => {
                let (x, y) = (read(a)?, read(b)?);
                Some(merge(x, y))
            }
            (Some(a), None) | (None, Some(a)) => Some(read(a)?),
            (None, None) => None,
        })
    }
}

// ---------- Linux ----------

#[cfg(target_os = "linux")]
mod engine {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn help() -> String {
        t!("Для захвата текста установите Tesseract, например: sudo apt install tesseract-ocr tesseract-ocr-rus", "To capture text, install Tesseract, for example: sudo apt install tesseract-ocr").into()
    }

    pub fn recognize(img: &RgbaImage) -> Result<Vec<Word>, String> {
        let list = Command::new("tesseract").arg("--list-langs").output().map_err(|_| help())?;
        let list = [list.stdout, list.stderr].concat();
        let list = String::from_utf8_lossy(&list).into_owned();
        let langs: Vec<&str> = ["rus", "eng"].into_iter().filter(|l| list.lines().any(|x| x.trim() == *l)).collect();
        if langs.is_empty() {
            return Err(help());
        }
        if langs[0] != "rus" {
            eprintln!("{}", tf!("pometka: для русского текста установите tesseract-ocr-rus", "pometka: for Russian text install tesseract-ocr-rus"));
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img.clone()).to_rgb8().write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
        // psm 11/12 терял бы порядок; 3 — обычная разметка страницы.
        let mut child = Command::new("tesseract")
            .args(["stdin", "stdout", "-l", &langs.join("+"), "--psm", "3", "tsv"])
            .env("OMP_THREAD_LIMIT", "2")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| help())?;
        let mut stdin = child.stdin.take().ok_or(t!("нет stdin у tesseract", "tesseract has no stdin"))?;
        // Картинку tesseract читает целиком и только потом пишет ответ.
        stdin.write_all(&png).map_err(|e| format!("tesseract: {e}"))?;
        drop(stdin);
        let out = child.wait_with_output().map_err(|e| format!("tesseract: {e}"))?;
        if !out.status.success() {
            return Err(t!("Tesseract не смог распознать картинку", "Tesseract could not recognize the image").into());
        }
        Ok(parse_tsv(&String::from_utf8_lossy(&out.stdout)))
    }

    /// level page block par line word left top width height conf text
    fn parse_tsv(s: &str) -> Vec<Word> {
        s.lines()
            .filter_map(|l| {
                let c: Vec<&str> = l.split('\t').collect();
                let n = |i: usize| c.get(i)?.parse::<f32>().ok();
                if c.len() < 12 || c[0] != "5" || n(10)? < 25.0 {
                    return None;
                }
                Some(Word { text: c[11].to_string(), rect: Rect::from_min_size(pos2(n(6)?, n(7)?), vec2(n(8)?, n(9)?)), spaced: false })
            })
            .collect()
    }
}

// ---------- macOS ----------

#[cfg(target_os = "macos")]
mod engine {
    use super::*;
    use objc2::encode::{Encode, Encoding};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send, sel};

    #[link(name = "Vision", kind = "framework")]
    extern "C" {}

    type Id = *mut AnyObject;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Range {
        location: usize,
        length: usize,
    }
    unsafe impl Encode for Range {
        const ENCODING: Encoding = Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Pair(f64, f64);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Origin(Pair);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size(Pair);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgRect {
        origin: Origin,
        size: Size,
    }
    unsafe impl Encode for Origin {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for CgRect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Origin::ENCODING, Size::ENCODING]);
    }

    unsafe fn ns_string(s: &str) -> Id {
        let c = std::ffi::CString::new(s).unwrap_or_default();
        msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()]
    }

    unsafe fn rust_string(s: Id) -> String {
        if s.is_null() {
            return String::new();
        }
        let p: *const std::ffi::c_char = msg_send![s, UTF8String];
        if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
    }

    unsafe fn error_text(e: Id) -> String {
        if e.is_null() {
            return t!("неизвестная ошибка", "unknown error").into();
        }
        rust_string(msg_send![e, localizedDescription])
    }

    pub fn recognize(img: &RgbaImage) -> Result<Vec<Word>, String> {
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
        let (w, h) = (img.width() as f64, img.height() as f64);
        autoreleasepool(|_| unsafe { run(&png, w, h) })
    }

    unsafe fn run(png: &[u8], w: f64, h: f64) -> Result<Vec<Word>, String> {
        let bytes = png.as_ptr() as *const std::ffi::c_void;
        let data: Id = msg_send![class!(NSData), dataWithBytes: bytes, length: png.len()];
        let options: Id = msg_send![class!(NSDictionary), dictionary];
        let handler: Id = msg_send![class!(VNImageRequestHandler), alloc];
        let handler: Id = msg_send![handler, initWithData: data, options: options];
        let _: Id = msg_send![handler, autorelease];
        let request: Id = msg_send![class!(VNRecognizeTextRequest), new];
        let _: Id = msg_send![request, autorelease];
        let _: () = msg_send![request, setRecognitionLevel: 0isize]; // точный режим
        // Автозамена портит код, ключи и адреса.
        let _: () = msg_send![request, setUsesLanguageCorrection: Bool::NO];

        // Русский есть не во всех версиях macOS: просим только то, что система умеет.
        let query = sel!(supportedRecognitionLanguagesAndReturnError:);
        let can: Bool = msg_send![request, respondsToSelector: query];
        if can.as_bool() {
            let mut err: Id = std::ptr::null_mut();
            let known: Id = msg_send![request, supportedRecognitionLanguagesAndReturnError: &mut err];
            let langs: Id = msg_send![class!(NSMutableArray), array];
            for l in ["ru-RU", "en-US"] {
                let l = ns_string(l);
                let has: Bool = if known.is_null() { Bool::NO } else { msg_send![known, containsObject: l] };
                if has.as_bool() {
                    let _: () = msg_send![langs, addObject: l];
                }
            }
            let n: usize = msg_send![langs, count];
            if n > 0 {
                let _: () = msg_send![request, setRecognitionLanguages: langs];
            }
        }

        let requests: Id = msg_send![class!(NSArray), arrayWithObject: request];
        let mut err: Id = std::ptr::null_mut();
        let ok: Bool = msg_send![handler, performRequests: requests, error: &mut err];
        if !ok.as_bool() {
            return Err(tf!("macOS не распознала текст: {}", "macOS could not recognize the text: {}", error_text(err)));
        }
        let results: Id = msg_send![request, results];
        let n: usize = if results.is_null() { 0 } else { msg_send![results, count] };
        let mut out = Vec::new();
        for i in 0..n {
            let obs: Id = msg_send![results, objectAtIndex: i];
            let top: Id = msg_send![obs, topCandidates: 1usize];
            let c: usize = msg_send![top, count];
            if c == 0 {
                continue;
            }
            let cand: Id = msg_send![top, objectAtIndex: 0usize];
            let line = rust_string(msg_send![cand, string]);
            // Место каждого слова — отдельным запросом; индексы в единицах UTF-16.
            let mut at = 0usize;
            for part in line.split(' ') {
                let len = part.encode_utf16().count();
                if len > 0 {
                    let mut err: Id = std::ptr::null_mut();
                    let range = Range { location: at, length: len };
                    let boxed: Id = msg_send![cand, boundingBoxForRange: range, error: &mut err];
                    let src = if boxed.is_null() { obs } else { boxed };
                    let b: CgRect = msg_send![src, boundingBox];
                    // Vision считает от левого нижнего угла в долях картинки.
                    let (Origin(o), Size(s)) = (b.origin, b.size);
                    let rect = Rect::from_min_size(pos2((o.0 * w) as f32, ((1.0 - o.1 - s.1) * h) as f32), vec2((s.0 * w) as f32, (s.1 * h) as f32));
                    out.push(Word { text: part.to_string(), rect, spaced: at > 0 });
                }
                at += len + 1;
            }
        }
        Ok(out)
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod engine {
    use super::*;
    pub fn recognize(_: &RgbaImage) -> Result<Vec<Word>, String> {
        Err(t!("распознавание текста на этой системе не поддерживается", "text recognition is not supported on this system").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, x: f32, y: f32, width: f32) -> Word {
        Word { text: text.into(), rect: Rect::from_min_size(pos2(x, y), vec2(width, 20.0)), spaced: false }
    }

    #[test]
    fn rows_and_layout() {
        let v = vec![w("мир", 60.0, 1.0, 30.0), w("Привет", 0.0, 0.0, 52.0), w("!", 94.0, 0.0, 3.0), w("Цена", 0.0, 30.0, 40.0), w("100", 200.0, 30.0, 30.0), w("Итог", 0.0, 120.0, 40.0)];
        assert_eq!(layout(&rows(v)), "Привет мир!\nЦена\t100\n\nИтог");
        assert_eq!(layout(&rows(Vec::new())), "");
        // Mac: рамки вплотную, но пробел известен.
        let v = vec![w("Hello", 0.0, 0.0, 50.0), Word { spaced: true, ..w("world", 51.0, 0.0, 50.0) }];
        assert_eq!(layout(&rows(v)), "Hello world");
    }

    #[test]
    fn finds_underscores() {
        use ab_glyph::FontArc;
        let font = FontArc::try_from_vec(crate::model::load_font_bytes().unwrap()).unwrap();
        let count = |t: &str| {
            let mut pm = tiny_skia::Pixmap::new(500, 60).unwrap();
            pm.fill(tiny_skia::Color::WHITE);
            crate::model::draw_text(&mut pm, &font, pos2(10.0, 10.0), t, 24.0, eframe::egui::Color32::BLACK);
            underscores(&crate::model::pixmap_to_rgba(&pm, None)).len()
        };
        assert_eq!(count("API_KEY=abc a_b"), 2);
        for t in ["cocoon tcp 3608", "xyz-98", "98 = 28", "12 — EFTL", "12 —", "xyz-98 = 28-12 — EFTL", "a = b", "28-12", "a — b", "E", "F", "T", "L", "EFTL"] {
            assert_eq!(count(t), 0, "{t}");
        }
    }

    #[test]
    fn merges_languages() {
        let cyr = vec![w("1et", 0.0, 0.0, 30.0), w("c01s", 40.0, 0.0, 40.0), w("сор", 90.0, 0.0, 30.0), w("проверить", 0.0, 40.0, 90.0), w("сор", 100.0, 40.0, 30.0), w("з", 0.0, 80.0, 10.0)];
        let lat = vec![w("let", 0.0, 0.0, 30.0), w("cols", 40.0, 0.0, 40.0), w("cop", 90.0, 0.0, 30.0), w("npoBepv1Tb", 0.0, 40.0, 90.0), w("cop", 100.0, 40.0, 30.0), w("3", 0.0, 80.0, 10.0), w("extra", 0.0, 120.0, 50.0)];
        assert_eq!(layout(&rows(merge(cyr, lat))).replace("\n\n", "\n"), "let cols cop\nпроверить сор\n3\nextra");
    }

    #[test]
    fn private_data() {
        let hidden = |s: &str| private_spans(s).into_iter().map(|r| s[r].to_string()).collect::<Vec<_>>();
        assert_eq!(hidden("Почта: ivan.petrov@example.com, срочно"), ["ivan.petrov@example.com"]);
        assert_eq!(hidden("тел. +7 (999) 123-45-67 звонить"), ["+7 (999) 123-45-67"]);
        assert_eq!(hidden("8 999 123 45 67"), ["8 999 123 45 67"]);
        assert_eq!(hidden("Карта 4111 1111 1111 1111 до 12/28"), ["4111 1111 1111 1111"]);
        assert_eq!(hidden("Пароль: qwerty12"), ["qwerty12"]);
        assert_eq!(hidden("API_KEY=abc123def"), ["abc123def"]);
        assert_eq!(hidden("APLKEY-abc123def"), ["abc123def"]);
        assert_eq!(hidden("Пароль: qwertyl 2"), ["qwertyl 2"]);
        assert_eq!(hidden("ghp_abcdefghij0123456789"), ["ghp_abcdefghij0123456789"]);
        for ok in ["2026-12-28 10:20:30", "28.12.2026 10:20", "Выручка 1 250 000 руб.", "версия 0.5.0", "Север 312 +12 %", "ключевые слова: нет"] {
            assert!(hidden(ok).is_empty(), "{ok}: {:?}", hidden(ok));
        }
    }

    #[test]
    fn reads_qr() {
        let code = qrcode::QrCode::new("https://example.com/проверка").unwrap();
        let n = code.width();
        let dark = code.to_colors();
        for invert in [false, true] {
            let img = RgbaImage::from_fn((n as u32 + 8) * 6, (n as u32 + 8) * 6, |x, y| {
                let (cx, cy) = ((x / 6) as i32 - 4, (y / 6) as i32 - 4);
                let on = cx >= 0 && cy >= 0 && (cx as usize) < n && (cy as usize) < n && dark[cy as usize * n + cx as usize] == qrcode::Color::Dark;
                image::Rgba(if on != invert { [0, 0, 0, 255] } else { [255, 255, 255, 255] })
            });
            let r = read_qr(&img);
            assert_eq!(r.len(), 1, "invert {invert}");
            assert_eq!(r[0].0, "https://example.com/проверка");
        }
    }

    /// Настоящее распознавание системой: на Windows и Mac движок встроен.
    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn system_engine_reads_text() {
        use ab_glyph::FontArc;
        let font = FontArc::try_from_vec(crate::model::load_font_bytes().unwrap()).unwrap();
        let mut pm = tiny_skia::Pixmap::new(700, 160).unwrap();
        pm.fill(tiny_skia::Color::WHITE);
        crate::model::draw_text(&mut pm, &font, pos2(20.0, 20.0), "Hello world 2026\nmail test@example.com", 32.0, eframe::egui::Color32::BLACK);
        let img = crate::model::pixmap_to_rgba(&pm, None);
        let text = read_text(&img).unwrap();
        assert!(text.contains("Hello world 2026"), "{text}\n{:?}", words(&img));
        let r = find_private(&img).unwrap();
        assert_eq!(r.len(), 1, "{text}\n{:?}", words(&img));
        assert!(r[0].min.x > 60.0 && r[0].max.x < 500.0 && r[0].min.y > 50.0, "{r:?}\n{:?}", words(&img));
    }
}
