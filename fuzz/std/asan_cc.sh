#!/bin/bash
# A C compiler for `patc --release` that puts the program's own code under
# AddressSanitizer, not only the runtime (which PAT_CFLAGS instruments):
# the LLVM IR patc writes is compiled with -fsanitize=address after every
# function is marked `sanitize_address` (clang instruments only the
# functions that carry it, and IR from patc carries none).
#
#   CC=fuzz/std/asan_cc.sh PAT_CFLAGS="-fsanitize=address -g" patc x.pat --release -o x
real=${ASAN_CC_REAL:-cc}
args=()
ir=0
for a in "$@"; do
  case "$a" in
    *.ll)
      sed -E -e 's/^(attributes #[0-9]+ = \{)/\1 sanitize_address/' \
             -e '/^define .*#[0-9]+ \{$/! s/^(define .*\)[^{]*) \{$/\1 sanitize_address {/' \
             "$a" > "$a.asan.ll" || exit 1
      args+=("$a.asan.ll"); ir=1 ;;
    *) args+=("$a") ;;
  esac
done
if [ $ir = 1 ]; then
  exec "$real" -fsanitize=address "${args[@]}"
fi
exec "$real" "$@"
