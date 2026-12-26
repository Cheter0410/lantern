#!/bin/bash
# Builds Lantern for Linux and Windows on one Linux PC:
#   dist/lantern-<v>-linux-x86_64.tar.gz   portable Linux program
#   dist/Lantern-Setup-<v>.exe             Windows installer (Inno Setup under Wine)
# The list of what belongs to this build: dist/files-linux-pc.txt (release.sh
# uploads exactly these). Nothing is done twice: tests once per commit,
# packages only when the program changed. SKIP_WINDOWS=1 skips Windows.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=../scripts/ui.sh
. scripts/ui.sh
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
mkdir -p dist target
FILES=()
ui_header "Lantern $V" "Linux + Windows bauen"

key=""
[ -z "$(git status --porcelain --untracked-files=no 2>/dev/null)" ] && key=$(git rev-parse HEAD 2>/dev/null || true)
if [ -n "$key" ] && [ -f "target/.tested/$key" ]; then
  ui_skip "Tests" "für diesen Stand schon bestanden"
else
  ui_run "Tests" cargo test --locked
  [ -n "$key" ] && mkdir -p target/.tested && touch "target/.tested/$key"
fi

# Linux: built against an old glibc (cargo-zigbuild), so the program also runs on
# distributions older than this Arch PC (Ubuntu from 20.04 on). A plain cargo build links
# against the newest glibc here, and the result refuses to start anywhere older.
GLIBC_MIN=${GLIBC_MIN:-2.31}
LINUX_OUT=target/x86_64-unknown-linux-gnu/release
# libasound of this PC wants a newer glibc than GLIBC_MIN; that is fine, the user's own libasound is loaded.
# glibc_check below makes sure that the program itself needs nothing newer.
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-Wl,--allow-shlib-undefined"
ui_run "Linux-Programm (glibc $GLIBC_MIN)" cargo zigbuild --release --locked --target "x86_64-unknown-linux-gnu.$GLIBC_MIN"
glibc_check() {
  local newest f
  for f in "$@"; do
    newest=$(objdump -T "$f" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -n 1)
    [ "$(printf '%s\n%s\n' "$newest" "$GLIBC_MIN" | sort -V | tail -n 1)" = "$GLIBC_MIN" ] ||
      { echo "$f needs glibc $newest, allowed is $GLIBC_MIN"; return 1; }
  done
}
BIN=$LINUX_OUT/lantern
ui_run "Linux-Programm läuft ab glibc $GLIBC_MIN" glibc_check "$BIN"
ui_run "FFmpeg für Linux" packaging/fetch-ffmpeg.sh linux-x86_64 target/ffmpeg/linux-out
KEY="$V-$(ui_fingerprint "$BIN" target/ffmpeg/linux-out/ffmpeg)"
NAME="lantern-$V-linux-x86_64"
TAR="dist/$NAME.tar.gz"
make_tar() {
  rm -rf "dist/$NAME" && mkdir -p "dist/$NAME"
  cp "$BIN" README.md NOTICE packaging/linux/lantern.desktop "dist/$NAME/"
  cp target/ffmpeg/linux-out/ffmpeg target/ffmpeg/linux-out/FFMPEG.txt "dist/$NAME/"
  cp assets/icon.png "dist/$NAME/lantern.png"
  tar -C dist -czf "$TAR" "$NAME" && rm -rf "dist/$NAME"
}
if ui_fresh "$TAR" "$KEY"; then ui_skip "Linux-Archiv" "unverändert"; else
  ui_run "Linux-Archiv" make_tar && ui_made "$TAR" "$KEY"
fi
FILES+=("$TAR")

if [ -z "${SKIP_WINDOWS:-}" ]; then
  ui_run "Windows-Programm" cargo build --release --locked --target x86_64-pc-windows-gnu
  EXE=target/x86_64-pc-windows-gnu/release/lantern.exe
  ui_run "FFmpeg für Windows" packaging/fetch-ffmpeg.sh windows-x86_64 target/ffmpeg/windows-out
  WKEY="$V-$(ui_fingerprint "$EXE" target/ffmpeg/windows-out/ffmpeg.exe)"
  ISCC="${ISCC:-$HOME/.wine/drive_c/InnoSetup/ISCC.exe}"
  WINE=$(command -v wine || command -v wine64 || true)
  export WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
  SETUP="dist/Lantern-Setup-$V.exe"
  make_setup() {
    rm -rf stage && mkdir -p stage && cp "$EXE" README.md NOTICE stage/
    cp target/ffmpeg/windows-out/ffmpeg.exe target/ffmpeg/windows-out/FFMPEG.txt stage/
    "$WINE" "$ISCC" "/DAppVersion=$V" "Z:$(pwd)/packaging/windows/lantern.iss"
    rm -rf stage
  }
  if [ -n "$WINE" ] && [ -f "$ISCC" ]; then
    if ui_fresh "$SETUP" "$WKEY"; then ui_skip "Windows-Installer" "unverändert"; else
      ui_run "Windows-Installer" make_setup && ui_made "$SETUP" "$WKEY"
    fi
    FILES+=("$SETUP")
  else
    ui_warn "Windows-Installer übersprungen: Wine oder Inno Setup fehlt (release.sh richtet beides ein)"
  fi
fi

{ echo "$V"; printf '%s\n' "${FILES[@]}"; } > dist/files-linux-pc.txt
ui_done
