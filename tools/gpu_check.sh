#!/bin/bash
# Verify std.gpu on a real GPU box (a Linux machine with an NVIDIA GPU
# and the driver loaded, e.g. a cloud GPU instance, or a Mac through
# Metal). Not part of the sweep (examples/gpu/ is outside
# examples/*.pat) and not run by the full check — run it by hand where a
# GPU exists:
#
#   tools/gpu_check.sh                 # on the GPU machine, repo at cwd
#
# It prints the adapter wgpu sees, whether the Vulkan driver exposes
# VK_KHR_cooperative_matrix (needed for examples/gpu/coopmat.pat —
# full non-MIG T4/L4/L40S/A10/A100/H100 or RDNA3+ have it (Apple GPUs
# have 8 x 8 matrices only, through Metal; coopmat.pat asks for 16 x 16),
# MIG-sliced NV* Azure instances do not), then builds patc and runs
# every example in examples/gpu/ in both backends and under `pat run`
# (the JIT, which loads the shim as a shared library), and a `pat test`
# of a std.gpu test, checking the output.
#
# Needs on the box: rustup/cargo, clang as `cc` (the LLVM backend
# compiles .ll with it), build-essential, zlib1g-dev, libvulkan1,
# vulkan-tools. e.g. on Ubuntu:
#   sudo apt-get install -y clang build-essential zlib1g-dev libvulkan1 vulkan-tools
#   curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
# (not -e: a build or a run that fails is recorded, and the rest still runs;
# not pipefail: `echo "$out" | grep -q` may end the echo early)
set -u
cd "$(dirname "$0")/.." || exit 2
ROOT=$PWD

# `timeout SECONDS CMD...` on Linux and on macOS (which has no
# timeout(1)): perl's alarm ends the command when the time is up
timeout() {
    perl -e 'alarm shift; exec @ARGV' "$@"
}

echo "== adapter / driver =="
nvidia-smi -L 2>/dev/null || echo "(no nvidia-smi: not an NVIDIA box or driver not loaded)"
if command -v vulkaninfo >/dev/null 2>&1; then
    vulkaninfo --summary 2>/dev/null | grep -E "apiVersion|deviceName|driverName" | head -6
    if vulkaninfo 2>/dev/null | grep -qi "VK_KHR_cooperative_matrix"; then
        echo "cooperative matrix: YES (coopmat.pat should run)"
    else
        echo "cooperative matrix: NO (coopmat.pat will raise a catchable GpuError)"
    fi
else
    echo "(install vulkan-tools for the adapter/coopmat check)"
fi

export PATH="$HOME/.cargo/bin:$PATH"
echo "== build patc =="
# a failed build fails the check (its errors shown), whatever grep finds
blog=$(mktemp) || exit 2
if ! cargo build --release > "$blog" 2>&1; then
    grep -E "^error" -A6 "$blog" || tail -20 "$blog"
    rm -f "$blog"
    exit 1
