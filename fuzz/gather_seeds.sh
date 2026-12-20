#!/usr/bin/env bash
# Fill fuzz/seeds/ (not committed) with pat sources for the cargo fuzz
# targets: pat's own examples, tests, runtime library (std and core),
# skill and tools, and the pat files of public companion projects; and
# fuzz/file_seeds/<target>/ with the manifest, lock and notebook
# targets' files.
#
# usage: fuzz/gather_seeds.sh [COMPANION_DIR ...]
#
# Each COMPANION_DIR is a checkout of a public companion project, one of
# those named below (another directory is skipped). With no argument, the checkouts beside this pat checkout named patdyn, patty,
# patui, patapi, patsql, patcli, patedit, patorch and patlearn are used,
# those that exist. A seed is named after its project and path
# (`pat_examples_hello.pat`); a file over 64 KB, the targets' input limit,
# is split at top-level definitions into `<name>_<k>.pat`.
set -euo pipefail

FUZZ=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$FUZZ")
SEEDS=$FUZZ/seeds
LIMIT=65536
COMPANIONS="patdyn patty patui patapi patsql patcli patedit patorch patlearn"

rm -rf "$SEEDS"
mkdir -p "$SEEDS"

# list a checkout's .pat files, relative to it: git-tracked ones when it
# is a git checkout
pat_files() {
    local dir=$1; shift
    if git -C "$dir" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        git -C "$dir" ls-files -- "$@" | grep '\.pat$' || true
    else
        (cd "$dir" && find "$@" -name '*.pat' -type f 2>/dev/null) || true
    fi
}

# copy one file as a seed, split when it is over the limit
add() {
    local src=$1 name=$2
    local size
    size=$(wc -c < "$src")
    if [ "$size" -le "$LIMIT" ]; then
        cp "$src" "$SEEDS/$name.pat"
        return
    fi
    # a new piece starts at a top-level definition once the current one
    # holds 48 KB
    awk -v out="$SEEDS/$name" '
        BEGIN { k = 0; n = 0 }
        /^(def |class |@|async def )/ && n > 49152 { k++; n = 0 }
        { print > (out "_" k ".pat"); n += length($0) + 1 }
    ' "$src"
    # a piece still over the limit (one huge definition) is dropped
    for p in "$SEEDS/$name"_*.pat; do
        [ "$(wc -c < "$p")" -le "$LIMIT" ] || rm -f "$p"
    done
}

# gather PROJECT DIR [PATHS...]
gather() {
    local project=$1 dir=$2; shift 2
    local n=0 f
    while IFS= read -r f; do
        [ -n "$f" ] || continue
        add "$dir/$f" "${project}_$(printf '%s' "${f%.pat}" | tr '/' '_')"
        n=$((n + 1))
    done < <(pat_files "$dir" "$@")
    echo "$project: $n files"
}

gather pat "$ROOT" examples tests runtime skill tools

if [ $# -gt 0 ]; then
    for dir in "$@"; do
        name=$(basename "$(cd "$dir" && pwd)")
        case " $COMPANIONS " in
            *" $name "*) gather "$name" "$dir" ;;
            *) echo "$dir: not one of the public companions ($COMPANIONS), skipped" >&2 ;;
        esac
    done
else
    for c in $COMPANIONS; do
        if [ -d "$ROOT/../$c" ]; then
            gather "$c" "$ROOT/../$c"
        fi
    done
fi
echo "$(ls "$SEEDS" | wc -l | tr -d ' ') seeds in $SEEDS"

# the manifest, lock and notebook targets' seeds, in fuzz/file_seeds/
# (apart: libFuzzer reads a seed directory's subdirectories too): the
# pat.toml and pat.lock files of the checkouts beside pat, one of each
# written here, and two notebook state files
FILES=$FUZZ/file_seeds
rm -rf "$FILES"
mkdir -p "$FILES/manifest" "$FILES/lock" "$FILES/notebook"
n=0
while IFS= read -r f; do
    n=$((n + 1))
    case $f in
        *.toml) cp "$f" "$FILES/manifest/$n.toml" ;;
        *) cp "$f" "$FILES/lock/$n.lock" ;;
    esac
done < <(find "$ROOT" "$ROOT/.." -maxdepth 3 \( -name pat.toml -o -name pat.lock \) -type f -not -path '*/target/*' 2>/dev/null)
# and one of each, whatever is beside
cat > "$FILES/manifest/0.toml" <<'TOML'
[package]
name = "seed"
entry = "src/main.pat"
description = "a project with a dependency and a native library"

[pat]
version = "0.7.4"

[dependencies]
patdyn = { github = "pat-language/patdyn", tag = "v0.1.0" }

[native]
crate = "native"
lib = "seed_native"
c = ["c/*.c"]
include = ["c/include"]
cflags = "-O2"
libs = ["m"]
fork_safe = "true"
TOML
cat > "$FILES/lock/0.lock" <<'LOCK'
# written by pat; edit pat.toml instead

[[requirement]]
name = "patdyn"
url = "github.com/pat-language/patdyn"
tag = "v0.1.0"
dir = ""

[[package]]
name = "patdyn"
url = "github.com/pat-language/patdyn"
git = "https://github.com/pat-language/patdyn"
version = "v0.1.0"
commit = "e66b9f7f3901b2303eb1cae2c5e9f25b672d2632"
dir = ""
LOCK
echo "$(ls "$FILES/manifest" | wc -l | tr -d ' ') manifests, $(ls "$FILES/lock" | wc -l | tr -d ' ') locks"
# a state file: the magic, the metadata's length (8 bytes, little
# endian), the metadata (JSON), the values' bytes (an int 5, a str, a
# list of ints: runtime/c/runtime.c's value codec)
python3 -I - "$FILES/notebook" <<'PY'
import json, struct, sys

def w(x):
    return struct.pack("<q", x)

def ws(s):
    return w(len(s.encode())) + s.encode()

blob = w(0) + w(5) + w(3) + ws("hi") + w(5) + w(ord("i")) + w(2) + w(1) + w(2)
values = [{"name": "a", "at": 0, "len": 16}, {"name": "s", "at": 16, "len": 18}, {"name": "l", "at": 34, "len": 40}]
bound = {"source": "var a = 5\n", "restorable": True, "reads": [], "binds": ["a", "s", "l"], "mutates": [], "values": values, "output": "", "ms": 0.1}
shown = {"source": "print(1)\n", "restorable": False, "reads": [], "binds": [], "mutates": [], "values": [], "output": "1\n", "ms": 0.0}
for k, cells in enumerate([[bound], [shown, dict(bound, values=values[:1], reads=["x"])]]):
    meta = json.dumps({"cells": cells, "summaries": {}}).encode()
    open(f"{sys.argv[1]}/{k}.state", "wb").write(b"PATNB01\n" + struct.pack("<Q", len(meta)) + meta + blob)
PY
echo "2 notebook states in $FILES/notebook"
