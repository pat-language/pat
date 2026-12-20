#!/bin/bash
# The four-mode sweep (spec/tooling.md): every example runs in the
# interpreter (`pat run --interp`, the reference semantics), through
# the in-process JIT (`pat run`), compiled with Cranelift and compiled
# with LLVM; the outputs must be byte-identical. One line per example.
#
#   tools/sweep.sh                 # both backends
#   MODES=clif tools/sweep.sh      # Cranelift only (or MODES=llvm, MODES=jit)
#   MODES=wasm tools/sweep.sh      # the wasm target, run by wasmtime (an
#                                  # example the target does not support
#                                  # yet prints wasm=unsupported), and
#                                  # by the browser host under Node when
#                                  # node is installed (web=)
#   ASAN=1 tools/sweep.sh          # the runtime built with AddressSanitizer:
#                                  # a double free or a use after free in
#                                  # the compiled programs fails the run
#   PAT=/usr/local/bin/pat PATC=/usr/local/bin/patc tools/sweep.sh
#
# Exit status: 0 when every example matches in every mode run.
# (not -e: a build or a run that fails is recorded, and the rest still runs)
set -u
cd "$(dirname "$0")/../examples" || exit 2
S=${S:-$(mktemp -d)} || exit 2
MODES=${MODES:-both}
PAT=${PAT:-../target/debug/pat}
PATC=${PATC:-../target/debug/patc}
WEB=$(cd ../runtime/web && pwd)
if [ "${ASAN:-}" = 1 ]; then
  export PAT_CFLAGS="-fsanitize=address -g"
  # a small quarantine and no stack recording keep the sanitizer's own
  # memory bounded on allocation-heavy examples (set ASAN_OPTIONS
  # yourself to get allocation stacks in a report)
  export ASAN_OPTIONS=${ASAN_OPTIONS:-detect_leaks=0:quarantine_size_mb=16:malloc_context_size=0}
fi
fail=0
# outputs compare equal but for timing lines (a benchmark's measured
# time varies between runs: pystone's two first lines)
same() { cmp -s <(grep -v -E '^(Pystone\(|This machine benchmarks at)' "$1") <(grep -v -E '^(Pystone\(|This machine benchmarks at)' "$2"); }
for f in *.pat; do n=${f%.pat}
  # files the examples write (a crashed run must not leave them)
  rm -f cart.txt data.txt "$S/cart.txt" "$S/data.txt"
  $PAT run --interp "$f" > "$S/$n.interp" 2>&1 < /dev/null; ie=$?
  j=skip; c=skip; l=skip; w=skip; b=skip
  if [ "$MODES" = both ] || [ "$MODES" = jit ]; then
    (timeout 300 $PAT run "$f" > "$S/$n.jit.out" 2>&1 < /dev/null)
    j=$(same "$S/$n.interp" "$S/$n.jit.out" && echo same || echo DIFF)
  fi
  if [ "$MODES" = both ] || [ "$MODES" = clif ]; then
    rm -f "$S/$n.clif"; $PATC "$f" -o "$S/$n.clif" >/dev/null 2>&1
    if [ -x "$S/$n.clif" ]; then (cd "$S" && timeout 300 "./$n.clif" > "$n.clif.out" 2>&1 < /dev/null); c=$(same "$S/$n.interp" "$S/$n.clif.out" && echo same || echo DIFF); else c=nocompile; fi
  fi
  if [ "$MODES" = both ] || [ "$MODES" = llvm ]; then
    rm -f "$S/$n.llvm"; $PATC "$f" -o "$S/$n.llvm" --release >/dev/null 2>&1
    if [ -x "$S/$n.llvm" ]; then (cd "$S" && timeout 300 "./$n.llvm" > "$n.llvm.out" 2>&1 < /dev/null); l=$(same "$S/$n.interp" "$S/$n.llvm.out" && echo same || echo DIFF); else l=nocompile; fi
  fi
  if [ "$MODES" = wasm ]; then
    rm -f "$S/$n.wasm"; $PATC "$f" -o "$S/$n.wasm" --target wasm > "$S/$n.wasm.err" 2>&1
    if [ -f "$S/$n.wasm" ]; then (cd "$S" && timeout 300 wasmtime run --dir=. "$n.wasm" > "$n.wasm.out" 2>&1 < /dev/null); w=$(same "$S/$n.interp" "$S/$n.wasm.out" && echo same || echo DIFF)
      # the browser host (runtime/web/pat_wasi.js) under Node, when present
      if command -v node > /dev/null; then
        rm -f "$S/cart.txt" "$S/data.txt"
        (cd "$S" && timeout 300 node "$WEB/run_node.mjs" "$n.wasm" > "$n.web.out" 2>&1 < /dev/null); b=$(same "$S/$n.interp" "$S/$n.web.out" && echo same || echo DIFF)
      fi
    elif grep -q "does not support" "$S/$n.wasm.err"; then w=unsupported; else w=nocompile; fi
  fi
  if [ "$MODES" = wasm ]; then echo "$n interp_exit=$ie wasm=$w web=$b"; else echo "$n interp_exit=$ie jit=$j clif=$c llvm=$l"; fi
  case "$j$c$l$w$b" in *DIFF*|*nocompile*) fail=1;; esac
done
rm -f cart.txt data.txt "$S/cart.txt" "$S/data.txt"
exit $fail
