# Linux（Ubuntu / Arch・Omarchy）での動作と配布

対象: **Ubuntu 22.04 / 24.04（x86_64）** と **Arch Linux / Omarchy（Hyprland, Wayland）**。
配布物は `ligrol-x.y.z-x86_64-linux.tar.gz`（実行ファイル + `libpdfium.so` + インストーラー）。

> Linux は macOS / Windows と違い、GUI と WebView を**システムライブラリへ動的リンク**する。
> アプリ単体には GTK / WebKitGTK / Vulkan は入っていないので、下記の実行時依存が必要。

---

## 1. インストール

### 1.1 tar.gz（Ubuntu / どのディストロでも可）

```sh
tar -xzf ligrol-x.y.z-x86_64-linux.tar.gz
cd ligrol
./install.sh
```

`install.sh` は次を行う（`LIGROL_INSTALL_DIR` で変更可）:

- 本体を `~/.local/opt/ligrol/` にコピー
- `~/.local/bin/ligrol` / `~/.local/bin/ligrol-mcp` に symlink
- `~/.local/share/applications/com.megablacklabel.ligrol.desktop`（Exec は絶対パス）
- `~/.local/share/icons/hicolor/256x256/apps/ligrol.png`

`~/.local/bin` が PATH に無ければ追加する。
`install.sh` を使わず、展開したディレクトリの `ligrol` を直接実行してもよい
（`libpdfium.so` は実行ファイルと同じディレクトリに置いたままにする）。

### 1.2 Arch / Omarchy（PKGBUILD）

GitHub Release に `PKGBUILD`（`ligrol-bin`）が添付されている。

```sh
# 同じディレクトリに PKGBUILD を置いて
makepkg -si
```

`PKGBUILD` はリリースの tar.gz を URL から取得し、`/usr/lib/ligrol` に配置、
`/usr/bin/ligrol[ -mcp]`・デスクトップエントリ・アイコン・ライセンスを入れる。
pacman 管理になるので、アプリ内の自動更新は無効になり「`sudo pacman -Syu` で更新」の案内に切り替わる。

---

## 2. 実行時依存

### Ubuntu 22.04 / 24.04

```sh
sudo apt install \
  libwebkit2gtk-4.1-0 libjavascriptcoregtk-4.1-0 libsoup-3.0-0 \
  libgtk-3-0 libxkbcommon0 libwayland-client0 libx11-6 libxcb1 \
  libfontconfig1 libfreetype6 libvulkan1 libegl1 libgl1 \
  xdg-utils gnome-keyring
```

Ubuntu 24.04 では GTK3 のパッケージ名が `libgtk-3-0t64` になる（`apt` が解決する）。
デスクトップ環境（GNOME）を普通に使っていれば大半は入っている。
**WebKitGTK 4.1 だけは入っていないことがある**（ログイン画面に必要）。

### Arch Linux / Omarchy

```sh
sudo pacman -S --needed \
  webkit2gtk-4.1 gtk3 libsoup3 libxkbcommon wayland libx11 libxcb \
  fontconfig freetype2 vulkan-icd-loader xdg-utils libsecret gnome-keyring
```

Omarchy のベースには `gtk3` / `fontconfig` / `libsecret` / `gnome-keyring` /
Wayland 関連が入っている。不足しがちなのは **`webkit2gtk-4.1`** と
**`vulkan-icd-loader`**（GPU ドライバーが提供する場合は不要）。

GPU が Vulkan を出せないと起動時に描画できない。確認:

```sh
vulkaninfo --summary
```

ソフトウェア描画で試す場合（VM など）:

```sh
sudo pacman -S mesa-vulkan-drivers   # Arch
sudo apt install mesa-vulkan-drivers # Ubuntu
```

---

## 3. 秘密情報（セッション Cookie / DB 鍵）と keyring

Ligrol はログインセッションと暗号鍵を **Secret Service（`org.freedesktop.secrets`）**
に保存する。

- **Ubuntu（GNOME）**: `gnome-keyring` が既定で動く。追加設定は不要。
- **Arch / Omarchy（Hyprland）**: `gnome-keyring` は入っているが、ログイン後に
  ロック解除が必要な場合がある。初回はターミナルで一度作成・解錠しておくとよい:

  ```sh
  # 動作確認（値の保存と読み出し）
  secret-tool store --label='ligrol test' ligrol test
  secret-tool lookup ligrol test
  ```

  プロンプトが出ない／失敗する場合:

  ```sh
  systemctl --user status gnome-keyring-daemon.service
  # 動いていなければ
  systemctl --user start gnome-keyring-daemon.service
  ```

  D-Bus 経由で自動起動しない環境では、Hyprland の autostart に
  `gnome-keyring-daemon --start --components=secrets` を追加する。

