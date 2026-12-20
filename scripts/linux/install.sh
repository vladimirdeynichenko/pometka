#!/usr/bin/env bash
# Устанавливает Pometka для текущего пользователя в ~/.local (права root не нужны).
#   ./install.sh            — установить
#   ./install.sh --uninstall — удалить
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
bin="$HOME/.local/bin"; apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"

if [[ "${1:-}" == "--uninstall" ]]; then
  "$bin/pometka" --quit-tray 2>/dev/null || true
  rm -f "$bin/pometka" "$apps/pometka.desktop" "$icons/pometka.png" "$autostart/pometka-tray.desktop"
  echo "Pometka удалена."
  exit 0
fi

mkdir -p "$bin" "$apps" "$icons"
install -m 755 "$here/pometka" "$bin/pometka"
install -m 644 "$here/pometka.png" "$icons/pometka.png"
sed "s|^Exec=pometka|Exec=$bin/pometka|" "$here/pometka.desktop" > "$apps/pometka.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$apps" 2>/dev/null || true

if [[ "${XDG_SESSION_TYPE:-}" == "wayland" ]]; then
  echo "Pometka установлена в $bin."
  echo "Wayland: назначьте клавише Print Screen команду «$bin/pometka» в настройках клавиатуры"
  echo "(GNOME: Параметры → Клавиатура → Комбинации клавиш; KDE: Параметры → Комбинации клавиш)."
else
  mkdir -p "$autostart"
  cat > "$autostart/pometka-tray.desktop" <<EOD
[Desktop Entry]
Type=Application
Name=Pometka (Print Screen)
Exec=$bin/pometka --tray
X-GNOME-Autostart-enabled=true
NoDisplay=true
EOD
  nohup "$bin/pometka" --tray >/dev/null 2>&1 &
  echo "Pometka установлена в $bin и запущена в фоне: снимок — клавиша Print Screen."
fi
