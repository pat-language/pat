#!/bin/bash
# The release archive for the host platform:
#
#   tools/dist.sh [outdir]      # default outdir: target/dist
#
# builds pat in release mode, the std.gpu and std.parquet shims, and
# writes <outdir>/pat-<version>-<triple>.tar.gz:
#
#   pat-<version>-<triple>/
#     bin/pat bin/patc bin/patfmt bin/pat-lsp
#     lib/pat/runtime/{c,vendor,core,std,web}   the C runtime's sources
#                                               (compiled by patc on first
#                                               use, cached in ~/.cache/pat),
#                                               the library's .pat sources
#                                               (the editor's go-to-definition)
#                                               and the wasm browser host
#     lib/pat/lib/libpat_{gpu,parquet}_shim.{a,dylib|so}
#     README.md LICENSE-MIT LICENSE-APACHE THIRD_PARTY.md
#
# The binaries find lib/pat beside their own bin/ (spec/tooling.md,
# "Installation"). tools/dist_check.sh <archive> checks the archive.
#
# macOS: built for macOS 11 and later (MACOSX_DEPLOYMENT_TARGET, the C
# runtime's objects included). Linux: the binaries need the glibc they
# were built against or a newer one; build on the oldest system the
# archive is meant for (tools/dist_docker.sh builds in a Debian 11
# container, glibc 2.31).
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd)
out=${1:-$root/target/dist}
mkdir -p "$out"
out=$(cd "$out" && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
triple=$(rustc -vV | sed -n 's/^host: //p')
name=pat-$version-$triple
case "$triple" in
  *apple-darwin)
    export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
    dylib=dylib ;;
  *) dylib=so ;;
esac

echo "dist: building $name"
# the binaries name no path of this machine: no source tree to fall
# back on (PAT_DIST), the sources' paths in panic locations relative
export PAT_DIST=1
cargo_home=${CARGO_HOME:-$HOME/.cargo}
# (the last matching prefix applies)
export RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$root=pat --remap-path-prefix=$cargo_home/registry/src=crates"
# target directories of their own: the flags above do not rebuild the
# tree's target/release, and a stale build of the tree's never ships
build=$out/build
cargo build --release --bins --target-dir "$build/pat"
for shim in gpu parquet; do
  (cd "runtime/$shim-shim" && cargo build --release --target-dir "$build/$shim-shim")
done

stage=$(mktemp -d "$out/stage.XXXXXX")
trap 'rm -rf "$stage"' EXIT
d=$stage/$name
mkdir -p "$d/bin" "$d/lib/pat/runtime" "$d/lib/pat/lib"
for b in pat patc patfmt pat-lsp; do
  cp "$build/pat/release/$b" "$d/bin/$b"
  # debug information and local symbols out; the runtime's exported
  # symbols stay (pat's JIT resolves its calls through them)
  case "$triple" in
    *apple-darwin) strip -x "$d/bin/$b" ;;
    *) strip --strip-debug "$d/bin/$b" ;;
  esac
done
# the support files (the runtime's sources; no build products)
tar cf - --exclude target --exclude '*.o' runtime/c runtime/vendor runtime/core runtime/std runtime/web \
  | tar xf - -C "$d/lib/pat"
for shim in gpu parquet; do
  for ext in a "$dylib"; do
    f=$build/$shim-shim/release/libpat_${shim}_shim.$ext
    [ -f "$f" ] || { echo "dist: missing $f" >&2; exit 1; }
    cp "$f" "$d/lib/pat/lib/"
  done
done
# the shims' debug information is not needed to link or load them
case "$triple" in
  *apple-darwin)
    # (the archives keep theirs: strip -S on a Rust staticlib makes its
    # codegen units' shared symbols collide at the program's link)
    for f in "$d"/lib/pat/lib/*.dylib; do
      install_name_tool -id "@rpath/$(basename "$f")" "$f"
      strip -x "$f"
    done ;;
  *)
    strip --strip-debug "$d"/lib/pat/lib/*.a "$d"/lib/pat/lib/*.so 2>/dev/null || true ;;
esac
cp README.md LICENSE-MIT LICENSE-APACHE THIRD_PARTY.md "$d/"
commit=${PAT_BUILD_COMMIT:-$(git rev-parse HEAD 2>/dev/null || echo unknown)}
printf 'pat %s (%s) for %s\n' "$version" "$commit" "$triple" > "$d/VERSION"

tar czf "$out/$name.tar.gz" -C "$stage" "$name"
echo "dist: $out/$name.tar.gz ($(du -h "$out/$name.tar.gz" | cut -f1))"
