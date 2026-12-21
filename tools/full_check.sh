#!/bin/bash
# The full check: every example alike in the interpreter, the JIT,
# Cranelift and LLVM (tools/sweep.sh), the same under ASan, the wasm
# target, and the tests. With PAT_LINUX_HOST set (an ssh host with
# Rust and clang as `cc`), the sweep and the tests run there too: Linux
# (x86-64) catches what macOS (arm64) lets pass. Prints CHECK PASSED or
# CHECK FAILED.
#
# Not -e: every part runs and reports, and the verdict comes at the end.
# The build is the exception: the sweeps would run stale binaries, so a
# failed build ends the check at once (its errors shown, CHECK FAILED).
set -u
cd "$(dirname "$0")/.." || exit 2
if ! cargo build > /tmp/build.txt 2>&1; then
    grep -E "^error" -A6 /tmp/build.txt || tail -20 /tmp/build.txt
    echo "CHECK FAILED"
    exit 1
fi
tools/sweep.sh > /tmp/sw.txt 2>&1; sw=$?
echo "SW $(grep -c 'jit=same clif=same llvm=same' /tmp/sw.txt)/$(grep -c . /tmp/sw.txt)"
ASAN=1 tools/sweep.sh > /tmp/asan.txt 2>&1; as=$?
echo "ASAN $(grep -c 'jit=same clif=same llvm=same' /tmp/asan.txt)"
MODES=wasm tools/sweep.sh > /tmp/wasm.txt 2>&1; wa=$?
echo "WASM same=$(grep -c 'wasm=same' /tmp/wasm.txt) unsupported=$(grep -c 'wasm=unsupported' /tmp/wasm.txt) web=$(grep -c 'web=same' /tmp/wasm.txt)"
grep -v "jit=same clif=same llvm=same" /tmp/sw.txt /tmp/asan.txt; grep -v "wasm=same web=\(same\|skip\)\|wasm=unsupported" /tmp/wasm.txt
# every test binary runs (by default cargo stops at the first that fails,
# and the report then misses the others)
cargo test --release --no-fail-fast > /tmp/tests.txt 2>&1; te=$?
grep -E "^test result|FAILED|panicked" /tmp/tests.txt | head -40
li=0
if [ -n "${PAT_LINUX_HOST:-}" ]; then
    dir=${PAT_LINUX_DIR:-pat-check}
    rsync -a --delete -e "ssh -o ServerAliveInterval=30 -o ServerAliveCountMax=4" --exclude target --exclude .git ./ "$PAT_LINUX_HOST:$dir/" || li=1
    ssh -o ServerAliveInterval=30 -o ServerAliveCountMax=4 "$PAT_LINUX_HOST" "export PATH=\$HOME/bin:\$HOME/.cargo/bin:\$PATH; cd $dir && cargo build 2>&1 | grep -E '^error'; tools/sweep.sh > /tmp/linux_sw.txt 2>&1; sw=\$?; echo LINUX SW \$(grep -c 'jit=same clif=same llvm=same' /tmp/linux_sw.txt)/\$(grep -c . /tmp/linux_sw.txt); grep -v 'jit=same clif=same llvm=same' /tmp/linux_sw.txt; cargo test --release --no-fail-fast > /tmp/linux_tests.txt 2>&1; te=\$?; grep -E '^test result|FAILED|panicked' /tmp/linux_tests.txt | sed 's/^/LINUX /' | head -20; [ \$sw -eq 0 ] && [ \$te -eq 0 ]" || li=1
fi
if [ $sw -eq 0 ] && [ $as -eq 0 ] && [ $wa -eq 0 ] && [ $te -eq 0 ] && [ $li -eq 0 ]; then echo "CHECK PASSED"; else echo "CHECK FAILED"; exit 1; fi
