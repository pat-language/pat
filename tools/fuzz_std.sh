#!/bin/bash
# The std parsers' fuzzer (fuzz/std/): seeded mutants of each parser's
# seeds, each run by the parser's harness (fuzz/std/harness/<parser>.pat)
# in three modes:
#   interp  the interpreter (`pat run --interp`)
#   clif    patc, the runtime under AddressSanitizer
#           (PAT_CFLAGS="-fsanitize=address -g")
#   llvm    patc --release, the program's own code under AddressSanitizer
#           too (fuzz/std/asan_cc.sh as the C compiler)
# A crash, an AddressSanitizer report, a run over 5 s, memory over 1 GB
# (2 GB under AddressSanitizer), a panic, an exit on an uncaught error or
# outputs that differ between modes is a finding: the first case of each
# is minimised and saved under fuzz/std/found/<parser>/ (the input as
# .bin, what each mode did as .txt).
#
#   tools/fuzz_std.sh                      # 2,000 cases a parser, seed 1
#   tools/fuzz_std.sh -n 500 -s 7 -p json,yaml
#   tools/fuzz_std.sh -p re -s 7 --case 123   # one case again
#
# Options: -n cases per parser (2000), -s seed (1), -p parsers (all:
# json,yaml,toml,csv,gzip,bgzf,tabix,re,datetime,codec,numbers,parquet,
# npy,zip,fmt,value),
# -j parallel cases (the CPU count), -m modes (interp,clif,llvm),
# -w work directory (a new temporary one), --case N (one case again),
# -o found directory (fuzz/std/found). PAT and PATC name the binaries
# (target/release's by default; build them with `cargo build --release`).
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PAT=${PAT:-$ROOT/target/release/pat}
PATC=${PATC:-$ROOT/target/release/patc}
CASES=2000
SEED=1
PARSERS=json,yaml,toml,csv,gzip,bgzf,tabix,re,datetime,codec,numbers,parquet,npy,zip,fmt,value
JOBS=$(sysctl -n hw.ncpu 2>/dev/null || nproc)
MODES=interp,clif,llvm
WORK=
ONE=-1
FOUND=$ROOT/fuzz/std/found
while [ $# -gt 0 ]; do
  case "$1" in
    -n) CASES=$2; shift 2 ;;
    -s) SEED=$2; shift 2 ;;
    -p) PARSERS=$2; shift 2 ;;
    -j) JOBS=$2; shift 2 ;;
    -m) MODES=$2; shift 2 ;;
    -w) WORK=$2; shift 2 ;;
    -o) FOUND=$2; shift 2 ;;
    --case) ONE=$2; shift 2 ;;
    -h|--help) sed -n '2,28p' "$0"; exit 0 ;;
    *) echo "fuzz_std: unknown option $1" >&2; exit 2 ;;
  esac
done
for b in "$PAT" "$PATC"; do
  [ -x "$b" ] || { echo "fuzz_std: $b is missing (cargo build --release)" >&2; exit 2; }
done
WORK=${WORK:-$(mktemp -d)}
mkdir -p "$WORK/seeds" "$WORK/bin/clif" "$WORK/bin/llvm" "$FOUND"
H=$ROOT/fuzz/std/harness
export ASAN_OPTIONS=detect_leaks=0:quarantine_size_mb=16:malloc_context_size=5

# the seeds: fuzz/std/make_seeds.pat's, then the repository's test data
"$PAT" run "$ROOT/fuzz/std/make_seeds.pat" "$WORK/seeds" || exit 1
mkdir -p "$WORK/seeds/tabix"
cp "$ROOT"/tests/data/yaml/files/*.yaml "$WORK/seeds/yaml/"
ls "$ROOT"/tests/data/yaml/suite/*.yaml | awk 'NR % 8 == 0' | while read -r f; do cp "$f" "$WORK/seeds/yaml/suite_$(basename "$f")"; done
cp "$ROOT"/tests/data/bgzf/t.vcf.gz.tbi "$WORK/seeds/tabix/"
cp "$ROOT"/tests/data/bgzf/t.bed.gz "$WORK/seeds/gzip/"
cp "$ROOT"/tests/data/bgzf/t.bed.gz "$WORK/seeds/bgzf/"
cp "$ROOT"/tests/data/csv/nan_inf.csv "$WORK/seeds/csv/"
cp "$ROOT"/tests/data/npy/*.npy "$WORK/seeds/npy/"
# the zip archives tests/data/zip/make.py writes (Python's zipfile)
mkdir -p "$WORK/seeds/zip"
if command -v python3 > /dev/null; then
  (cd "$WORK/seeds/zip" && python3 "$ROOT/tests/data/zip/make.py" > /dev/null && rm -f expected.txt)
else
  echo "fuzz_std: no python3: the zip parser has no seeds" >&2
fi

# the harnesses, compiled in the two compiled modes
build() {
  local mode=$1 p=$2
  case $mode in
    clif) PAT_CFLAGS="-fsanitize=address -g" "$PATC" "$H/$p.pat" -o "$WORK/bin/clif/$p" ;;
    llvm) CC="$ROOT/fuzz/std/asan_cc.sh" PAT_CFLAGS="-fsanitize=address -g" "$PATC" "$H/$p.pat" -o "$WORK/bin/llvm/$p" --release ;;
  esac > "$WORK/bin/$mode/$p.log" 2>&1 || { echo "fuzz_std: $p does not build in $mode:" >&2; cat "$WORK/bin/$mode/$p.log" >&2; return 1; }
}
for p in ${PARSERS//,/ }; do
  for m in ${MODES//,/ }; do
    [ "$m" = interp ] && continue
    build "$m" "$p" || exit 1
  done
done

# the driver, itself a pat program
"$PATC" "$ROOT/fuzz/std/fuzz_std.pat" -o "$WORK/bin/fuzz_std" --release > "$WORK/bin/fuzz_std.log" 2>&1 || { cat "$WORK/bin/fuzz_std.log" >&2; exit 1; }
echo "fuzz_std: work directory $WORK, seed $SEED, $CASES cases a parser, modes $MODES"
"$WORK/bin/fuzz_std" --work "$WORK" --found "$FOUND" --harness "$H" --pat "$PAT" \
  --parsers "$PARSERS" --cases "$CASES" --seed "$SEED" --jobs "$JOBS" --modes "$MODES" \
  --data "$ROOT/tests/data/bgzf/t.vcf.gz" --case "$ONE"
