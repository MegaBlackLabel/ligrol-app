#!/usr/bin/env bash
# Linux の配布 tar.gz（ligrol/ 1 ディレクトリ）を作る。
#
#   scripts/package-linux.sh <version> <profile-dir> <arch>
#   例: scripts/package-linux.sh 0.3.13 target/x86_64-unknown-linux-gnu/release x86_64
#
# profile-dir は `ligrol` / `ligrol-mcp` が置かれたディレクトリ（release.yml からは
# target/<triple>/release、CI のレイアウト確認からは target/debug を渡す）。
# PDFium は `crates/core/libpdfium.so`（scripts/fetch-pdfium.sh が置く）。
set -euo pipefail

version="${1:?version}"
profile_dir="${2:?profile-dir}"
arch="${3:?arch}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

test -x "$profile_dir/ligrol"
test -x "$profile_dir/ligrol-mcp"
test -f crates/core/libpdfium.so

stage="$profile_dir/dist/ligrol"
rm -rf "$profile_dir/dist"
mkdir -p "$stage"
cp "$profile_dir/ligrol" "$stage/ligrol"
cp "$profile_dir/ligrol-mcp" "$stage/ligrol-mcp"
cp crates/core/libpdfium.so "$stage/libpdfium.so"
# 配布物を小さくする（署名の無い Linux では strip しても壊れない）。
strip "$stage/ligrol" "$stage/ligrol-mcp"
chmod 755 "$stage/ligrol" "$stage/ligrol-mcp"

# ライセンス・案内・デスクトップ統合（install.sh は絶対パスで Exec を書き出す）。
cp AI_GUIDE.md LICENSE "$stage/"
cp crates/app/assets/third-party/lucide-LICENSE.txt "$stage/"
cp crates/app/assets/third-party/pdfium-LICENSE.txt "$stage/"
cp crates/app/assets/app-icon/icon_256.png "$stage/ligrol.png"
cp packaging/linux/install.sh "$stage/install.sh"
cp packaging/linux/ligrol.desktop "$stage/com.megablacklabel.ligrol.desktop"
chmod 755 "$stage/install.sh"

# 更新フィード（`linux` + `.tar.gz`）が選ぶ名前。中身は `ligrol/` 1 ディレクトリ。
tar -C "$profile_dir/dist" -czf "ligrol-${version}-${arch}-linux.tar.gz" ligrol
echo "created ligrol-${version}-${arch}-linux.tar.gz"
