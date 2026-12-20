<p align="center">
  <img src="docs/banner-ru.png" alt="Pometka — снимки экрана в 4K с выделением и пометками" width="100%">
</p>

<p align="center">
  <a href="https://github.com/vladimirdeynichenko/pometka/releases/latest"><img src="https://img.shields.io/github/v/release/vladimirdeynichenko/pometka?label=%D0%B2%D0%B5%D1%80%D1%81%D0%B8%D1%8F&color=e11d48" alt="Версия"></a>
  <a href="https://github.com/vladimirdeynichenko/pometka/actions/workflows/ci.yml"><img src="https://github.com/vladimirdeynichenko/pometka/actions/workflows/ci.yml/badge.svg" alt="Сборка"></a>
  <img src="https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-555?logo=rust&logoColor=white" alt="Windows · macOS · Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/%D0%BB%D0%B8%D1%86%D0%B5%D0%BD%D0%B7%D0%B8%D1%8F-MPL--2.0-2ea44f" alt="Лицензия MPL-2.0"></a>
</p>

<p align="center">
  <b>Русский</b> · <a href="README.en.md">English</a>
</p>

**Pometka** — программа для снимков экрана. Нажмите Print Screen (на Mac — ⌘⇧2), выделите область
на любом мониторе, добавьте стрелки, рамки, текст или размытие и сразу скопируйте
результат в буфер или сохраните в файл.

Снимок делается в физическом разрешении экрана, поэтому на 4K-мониторах и Retina-дисплеях
текст остаётся чётким. Программа работает на Windows, macOS и Linux, написана на Rust
и состоит из одного файла без браузерного движка и фоновых служб.

<p align="center">
  <a href="https://github.com/vladimirdeynichenko/pometka/releases/latest"><b>⬇ Скачать Pometka</b></a>
</p>

<p align="center">
  <img src="docs/screenshots/detail.webp" alt="Pometka: выделенная область с пометками и панелями инструментов" width="100%">
</p>

## Возможности

### Снимок
- **Print Screen** открывает снимок сразу: фоновый процесс перехватывает клавишу раньше «Ножниц» Windows 11.
- **Все мониторы сразу**, в том числе с разным масштабом. Выделение можно растянуть на несколько экранов.
- **Выделение области мышью.** Клик выбирает монитор под курсором, Ctrl+A — все экраны.
  У рамки есть ручки, стрелки сдвигают её на 1 пиксель, Shift+стрелки меняют размер.
- **Панели рядом с выделением**: инструменты сбоку, цвета и действия снизу.

### Пометки
- Кисть, линия, стрелка, прямоугольник, эллипс, текст, номерки 1, 2, 3…
- Маркер: толстая полупрозрачная линия от руки (по умолчанию жёлтая, Shift — прямая). Размытие и пикселизация скрывают данные.
- 8 цветов и любой свой, три толщины, заливка фигур. Shift выравнивает линии по 15° и делает фигуры правильными.
- Любую пометку можно выбрать, сдвинуть или удалить. Отмена и повтор без ограничений.

### Результат
- **Enter** — скопировать в буфер и закрыться. **Ctrl+S** — сохранить в «Изображения/Screenshots».
- **Ctrl+Shift+S** — сохранить как PNG, JPEG или WebP.
- Можно открыть любую картинку (`pometka -f файл.png`) или вставить её из буфера и разметить.

<p align="center">
  <img src="docs/screenshots/editor.webp" alt="Pometka: редактор с маркером, пикселизацией и стрелкой" width="100%">
</p>

## Установка

