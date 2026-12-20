#!/usr/bin/env bash
# Собирает dist/pometka-<версия>-linux-x86_64.tar.gz: программа, ярлык, значок и install.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build --release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1 | tr -d '')
name="pometka-$version-linux-x86_64"
stage="dist/$name"
rm -rf "$stage" && mkdir -p "$stage"
cp target/release/pometka "$stage/"
./target/release/pometka --write-icon "$stage/pometka.png"
cp scripts/linux/pometka.desktop scripts/linux/install.sh LICENSE README.md README.en.md THIRD-PARTY-LICENSES.txt "$stage/" 2>/dev/null || true
chmod +x "$stage/install.sh" "$stage/pometka"
tar -C dist -czf "dist/$name.tar.gz" "$name"
echo "dist/$name.tar.gz"
