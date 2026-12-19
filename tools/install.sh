#!/bin/sh
# Installs a prebuilt rjq from GitHub releases, verified against the release's SHA256SUMS.
# Usage: install.sh [--as-jq] [--cargo] [--dynamic] [--dry-run]
# Env: RJQ_VERSION (tag, default latest), PREFIX (default $HOME/.local),
#      RJQ_REPO (default AnshulDesai/rjq), RJQ_BASE_URL (mirror of the release downloads).
set -eu

repo=${RJQ_REPO:-AnshulDesai/rjq}
prefix=${PREFIX:-$HOME/.local}
bindir=$prefix/bin
as_jq=0
dynamic=0
cargo=0
dry_run=0
glibc_floor=2.28

say() { printf 'rjq install: %s\n' "$*"; }
die() { printf 'rjq install: error: %s\n' "$*" >&2; exit 1; }

usage() {
  cat <<EOF
Usage: install.sh [--as-jq] [--cargo] [--dynamic] [--dry-run]

Installs rjq to \${PREFIX:-\$HOME/.local}/bin/rjq. On x86-64 Linux with an
x86-64-v3 CPU (AVX2, BMI2, FMA) this is the build Rattle proved; elsewhere it
is the static cargo build.

  --as-jq     also create a jq symlink next to rjq
  --cargo     on Linux, install the static cargo build, not Rattle's
  --dynamic   on Linux, install the cargo build linked to the system's
              glibc (2.28 or newer)
  --dry-run   print what would be installed and stop, with no network access
  -h, --help  show this help

Environment:
  RJQ_VERSION   release tag to install, e.g. v0.1.0 (default: latest release)
  PREFIX        install prefix (default: \$HOME/.local)
  RJQ_REPO      GitHub repository (default: AnshulDesai/rjq)
  RJQ_BASE_URL  base URL holding <tag>/<asset> (default: GitHub release downloads)
EOF
}

for arg in "$@"; do
  case $arg in
    --as-jq) as_jq=1 ;;
    --dynamic) dynamic=1 ;;
    --cargo) cargo=1 ;;
    --dry-run) dry_run=1 ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; die "unknown option: $arg" ;;
  esac
done

# Succeeds when dotted version $1 >= $2.
version_ge() {
  awk -v a="$1" -v b="$2" 'BEGIN {
    na = split(a, x, "."); nb = split(b, y, ".")
    n = na > nb ? na : nb
    for (i = 1; i <= n; i++) {
      if ((x[i] + 0) > (y[i] + 0)) exit 0
      if ((x[i] + 0) < (y[i] + 0)) exit 1
    }
    exit 0
  }'
}

check_glibc() {
  libc=$(getconf GNU_LIBC_VERSION 2>/dev/null || true)
  case $libc in
    glibc\ *) ;;
    *) die "could not find glibc, which rjq's glibc-linked build needs" ;;
  esac
  ver=${libc#glibc }
  if ! version_ge "$ver" "$glibc_floor"; then
    die "glibc $ver is older than $glibc_floor, which rjq's glibc-linked build needs"
  fi
}

# Rattle's code needs x86-64-v3; this checks the flags its instructions use.
has_v3() {
  [ -r /proc/cpuinfo ] || return 1
  flags=$(grep -m1 '^flags' /proc/cpuinfo)
  # Linux reports LZCNT as abm.
  for f in avx2 bmi1 bmi2 fma movbe abm popcnt; do
    case " $flags " in
      *" $f "*) ;;
      *) return 1 ;;
    esac
  done
}

detect_target() {
  os=$(uname -s)
  arch=$(uname -m)
  case $arch in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) die "unsupported CPU: $arch (supported: x86_64, aarch64)" ;;
  esac
  case $os in
    Linux)
      # Rattle's proved build first; the static cargo build runs on any Linux.
      target=$arch-unknown-linux-gnu-static
      if [ "$arch" = x86_64 ] && [ "$cargo" = 0 ] && [ "$dynamic" = 0 ] && has_v3; then
        target=x86_64-unknown-linux-rattle
      fi
      if [ "$dynamic" = 1 ]; then
        check_glibc
        target=$arch-unknown-linux-gnu
      fi
      ;;
    Darwin)
      # A shell under Rosetta reports x86_64 on Apple silicon; prefer the native build.
      if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
        arch=aarch64
      fi
      target=$arch-apple-darwin
      ;;
    *) die "unsupported OS: $os (supported: Linux, macOS; on Windows, download the .zip from the release page)" ;;
  esac
}

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl --proto '=https,file' -sSfL -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    die "need curl or wget"
  fi
}

