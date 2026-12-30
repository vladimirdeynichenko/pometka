#!/usr/bin/env bash
# Запись видео на Wayland настоящей программой в настоящем GNOME без экрана (виртуальный монитор).
#   bash scripts/linux/check-wayland.sh target/release/pometka
# Свой звуковой сервер: «звук компьютера» — тон 440 Гц, «микрофон» — 1500 Гц. Ваш экран и звук не участвуют.
# Нужны gnome-shell, xdg-desktop-portal-gnome, pipewire-pulse, wireplumber, ffmpeg и модули GStreamer
# (список пакетов — в .github/workflows/ci.yml).
set -euo pipefail

if [[ "${2:-}" != inside ]]; then
  exe=$(realpath "$1")
  dir=$(mktemp -d); mkdir -m 700 "$dir/run"; mkdir "$dir/cfg" "$dir/data" "$dir/pometka" "$dir/video"
  unset DISPLAY WAYLAND_DISPLAY PULSE_SERVER
  export XDG_RUNTIME_DIR=$dir/run XDG_CONFIG_HOME=$dir/cfg XDG_DATA_HOME=$dir/data XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=wayland
  export GSETTINGS_BACKEND=keyfile LIBGL_ALWAYS_SOFTWARE=1 POMETKA_CONFIG_DIR=$dir/pometka W=$dir
  if timeout 100 dbus-run-session -- bash "$0" "$exe" inside 2>"$dir/log"; then rm -rf "$dir" 2>/dev/null || true; exit 0; fi
  echo "ОШИБКА. Журналы:"; tail -n 25 "$dir/log" "$dir"/*.txt; exit 1
fi

exe=$1
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
pipewire & sleep 0.5; wireplumber & pipewire-pulse & sleep 1.5
pactl load-module module-null-sink sink_name=out >/dev/null
pactl load-module module-null-sink sink_name=voice >/dev/null
pactl set-default-sink out; pactl set-default-source voice.monitor
gst-launch-1.0 -q audiotestsrc freq=440 volume=0.3 ! pulsesink device=out &
gst-launch-1.0 -q audiotestsrc freq=1500 volume=0.3 ! pulsesink device=voice &
gsettings set org.gnome.desktop.interface enable-hot-corners false
gnome-shell --headless --no-x11 --virtual-monitor 1280x720 --unsafe-mode >"$W/shell.txt" 2>&1 &
for _ in $(seq 40); do sleep 0.5; [[ -S $XDG_RUNTIME_DIR/wayland-0 ]] && break; done
export WAYLAND_DISPLAY=wayland-0; dbus-update-activation-environment --all; sleep 2

js() { gdbus call --session -d org.gnome.Shell -o /org/gnome/Shell -m org.gnome.Shell.Eval "$1"; }
js 'const C = imports.gi.Clutter; global.mouse = global.stage.context.get_backend().get_default_seat().create_virtual_device(C.InputDeviceType.POINTER_DEVICE); Main.overview.hide(); 1' >/dev/null
click() {
  for _ in 1 2; do js "global.mouse.notify_absolute_motion(0, $1, $2)" >/dev/null; sleep 0.2; done
  js 'global.mouse.notify_button(0, 1, 1)' >/dev/null; sleep 0.1; js 'global.mouse.notify_button(0, 1, 0)' >/dev/null
}
fail() { echo "НЕ ПРОШЛО: $*"; exit 1; }
window() { # дождаться окна с таким заголовком
  for _ in $(seq 30); do sleep 0.3; [[ $(js 'global.get_window_actors().map(a => a.meta_window.title).join()') == *"$1"* ]] && return; done
  fail "не открылось окно «$1»"
}

# record ЗВУК МИКРОФОН ОСТАНОВКА СПОСОБ — записать и проверить файл. Способ: button — кнопкой после выделения
# на обычном снимке, last — --record с запомненной областью, new — с новой, screen — весь экран
record() {
  rm -f "$W"/video/*
  printf 'lang=ru\nvideo_folder=%s/video\nsound=%s\nmic=%s\n' "$W" "$1" "$2" >"$W/pometka/settings.ini"
  local size=640,360
  if [[ $4 == button ]]; then
    POMETKA_SCRIPT="$W/x.png|wait=1;drag=200,150,840,510;wait=0.3;record" "$exe" 2>"$W/pometka.txt" &
  elif [[ $4 == new ]]; then
    size=320,200
    "$exe" --record --new-area 2>"$W/pometka.txt" &
    window "1280×720"; sleep 0.7
    # Выделить мышью: окно выбора — отдельный процесс.
    js 'global.mouse.notify_absolute_motion(0, 100, 100); global.mouse.notify_button(0, 1, 1)' >/dev/null; sleep 0.2
    for p in "200, 200" "420, 300"; do js "global.mouse.notify_absolute_motion(0, $p)" >/dev/null; sleep 0.1; done
    js 'global.mouse.notify_button(0, 1, 0)' >/dev/null
  elif [[ $4 == screen ]]; then
    size=1280,720
    "$exe" --record-screen 2>"$W/pometka.txt" &
  else
    "$exe" --record 2>"$W/pometka.txt" &
  fi
  # Экран спрашивают один раз, дальше выбор запомнен.
  if [[ ! -s $W/pometka/screencast-token ]]; then window "Share Screen"; sleep 1; click 922 149; fi
  window "Pometka — запись"; sleep 0.5
  "$exe" --record; sleep 5
  if [[ $3 == icon ]]; then click 1156 16; else "$exe" --record; fi
  for _ in $(seq 30); do sleep 0.2; grep -q 'pometka: видео' "$W/pometka.txt" && break; done
  pkill -f "^$exe" || fail "программа вышла раньше времени"
  f=$(ls "$W"/video/*.mp4) || fail "нет файла"
  [[ $(ffprobe -v error -select_streams v -show_entries stream=codec_name,width,height -of csv=p=0 "$f") == "h264,$size" ]] || fail "не то видео"
  ffprobe -v error -show_entries format=duration -of csv=p=0 "$f" | awk '{exit !($1 > 3 && $1 < 7)}' || fail "не та длительность"
  tone 440 "$1"; tone 1500 "$2"
  echo "Записано: звук компьютера $1, микрофон $2, остановка $3, $4"
}
tone() { # тон слышен, когда источник включён, и не слышен, когда выключен
  local v
  v=$({ ffmpeg -hide_banner -i "$f" -af "bandpass=f=$1:width_type=h:w=40,volumedetect" -vn -f null - 2>&1 || true; } | sed -n 's/.*mean_volume: \(.*\) dB/\1/p')
  awk -v v="${v:--99}" -v on="$2" 'BEGIN {exit !(on ? v > -30 : v < -40)}' || fail "тон $1 Гц: ${v:-нет звука} дБ, включён: $2"
}
# Снимок экрана без вопроса, как после ответа «Разрешить».
store=org.freedesktop.impl.portal.PermissionStore
gdbus call --session -d $store -o /org/freedesktop/impl/portal/PermissionStore -m $store.SetPermission screenshot true screenshot "" "['yes']" >/dev/null
record 1 1 key button
record 1 0 icon last
record 0 1 key new
record 0 0 key screen