fi
rm -f "$blog"
PATC=./target/release/patc
S=$(mktemp -d)
fail=0
PAT=./target/release/pat
for ex in vec_add vec_add_kernel coopmat matmul_kernel batch tiled_matmul kernel_cases sort_cases; do
    for mode in "--release" "" "jit"; do
        tag="$ex${mode:+-${mode#--}}"
        if [ "$mode" = jit ]; then
            out=$(timeout 300 $PAT run "examples/gpu/$ex.pat" 2>&1)
        else
            $PATC "examples/gpu/$ex.pat" -o "$S/$tag" $mode >/dev/null 2>&1 || { echo "$tag: COMPILE FAILED"; fail=1; continue; }
            out=$(cd "$S" && timeout 300 "./$tag" 2>&1)
        fi
        echo "--- $tag ---"
        echo "$out" | head -4
        case "$ex" in
            vec_add)
                echo "$out" | grep -q "0.0 2.0 510.0" && echo "$out" | grep -q "65280.0" \
                    && echo "$out" | grep -q "read_into / write_from: 0.0 2.0 510.0 256 of 256" || { echo "$tag: WRONG OUTPUT"; fail=1; } ;;
            vec_add_kernel)
                echo "$out" | grep -q "0.0 2.0 510.0" && echo "$out" | grep -q "65280.0" || { echo "$tag: WRONG OUTPUT"; fail=1; } ;;
            batch)
                echo "$out" | grep -q "1000 saxpy dispatches in one batch: 500.0 500.0" || { echo "$tag: WRONG OUTPUT"; fail=1; } ;;
            tiled_matmul)
                echo "$out" | grep -q "largest difference from the CPU's: 0.0" || { echo "$tag: WRONG OUTPUT"; fail=1; } ;;
            kernel_cases)
                # every case gave the CPU's values: the last line, N of N
                # (the cases that did not are printed)
                echo "$out" | tail -1 | awk '$1 == "kernel" && $2 == "cases:" && $4 == "of" && $3 == $5 && $3 > 0 { ok = 1 } END { exit !ok }' \
                    || { echo "$out" | grep -v ": ok$"; echo "$tag: WRONG OUTPUT"; fail=1; } ;;
            sort_cases)
                # every sort gave the CPU's stable order: the last line, N of N
                echo "$out" | tail -1 | awk '$1 == "sort" && $2 == "cases:" && $4 == "of" && $3 == $5 && $3 > 0 { ok = 1 } END { exit !ok }' \
                    || { echo "$out" | grep -v ": ok$"; echo "$tag: WRONG OUTPUT"; fail=1; } ;;
            coopmat|matmul_kernel)
                # f16 bits: 16x16 ones * twos -> 32.0 = 0x5000 = 20480
                if echo "$out" | grep -q "20480 20480"; then echo "$tag: $ex RAN (20480 20480 = f16 32.0)"
                elif echo "$out" | grep -q "GpuError"; then echo "$tag: $ex unsupported here (GpuError, expected without tensor cores)"
                else echo "$tag: WRONG OUTPUT"; fail=1; fi ;;
        esac
    done
done
# a std.gpu test under `pat test`
cat > "$S/test_gpu.pat" <<'PAT'
"""std.gpu under pat test."""

from std.gpu import gpu, gpu_buffer, GpuError, GpuBuffer

def test_roundtrip() throws GpuError:
    """A buffer written and read back.

    throws GpuError: no GPU.
    """
    var dev = gpu()
    var b: GpuBuffer[float32] = gpu_buffer(dev, 3)
    b.write([float32(1.5), float32(2.5), float32(3.5)])
    assert b.read()[2] == float32(3.5)
PAT
out=$(cd "$S" && timeout 300 "$ROOT/$PAT" test test_gpu.pat 2>&1)
echo "--- pat test ---"
echo "$out" | tail -3
echo "$out" | grep -q "test_gpu.pat::test_roundtrip ... ok" || { echo "pat test: FAILED"; fail=1; }
# a buffer's copy through a raw pointer outside `unsafe` is refused
cat > "$S/raw_outside.pat" <<'PAT'
"""read_into outside unsafe."""

from std.gpu import gpu, gpu_buffer, GpuError, GpuBuffer

def main() throws GpuError:
    """Run.

    throws GpuError: no GPU.
    """
    var b: GpuBuffer[float32] = gpu_buffer(gpu(), 4)
    var p: ptr[float32] = null()
    b.read_into(p)
PAT
out=$($PATC "$S/raw_outside.pat" -o "$S/raw_outside" 2>&1)
echo "--- read_into outside unsafe ---"
echo "$out" | tail -1
echo "$out" | grep -q "\`read_into\` works on raw memory: call it inside an \`unsafe\` block" || { echo "read_into outside unsafe: NOT REFUSED"; fail=1; }
rm -rf "$S"
[ "$fail" -eq 0 ] && echo "GPU CHECK PASSED" || echo "GPU CHECK FAILED"
exit $fail
