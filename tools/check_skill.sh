#!/usr/bin/env bash
# Check the agent skill in skill/pat/ against the installed pat.
#
# - every examples/NN_name.pat builds without a warning and, run on its
#   .in, prints exactly its .out on stdout;
# - every ```pat block of guide.md builds without a warning and prints
#   exactly its `#>` lines on stdout, fed its `#<` lines on stdin. A block
#   that starts with a docstring is a whole program; any other block is
#   the body of a main() the script wraps around it;
# - patfmt --check passes on the examples and on guide.md.
#
# usage: tools/check_skill.sh        (PATC=..., PATFMT=... to pick the tools)
set -u
PATC=${PATC:-patc}
PATFMT=${PATFMT:-patfmt}
SKILL="$(cd "$(dirname "$0")/../skill/pat" && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
pass=0
fail=0

# check NAME SOURCE INPUT EXPECTED: build SOURCE, run it on INPUT, compare.
check() {
    local name=$1 src=$2 input=$3 expected=$4 bin="$WORK/bin" log="$WORK/log"
    if ! "$PATC" "$src" -o "$bin" >"$log" 2>&1; then
        echo "FAIL $name: does not build"
        sed 's/^/    /' "$log"
        fail=$((fail + 1))
        return
    fi
    if grep -q "warning:" "$log"; then
        echo "FAIL $name: builds with warnings"
        grep "warning:" "$log" | sed 's/^/    /'
        fail=$((fail + 1))
        return
    fi
    "$bin" <"$input" >"$WORK/actual" 2>/dev/null
    if ! diff -u "$expected" "$WORK/actual" >"$WORK/diff"; then
        echo "FAIL $name: wrong output"
        sed 's/^/    /' "$WORK/diff"
        fail=$((fail + 1))
        return
    fi
    pass=$((pass + 1))
}

for src in "$SKILL"/examples/*.pat; do
    base="${src%.pat}"
    check "examples/$(basename "$src")" "$src" "$base.in" "$base.out"
done

# Split guide.md: block_<line>.pat (wrapped when a snippet), .in, .out.
mkdir -p "$WORK/guide"
awk -v dir="$WORK/guide" '
    function flush(   i, prog, f) {
        f = dir "/block_" start
        prog = (n > 0 && body[1] ~ /^"""/)
        if (!prog) {
            print "\"\"\"A guide.md snippet.\"\"\"\n\ndef main():\n    \"\"\"Run the snippet.\"\"\"" > (f ".pat")
        }
        for (i = 1; i <= n; i++) {
            print (prog || body[i] == "" ? "" : "    ") body[i] > (f ".pat")
        }
        printf "" > (f ".in")
        printf "" > (f ".out")
        for (i = 1; i <= n; i++) {
            line = body[i]
            sub(/^ +/, "", line)
            if (line ~ /^#</) { sub(/^#< ?/, "", line); print line > (f ".in") }
            if (line ~ /^#>/) { sub(/^#> ?/, "", line); print line > (f ".out") }
        }
        close(f ".pat"); close(f ".in"); close(f ".out")
    }
    inblock && /^```/ { flush(); inblock = 0; next }
    inblock { body[++n] = $0; next }
    /^```pat[ \t]*$/ { inblock = 1; n = 0; start = NR + 1 }
' "$SKILL/guide.md"

for src in $(ls "$WORK"/guide/block_*.pat | sort -t_ -k2 -n); do
    base="${src%.pat}"
    check "guide.md:${base##*_}" "$src" "$base.in" "$base.out"
done

if "$PATFMT" --check "$SKILL"/examples/*.pat "$SKILL/guide.md" >"$WORK/fmt" 2>&1; then
    pass=$((pass + 1))
else
    echo "FAIL patfmt --check:"
    sed 's/^/    /' "$WORK/fmt"
    fail=$((fail + 1))
fi

echo "skill check: $pass passed, $fail failed (with $(command -v "$PATC"))"
[ "$fail" -eq 0 ]
