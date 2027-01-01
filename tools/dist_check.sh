#!/bin/bash
# Check a release archive (tools/dist.sh): extracted into a fresh
# directory, every mode works from there, with the source tree out of
# reach.
#
#   tools/dist_check.sh <archive> [--hide DIR] [--gpu]
#
# --hide DIR  renames DIR (the source tree the archive was built from)
#             for the duration of the checks and back at the end, so a
#             binary that still reads the build tree fails
# --gpu       a std.gpu failure fails the check (by default a machine
#             without a GPU reports it skipped)
#
# Each example runs in the interpreter (the reference) and through
# `pat run`, `patc` and `patc --release`, outputs compared; then
# `--target wasm` (when wasm-ld, a WASI sysroot and node or wasmtime are
# there), `pat test`, the REPL, `pat new` + `pat build`, std.parquet,
# std.gpu, patfmt and pat-lsp. The build cache is a fresh directory
# (XDG_CACHE_HOME): the C runtime compiles from the archive's sources.
# Prints DIST CHECK PASSED or DIST CHECK FAILED.
#
# On Windows, under a POSIX shell (`sh tools/dist_check.sh <archive.zip>`)
# with its tools on the PATH and no C compiler: the archive's own has to
# serve. The archive goes to a directory whose name has a space and an
# accent. std.gpu and std.parquet are refused there by their name.
# (not -e: a build or a run that fails is recorded, and the rest still runs)
set -u
here=$(cd "$(dirname "$0")/.." && pwd)
archive=
hide=
need_gpu=0
while [ $# -gt 0 ]; do
  case "$1" in
    --hide) hide=$(cd "$2" && pwd); shift 2 ;;
    --gpu) need_gpu=1; shift ;;
    *) archive=$1; shift ;;
  esac
done
[ -f "$archive" ] || { echo "usage: tools/dist_check.sh <archive> [--hide DIR] [--gpu]" >&2; exit 2; }
archive=$(cd "$(dirname "$archive")" && pwd)/$(basename "$archive")

windows=
exe=
case "$archive" in *windows*.zip) windows=1; exe=.exe ;; esac
if [ -n "$windows" ]; then
  T="$(cygpath -m "$TEMP" 2> /dev/null || echo "$TEMP" | tr '\\\\' /)/pat dist é $$"
  mkdir -p "$T" || exit 2
else
  T=$(mktemp -d "${TMPDIR:-/tmp}/pat-dist-check.XXXXXX") || exit 2
fi
mkdir -p "$T/install" "$T/work" "$T/cache" || exit 2
if [ -n "$windows" ]; then unzip -q "$archive" -d "$T/install"; else tar xzf "$archive" -C "$T/install"; fi || { echo "cannot extract $archive"; exit 2; }
top=$(ls "$T/install")
BIN=$T/install/$top/bin
(cd "$T/install" && find . | sort) > "$T/files.before"
# the examples, copied before the tree is hidden
for f in fizzbuzz generators stdlib dataframe kitchen_sink; do
  cp "$here/examples/$f.pat" "$T/work/" || exit 2
done
cp "$here/examples/gpu/vec_add_kernel.pat" "$T/work/gpu.pat" || exit 2

restore() {
  if [ -n "$hide" ] && [ -d "$hide.dist-hidden" ]; then
    mv "$hide.dist-hidden" "$hide"
  fi
}
if [ -n "$hide" ]; then
  mv "$hide" "$hide.dist-hidden" || { echo "cannot hide $hide"; exit 2; }
  trap restore EXIT INT TERM
fi

if [ -n "$windows" ]; then
  for c in cc gcc clang ar ld; do
    if command -v $c > /dev/null; then echo "$(command -v $c) is on the PATH: take it off"; exit 2; fi
  done
  PATH="$BIN;$PATH"
  unset CC
else
  PATH="$BIN:$PATH"
fi
export PATH XDG_CACHE_HOME="$T/cache"
unset PAT_HOME PAT_RUNTIME PAT_CFLAGS
cd "$T/work" || exit 2
fail=0
ok() { printf '%-40s ok\n' "$1"; }
bad() { printf '%-40s FAILED %s\n' "$1" "${2:-}"; fail=1; }
skip() { printf '%-40s skipped (%s)\n' "$1" "$2"; }
same() { cmp -s "$1" "$2"; }

echo "dist check: $top in $T/install"
for n in fizzbuzz generators stdlib dataframe kitchen_sink; do
  if ! pat run --interp "$n.pat" > "$n.interp" 2>&1 < /dev/null || ! [ -s "$n.interp" ]; then
    bad "$n: pat run --interp" "$(head -3 "$n.interp")"; continue
  fi
  pat run "$n.pat" > "$n.jit" 2>&1 < /dev/null
  same "$n.interp" "$n.jit" && ok "$n: pat run" || bad "$n: pat run" "(differs from --interp)"
  if patc "$n.pat" -o "$n.dev$exe" > "$n.dev.err" 2>&1; then
    ./"$n.dev$exe" > "$n.dev.out" 2>&1 < /dev/null
    same "$n.interp" "$n.dev.out" && ok "$n: patc" || bad "$n: patc" "(output differs)"
  else
    bad "$n: patc" "$(head -3 "$n.dev.err")"
  fi
  if patc "$n.pat" -o "$n.rel$exe" --release > "$n.rel.err" 2>&1; then
    ./"$n.rel$exe" > "$n.rel.out" 2>&1 < /dev/null
    same "$n.interp" "$n.rel.out" && ok "$n: patc --release" || bad "$n: patc --release" "(output differs)"
  else
    bad "$n: patc --release" "$(head -3 "$n.rel.err")"
  fi
