"""Run pat's benchmarks against Python, PyPy, Nuitka, Rust and Mojo, and
write RESULTS.md.

Every implementation of a workload must print what CPython's prints and
write the same files; a mismatch stops the run. Times are wall-clock,
the best of as many runs as fill about --budget seconds (at least 3, at
most 100: a short run is repeated more, as hyperfine does), the build
excluded.

usage: python3 run.py [--reads N] [--budget SECONDS] [--work DIR] [--only pystone|kmer|filter|all]
needs: pat and patc (cargo build --release), python3 with nuitka, pypy,
rustc, mojo; the ~/.venv tools are used when present
"""

import argparse
import os
import platform
import re
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
VENV = os.path.expanduser("~/.venv/bin")


def tool(name: str) -> str:
    p = os.path.join(VENV, name)
    return p if os.path.exists(p) else shutil.which(name) or name


PY = tool("python3")
PYPY = tool("pypy")
MOJO = tool("mojo")
PAT = os.path.join(ROOT, "target/release/pat")
PATC = os.path.join(ROOT, "target/release/patc")


def run(cmd: list[str], cwd: str) -> str:
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit(f"failed: {' '.join(cmd)}\n{r.stderr}")
    return r.stdout


def repeats(first: float, budget: float) -> int:
    """How many runs fill the budget, given the first one's time."""
    return max(3, min(100, int(budget / max(first, 1e-3))))


def timed(cmd: list[str], cwd: str, budget: float) -> tuple[float, str, int]:
    """The best wall-clock time of the runs, the output, the run count."""
    t = time.perf_counter()
    out = run(cmd, cwd)
    best = time.perf_counter() - t
    n = repeats(best, budget)
    for _ in range(n - 1):
        t = time.perf_counter()
        out = run(cmd, cwd)
        best = min(best, time.perf_counter() - t)
    return best, out, n


def runtime_size() -> tuple[int, int]:
    """The C runtime's line count (core.c + dataframe.c + platform.c + pool.c + executor.c + green.c + context.c + generator.c + gz_deflate.c + gz_inflate.c) and its
    exported (non-static) pat_* functions: the value model is to shrink
    (ROADMAP, Phase 9)."""
    text = ""
    for name in ("core.c", "dataframe.c", "platform.c", "pool.c", "executor.c", "green.c", "context.c", "generator.c", "gz_deflate.c", "gz_inflate.c"):
        with open(os.path.join(ROOT, "runtime/c", name)) as f:
            text += f.read() + "\n"
    exported = set(re.findall(r"^(?!static)[A-Za-z_][\w \*]*?\b(pat_\w+)\s*\(", text, re.M))
    return text.count("\n"), len(exported)


def version(cmd: list[str]) -> str:
    r = subprocess.run(cmd, capture_output=True, text=True)
    return (r.stdout or r.stderr).strip().splitlines()[0]


def nuitka(script: str, work: str) -> str:
    out = os.path.join(work, "nuitka")
    run([PY, "-m", "nuitka", "--quiet", "--remove-output", f"--output-dir={out}", script], work)
    return os.path.join(out, os.path.splitext(os.path.basename(script))[0] + ".bin")


def builds(name: str, sub: str, work: str) -> dict[str, list[str]]:
    """The commands of each implementation of a workload (built here)."""
    src = os.path.join(HERE, sub)
    rs = os.path.join(work, f"{name}_rs")
    run(["rustc", "-O", "-o", rs, os.path.join(src, f"{name}.rs")], work)
    mj = os.path.join(work, f"{name}_mojo")
    run([MOJO, "build", os.path.join(src, f"{name}.mojo"), "-o", mj], work)
    pc = os.path.join(work, f"{name}_pat")
    run([PATC, os.path.join(src, f"{name}.pat"), "-o", pc, "--release"], work)
    return {
        "CPython": [PY, os.path.join(src, f"{name}.py")],
        "PyPy": [PYPY, os.path.join(src, f"{name}.py")],
        "Nuitka": [nuitka(os.path.join(src, f"{name}.py"), work)],
        "pat (compiled, --release)": [pc],
        "pat run (JIT)": [PAT, "run", os.path.join(src, f"{name}.pat")],
        "Rust (rustc -O, std)": [rs],
        "Mojo": [mj],
    }


