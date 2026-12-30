#!/bin/bash
# The runtime's text of a float against a search by Python's rule, or
# (OLD=1) the search pat used before (tools/fmt_float_check.c says which
# floats and how; LIST=1 prints each difference): the runtime compiled as
# the JIT's is (-DPAT_LIB), linked with the check; the symbols a program
# defines are left unresolved (the check never reaches them).
#
#   tools/fmt_float_check.sh                    # every set, N=100000000
#   N=1000000 tools/fmt_float_check.sh f64-random f16-all
#   THREADS=4 tools/fmt_float_check.sh f32-all   # 4 processes
#   OLD=1 LIST=1 tools/fmt_float_check.sh f64-edges > changed.txt
#
# Exit status: 0 when every text is the same.
set -euo pipefail
cd "$(dirname "$0")/.."
D=$(mktemp -d)
trap 'rm -rf "$D"' EXIT
for f in core platform pool executor green context generator; do
  cc -O2 -DPAT_LIB -pthread -c runtime/c/$f.c -o "$D/$f.o"
done
if [ "$(uname)" = Darwin ]; then
  UNRESOLVED=-Wl,-undefined,dynamic_lookup
else
  UNRESOLVED=-Wl,--unresolved-symbols=ignore-all
fi
cc -O2 tools/fmt_float_check.c "$D"/{core,platform,pool,executor,green,context,generator}.o $UNRESOLVED -lz -lm -o "$D/check"
"$D/check" "$@"
