#!/usr/bin/env bash
# Обновляет THIRD-PARTY-LICENSES.txt: cargo install cargo-about --features cli
set -euo pipefail
cd "$(dirname "$0")/.."
cargo about generate about.hbs -o THIRD-PARTY-LICENSES.txt
# cargo-about не знает текст Ubuntu Font Licence (шрифт Ubuntu внутри egui) — добавляем из пакета.
ufl=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/epaint_default_fonts-*/fonts/UFL.txt 2>/dev/null | tail -1)
if [[ -n "$ufl" ]]; then
  {
    echo "------------------------------------------------------------------------------"
    echo "Ubuntu Font Licence 1.0 — epaint_default_fonts (Ubuntu-Light.ttf)"
    echo "------------------------------------------------------------------------------"
    echo
    cat "$ufl"
  } >> THIRD-PARTY-LICENSES.txt
fi
