#!/bin/sh
set -eu
version=${ASSAY_VERSION:-}
dir=${ASSAY_INSTALL_DIR:-}
download_only=0
if [ "${1:-}" = "--download-only" ]; then
  download_only=1
  shift
fi
usage() {
  echo 'Usage: install.sh [--version X.Y.Z[-rc.N]] [--dir PATH]' >&2
  exit 2
}
github_curl() {
  curl -q -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 "$@"
}
while [ "$#" -gt 0 ]; do
  case "$1" in
    --version) [ "$#" -ge 2 ] || usage; version=$2; shift 2;;
    --dir) [ "$#" -ge 2 ] || usage; dir=$2; shift 2;;
    *) usage;;
  esac
done
[ -n "$dir" ] || dir="${HOME:?HOME is required without --dir}/.local/bin"
case "$dir" in /*) ;; *) dir="$(pwd -P)/$dir";; esac
case "$(uname -s)" in Darwin) os=macos;; *) echo 'Prebuilt binaries currently support macOS Apple Silicon (arm64) only; build from source on other platforms.' >&2; exit 1;; esac
case "$(uname -m)" in arm64|aarch64) arch=arm64;; *) echo 'Prebuilt binaries currently support macOS Apple Silicon (arm64) only; build from source on other platforms.' >&2; exit 1;; esac
if [ -z "$version" ]; then
  version=$(github_curl --max-time 30 --max-filesize 1048576 https://api.github.com/repos/yiminspace/assay/releases/latest | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -n 1)
  printf '%s\n' "$version" | grep -Eq '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' || { echo 'No stable Assay release is published yet; pass an explicit --version.' >&2; exit 1; }
fi
printf '%s\n' "$version" | grep -Eq '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-rc\.[1-9][0-9]*)?$' || { echo 'Invalid version' >&2; exit 1; }
asset="assay-$version-$os-$arch.tar.gz"
base="https://github.com/yiminspace/assay/releases/download/v$version"
tmp=$(mktemp -d)
staging=
cleanup() {
  rm -rf "$tmp"
  [ -z "$staging" ] || rm -rf "$staging"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
github_curl --max-time 120 --max-filesize 134217728 "$base/$asset" -o "$tmp/$asset"
github_curl --max-time 30 --max-filesize 1048576 "$base/SHA256SUMS" -o "$tmp/SHA256SUMS"
expected=$(awk -v f="$asset" '$2==f {print $1}' "$tmp/SHA256SUMS")
printf '%s\n' "$expected" | grep -Eq '^[a-f0-9]{64}$' || { echo 'Missing/invalid checksum' >&2; exit 1; }
if command -v sha256sum >/dev/null 2>&1; then actual=$(sha256sum "$tmp/$asset" | awk '{print $1}'); else actual=$(shasum -a 256 "$tmp/$asset" | awk '{print $1}'); fi
[ "$actual" = "$expected" ] || { echo 'Checksum mismatch' >&2; exit 1; }
tar -xzf "$tmp/$asset" -C "$tmp" assay
[ -f "$tmp/assay" ] && [ ! -L "$tmp/assay" ] || { echo 'Archive is missing the assay executable' >&2; exit 1; }
chmod 755 "$tmp/assay"
reported=$("$tmp/assay" --version)
case "$reported" in
  "assay $version"|"assay $version "*) ;;
  *) echo "Release executable has an unexpected version: $reported" >&2; exit 1;;
esac
mkdir -p "$dir"
dir=$(cd "$dir" && pwd -P)
if [ "$download_only" -eq 1 ]; then
  cp "$tmp/assay" "$dir/assay"
  exit 0
fi

launcher="$dir/assay"
store="$dir/.assay"
link=.assay/current
if [ -L "$launcher" ] && [ "$(readlink "$launcher")" != "$link" ]; then
  echo 'The selected directory has an assay launcher owned by another installer.' >&2
  exit 1
fi
if [ -e "$launcher" ] && [ ! -f "$launcher" ]; then
  echo 'The selected directory already contains a non-file assay entry.' >&2
  exit 1
fi
if [ -L "$launcher" ] && [ -x "$launcher" ] && [ "$("$launcher" --internal-assay-install-protocol 2>/dev/null || :)" = 1 ]; then
  "$launcher" --internal-assay-install "$dir" "$version" "$tmp/assay"
elif [ "$("$tmp/assay" --internal-assay-install-protocol 2>/dev/null || :)" = 1 ]; then
  "$tmp/assay" --internal-assay-install "$dir" "$version" "$tmp/assay"
else
  release="$store/releases/$version"
  for directory in "$store" "$store/releases" "$release"; do
    [ ! -L "$directory" ] || { echo 'Invalid Assay install directory' >&2; exit 1; }
    mkdir -p "$directory"
  done
  if [ -d "$store/current" ] || [ -d "$release/assay" ]; then
    echo 'Invalid Assay install layout' >&2
    exit 1
  fi
  staging=$(mktemp -d "$store/.install.XXXXXX")
  cp "$tmp/assay" "$staging/assay"
  mv -f "$staging/assay" "$release/assay"
  if [ -f "$launcher" ] && [ ! -L "$launcher" ]; then
    backup=$(mktemp "$store/previous-assay-XXXXXX")
    cp -p "$launcher" "$backup"
  fi
  ln -s "releases/$version/assay" "$staging/current"
  mv -f "$staging/current" "$store/current"
  if [ ! -L "$launcher" ]; then
    ln -s "$link" "$staging/assay"
    mv -f "$staging/assay" "$launcher"
  fi
fi
printf 'Installed Assay %s at %s/assay\nAdd %s to PATH if needed. Restart any running assay gui or MCP sessions to use the new binary.\n' "$version" "$dir" "$dir"
