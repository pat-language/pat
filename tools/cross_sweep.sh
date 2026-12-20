#!/bin/bash
# The sweep for a cross target: every example compiled here with
# Cranelift and with LLVM for another system (`patc --target`), run on a
# machine of that kind over ssh, its output compared with the
# interpreter's here (the reference semantics). One line per example.
#
#   tools/cross_sweep.sh linuxbox                # x86_64-linux
#   TARGET=aarch64-linux tools/cross_sweep.sh <host>
#   TARGET=x86_64-freebsd tools/cross_sweep.sh <host>
#   PAT=... PATC=... tools/cross_sweep.sh <host>
#   SSH="ssh -F <config>" tools/cross_sweep.sh <host>
#
# Needs the target's sysroot (tools/sysroot.sh). The loop there runs
# under sh, whatever the login shell (csh for a FreeBSD or OPNsense
# root). Exit status: 0 when every example matches in both modes.
# (not -e: a build or a run that fails is recorded, and the rest still runs)
set -u
host=${1:?usage: tools/cross_sweep.sh <ssh host>}
TARGET=${TARGET:-x86_64-linux}
SSH=${SSH:-ssh}
cd "$(dirname "$0")/../examples" || exit 2
S=${S:-$(mktemp -d)}
PAT=${PAT:-../target/release/pat}
PATC=${PATC:-../target/release/patc}
same() { cmp -s <(grep -v -E '^(Pystone\(|This machine benchmarks at)' "$1") <(grep -v -E '^(Pystone\(|This machine benchmarks at)' "$2"); }
mkdir -p "$S/bin" || exit 2
names=()
for f in *.pat; do n=${f%.pat}
  names+=("$n")
  rm -f cart.txt data.txt
  $PAT run --interp "$f" > "$S/$n.interp" 2>&1 < /dev/null
  $PATC "$f" --target "$TARGET" -o "$S/bin/$n.clif" > "$S/$n.clif.err" 2>&1
  $PATC "$f" --target "$TARGET" --release -o "$S/bin/$n.llvm" > "$S/$n.llvm.err" 2>&1
  rm -f "$S/bin/"*.o "$S/bin/"*.ll
done
rm -f cart.txt data.txt
# run them all there, in a directory of their own
remote=$($SSH "$host" mktemp -d) && [ -n "$remote" ] || { echo "cannot make a directory on $host" >&2; exit 2; }
COPYFILE_DISABLE=1 tar --no-xattrs -C "$S/bin" -cf - . | $SSH "$host" "tar -xf - -C $remote"
$SSH "$host" "sh -c 'cd $remote && for b in *.clif *.llvm; do [ -x \"\$b\" ] || continue; rm -f cart.txt data.txt; timeout 300 ./\$b > \$b.out 2>&1 < /dev/null; done; rm -f cart.txt data.txt'"
$SSH "$host" "cd $remote && tar -cf - *.out" | tar -xf - -C "$S"
$SSH "$host" "rm -rf $remote"
fail=0
for n in "${names[@]}"; do
  r=()
  for m in clif llvm; do
    if [ ! -x "$S/bin/$n.$m" ]; then r+=("$m=nocompile"); fail=1
    elif same "$S/$n.interp" "$S/$n.$m.out"; then r+=("$m=same")
    else r+=("$m=DIFF"); fail=1; fi
  done
  echo "$n ${r[*]}"
done
echo "outputs in $S"
exit $fail
