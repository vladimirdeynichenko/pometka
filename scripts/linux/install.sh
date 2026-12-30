#!/usr/bin/env bash
# Устанавливает Pometka для текущего пользователя в ~/.local (права root не нужны).
#   ./install.sh            — установить
#   ./install.sh --uninstall — удалить
set -euo pipefail
# Русская система — сообщения по-русски, любая другая — по-английски.
say() { if [[ "${LANGUAGE:-${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}}" == ru* ]]; then echo "$1"; else echo "$2"; fi; }
here="$(cd "$(dirname "$0")" && pwd)"
bin="$HOME/.local/bin"; apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"

# Обновить кэши меню и значков. Без этого GTK, у которого в ~/.local/share/icons/hicolor
# уже есть icon-theme.cache (его создают другие программы), не увидит новый значок
# и покажет стандартную шестерёнку; KDE берёт меню из своего кэша sycoca.
refresh() {
  local hicolor="${icons%/256x256/apps}"
  touch "$hicolor" 2>/dev/null || true
  command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -f -t "$hicolor" 2>/dev/null || true
  command -v update-desktop-database >/dev/null && update-desktop-database -q "$apps" 2>/dev/null || true
  for k in kbuildsycoca6 kbuildsycoca5; do
    if command -v "$k" >/dev/null; then "$k" --noincremental >/dev/null 2>&1 || true; break; fi
  done
}

if [[ "${1:-}" == "--uninstall" ]]; then
  "$bin/pometka" --quit-tray 2>/dev/null || true
  rm -f "$bin/pometka" "$apps/pometka.desktop" "$icons/pometka.png" "$autostart/pometka-tray.desktop"
  refresh
  say "Pometka удалена." "Pometka is removed."
  exit 0
fi

mkdir -p "$bin" "$apps" "$icons"
install -m 755 "$here/pometka" "$bin/pometka"
install -m 644 "$here/pometka.png" "$icons/pometka.png"
sed "s|^Exec=pometka|Exec=$bin/pometka|" "$here/pometka.desktop" > "$apps/pometka.desktop"
refresh

if [[ "${XDG_SESSION_TYPE:-}" == "wayland" ]]; then
  say "Pometka установлена в $bin." "Pometka is installed in $bin."
  say "Wayland: назначьте клавише Print Screen команду «$bin/pometka» в настройках клавиатуры" \
      "Wayland: assign the Print Screen key to the command “$bin/pometka” in the keyboard settings"
  say "(GNOME: Параметры → Клавиатура → Комбинации клавиш; KDE: Параметры → Комбинации клавиш)." \
      "(GNOME: Settings → Keyboard → View and Customize Shortcuts; KDE: System Settings → Keyboard → Shortcuts)."
  say "В GNOME сначала освободите клавишу от встроенного снимка экрана:" \
      "On GNOME, first free the key from the built-in screenshot tool:"
  echo "  gsettings set org.gnome.shell.keybindings show-screenshot-ui \"[]\""
  say "Запись видео — команда «$bin/pometka --record»: ей тоже назначьте клавишу, она же останавливает запись." \
      "Video recording is the command “$bin/pometka --record”: give it a key too, the same key stops the recording."
  # Чего не хватает, скажет сама программа при первой записи; здесь — подсказка заранее.
  if ! command -v gst-inspect-1.0 >/dev/null || ! gst-inspect-1.0 --exists pipewiresrc 2>/dev/null; then
    say "Для записи видео нужен GStreamer с модулем PipeWire, команды установки — в README." \
        "Video recording needs GStreamer with the PipeWire module, see the README for the install commands."
  fi
else
  mkdir -p "$autostart"
  cat > "$autostart/pometka-tray.desktop" <<EOD
[Desktop Entry]
Type=Application
Name=Pometka (Print Screen)
Exec=$bin/pometka --tray
Icon=pometka
X-GNOME-Autostart-enabled=true
NoDisplay=true
EOD
  nohup "$bin/pometka" --tray >/dev/null 2>&1 &
  say "Pometka установлена в $bin и запущена в фоне: снимок — клавиша Print Screen." \
      "Pometka is installed in $bin and runs in the background: press Print Screen to take a screenshot."
fi
