#!/bin/sh
# Copy a Linux machine's C library, kernel headers, zlib and GCC runtime
# into a sysroot for cross compilation (`pat build --target x86_64-linux`):
#
#     tools/sysroot.sh <ssh host> [directory]
#
# The machine (Debian or Ubuntu: dpkg) must be of the target's kind; the
# binaries then run there and on systems with a glibc at least as recent.
#
# A FreeBSD sysroot (`--target x86_64-freebsd`) is extracted from a
# release's base system instead, no machine needed:
#
#     tools/sysroot.sh --freebsd 14.2 [directory]
#
# It takes usr/include, usr/lib and lib out of the release's base.txz
# (download.freebsd.org; a release past its end of life is on the
# archive server, which serves plain http only: the script prints the
# file's SHA-256 to check against the release's announcement). The
# binaries then run on that release and every later one. The directory
# defaults to ~/.pat/sysroots/<triple>, where pat looks.
set -euo pipefail
if [ "${1:-}" = "--freebsd" ]; then
    release=${2:?usage: tools/sysroot.sh --freebsd <release, e.g. 14.2> [directory]}
    dir=${3:-$HOME/.pat/sysroots/x86_64-unknown-freebsd}
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    for url in https://download.freebsd.org/releases/amd64/$release-RELEASE/base.txz \
               http://ftp-archive.freebsd.org/pub/FreeBSD-Archive/old-releases/amd64/$release-RELEASE/base.txz; do
        if curl -fsSL -o "$tmp/base.txz" "$url"; then
            break
        fi
        rm -f "$tmp/base.txz"
    done
    [ -f "$tmp/base.txz" ] || { echo "no base.txz for FreeBSD $release" >&2; exit 1; }
    echo "base.txz from $url"
    echo "SHA-256 $(shasum -a 256 "$tmp/base.txz" 2>/dev/null || sha256 -q "$tmp/base.txz")"
    mkdir -p "$dir"
    echo "sysroot of FreeBSD $release (x86_64-unknown-freebsd) into $dir"
    # bsdtar (macOS's tar, FreeBSD's) reads the xz archive; ./lib holds
    # the libraries the links in usr/lib point to
    tar -xf "$tmp/base.txz" -C "$dir" ./usr/include ./usr/lib ./lib
    echo "done: $(du -sh "$dir" | cut -f1)"
    exit 0
fi
host=${1:?usage: tools/sysroot.sh <ssh host> [directory] | --freebsd <release> [directory]}
machine=$(ssh "$host" gcc -dumpmachine)
triple=$(echo "$machine" | sed 's/-linux-gnu$/-unknown-linux-gnu/')
dir=${2:-$HOME/.pat/sysroots/$triple}
mkdir -p "$dir"
echo "sysroot of $host ($triple) into $dir"
ssh "$host" python3 - <<'EOF' | tar -xzf - -C "$dir"
import glob, os, subprocess, sys, tarfile

machine = subprocess.check_output(["gcc", "-dumpmachine"]).decode().strip()
crt = sorted(glob.glob(f"/usr/lib/gcc/{machine}/*/crtbegin.o"),
             key=lambda p: [int(x) for x in p.split("/")[-2].split(".") if x.isdigit()])
if not crt:
    sys.exit("no GCC runtime (crtbegin.o): install gcc there")
gcc_pkg = subprocess.check_output(["dpkg", "-S", crt[-1]]).decode().split(":")[0]
pkgs = ["libc6", "libc6-dev", "linux-libc-dev", "zlib1g", "zlib1g-dev", "libgcc-s1", gcc_pkg]
paths = set()
for p in pkgs:
    out = subprocess.run(["dpkg", "-L", p], capture_output=True, text=True).stdout
    paths.update(l for l in out.splitlines() if l.startswith("/"))
tar = tarfile.open(fileobj=sys.stdout.buffer, mode="w|gz")
done = set()

def add(p):
    # the path with its directories' links resolved: /lib/x -> /usr/lib/x
    real = os.path.join(os.path.realpath(os.path.dirname(p)), os.path.basename(p))
    if real in done or real.startswith("/usr/share") or not os.path.lexists(real):
        return
    if os.path.isdir(real) and not os.path.islink(real):
        return
    done.add(real)
    info = tar.gettarinfo(real, arcname=real.lstrip("/"))
    if info.issym() and info.linkname.startswith("/"):
        # an absolute link made relative: it stays inside the sysroot
        info.linkname = os.path.relpath(info.linkname, os.path.dirname(real))
    if info.isreg():
        with open(real, "rb") as f:
            tar.addfile(info, f)
    else:
        tar.addfile(info)

# the merged /usr's top links (/lib -> usr/lib), so paths in linker
# scripts (/lib/x86_64-linux-gnu/libc.so.6) resolve
for top in ["/lib", "/lib64", "/lib32", "/libx32"]:
    if os.path.islink(top):
        info = tar.gettarinfo(top, arcname=top.lstrip("/"))
        info.linkname = os.readlink(top).lstrip("/")
        tar.addfile(info)
for p in sorted(paths):
    add(p)
tar.close()
EOF
echo "done: $(du -sh "$dir" | cut -f1)"
