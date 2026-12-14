#!/usr/bin/env bash
# Pre-fetch the pinned cloudflared assets into vendor/cloudflared/.
#
#   scripts/fetch-cloudflared.sh          # the current platform
#   scripts/fetch-cloudflared.sh --all    # every asset cfp can embed
#
# The build script (crates/cloudpipe/build.rs) uses this cache before
# trying the network, so running this once makes offline builds possible.
# Every downloaded asset is verified against the SHA-256 table in
# crates/cloudpipe-sdk/src/binary.rs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/crates/cloudpipe-sdk/src/binary.rs"
DEST="$ROOT/vendor/cloudflared"
BASE="https://github.com/cloudflare/cloudflared/releases/download"
PROXY="${CFP_GITHUB_PROXY-https://v4.gh-proxy.org/}"
PROXY="${PROXY%/}"

[ -f "$SRC" ] || { echo "cannot find $SRC" >&2; exit 1; }

VERSION="$(sed -n 's/^pub const CLOUDFLARED_VERSION: &str = "\(.*\)";$/\1/p' "$SRC")"
[ -n "$VERSION" ] || { echo "cannot parse CLOUDFLARED_VERSION" >&2; exit 1; }

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

pinned_digest() {
  # Asset names also appear in ALL_ASSETS; only the ASSET_SHA256 table has
  # the digest that follows them.
  awk -v asset="$1" '
    /^const ASSET_SHA256/ { in_table = 1 }
    in_table && $0 ~ "\"" asset "\"," { found = 1; next }
    in_table && found && /"[0-9a-f]{64}",/ {
      gsub(/^[[:space:]]*"|",$/, "")
      print
      exit
    }
  ' "$SRC"
}

current_asset() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    MINGW*|MSYS*|CYGWIN*) echo "cloudflared-windows-amd64.exe" ;;
    Darwin)
      case "$arch" in
        arm64|aarch64) echo "cloudflared-darwin-arm64.tgz" ;;
        x86_64) echo "cloudflared-darwin-amd64.tgz" ;;
        *) return 1 ;;
      esac
      ;;
    Linux)
      case "$arch" in
        x86_64|amd64) echo "cloudflared-linux-amd64" ;;
        aarch64|arm64) echo "cloudflared-linux-arm64" ;;
        armv7l|armv7*) echo "cloudflared-linux-arm" ;;
        *) return 1 ;;
      esac
      ;;
    *) return 1 ;;
  esac
}

if [ "${1:-}" = "--all" ]; then
  ASSETS="$(sed -n '/^pub const ALL_ASSETS/,/^];$/p' "$SRC" \
    | sed -n 's/^[[:space:]]*"\(cloudflared[^"]*\)",$/\1/p')"
else
  ASSETS="$(current_asset)" || {
    echo "unsupported platform: $(uname -s) $(uname -m); pass --all to fetch everything" >&2
    exit 1
  }
fi

mkdir -p "$DEST"
for asset in $ASSETS; do
  expected="$(pinned_digest "$asset")"
  [ -n "$expected" ] || { echo "no pinned digest for $asset" >&2; exit 1; }

  dest="$DEST/$asset"
  if [ -f "$dest" ] && [ "$(sha256 "$dest")" = "$expected" ]; then
    echo "ok: $asset (cached)"
    continue
  fi

  tmp="$dest.part"
  ok=0
  # Official URL first: the pinned digests are the bytes GitHub serves, so a
  # mirror is only a fallback and its bytes are cross-checked by the digest.
  for url in "$BASE/$VERSION/$asset" ${PROXY:+"$PROXY/$BASE/$VERSION/$asset"}; do
    echo "fetching $url"
    if [ "$url" != "$BASE/$VERSION/$asset" ]; then
      echo "warning: $asset is coming from the mirror $PROXY" >&2
    fi
    if curl -fsSL --retry 3 --retry-all-errors --connect-timeout 30 \
      --max-time 900 -o "$tmp" "$url"; then
      actual="$(sha256 "$tmp")"
      if [ "$actual" = "$expected" ]; then
        mv "$tmp" "$dest"
        ok=1
        break
      fi
      echo "checksum mismatch for $asset from $url (expected $expected, got $actual)" >&2
    fi
  done
  rm -f "$tmp"
  [ "$ok" = 1 ] || { echo "failed to fetch $asset" >&2; exit 1; }
  echo "ok: $asset"
done
