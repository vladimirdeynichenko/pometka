<p align="center">
  <img src="docs/banner-en.png" alt="Pometka — crisp 4K screenshots with selection and markup" width="100%">
</p>

<p align="center">
  <a href="https://github.com/vladimirdeynichenko/pometka/releases/latest"><img src="https://img.shields.io/github/v/release/vladimirdeynichenko/pometka?label=release&color=e11d48" alt="Release"></a>
  <a href="https://github.com/vladimirdeynichenko/pometka/actions/workflows/ci.yml"><img src="https://github.com/vladimirdeynichenko/pometka/actions/workflows/ci.yml/badge.svg" alt="Build"></a>
  <img src="https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-555?logo=rust&logoColor=white" alt="Windows · macOS · Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MPL--2.0-2ea44f" alt="License MPL-2.0"></a>
</p>

<p align="center">
  <a href="README.md">Русский</a> · <b>English</b>
</p>

**Pometka** is a screenshot tool. Press Print Screen (⌘⇧2 on a Mac), select an area on any monitor,
add arrows, boxes, text or blur, and copy the result to the clipboard or save it to a file.

Screenshots are taken at the screen's physical resolution, so text stays sharp on 4K
monitors and Retina displays. Pometka runs on Windows, macOS and Linux, is written in Rust
and ships as a single file with no browser engine and no background services.

<p align="center">
  <a href="https://github.com/vladimirdeynichenko/pometka/releases/latest"><b>⬇ Download Pometka</b></a>
</p>

<p align="center">
  <img src="docs/screenshots/detail.webp" alt="Pometka: a selected area with annotations and toolbars" width="100%">
</p>

## New in 0.9.0

### English and Russian interface
Pometka speaks Russian on a Russian system and English on any other. To choose the language yourself, open
**Settings → Language**: "System default", "Русский" or "English". There is no need to reinstall the app.

## New in 0.8.0

### Updates from inside the app
When a new version is out, Pometka shows what changed and installs it when you click **Update**.
It checks once a day after a screenshot: it asks GitHub for the latest version number and sends nothing about you.
You can turn this off in the settings, or check right away from the icon menu (Windows and Mac), the settings or with `pometka --update`.

### Video with your previous choices
The video hotkey opens the panel with the previous area and sound already set, so you only press **Start**.
Two new buttons: the **dashed frame** picks another area, the **monitor** switches to the whole screen and back.
Recording the whole screen is also a separate command that can have its own hotkey.

## New in 0.6.0

### Text from the screen, straight to the clipboard
Press **Ctrl+Shift+Print Screen** (**⌘⇧7** on a Mac), select an area, and its text is copied. It works with pictures,
videos, error windows — anything you cannot select with the mouse. During a normal capture press **O**.
- Russian and English are read together; lines and column gaps are kept.
- A **QR code** in the area is read too, and its content is added to the text. Links are never opened by themselves.
- The operating system does the recognition offline: the picture never leaves your computer.

### Hide personal data
Press **H** or the crossed-out eye button: Pometka finds emails, phone numbers, card numbers, passwords and keys
and covers them with large pixels. Ctrl+Z brings everything back in one step.
Recognition can miss something, so look the picture over before you send it.

<p align="center">
  <img src="docs/screenshots/private.webp" alt="Email, phone, card number, password and keys covered with pixels" width="80%">
</p>

### Record an area
Press **Ctrl+Alt+Print Screen** (**⌘⇧8** on a Mac), select an area, and a small panel appears. Choose the sound and press **Start**:
Pometka records up to 60 seconds, cursor included. The panel then shows the time, stop and cancel. The same hotkey also starts and stops it.
A red frame marks the recorded area (on Wayland it is marked on a small picture of the screen).

**Sound** has two buttons on the same panel, to be set before you start: the speaker is what the computer plays, the microphone is your voice.
On Windows you can also switch them while recording. A Mac records the microphone only.
The choice is remembered, and the same switches are in the settings. When the microphone is off, Pometka does not open it.

Videos go to Videos/Screencasts or a folder from the settings, as MP4 (MOV on a Mac).

## New in 0.5.0

### Magnifier and color picker
While you select an area or drag its edge, a magnifier follows the cursor. It shows an enlarged piece of the screen,
the coordinates and the pixel color, so you can hit the exact edge of a button or a picture.
Press **K** to pick a color: its code (for example `#EC4899`) goes to the clipboard, and the color is selected for annotations.

<p align="center">
  <img src="docs/screenshots/magnifier.webp" alt="Magnifier at the cursor while selecting an area: zoom, pixel color and coordinates" width="100%">
</p>