done

# the wasm target, run by the archive's browser host under node (else
# by wasmtime)
host=$T/install/$top/lib/pat/runtime/web/run_node.mjs
for n in fizzbuzz generators; do
  if ! command -v wasm-ld > /dev/null && ! [ -x /opt/homebrew/opt/lld/bin/wasm-ld ]; then
    skip "$n: patc --target wasm" "no wasm-ld"; continue
  fi
  if ! patc "$n.pat" -o "$n.wasm" --target wasm > "$n.wasm.err" 2>&1; then
    if grep -q "WASI sysroot\|wasm-opt" "$n.wasm.err"; then skip "$n: patc --target wasm" "$(head -1 "$n.wasm.err")"; else bad "$n: patc --target wasm" "$(head -3 "$n.wasm.err")"; fi
    continue
  fi
  if command -v node > /dev/null; then
    node "$host" "$n.wasm" > "$n.wasm.out" 2>&1 < /dev/null
  elif command -v wasmtime > /dev/null; then
    wasmtime run --dir=. "$n.wasm" > "$n.wasm.out" 2>&1 < /dev/null
  else
    skip "$n: patc --target wasm" "no node nor wasmtime to run it"; continue
  fi
  same "$n.interp" "$n.wasm.out" && ok "$n: patc --target wasm" || bad "$n: patc --target wasm" "(output differs)"
done

# pat test
cat > t.pat <<'EOF'
"""Tests the release check runs."""

def test_sum():
    """Sum of a list."""
    assert sum([1, 2, 3]) == 6

def test_text():
    """A formatted string."""
    assert f"{1 + 1}" == "2"
EOF
for m in "" --interp; do
  if pat test $m t.pat > "test$m.out" 2>&1 && grep -q "test_text ... ok" "test$m.out"; then ok "pat test $m"; else bad "pat test $m" "$(tail -3 "test$m.out")"; fi
done

# the REPL
for m in "" --interp; do
  out=$(printf 'var x = 20\nprint(x * 2 + 2)\n' | pat repl $m 2>&1)
  case "$out" in *42*) ok "pat repl $m" ;; *) bad "pat repl $m" "$out" ;; esac
done

# a project: pat new, pat build, pat build --release
if pat new demo > /dev/null 2>&1 && (cd demo && pat build > ../build.out 2>&1 && pat build --release >> ../build.out 2>&1); then
  a=$("demo/target/debug/demo$exe" 2>&1); b=$("demo/target/release/demo$exe" 2>&1); c=$(cd demo && pat run 2>&1)
  [ -n "$a" ] && [ "$a" = "$b" ] && [ "$a" = "$c" ] && ok "pat new + pat build (dev, release)" || bad "pat new + pat build" "('$a' '$b' '$c')"
else
  bad "pat new + pat build" "$(tail -3 build.out 2>/dev/null)"
fi

# child processes, pipes, and TLS up to the connection, with no network
cat > net.pat <<'EOF'
"""A child process, and an https URL that nobody serves."""

from std.http import http_request
from std.process import run_process

async def ask() -> bool:
    """Whether the connection is refused.

    returns: it.
    """
    try:
        await http_request("GET", "https://127.0.0.1:1/")
        return false
    except IoError as e:
        return e.message().starts_with("connect 127.0.0.1:1: ")

def main() throws IoError:
    """Both.

    throws IoError: the child does not start.
    """
    var r = run_process(["pat", "run", "--interp", "fizzbuzz.pat"])?
    print(r.status, r.out == read_file("fizzbuzz.interp")?, block_on(ask()))
EOF
want="0 true true"
for m in "" --interp; do
  got=$(pat run $m net.pat 2>&1); [ "$got" = "$want" ] && ok "std.process, std.http: pat run $m" || bad "std.process, std.http: pat run $m" "$got"
done
for r in "" --release; do
  if patc net.pat -o "net$exe" $r > net.err 2>&1; then
    got=$("./net$exe" 2>&1); [ "$got" = "$want" ] && ok "std.process, std.http: patc $r" || bad "std.process, std.http: patc $r" "$got"
  else
    bad "std.process, std.http: patc $r" "$(head -3 net.err)"
  fi
done

# std.parquet: the shim loaded by pat run, linked by patc
cat > pq.pat <<'EOF'
"""std.parquet: a frame written to parquet and read back."""

from std.dataframe import read_df, read_parquet, write_parquet

