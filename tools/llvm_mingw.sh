#!/bin/sh
# The C compiler a Windows release of pat has in its folder: llvm-mingw
# (clang, lld and the MinGW-w64 C library over Windows's own UCRT), fetched
# by its version and checksum, then trimmed to what pat calls.
#
#   tools/llvm_mingw.sh [--kept] [DIR] [ARCHIVE]   # default DIR: target/llvm-mingw
#
# DIR is made anew; with --kept, only where it is not this version's. A pat built in the repository finds its compiler in
# target/llvm-mingw, one of a release in lib/llvm-mingw, beside lib/pat
# (spec/tooling.md, "Windows"; src/codegen/mod.rs, windows_toolchain).
# ARCHIVE: a copy of the release's .zip downloaded before; its checksum is
# checked all the same.
#
# What stays: clang for C (its targets are inside it: x86-64, and AArch64
# for `--target aarch64-none`), lld, llvm-ar, their libraries, the headers
# and libraries of x86-64 Windows, and the licence texts. C++, the other
# processors' files, the debugger, Python and the C libraries that are not
# the UCRT go. The DLL forms of winpthreads and libunwind go too, so that
# a program links the static ones, and runs alone on another machine.
#
# Runs under any POSIX shell with curl, and unzip (busybox's on Windows) or
# the tar of Windows, which reads a .zip too (Git for Windows has no unzip).
set -eu
version=20261215
name=llvm-mingw-$version-ucrt-x86_64
# the checksum GitHub gives for the release's file
sha256=3a8a99a53ba23f48e8f9c41214e3170a97aeb1b0b7d9dd2eb4e2c514669a2797

kept=
if [ "${1:-}" = --kept ]; then kept=1; shift; fi
root=$(cd "$(dirname "$0")/.." && pwd)
dir=${1:-$root/target/llvm-mingw}
archive=${2:-}
if [ -n "$kept" ] && grep -q "$name" "$dir/VERSION" 2> /dev/null; then exit 0; fi
mkdir -p "$(dirname "$dir")"
dir=$(cd "$(dirname "$dir")" && pwd)/$(basename "$dir")

tmp=$dir.tmp.$$
rm -rf "$tmp"
mkdir "$tmp"
trap 'rm -rf "$tmp"' EXIT
if [ -z "$archive" ]; then
  archive=$tmp/archive.zip
  curl -fsSL -o "$archive" "https://github.com/mstorsjo/llvm-mingw/releases/download/$version/$name.zip"
fi
if command -v sha256sum > /dev/null; then got=$(sha256sum < "$archive"); else got=$(shasum -a 256 < "$archive"); fi
got=${got%% *}
[ "$got" = "$sha256" ] || { echo "llvm_mingw: the archive's SHA-256 is $got, not $sha256" >&2; exit 1; }

mkdir "$tmp/all"
if command -v unzip > /dev/null; then unzip -q "$archive" -d "$tmp/all"; else "$SYSTEMROOT/System32/tar.exe" -xf "$archive" -C "$tmp/all"; fi
from=$tmp/all/$name
to=$tmp/llvm-mingw
clang=$(ls "$from/lib/clang") # its version, 23
mkdir -p "$to/bin" "$to/lib/clang/$clang/lib/windows" "$to/x86_64-w64-mingw32/share"

# (clang.exe there is a wrapper that starts this one)
mv "$from/bin/clang-$clang.exe" "$to/bin/clang.exe"
for f in ld.lld.exe llvm-ar.exe "libLLVM-$clang.dll" libclang-cpp.dll libc++.dll libunwind.dll x86_64-w64-windows-gnu.cfg mingw32-common.cfg; do
  mv "$from/bin/$f" "$to/bin/"
done

# clang's own headers, and compiler-rt's functions
mv "$from/lib/clang/$clang/include" "$to/lib/clang/$clang/"
(cd "$to/lib/clang/$clang/include" && rm -rf ./*_wrappers sanitizer fuzzer orc xray profile arm* andes* msa.h __clang_* velintrin* spirvintrin.h amdhsa* riscv* sifive* opencl* altivec.h vec*intrin.h s390* hexagon* hvx* hlsl* lasxintrin.h lsxintrin.h larchintrin.h amdgpu* nvptx* wasm_simd128.h amo.h ppc* htm*)
mv "$from/lib/clang/$clang/lib/windows/libclang_rt.builtins-x86_64.a" "$to/lib/clang/$clang/lib/windows/"

# Windows's headers and import libraries
mv "$from/include" "$to/"
(cd "$to/include" && rm -rf c++ wrl ddk mach-o ./*.idl ./*.c ./*.tlb ./*.dlg ./*.modulemap ./*.hxx windows.*.h)
mv "$from/x86_64-w64-mingw32/lib" "$to/x86_64-w64-mingw32/"
(cd "$to/x86_64-w64-mingw32/lib" && rm -f libc++* libomp* libmsvcr[1-9]* libmsvcp* libcrtdll* libvcruntime* libucrtbased* libucrtapp* ./*_apiset.a libnanosrv.a libpthread.dll.a libwinpthread.dll.a libunwind.dll.a ./*.la)

cp "$from/LICENSE.TXT" "$to/"
mv "$from/x86_64-w64-mingw32/share/mingw32" "$to/x86_64-w64-mingw32/share/"
printf 'llvm-mingw %s (https://github.com/mstorsjo/llvm-mingw), %s.zip, trimmed by pat'"'"'s tools/llvm_mingw.sh\n' "$version" "$name" > "$to/VERSION"

rm -rf "$dir"
mv "$to" "$dir"
echo "llvm_mingw: $dir ($(du -sh "$dir" | cut -f1))"