### Windows 10 и 11
Скачайте `Pometka-<версия>-Setup.exe` со [страницы релизов](https://github.com/vladimirdeynichenko/pometka/releases/latest).
Установщик не требует прав администратора. Он включает снимок по Print Screen (значок в трее и автозапуск),
добавляет ярлык в «Пуск» с клавишей Ctrl+Alt+S и по желанию пункт «Аннотировать в Pometka» в контекстное меню картинок.

### Linux
Скачайте `pometka-<версия>-linux-x86_64.tar.gz`, распакуйте и запустите `./install.sh`.
Программа ставится в `~/.local` для текущего пользователя, удаление: `./install.sh --uninstall`.

- **X11** работает как Windows: выделение поверх всех мониторов, Print Screen перехватывает фоновый процесс (он добавляется в автозапуск).
- **Wayland** не позволяет программам читать экран напрямую. Снимок делает системный портал
  (GNOME и KDE показывают свой выбор области), затем картинка открывается в редакторе Pometka.
  Назначьте клавише Print Screen команду `pometka` в настройках клавиатуры.

Нужны библиотеки OpenGL и xkbcommon, они есть в любом дистрибутиве с графическим окружением.

### macOS 11 и новее
Скачайте `Pometka-<версия>-macos.dmg` (Apple Silicon и Intel) и перетащите Pometka в «Программы».
Программа пока не заверена Apple, поэтому первый запуск — правой кнопкой по Pometka → «Открыть»
(или Системные настройки → Конфиденциальность и безопасность → «Всё равно открыть»).

- После запуска Pometka живёт в **строке меню**. Снимок — **⌘⇧2** или пункт меню, там же включается запуск при входе в систему.
- При первом снимке macOS попросит разрешение **«Запись экрана»**: включите Pometka в Системных настройках
  (Конфиденциальность и безопасность → Запись экрана и системного аудио) и сделайте снимок ещё раз.
- Снимается экран, на котором стоит курсор. Сочетания клавиш те же, только вместо Ctrl — ⌘.
- Из терминала: `/Applications/Pometka.app/Contents/MacOS/pometka -f картинка.png`.

## Клавиши

| Инструмент | Клавиша | | Действие | Клавиши |
|---|---|---|---|---|
| Выбор и перемещение | P | | Копировать | Ctrl+C |
| Область (обрезка) | C | | Копировать и закрыть | Enter |
| Кисть | B | | Сохранить | Ctrl+S |
| Линия | I | | Сохранить как | Ctrl+Shift+S |
| Стрелка | A | | Отменить / повторить | Ctrl+Z / Ctrl+Y |
| Прямоугольник | R | | Удалить пометку | Del |
| Эллипс | E | | Толщина S / M / L | 1 / 2 / 3, колесо мыши |
| Текст | T | | Заливка | F |
| Номерок | M | | Все экраны | Ctrl+A |
| Маркер | G | | Выход | Esc |
| Размытие | U | | Открыть файл | Ctrl+O |
| Пикселизация | X | | Вставить картинку | Ctrl+V |

## Командная строка

```
pometka                     снимок экрана с выделением области
pometka -f картинка.png     открыть файл в редакторе (-f - читает из stdin)
pometka -o ШАБЛОН           имя файла для Ctrl+S, strftime: pometka-%Y-%m-%d_%H-%M-%S.png
pometka --delay 3           снимок через 3 секунды
pometka --tray              фоновый режим: Print Screen, на Mac ⌘⇧2
pometka --quit-tray         закрыть фоновый режим
```

## Сборка из исходников

Нужен [Rust](https://rustup.rs) 1.80 или новее.

```
cargo build --release
```

- **Установщик Windows** (нужен [Inno Setup 6](https://jrsoftware.org/isinfo.php)): `powershell -File installer\build.ps1`, результат в `dist\`.
- **Архив Linux**: `bash scripts/linux/package.sh`, результат в `dist/`.
- **Pometka.app и .dmg** (на Mac с Xcode Command Line Tools): `bash scripts/macos/bundle.sh`, результат в `dist/`.
- **Скриншоты и баннеры README** рисуются скриптами из `scripts/docs` на синтетической картинке, настоящий экран не снимается.

## Лицензия

Pometka © 2026 Vladimir Deynichenko, распространяется под лицензией [Mozilla Public License 2.0](LICENSE).
Лицензии библиотек, которые входят в программу, собраны в [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
