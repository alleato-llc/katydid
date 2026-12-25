#!/usr/bin/env bash
# Build dav1d (the AV1 decoder katydid reads AVIF with) as a static library,
# for a release build that must not depend on a dav1d installed on the
# user's machine.
#
# Usage: scripts/dav1d.sh <out-dir>
#
# Writes <out-dir>/lib/libdav1d.a (and dav1d.lib, the same archive, on
# Windows, where the MSVC linker looks for that name) and prints the
# environment that makes dav1d-sys link it statically instead of asking
# pkg-config for a shared one:
#
#   SYSTEM_DEPS_DAV1D_NO_PKG_CONFIG=1
#   SYSTEM_DEPS_DAV1D_LIB=dav1d
#   SYSTEM_DEPS_DAV1D_LINK=static
#   SYSTEM_DEPS_DAV1D_SEARCH_NATIVE=<out-dir>/lib
#
# release.yml appends those lines to $GITHUB_ENV. On macOS it builds the
# library for both arm64 and x86_64 and fuses them with lipo, because salpa's
# universal build links both slices from one search directory; the linker
# takes the matching half of a fat archive for each.
#
# Needs git, meson, ninja and a C compiler; nasm for the x86-64 assembly
# (DAV1D_ASM=false builds without any assembly, slower but portable, which
# the Windows ARM64 leg uses: MSVC cannot assemble dav1d's ARM code).
set -euo pipefail

out=${1:?usage: scripts/dav1d.sh <out-dir>}
# The release dav1d-sys 0.8 builds itself, when asked to (one version, so a
# release and `SYSTEM_DEPS_DAV1D_BUILD_INTERNAL=always` agree).
tag=1.5.0
asm=${DAV1D_ASM:-true}

mkdir -p "$out"
out=$(cd "$out" && pwd)
src="$out/src"
if [ ! -d "$src/.git" ]; then
  git -c advice.detachedHead=false clone --quiet --depth 1 -b "$tag" \
    https://code.videolan.org/videolan/dav1d.git "$src" >&2
fi

options=(
  --buildtype=release
  --default-library=static
  -Denable_tools=false
  -Denable_tests=false
  -Denable_examples=false
  -Denable_asm="$asm"
)

# build <dir> [meson args...]: configure, build and install into <dir>/prefix.
build() {
  local dir=$1
  shift
  # Their progress goes to stderr: stdout carries only the environment.
  meson setup "$dir" "$src" "${options[@]}" --prefix "$dir/prefix" --libdir lib "$@" >&2
  ninja -C "$dir" >&2
  meson install -C "$dir" --quiet >&2
}

mkdir -p "$out/lib"
case "$(uname -s)" in
  Darwin)
    # The oldest macOS the app runs on (salpa's Info.plist says 11.0).
    export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
    cross="$out/x86_64-darwin.ini"
    cat >"$cross" <<'INI'
[binaries]
c = 'cc'
cpp = 'c++'
ar = 'ar'
strip = 'strip'
nasm = 'nasm'

[built-in options]
c_args = ['-arch', 'x86_64']
c_link_args = ['-arch', 'x86_64']

[host_machine]
system = 'darwin'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
INI
    if [ "$(uname -m)" = arm64 ]; then
      build "$out/arm64"
      build "$out/x86_64" --cross-file "$cross"
    else
      build "$out/x86_64"
      native="$out/arm64-darwin.ini"
      sed -e "s/'x86_64'/'arm64'/g; s/cpu_family = 'arm64'/cpu_family = 'aarch64'/" "$cross" >"$native"
      build "$out/arm64" --cross-file "$native"
    fi
    lipo -create -output "$out/lib/libdav1d.a" \
      "$out/arm64/prefix/lib/libdav1d.a" "$out/x86_64/prefix/lib/libdav1d.a"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    build "$out/native"
    cp "$out/native/prefix/lib/libdav1d.a" "$out/lib/libdav1d.a"
    cp "$out/lib/libdav1d.a" "$out/lib/dav1d.lib"
    ;;
  *)
    build "$out/native"
    cp "$out/native/prefix/lib/libdav1d.a" "$out/lib/libdav1d.a"
    ;;
esac

# rustc on Windows reads Windows paths, not Git Bash's /d/a/... ones.
lib="$out/lib"
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) lib=$(cygpath -m "$lib") ;; esac

echo "SYSTEM_DEPS_DAV1D_NO_PKG_CONFIG=1"
echo "SYSTEM_DEPS_DAV1D_LIB=dav1d"
echo "SYSTEM_DEPS_DAV1D_LINK=static"
echo "SYSTEM_DEPS_DAV1D_SEARCH_NATIVE=$lib"
