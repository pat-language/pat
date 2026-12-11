#!/usr/bin/env bash
# Fill fuzz/seeds/ (not committed) with pat sources for the cargo fuzz
# targets: pat's own examples, tests, runtime library (std and core),
# skill and tools, and the pat files of public companion projects.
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
