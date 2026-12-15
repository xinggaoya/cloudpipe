#!/usr/bin/env bash
# Install the latest cfp release into a per-user directory and add it to PATH.
#
# Recommended:
#   curl -fsSL https://raw.githubusercontent.com/xinggaoya/cloudpipe/main/scripts/install.sh | bash
#
# Options (pass after `bash -s --` when piping):
#   --version <tag>    Release tag to install (default: latest, e.g. v0.3.3)
#   --dir <path>       Install directory (default: $XDG_BIN_HOME or ~/.local/bin)
#   --mirror <url>     GitHub mirror prefix for the binary (default: $CFP_GITHUB_PROXY)
#   --no-modify-path   Do not edit shell startup files
#   -h, --help         Show this help
#
# Environment overrides:
#   CFP_INSTALL_DIR, CFP_GITHUB_PROXY, CFP_INSTALL_OS, CFP_INSTALL_ARCH
set -euo pipefail

REPO="xinggaoya/cloudpipe"

VERSION="${CFP_VERSION:-latest}"
INSTALL_DIR="${CFP_INSTALL_DIR:-${XDG_BIN_HOME:-$HOME/.local/bin}}"
MIRROR="${CFP_GITHUB_PROXY:-}"
MODIFY_PATH=1

usage() {
  cat <<'EOF'
Install the latest cfp release into a per-user directory and add it to PATH.

Usage:
  curl -fsSL https://raw.githubusercontent.com/xinggaoya/cloudpipe/main/scripts/install.sh | bash

Options (pass after `bash -s --` when piping):
  --version <tag>    Release tag to install (default: latest, e.g. v0.3.3)
  --dir <path>       Install directory (default: $XDG_BIN_HOME or ~/.local/bin)
  --mirror <url>     GitHub mirror prefix for the binary (default: $CFP_GITHUB_PROXY)
  --no-modify-path   Do not edit shell startup files
  -h, --help         Show this help
EOF
}

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      [ $# -ge 2 ] || die "--version needs a value"
      VERSION="$2"
      shift 2
      ;;
    --dir)
      [ $# -ge 2 ] || die "--dir needs a value"
      INSTALL_DIR="$2"
      shift 2
      ;;
    --mirror)
      [ $# -ge 2 ] || die "--mirror needs a value"
      MIRROR="$2"
      shift 2
      ;;
    --no-modify-path)
      MODIFY_PATH=0
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown option: $1 (try --help)"
      ;;
  esac
done

if [ "$VERSION" != "latest" ] && [ "${VERSION#v}" = "$VERSION" ]; then
  VERSION="v$VERSION"
fi

OS="${CFP_INSTALL_OS:-$(uname -s)}"
ARCH="${CFP_INSTALL_ARCH:-$(uname -m)}"

case "$OS" in
  Linux|linux) OS="linux" ;;
  Darwin|darwin) OS="darwin" ;;
  MINGW*|MSYS*|CYGWIN*)
    die "Windows is installed with scripts/install.ps1 (PowerShell), not this shell script"
    ;;
  *) die "unsupported operating system: $OS" ;;
esac

case "$ARCH" in
  x86_64|amd64) ARCH="amd64" ;;
  aarch64|arm64) ARCH="arm64" ;;
  *) die "unsupported architecture: $ARCH (release assets cover amd64 and arm64)" ;;
esac

ASSET="cfp-$OS-$ARCH"

if command -v curl >/dev/null 2>&1; then
  fetch() {
    curl -fsSL --retry 3 --connect-timeout 20 -o "$2" "$1"
  }
elif command -v wget >/dev/null 2>&1; then
  fetch() {
    wget -q -O "$2" "$1"
  }
else
  die "curl or wget is required"
fi

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$1" | awk '{print $NF}'
  else
    die "sha256sum, shasum, or openssl is required to verify the download"
  fi
}

if [ "$VERSION" = "latest" ]; then
  RELEASE_PATH="latest/download"
