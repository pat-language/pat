#!/usr/bin/env bash
# Check the agent skill in skill/pat/ against the installed pat.
#
# - every examples/NN_name.pat builds without a warning and, run on its
#   .in, prints exactly its .out on stdout;
# - every ```pat block of every .md file (guide.md and the topic files)
#   builds without a warning and prints exactly its `#>` lines on stdout
#   (trailing blanks aside), fed its `#<` lines on stdin. A block that
#   starts with a docstring is a whole program; any other block is the
#   body of a `main() throws IoError, ValueError` the script wraps around
#   it. Each program runs in an empty directory of its own, so a block
#   that writes a file (a figure, a CSV) writes it there;
# - patfmt --check passes on the examples and on every .md file.
#
# usage: tools/check_skill.sh        (PATC=..., PATFMT=... to pick the tools)
# (not -e: a build or a run that fails is recorded, and the rest still runs)
set -u
PATC=${PATC:-patc}
PATFMT=${PATFMT:-patfmt}
SKILL="$(cd "$(dirname "$0")/../skill/pat" && pwd)" || exit 2
WORK="$(mktemp -d)" || exit 2
trap 'rm -rf "$WORK"' EXIT
pass=0
fail=0

# check NAME SOURCE INPUT EXPECTED [trim]: build SOURCE, run it on INPUT,
# compare; with `trim`, the output's trailing blanks are dropped first
# (a `#>` line cannot keep them: patfmt strips them).
check() {
    local name=$1 src=$2 input=$3 expected=$4 trim=${5:-} bin="$WORK/bin" log="$WORK/log"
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
    rm -rf "$WORK/run" && mkdir "$WORK/run"
    (cd "$WORK/run" && "$bin" <"$input" >"$WORK/actual" 2>/dev/null)
    if [ -n "$trim" ]; then
        sed 's/[[:space:]]*$//' "$WORK/actual" >"$WORK/trimmed"
        mv "$WORK/trimmed" "$WORK/actual"
    fi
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

# Split each .md file: block_<line>.pat (wrapped when a snippet), .in, .out.
for md in "$SKILL"/*.md; do
    name=$(basename "$md")
    dir="$WORK/blocks/$name"
    mkdir -p "$dir"
    awk -v dir="$dir" '
        function flush(   i, prog, f) {
            f = dir "/block_" start
            prog = (n > 0 && body[1] ~ /^"""/)
            if (!prog) {
                print "\"\"\"A skill snippet.\"\"\"\n\ndef main() throws IoError, ValueError:\n    \"\"\"Run the snippet.\n\n    throws IoError: a file cannot be read or written.\n    throws ValueError: a bad value.\n    \"\"\"" > (f ".pat")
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
    ' "$md"
    for blk in $(cd "$dir" && ls block_*.pat 2>/dev/null | sort -t_ -k2 -n); do
        src="$dir/$blk"
        base="${src%.pat}"
        check "$name:${base##*_}" "$src" "$base.in" "$base.out" trim
    done
done

if "$PATFMT" --check "$SKILL"/examples/*.pat "$SKILL"/*.md >"$WORK/fmt" 2>&1; then
    pass=$((pass + 1))
else
    echo "FAIL patfmt --check:"
    sed 's/^/    /' "$WORK/fmt"
    fail=$((fail + 1))
fi

echo "skill check: $pass passed, $fail failed (with $(command -v "$PATC"))"
[ "$fail" -eq 0 ]
