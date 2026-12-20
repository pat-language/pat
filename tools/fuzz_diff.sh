#!/bin/bash
# Differential testing of the back ends (fuzz/gen/): random programs from
# fuzz/gen/gen.pat, well typed and terminating, each run in the
# interpreter, the JIT, patc, patc --release and wasm (wasmtime); the
# outputs must be identical. A difference, a mode that does not build, a
# crash or a timeout is minimised by deleting statements while it
# persists, and saved under fuzz/gen/found/ (the program as .pat, each
# mode's output as .txt).
#
#   tools/fuzz_diff.sh                 # 2,000 programs, seeds 1 to 2000
#   tools/fuzz_diff.sh -n 200 -s 5000  # seeds 5000 to 5199
#   tools/fuzz_diff.sh --one 1234      # the program of seed 1234 again
#
# Options: -n programs (2000), -s first seed (1), -j programs run at once
# (the CPU count), -m modes (interp,jit,clif,llvm,wasm; wasm is left out
# when wasmtime is missing), -w work directory (a new temporary one),
# -o found directory (fuzz/gen/found), --one SEED (that program alone,
# its files kept in the work directory). PAT and PATC name the binaries
# (target/release's by default; build them with `cargo build --release`).
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PAT=${PAT:-$ROOT/target/release/pat}
PATC=${PATC:-$ROOT/target/release/patc}
COUNT=2000
FIRST=1
JOBS=$(sysctl -n hw.ncpu 2>/dev/null || nproc)
MODES=interp,jit,clif,llvm,wasm
WORK=
FOUND=$ROOT/fuzz/gen/found
while [ $# -gt 0 ]; do
  case "$1" in
    -n) COUNT=$2; shift 2 ;;
    -s) FIRST=$2; shift 2 ;;
    -j) JOBS=$2; shift 2 ;;
    -m) MODES=$2; shift 2 ;;
    -w) WORK=$2; shift 2 ;;
    -o) FOUND=$2; shift 2 ;;
    --one) FIRST=$2; COUNT=1; shift 2 ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "fuzz_diff: unknown option $1" >&2; exit 2 ;;
  esac
done
for b in "$PAT" "$PATC"; do
  [ -x "$b" ] || { echo "fuzz_diff: $b is missing (cargo build --release)" >&2; exit 2; }
done
if ! command -v wasmtime > /dev/null; then
  MODES=$(echo "$MODES" | sed -e 's/,wasm//' -e 's/^wasm,//')
fi
WORK=${WORK:-$(mktemp -d)}
mkdir -p "$WORK" "$FOUND"
"$PATC" "$ROOT/fuzz/gen/fuzz_diff.pat" -o "$WORK/fuzz_diff" --release > "$WORK/fuzz_diff.log" 2>&1 || { cat "$WORK/fuzz_diff.log" >&2; exit 1; }
echo "fuzz_diff: work directory $WORK, seeds $FIRST to $((FIRST + COUNT - 1)), modes $MODES"
"$WORK/fuzz_diff" --work "$WORK" --found "$FOUND" --pat "$PAT" --patc "$PATC" \
  --first "$FIRST" --count "$COUNT" --jobs "$JOBS" --modes "$MODES"