### Edit existing annotations
No need to delete an annotation and draw it again. Press **P** and click it:
- **color, size and fill** change from the toolbar or with 1, 2, 3 and F;
- **lines and arrows** are dragged by their ends; **rectangles, ellipses, blur and pixelate** by their corners.
  Hold Shift for a straight angle or a regular shape;
- **text** opens with a double click. Arrow keys, Home, End, Delete and mouse clicks work inside it.

Ctrl+Z undoes any edit.

<p align="center">
  <img src="docs/screenshots/edit.webp" alt="A selected arrow: handles at its ends, color and size change from the toolbar" width="100%">
</p>

### Repeat the last area
Handy when you capture the same place several times: a chart, an application window, a video frame.
**Shift+Print Screen** (**⌘⇧1** on a Mac) opens a capture with the last area already selected; just press Enter.
During a normal capture press **L**, or run `pometka --last` from a terminal.
The area is remembered when you copy or save a capture.

### Move the selection by selecting elsewhere
Start selecting in another place and the area moves there. Annotations stay, Ctrl+Z brings the previous area back,
and an accidental click nearby changes nothing.

### Settings and memory
Open the settings window from the Pometka icon menu (Windows and macOS), the editor toolbar or with `pometka --settings`.
There you can set:
- **folder and file name** for Ctrl+S. The name can include the date and time, with a live preview;
- **hotkeys** for a capture and for the last area. On Wayland they are assigned in the system settings;
- **last tool**: whether it turns on right after an area is selected;
- **update check** once a day;
- **language**: system default, Russian or English.

Pometka remembers the color, highlighter color, size and fill by itself, and the last tool in the editor.

<p align="center">
  <img src="docs/screenshots/settings-en.webp" alt="Settings window: folders, file name, hotkeys and language" width="70%">
</p>

## Features

### Capture
- **Print Screen** opens a capture instantly: a background process takes the key before the Windows 11 Snipping Tool does.
- **All monitors at once**, including mixed scaling. A selection can span several screens.
- **Select an area with the mouse.** A click selects the monitor under the cursor, Ctrl+A selects all screens.
  A magnifier at the cursor shows exact edges, coordinates and the pixel color.
- **Repeat the last area** with Shift+Print Screen (⌘⇧1 on a Mac) or the L key while selecting.
- **Text and QR codes** from an area: Ctrl+Shift+Print Screen (⌘⇧7 on a Mac) or the O key.
- **Video of an area**, up to 60 seconds: Ctrl+Alt+Print Screen (⌘⇧8 on a Mac) or the V key.
- **Fine-tuning.** The selection has handles; arrow keys move it by 1 pixel, Shift+arrows resize it.
- **Toolbars next to the selection**: tools on the side, colors and actions below.

### Annotations
- Brush, line, arrow, rectangle, ellipse, text, numbered markers 1, 2, 3…
- Highlighter: a thick translucent freehand stroke (yellow by default, Shift for a straight line). Blur and pixelate hide sensitive data.
- 8 colors plus any custom one, three sizes, filled shapes. Shift snaps lines to 15° and makes shapes regular.
- Any annotation can be selected (P), moved, deleted, recolored, resized, or reshaped by its ends or corners.
  Double-click a text to edit it. Unlimited undo and redo.
- Pometka finds and covers emails, phones, cards, passwords and keys by itself (H).
- The color picker (K) copies the color code under the cursor and selects it for annotations.

### Output
- **Enter** copies to the clipboard and closes. **Ctrl+S** saves to Pictures/Screenshots or a folder of your choice.
- **Ctrl+Shift+S** saves as PNG, JPEG or WebP.
- Open any image (`pometka -f file.png`) or paste one from the clipboard to annotate it.

<p align="center">
  <img src="docs/screenshots/editor.webp" alt="Pometka: the editor with highlighter, pixelate and an arrow" width="100%">
</p>

## Installation