Secret Service が無いと、ログイン（Cookie の保存）や取り込み（DB 鍵の作成）が失敗する。
起動・閲覧だけなら鍵が要らない本は開ける。

---

## 4. 画面まわりの注意（Wayland / NVIDIA / WebKit）

- Wayland（Hyprland）と X11（XWayland）の両方で動く。ウィンドウの `app_id` /
  `WM_CLASS` は `com.megablacklabel.ligrol` で、デスクトップエントリと一致させている。
  タイトルバーはアプリが描くため、Linux ではクライアント側装飾を要求する。
  コンポジターの無い X11 ではサーバー側装飾へフォールバックし、WM のタイトルバーと
  二重に見えることがある（Ubuntu GNOME / Omarchy の Hyprland はコンポジターありで問題なし）。
- **ログイン画面（技術書典 / BOOTH / FANZA / DLsite / Google）が真っ白・落ちる場合**は
  WebKitGTK の DMABUF / 合成を無効にして起動する:

  ```sh
  WEBKIT_DISABLE_DMABUF_RENDERER=1 ligrol
  # それでも駄目なら
  WEBKIT_DISABLE_COMPOSITING_MODE=1 ligrol
  ```

  NVIDIA の proprietory ドライバーや仮想マシンで起こりやすい。
- 高 DPI の拡大率は Hyprland / GNOME の設定に従う。極端な小数倍率で文字がぼやける場合は
  `GDK_SCALE` ではなく Wayland 側のスケール設定を調整する。

---

## 5. 自動更新

- **tar.gz を `install.sh` で入れた場合**: アプリ内の更新（GitHub Releases の
  `ligrol-*-linux.tar.gz`、SHA256 + minisign）が実行ファイルのディレクトリごと置き換える。
  再起動すると新しい版になる。
- **pacman（PKGBUILD）で入れた場合**: pacman 管理と判定され、自己更新は行わない。
  `sudo pacman -Syu` で更新する（AUR / ローカル PKGBUILD の版を上げる）。

---

## 6. ソースからビルド（開発者向け）

```sh
# Ubuntu 22.04/24.04: ビルド依存
sudo apt install build-essential pkg-config \
  libfontconfig1-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libx11-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libvulkan-dev libgl1-mesa-dev libegl1-mesa-dev libgtk-3-dev \
  libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev libssl-dev

# Arch
sudo pacman -S --needed base-devel pkgconf webkit2gtk-4.1 gtk3 libsoup3 \
  libxkbcommon wayland libx11 libxcb fontconfig freetype2 vulkan-icd-loader

# PDFium（実行時ロード。crates/core/ に libpdfium.so を置く）
bash scripts/fetch-pdfium.sh

cargo build --release -p ligrol -p ligrol-mcp
cargo test -p nartik -p ligrol-core
```

CI（`.github/workflows/ci.yml` の `linux-build`）が **Ubuntu 22.04 でアプリ本体のビルド・
clippy・アプリテスト・配布 tar.gz のレイアウト・`ldd`（未解決ライブラリが無いこと）** を検証する。
配布物の作成は `scripts/package-linux.sh <version> <profile-dir> <arch>` に共通化しており、
リリースワークフローも同じスクリプトを使う。配布ビルドは Ubuntu 22.04 で行い、
古めの glibc に合わせている（Ubuntu 24.04 / Arch で動く）。

---

## 7. リリース前の実機チェックリスト

- [ ] 起動して本棚が描画される（Vulkan / Wayland・X11）
- [ ] ローカルの PDF 本を開いてページが描画される（`libpdfium.so`）
- [ ] ストアのログイン WebView が表示される（WebKitGTK 4.1）
- [ ] 同期・取り込み・Google ログインが動く（Secret Service / keyring）
- [ ] tar.gz 版の自動更新（minisign 検証つき）が通る
- [ ] PKGBUILD で入れた版が pacman 管理として扱われる
- [ ] `ligrol-mcp` を MCP クライアントから起動できる
