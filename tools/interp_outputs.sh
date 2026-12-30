#!/usr/bin/env bash
# Every example's output in the interpreter, one file each, to compare
# one system's interpreter with another's, or the compiled programs with
# the interpreter:
#
#   tools/interp_outputs.sh DIR              # DIR/<example>.txt: stdout, stderr, exit status
#   tools/interp_outputs.sh DIR REFERENCE    # and compare with another run's
#   tools/interp_outputs.sh --jit DIR ...    # the same, compiled in memory (`pat run`)
#
# With REFERENCE, prints each example that differs. On Windows, those of
# what it has not yet are named with their error. Exit status: 0 when all
# the others match. PAT names the pat to run (default: target/release/pat).
set -u
mode=--interp
if [ "$1" = --jit ]; then mode=; shift; fi
out=$1
reference=${2:-}
mkdir -p "$out"
out=$(cd "$out" && pwd)
[ -z "$reference" ] || reference=$(cd "$reference" && pwd) || exit 2
cd "$(dirname "$0")/../examples" || exit 2
PAT=${PAT:-../target/release/pat}
# the examples of what Windows has not yet: TLS (which std.http runs over)
# and std.python
refused=
case "$(uname -s)" in MINGW*|MSYS*|Windows*) refused=" async_tasks python ";; esac

# an output without what may differ: a benchmark's measured time, and the
# system's own words for a missing file
same_part() {
  grep -v -E '^(Pystone\(|This machine benchmarks at)' "$1" |
    sed 's/The system cannot find the file specified\./No such file or directory/'
}

fail=0
for f in *.pat; do
  n=${f%.pat}
  # files the examples write
  rm -f cart.txt data.txt
  "$PAT" run $mode "$f" > "$out/$n.txt" 2> "$out/$n.err" < /dev/null
  code=$?
  { echo "--- stderr"; cat "$out/$n.err"; echo "--- exit $code"; } >> "$out/$n.txt"
  rm -f "$out/$n.err"
  [ -n "$reference" ] || continue
  same_part "$reference/$n.txt" > "$out/$n.want"
  same_part "$out/$n.txt" > "$out/$n.got"
  same=
  if cmp -s "$out/$n.want" "$out/$n.got"; then same=1; fi
  rm -f "$out/$n.want" "$out/$n.got"
  [ -z "$same" ] || continue
  if [ "${refused#* $n }" != "$refused" ] && grep -q "is not supported on Windows yet" "$out/$n.txt"; then
    echo "$n: refused: $(grep "is not supported on Windows yet" "$out/$n.txt")"
    continue
  fi
  echo "$n: DIFFERS"
  diff "$reference/$n.txt" "$out/$n.txt" | head -20
  fail=1
done
rm -f cart.txt data.txt
exit $fail