### Windows 10 and 11
Download `Pometka-<version>-Setup.exe` from the [releases page](https://github.com/vladimirdeynichenko/pometka/releases/latest).
The installer needs no administrator rights. It enables Print Screen capture (tray icon and autostart),
adds a Start menu shortcut with Ctrl+Alt+S and, optionally, an "Annotate in Pometka" item to the image context menu.

### Linux
Download `pometka-<version>-linux-x86_64.tar.gz`, extract it and run `./install.sh`.
Pometka is installed into `~/.local` for the current user; to remove it, run `./install.sh --uninstall`.

- **X11** works like Windows: the selection covers all monitors and a background process handles Print Screen (it is added to autostart).
  If another program holds the key, Pometka shows a notification and takes the key once it is free.
- **Wayland** does not let applications read the screen directly: Pometka gets the screen image from the
  system portal without extra dialogs and lets you select the area in its own window, as on X11. Selection
  works within the display the window opens on. If the system refuses, Pometka shows the reason
  and offers to ask for permission again or to use the system area picker.
  To always use the system picker, start it with `POMETKA_PORTAL_DIALOG=1`.
  Bind the Print Screen key to the `pometka` command in your keyboard settings. On GNOME, first free the key
  from the built-in screenshot tool, or it will open before Pometka:
  `gsettings set org.gnome.shell.keybindings show-screenshot-ui "[]"`.

Pometka needs the OpenGL and xkbcommon libraries, which any distribution with a desktop environment already has.
Text capture needs Tesseract; on Ubuntu and Debian: `sudo apt install tesseract-ocr tesseract-ocr-rus`.

**Video recording** uses ffmpeg on X11 (`sudo apt install ffmpeg`) and GStreamer on Wayland:
- Ubuntu and Debian: `sudo apt install gstreamer1.0-tools gstreamer1.0-pipewire gstreamer1.0-pulseaudio gstreamer1.0-plugins-{good,bad,ugly} gstreamer1.0-libav`
- Fedora: `sudo dnf install gstreamer1 pipewire-gstreamer gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-openh264`

On Wayland the system asks which screen to share the first time. Keep "Remember this selection" on and it will not ask again.
Pometka shows no windows while recording, so they never end up in the video. To stop, run `pometka --record` or `pometka --record-screen` again
(bind them to keys, the Pometka settings explain how), click the system recording indicator in the top bar or, on GNOME, use the button in the notification.
Recording stops by itself after 60 seconds.

### macOS 11 and later
Download `Pometka-<version>-macos.dmg` (Apple Silicon and Intel) and drag Pometka to Applications.
The app is not notarized by Apple yet, so open it the first time with right-click → Open
(or System Settings → Privacy & Security → Open Anyway).

- Once started, Pometka lives in the **menu bar**. Take a screenshot with **⌘⇧2** or from the menu; the menu also turns on launch at login.
- On the first capture macOS asks for **Screen Recording** permission: enable Pometka in System Settings
  (Privacy & Security → Screen & System Audio Recording) and take the screenshot again.
- The display under the cursor is captured. Shortcuts are the same, with ⌘ instead of Ctrl.
- From a terminal: `/Applications/Pometka.app/Contents/MacOS/pometka -f image.png`.

## Keys

| Tool | Key | | Action | Keys |
|---|---|---|---|---|
| Select and move | P | | Copy | Ctrl+C |
| Area (crop) | C | | Copy and close | Enter |
| Brush | B | | Save | Ctrl+S |
| Line | I | | Save as | Ctrl+Shift+S |
| Arrow | A | | Undo / redo | Ctrl+Z / Ctrl+Y |
| Rectangle | R | | Delete annotation | Del |
| Ellipse | E | | Size S / M / L | 1 / 2 / 3, mouse wheel |
| Text | T | | Fill | F |
| Numbered marker | M | | All screens | Ctrl+A |
| Highlighter | G | | Exit | Esc |
| Blur | U | | Open file | Ctrl+O |
| Pixelate | X | | Paste image | Ctrl+V |
| Color picker | K | | Last area | L |
| Hide personal data | H | | Copy text and QR | O |
| Whole screen instead of the area | W | | Record video | V |

The interface is in English and Russian.

## Command line

```
pometka                     capture the screen and select an area
pometka -f image.png        open a file in the editor (-f - reads stdin)
pometka -o PATTERN          file name for Ctrl+S, strftime: pometka-%Y-%m-%d_%H-%M-%S.png
pometka --last              capture with the last area already selected
pometka --text              copy text and QR codes from an area
pometka --record            record the previous area; run again to start, once more to stop
pometka --record --new-area record a new area
pometka --record-screen     record the whole screen
pometka --settings          settings window
pometka --check-update      update window; --update updates without it
pometka --delay 3           capture after 3 seconds
pometka --tray              background mode: Print Screen, ⌘⇧2 on a Mac
pometka --quit-tray         stop background mode
```

## Building from source

Requires [Rust](https://rustup.rs) 1.80 or newer.

```
cargo build --release
```

- **Windows installer** (requires [Inno Setup 6](https://jrsoftware.org/isinfo.php)): `powershell -File installer\build.ps1`, output in `dist\`.
- **Linux archive**: `bash scripts/linux/package.sh`, output in `dist/`.
- **Pometka.app and .dmg** (on a Mac with Xcode Command Line Tools): `bash scripts/macos/bundle.sh`, output in `dist/`.
- **README screenshots and banners** are rendered by the scripts in `scripts/docs` from a synthetic picture; no real screen is captured.

## License

Pometka © 2026 Vladimir Deynichenko, released under the [Mozilla Public License 2.0](LICENSE).
Licenses of the bundled libraries are listed in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