def main() throws IoError, ValueError:
    """CSV -> frame -> parquet -> frame, compared.

    throws IoError: a file cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv("sales.csv", [["order", "amount"], ["1", "42.50"], ["2", "18.00"]], ',')?
    var df = read_df("sales.csv")
    write_parquet(df, "sales.parquet")
    var back = read_parquet("sales.parquet")
    print(back.schema())
    print(back.height, back == df)
    remove("sales.csv")?
    remove("sales.parquet")?
EOF
if [ -z "$windows" ]; then
want=$(printf '[order: int, amount: float]\n2 true')
got=$(pat run pq.pat 2>&1); [ "$got" = "$want" ] && ok "std.parquet: pat run" || bad "std.parquet: pat run" "$got"
for r in "" --release; do
  if patc pq.pat -o pq $r > pq.err 2>&1; then
    got=$(./pq 2>&1); [ "$got" = "$want" ] && ok "std.parquet: patc $r" || bad "std.parquet: patc $r" "$got"
  else
    bad "std.parquet: patc $r" "$(head -3 pq.err)"
  fi
done

# std.gpu: the shim loaded by pat run, linked by patc
pat run gpu.pat > gpu.jit 2>&1; je=$?
if [ $je -ne 0 ] && [ $need_gpu = 0 ] && grep -qi "no device\|no adapter\|GpuError" gpu.jit; then
  skip "std.gpu" "$(head -1 gpu.jit)"
elif [ $je -ne 0 ]; then
  bad "std.gpu: pat run" "$(head -3 gpu.jit)"
else
  ok "std.gpu: pat run ($(head -1 gpu.jit))"
  for r in "" --release; do
    if patc gpu.pat -o gpu $r > gpu.err 2>&1; then
      ./gpu > gpu.out 2>&1; same gpu.jit gpu.out && ok "std.gpu: patc $r" || bad "std.gpu: patc $r" "(output differs)"
    else
      bad "std.gpu: patc $r" "$(head -3 gpu.err)"
    fi
  done
fi
else
for m in parquet gpu; do
  [ $m = parquet ] && f=pq || f=gpu
  if patc $f.pat -o $f > $f.err 2>&1 || ! grep -q "std.$m is not supported on Windows yet" $f.err; then bad "std.$m: refused" "$(head -3 $f.err)"; else ok "std.$m: refused"; fi
done
fi

# patfmt
printf 'def main():\n    print(  1+2 )\n' > fmt.pat
patfmt -w fmt.pat > /dev/null 2>&1
patfmt --check fmt.pat > /dev/null 2>&1 && grep -q "print(1 + 2)" fmt.pat && ok "patfmt" || bad "patfmt" "$(cat fmt.pat)"

# pat-lsp: initialize, a document with an error (its diagnostic), the
# definition of a standard-library function (the archive's copy of its
# source), shutdown
msg() { printf 'Content-Length: %d\r\n\r\n%s' "${#1}" "$1"; }
uri="file://${windows:+/}$(echo "$T" | sed 's/ /%20/g')/work/lsp.pat"
printf 'from std.stats import mean\n\ndef main():\n    print(mean([1.0, 2.0]))\n    var y: int = "s"\n' > lsp.pat
text='from std.stats import mean\n\ndef main():\n    print(mean([1.0, 2.0]))\n    var y: int = \"s\"\n'
{
  msg '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}'
  msg '{"jsonrpc":"2.0","method":"initialized","params":{}}'
  msg "{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didOpen\",\"params\":{\"textDocument\":{\"uri\":\"$uri\",\"languageId\":\"pat\",\"version\":1,\"text\":\"$text\"}}}"
  msg "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"textDocument/definition\",\"params\":{\"textDocument\":{\"uri\":\"$uri\"},\"position\":{\"line\":3,\"character\":11}}}"
  sleep 3
  msg '{"jsonrpc":"2.0","id":3,"method":"shutdown"}'
  msg '{"jsonrpc":"2.0","method":"exit"}'
} | pat-lsp > lsp.out 2> lsp.err
if grep -q '"capabilities"' lsp.out && grep -q 'publishDiagnostics' lsp.out && grep -q "lib/pat/runtime/std/stats.pat" lsp.out; then
  ok "pat-lsp"
else
  bad "pat-lsp" "$(head -c 600 lsp.out) $(head -3 lsp.err)"
fi

# no binary names the build tree
if [ -n "$hide" ]; then
  leaks=$(grep -l -a -F "$hide" "$BIN"/* "$T/install/$top"/lib/pat/lib/* 2>/dev/null)
  [ -z "$leaks" ] && ok "no build-tree path in the binaries" || bad "no build-tree path in the binaries" "$leaks"
fi

# nothing written in the installation (the cache took the objects)
(cd "$T/install" && find . | sort) > "$T/files.after"
if same "$T/files.before" "$T/files.after"; then
  ok "installation left unwritten"
else
  bad "installation left unwritten" "$(diff "$T/files.before" "$T/files.after" | head -5)"
fi

cd / && rm -rf "$T"
if [ $fail = 0 ]; then echo "DIST CHECK PASSED"; else echo "DIST CHECK FAILED"; fi
exit $fail