latest_tag() {
  if command -v curl >/dev/null 2>&1; then
    url=$(curl --proto '=https' -sSfL -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest") ||
      die "could not look up the latest release of $repo"
    tag=${url##*/}
  else
    tag=$(wget -q -O - "https://api.github.com/repos/$repo/releases/latest" |
      sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)
  fi
  case $tag in
    v[0-9]*) printf '%s\n' "$tag" ;;
    *) die "no release found for $repo" ;;
  esac
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 -r "$1" | awk '{print $1}'
  else
    die "need sha256sum, shasum or openssl to verify the download"
  fi
}

detect_target

tag=${RJQ_VERSION:-}
case $tag in
  '') ;;
  v*) ;;
  *) tag=v$tag ;;
esac

if [ "$dry_run" = 1 ]; then
  shown=${tag:-"<latest release>"}
  base=${RJQ_BASE_URL:-https://github.com/$repo/releases/download}
  say "target:  $target"
  say "version: $shown"
  say "asset:   $base/$shown/rjq-$shown-$target.tar.gz"
  say "sums:    $base/$shown/SHA256SUMS"
  say "install: $bindir/rjq"
  [ "$as_jq" = 1 ] && say "symlink: $bindir/jq -> rjq"
  exit 0
fi

[ -n "$tag" ] || tag=$(latest_tag)
base=${RJQ_BASE_URL:-https://github.com/$repo/releases/download}

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t rjq)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM

fetch "$base/$tag/SHA256SUMS" "$tmp/SHA256SUMS" || die "download failed: $base/$tag/SHA256SUMS"
listed() { awk -v f="$1" '$2 == f || $2 == "*" f { found = 1 } END { exit !found }' "$tmp/SHA256SUMS"; }

# Releases before v0.2.0 have no Rattle build, and v0.1.0 has no static one.
case $target in
  *-rattle)
    if ! listed "rjq-$tag-$target.tar.gz"; then
      target=x86_64-unknown-linux-gnu-static
      say "$tag has no Rattle build; using the static cargo one"
    fi
    ;;
esac
case $target in
  *-static)
    if ! listed "rjq-$tag-$target.tar.gz"; then
      check_glibc
      target=${target%-static}
      say "$tag has no static build; using the glibc one"
    fi
    ;;
esac
name=rjq-$tag-$target
asset=$name.tar.gz

say "downloading $asset"
fetch "$base/$tag/$asset" "$tmp/$asset" || die "download failed: $base/$tag/$asset"

want=$(awk -v f="$asset" '$2 == f || $2 == "*" f { print $1; exit }' "$tmp/SHA256SUMS")
[ -n "$want" ] || die "$asset is not listed in SHA256SUMS"
got=$(sha256_of "$tmp/$asset")
if [ "$got" != "$want" ]; then
  die "checksum mismatch for $asset (expected $want, got $got); nothing was installed"
fi
say "checksum OK"

tar -xzf "$tmp/$asset" -C "$tmp"
[ -f "$tmp/$name/rjq" ] || die "archive has no $name/rjq"

if [ "$as_jq" = 1 ] && [ -e "$bindir/jq" ] && [ "$(readlink "$bindir/jq" 2>/dev/null || true)" != rjq ]; then
  die "$bindir/jq already exists and is not a link to rjq; remove it or install without --as-jq"
fi

mkdir -p "$bindir"
cp "$tmp/$name/rjq" "$bindir/.rjq.new.$$"
chmod 755 "$bindir/.rjq.new.$$"
mv -f "$bindir/.rjq.new.$$" "$bindir/rjq"
say "installed $bindir/rjq ($tag)"

if [ "$as_jq" = 1 ]; then
  ln -sf rjq "$bindir/jq"
  say "linked $bindir/jq -> rjq"
fi

case :${PATH}: in
  *:"$bindir":*) ;;
  *) say "add $bindir to your PATH, e.g. export PATH=\"$bindir:\$PATH\"" ;;
esac