else
  RELEASE_PATH="download/$VERSION"
fi

# The checksum must come from the canonical GitHub release; only the binary
# may use a mirror. A mirror serving both would defeat verification.
CANONICAL_BASE="https://github.com/$REPO/releases/$RELEASE_PATH"
CHECKSUM_URL="$CANONICAL_BASE/SHA256SUMS"
ASSET_URL="$CANONICAL_BASE/$ASSET"
MIRROR="${MIRROR%/}"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/cfp-install.XXXXXX")"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

echo "Fetching $ASSET ($VERSION)..."
fetch "$CHECKSUM_URL" "$TMP_DIR/SHA256SUMS" \
  || die "cannot download SHA256SUMS from $CHECKSUM_URL (the checksum is never fetched through a mirror)"

if [ -n "$MIRROR" ]; then
  if ! fetch "$MIRROR/$ASSET_URL" "$TMP_DIR/$ASSET"; then
    echo "Mirror failed, retrying from github.com..." >&2
    fetch "$ASSET_URL" "$TMP_DIR/$ASSET" || die "cannot download $ASSET from $ASSET_URL"
  fi
else
  fetch "$ASSET_URL" "$TMP_DIR/$ASSET" || die "cannot download $ASSET from $ASSET_URL"
fi

EXPECTED="$(awk -v asset="$ASSET" '
  {
    name = $2
    sub(/^\*/, "", name)
    if (name == asset) { print tolower($1); exit }
  }
' "$TMP_DIR/SHA256SUMS")"
[ -n "$EXPECTED" ] || die "SHA256SUMS has no entry for $ASSET"

ACTUAL="$(sha256_of "$TMP_DIR/$ASSET" | tr 'A-F' 'a-f')"
[ "$ACTUAL" = "$EXPECTED" ] || die "checksum mismatch for $ASSET (expected $EXPECTED, got $ACTUAL)"

mkdir -p "$INSTALL_DIR"
INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd -P)"
TARGET="$INSTALL_DIR/cfp"
STAGE="$INSTALL_DIR/.cfp.tmp.$$"

cleanup_stage() {
  rm -f "$STAGE"
}
trap 'cleanup; cleanup_stage' EXIT

cp "$TMP_DIR/$ASSET" "$STAGE"
chmod 0755 "$STAGE"
mv -f "$STAGE" "$TARGET"

configure_path() {
  local dir="$1" shell_name rc line escaped
  shell_name="$(basename "${SHELL:-sh}")"
  case "$shell_name" in
    zsh) rc="$HOME/.zshrc" ;;
    bash) rc="$HOME/.bashrc" ;;
    fish) rc="$HOME/.config/fish/conf.d/cfp.fish" ;;
    *) rc="$HOME/.profile" ;;
  esac

  escaped="$(printf '%s' "$dir" | sed 's/[\\"]/\\&/g')"
  if [ "$shell_name" = "fish" ]; then
    line="fish_add_path \"$escaped\""
  else
    line="export PATH=\"$escaped:\$PATH\""
  fi

  if [ -f "$rc" ] && grep -Fq "$line" "$rc"; then
    echo "PATH already configured in $rc"
    return 0
  fi

  mkdir -p "$(dirname "$rc")"
  {
    printf '\n# Added by cfp installer\n'
    printf '%s\n' "$line"
  } >> "$rc"
  echo "Added $dir to PATH in $rc"
  echo "Restart your shell or run: source \"$rc\""
}

if [ "$MODIFY_PATH" = 1 ]; then
  configure_path "$INSTALL_DIR"
else
  echo "Skipped PATH update (--no-modify-path). Add this to your shell profile:"
  printf '  export PATH="%s:$PATH"\n' "$INSTALL_DIR"
fi

VERSION_OUT="$("$TARGET" --version 2>/dev/null || true)"
if [ -n "$VERSION_OUT" ]; then
  echo "Installed $VERSION_OUT to $TARGET"
else
  echo "Installed cfp to $TARGET"
fi