def workload(title: str, name: str, sub: str, args: list[str], outfile: str | None, work: str, budget: float) -> list[str]:
    rows, ref, ref_file = [], None, None
    for impl, cmd in builds(name, sub, work).items():
        out_args = [a if a != "OUT" else f"{impl.split()[0].lower()}.out" for a in args]
        t, out, n = timed(cmd + out_args, work, budget)
        written = None
        if outfile:
            with open(os.path.join(work, out_args[-1]), "rb") as f:
                written = f.read()
        if ref is None:
            ref, ref_file = out, written
        elif out != ref or written != ref_file:
            sys.exit(f"{title}: {impl} differs from CPython")
        rows.append((impl, t, n))
        print(f"{title}: {impl}: {t:.3f} s (best of {n})", flush=True)
    base = rows[0][1]
    lines = [f"### {title}", "", "| implementation | time (s) | vs CPython | runs |", "|---|---:|---:|---:|"]
    for impl, t, n in rows:
        lines.append(f"| {impl} | {t:.3f} | {base / t:.1f}× | {n} |")
    return lines + ["", f"Output (identical for all): `{ref.splitlines()[0]}` …", ""]


def pystone(work: str, budget: float) -> list[str]:
    script = os.path.join(HERE, "pystone/pystone3.py")
    pc = os.path.join(work, "pystone_pat")
    run([PATC, os.path.join(ROOT, "examples/pystone.pat"), "-o", pc, "--release"], work)
    impls = {
        "CPython": [PY, script],
        "PyPy": [PYPY, script],
        "Nuitka": [nuitka(script, work)],
        "pat (compiled, --release)": [pc],
        "pat run (JIT)": [PAT, "run", os.path.join(ROOT, "examples/pystone.pat")],
    }
    rows = []
    for impl, cmd in impls.items():
        t = time.perf_counter()
        best = float(re.search(r"benchmarks at ([0-9.eE+-]+)", run(cmd, work)).group(1))
        n = repeats(time.perf_counter() - t, budget)
        for _ in range(n - 1):
            m = re.search(r"benchmarks at ([0-9.eE+-]+)", run(cmd, work))
            best = max(best, float(m.group(1)))
        rows.append((impl, best, n))
        print(f"pystone: {impl}: {best:.0f} (best of {n})", flush=True)
    base = rows[0][1]
    lines = ["### pystone (50,000 passes)", "", "| implementation | pystones/s | vs CPython | runs |", "|---|---:|---:|---:|"]
    for impl, v, n in rows:
        lines.append(f"| {impl} | {v / 1000:.0f}k | {v / base:.1f}× | {n} |")
    return lines + ["", "Rust and Mojo: not ported (pystone measures an interpreter's object model).", ""]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--reads", type=int, default=200_000)
    ap.add_argument("--budget", type=float, default=10.0)
    ap.add_argument("--work", default=os.path.join("/tmp", "pat_bench"))
    ap.add_argument("--only", choices=["pystone", "kmer", "filter", "all"], default="all")
    a = ap.parse_args()
    os.makedirs(a.work, exist_ok=True)
    data = os.path.join(a.work, "reads.fastq")
    if not os.path.exists(data):
        run([PY, os.path.join(HERE, "gen_fastq.py"), str(a.reads), data], a.work)
    machine = version(["sysctl", "-n", "machdep.cpu.brand_string"]) if platform.system() == "Darwin" else platform.processor()
    lines = [
        "# Benchmarks",
        "",
        "Written by `bench/run.py` (method: bench/README.md).",
        "",
        f"- machine: {machine}, {platform.system()} {platform.release()}",
        f"- pat: {version(['git', '-C', ROOT, 'rev-parse', '--short', 'HEAD'])}; {version([PY, '--version'])}; "
        f"PyPy {version([PYPY, '--version'])}; Nuitka {version([PY, '-m', 'nuitka', '--version'])}; "
        f"{version(['rustc', '--version'])}; {version([MOJO, '--version'])}",
        "- runtime: {:,} lines in runtime/c (core.c + dataframe.c + platform.c + pool.c + executor.c + green.c + context.c + generator.c + gz_deflate.c + gz_inflate.c), {} exported `pat_*` functions (in the source, all build configurations)".format(*runtime_size()),
        f"- data: {a.reads:,} reads of 150 bases ({os.path.getsize(data) / 1e6:.0f} MB), `gen_fastq.py`",
        f"- times: wall clock, best of the runs that fill about {a.budget:.0f} s (3 to 100; the `runs` column), build excluded",
        "",
    ]
    if a.only in ("kmer", "all"):
        lines += workload("k-mer counting (k = 21)", "kmer", "kmer", ["reads.fastq"], None, a.work, a.budget)
    if a.only in ("filter", "all"):
        lines += workload("FASTQ quality filter", "filter", "fastq", ["reads.fastq", "OUT"], "OUT", a.work, a.budget)
    if a.only in ("pystone", "all"):
        lines += pystone(a.work, a.budget)
    with open(os.path.join(HERE, "RESULTS.md"), "w") as f:
        f.write("\n".join(lines))
    print("wrote bench/RESULTS.md")


main()
