// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Язык интерфейса: русский или английский. Обе строки стоят рядом в коде:
//! `t!("Закрыть", "Close")`, с подстановкой — `tf!("Готово: {name}", "Done: {name}")`.

use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

pub fn en() -> bool {
    EN.load(Ordering::Relaxed)
}

/// `lang` из настроек: «ru», «en» или пусто — как в системе.
pub fn set(lang: &str) {
    EN.store(resolve(lang, sys_locale::get_locale().as_deref()) == "en", Ordering::Relaxed);
}

/// Русская система — русский, любая другая — английский.
fn resolve(lang: &str, system: Option<&str>) -> &'static str {
    match lang {
        "ru" => "ru",
        "en" => "en",
        _ if system.is_some_and(|l| l.to_lowercase().split(['-', '_', '.']).next() == Some("ru")) => "ru",
        _ => "en",
    }
}

/// Строка на языке интерфейса.
macro_rules! t {
    ($ru:literal, $en:literal) => {
        if $crate::i18n::en() { $en } else { $ru }
    };
}

/// То же с подстановкой, как в `format!`.
macro_rules! tf {
    ($ru:literal, $en:literal $(, $a:expr)* $(,)?) => {
        if $crate::i18n::en() { format!($en $(, $a)*) } else { format!($ru $(, $a)*) }
    };
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn language() {
        for (lang, system, want) in [
            ("", Some("ru-RU"), "ru"),
            ("", Some("ru"), "ru"),
            ("", Some("ru_RU.UTF-8"), "ru"),
            ("", Some("en-US"), "en"),
            ("", Some("de-DE"), "en"),
            ("", Some("run"), "en"),
            ("", None, "en"),
            ("en", Some("ru-RU"), "en"),
            ("ru", Some("en-US"), "ru"),
            ("xx", Some("ru-RU"), "ru"),
        ] {
            assert_eq!(resolve(lang, system), want, "{lang:?} {system:?}");
        }
    }
}
