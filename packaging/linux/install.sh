#!/usr/bin/env bash
# 展開した Ligrol を ~/.local にインストールする。
#
# `~/.local/opt/ligrol` に本体を置き、`~/.local/bin/ligrol` と
# `~/.local/share/applications/com.megablacklabel.ligrol.desktop` を作る。
# アプリ内の自動更新はこのディレクトリ（実行ファイルの隣）を丸ごと置き換えるので、
# 更新後も同じ場所・同じデスクトップエントリで動き続ける。
#
# 場所を変えたいとき: LIGROL_INSTALL_DIR=/opt/ligrol ./install.sh
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
dest="${LIGROL_INSTALL_DIR:-$HOME/.local/opt/ligrol}"
bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"

mkdir -p "$dest" "$bin_dir" "$data_home/applications" \
  "$data_home/icons/hicolor/256x256/apps"

# 展開先とインストール先が同じならコピーしない（同じファイルへの cp で落ちるため）。
if [ "$(realpath "$here")" != "$(realpath "$dest")" ]; then
  cp -a "$here/." "$dest/"
fi
chmod +x "$dest/ligrol" "$dest/ligrol-mcp"

ln -sf "$dest/ligrol" "$bin_dir/ligrol"
ln -sf "$dest/ligrol-mcp" "$bin_dir/ligrol-mcp"
install -m644 "$dest/ligrol.png" \
  "$data_home/icons/hicolor/256x256/apps/ligrol.png"

cat > "$data_home/applications/com.megablacklabel.ligrol.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Ligrol
Comment=購入した電子書籍の同人誌を読むビューアー
Exec="$dest/ligrol" %U
Icon=ligrol
Terminal=false
Categories=Graphics;Viewer;
MimeType=application/pdf;application/epub+zip;application/zip;
StartupWMClass=com.megablacklabel.ligrol
Keywords=ebook;pdf;epub;manga;doujinshi;
DESKTOP
chmod 644 "$data_home/applications/com.megablacklabel.ligrol.desktop"

# 任意のキャッシュ更新（無い環境では黙って飛ばす）。
command -v update-desktop-database >/dev/null 2>&1 \
  && update-desktop-database "$data_home/applications" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 \
  && gtk-update-icon-cache -q "$data_home/icons/hicolor" >/dev/null 2>&1 || true

echo "インストールしました: $dest"
echo "コマンド: $bin_dir/ligrol"
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) echo "注意: $bin_dir が PATH にありません。シェルの設定に追加してください。" ;;
esac
