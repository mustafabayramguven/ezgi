#!/bin/sh
# Puts ezgi into ~/.local: no root, nothing else is touched. Remove: delete the three files below.
set -eu
repo=shabyous/ezgi
arch=$(uname -m)
case $arch in
    x86_64 | aarch64) ;;
    *) echo "ezgi: no build for $arch, use: cargo install --git https://github.com/$repo" >&2; exit 1 ;;
esac
url=https://github.com/$repo/releases/latest/download
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
get() { if command -v curl >/dev/null; then curl -fsSLO "$url/$1"; else wget -q "$url/$1"; fi; }
get "ezgi-$arch.tar.gz"
get "sha256-$arch.txt"
grep " ezgi-$arch.tar.gz\$" "sha256-$arch.txt" | sha256sum -c - >/dev/null
tar xzf "ezgi-$arch.tar.gz"
data=${XDG_DATA_HOME:-$HOME/.local/share}
install -Dm755 "ezgi-$arch/ezgi" "$HOME/.local/bin/ezgi"
install -Dm644 "ezgi-$arch/ezgi.desktop" "$data/applications/ezgi.desktop"
install -Dm644 "ezgi-$arch/ezgi.svg" "$data/icons/hicolor/scalable/apps/ezgi.svg"
echo "ezgi: $("$HOME/.local/bin/ezgi" --version) -> ~/.local/bin/ezgi"
case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) echo "Add ~/.local/bin to your PATH." ;; esac
