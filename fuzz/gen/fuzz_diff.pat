"""Differential testing of pat's back ends (run by tools/fuzz_diff.sh):
random programs from fuzz/gen/gen.pat, each run in the interpreter, the
JIT, patc, patc --release and wasm; their outputs must be identical. A
difference, a crash or a timeout is minimised by deleting statements
while it persists, and saved under the found directory.

usage: fuzz_diff --work DIR --found DIR --pat PAT --patc PATC
                 [--first S] [--count N] [--jobs J]
                 [--modes interp,jit,clif,llvm,wasm]

Program `k` is gen.pat's program of seed `first + k`: `--first S
--count 1` makes the program of seed S again.
"""

from gen import generate
from std.args import argv, getopt
from std.task import par_map, set_threads

# seconds a build or a run may take
BUILD_TIMEOUT = 120
RUN_TIMEOUT = 10
# the most trials a minimisation runs
MIN_TRIES = 300

@clone
class Config:
    """What a run is asked to do.

    work: the work directory (programs, binaries, outputs).
    found: where findings are saved.
    pat: the `pat` binary.
    patc: the `patc` binary.
    modes: the modes run, the reference first.
    keep: whether a passing program's files are kept (one program run
        again).
    """
    work: str
    found: str
    pat: str
    patc: str
    modes: list[str]
    keep: bool

@clone
class Run:
    """A program run in one mode.

    mode: the mode.
    built: whether it compiled (always true for interp and jit, which
        report a compile error as their output).
    status: the run's exit status (124 or 137: a timeout).
    out: its standard output and error.
    """
    mode: str
    built: bool
    status: int
    out: str

@clone
class Result:
    """A program and what its runs showed.

    seed: its seed.
    path: its source.
    runs: one run a mode.
    valid: whether the reference mode ran it to its end.
    findings: the findings' signatures.
    """
    seed: int
    path: str
    runs: list[Run]
    valid: bool
    findings: list[str]

def quote(s: str) -> str:
    """A word quoted for /bin/sh.

    s: the word.
    returns: it in single quotes.
    """
    return "'" + s.replace("'", "'\\''") + "'"

def shell(cmd: str, out: str) -> int:
    """Run a shell command, its output and errors to a file.

    cmd: the command.
    out: the file.
    returns: its exit status (-1 when it cannot be started).
    """
    match run_process(["/bin/sh", "-c", cmd + " > " + quote(out) + " 2>&1"]):
        case Ok(p):
            return p.status
        case Err(_):
            return -1

def text_of(path: str) -> str:
    """A file's text, ill-formed UTF-8 replaced ("" when it cannot be
    read).

    path: the file.
    returns: the text.
    """
    match read_bytes(path):
        case Ok(b):
            return decode_utf8_lossy(b)
        case Err(_):
            return ""

def run_mode(cfg: Config, mode: str, src: str) -> Run:
    """Build (if the mode compiles) and run a program in a mode.

    cfg: the run's configuration.
    mode: interp, jit, clif, llvm or wasm.
    src: the program's source file.
    returns: the run.
    """
    var base = src.byte_slice(0, src.byte_len() - 4) + "." + mode
    remove(base + ".bin")
    remove(base + ".wasm")
    var out = base + ".out"
    var t = f"timeout -s KILL {RUN_TIMEOUT} "
    var bt = f"timeout -s KILL {BUILD_TIMEOUT} "
    if mode == "interp" or mode == "jit":
        var flag = " --interp" if mode == "interp" else ""
        var st = shell(t + quote(cfg.pat) + " run" + flag + " " + quote(src), out)
        return Run(mode, true, st, text_of(out).replace(src, "PROG"))
    var bin = base + (".wasm" if mode == "wasm" else ".bin")
    var extra = ""
    if mode == "llvm":
        extra = " --release"
    elif mode == "wasm":
        extra = " --target wasm"
    var bst = shell(
        bt + quote(cfg.patc) + " " + quote(src) + " -o " + quote(bin) + extra,
        base + ".build",
    )
    if bst != 0 or not exists(bin):
        return Run(mode, false, bst, text_of(base + ".build").replace(src, "PROG"))
    var cmd = t + (f"wasmtime run {quote(bin)}" if mode == "wasm" else quote(bin))
    var st = shell(cmd, out)
    return Run(mode, true, st, text_of(out))

def stable(s: str) -> str:
    """A message's first line, its digits blurred, at most 60 characters.

    s: the message.
    returns: the blurred line.
    """
    var line = s.trim().split("\n")[0]
    var out: list[str] = []
    for c in line:
        if c >= '0' and c <= '9':
            if len(out) == 0 or out[-1] != "#":
                out.append("#")
        else:
            out.append(str(c))
    var t = "".join(out)
    return t[:60] if len(t) > 60 else t

def classify(runs: list[Run]) -> (bool, list[str]):
    """Whether the reference run is valid, and the findings: a mode that
    does not build, a crash, a timeout, an output or status that differs
    from the reference's.

    runs: one run a mode, the reference first.
    returns: (valid, signatures).
    """
    var found: list[str] = []
    var base_run = runs[0]
    var valid = base_run.status == 0
    if not valid:
        if base_run.status == 124 or base_run.status == 137:
            found.append("timeout:" + base_run.mode)
        elif base_run.status >= 128:
            found.append("crash:" + base_run.mode + f":{base_run.status}")
        return (false, found)
    for k in range(1, len(runs)):
        var r = runs[k]
        if not r.built:
            if r.out.contains("does not support"):
                continue
            found.append("nocompile:" + r.mode + ":" + stable(r.out.split("error: ")[-1]))
        elif r.status == 124 or r.status == 137:
            found.append("timeout:" + r.mode)
        elif r.status >= 128 and r.mode != "wasm":
            found.append("crash:" + r.mode + f":{r.status}")
        elif r.status != base_run.status or r.out != base_run.out:
            found.append("diff:" + base_run.mode + "-" + r.mode)
    # the reference alone against every other mode, which agree: one
    # finding (most likely the reference's own)
    var diffs = [f for f in found if f.starts_with("diff:")]
    if len(runs) > 2 and len(diffs) == len(runs) - 1:
        var agree = true
        for k in range(2, len(runs)):
            if runs[k].out != runs[1].out or runs[k].status != runs[1].status:
                agree = false
        if agree:
            found = [f for f in found if not f.starts_with("diff:")]
            found.append("diff:" + base_run.mode + "-all")
    return (true, found)

def run_program(cfg: Config, seed: int, src: str, modes: list[str]) -> Result:
    """Run a program in the given modes.

    cfg: the run's configuration.
    seed: its seed.
    src: its source file.
    modes: the modes, the reference first.
    returns: the result.
    """
    var runs: list[Run] = []
    for m in modes:
        runs.append(run_mode(cfg, m, src))
    var c = classify(runs)
    return Result(seed, src, runs, c[0], c[1].clone())

def one(cfg: Config, seed: int) -> Result:
    """Generate the program of a seed and run it in every mode; its files
    are removed when it passes.

    cfg: the run's configuration.
    seed: the seed.
    returns: the result.
    """
    # a directory a program: patc writes the runtime's objects beside
    # the binary
    var dir = cfg.work + f"/p{seed}"
    match makedirs(dir):
        case Ok(_):
            pass
        case Err(e):
            return Result(seed, dir, [], false, ["driver:" + str(e)])
    var src = dir + f"/p{seed}.pat"
    match write_file(src, generate(seed)):
        case Ok(_):
            pass
        case Err(e):
            return Result(seed, src, [], false, ["driver:" + str(e)])
    var r = run_program(cfg, seed, src, cfg.modes)
    if r.valid and len(r.findings) == 0 and not cfg.keep:
        clean(dir)
    return r

def clean(dir: str):
    """Remove a directory and what it holds.

    dir: the directory.
    """
    shell("rm -rf " + quote(dir), "/dev/null")

def blocks(lines: list[str]) -> list[(int, int)]:
    """The statements a minimisation may delete: each line inside a
    function's body with the lines indented under it, the last first.

    lines: the program's lines.
    returns: (first line, end) ranges.
    """
    var out: list[(int, int)] = []
    for i in range(len(lines) - 1, -1, -1):
        var l = lines[i]
        var ind = l.byte_len() - l.trim_start().byte_len()
        if (
            ind < 4
            or l.trim() == ""
            or l.trim().starts_with("\"\"\"")
            or l.trim().starts_with("return ")
        ):
            continue
        var j = i + 1
        while j < len(lines):
            var m = lines[j]
            if m.trim() != "" and m.byte_len() - m.trim_start().byte_len() <= ind:
                break
            j += 1
        out.append((i, j))
    return out

def minimise(cfg: Config, sig: str, r: Result) -> str throws IoError:
    """Delete statements while the finding persists, in the reference
    mode and the mode the finding names.

    cfg: the run's configuration.
    sig: the finding's signature.
    r: the program's result.
    returns: the smallest program found.
    throws IoError: a trial program cannot be written.
    """
    var modes = [cfg.modes[0]]
    var target = sig
    if sig.ends_with("-all"):
        # the reference against all: minimised against the next mode
        modes.append(cfg.modes[1])
        target = "diff:" + cfg.modes[0] + "-" + cfg.modes[1]
    else:
        for m in cfg.modes:
            if m != cfg.modes[0] and (sig.contains(":" + m) or sig.ends_with("-" + m)):
                modes.append(m)
    var best = read_file(r.path)?.split("\n")
    var trial_dir = r.path.byte_slice(0, r.path.byte_len() - 4) + "_min"
    makedirs(trial_dir)?
    var trial_src = trial_dir + "/min.pat"
    var tries = 0
    var changed = true
    while changed and tries < MIN_TRIES:
        changed = false
        for b in blocks(best):
            if tries >= MIN_TRIES:
                break
            if b[1] > len(best):
                continue
            var trial: list[str] = best[:b[0]]
            trial.extend(best[b[1]:])
            write_file(trial_src, "\n".join(trial))?
            tries += 1
            var t = run_program(cfg, r.seed, trial_src, modes)
            if t.valid and target in t.findings:
                best = trial
                changed = true
    clean(trial_dir)
    return "\n".join(best)

def sig_name(sig: str) -> str:
    """A signature as part of a file name.

    sig: the signature.
    returns: its letters and digits, others as `_`, at most 50.
    """
    var out: list[str] = []
    for c in sig:
        if (
            (c >= 'a' and c <= 'z')
            or (c >= 'A' and c <= 'Z')
            or (c >= '0' and c <= '9')
            or c == '-'
        ):
            out.append(str(c))
        else:
            out.append("_")
    var t = "".join(out)
    return t[:50] if len(t) > 50 else t

def main() throws IoError, ValueError:
    """Generate and run the programs, then minimise and save each new
    finding.

    throws IoError: a file cannot be read or written.
    throws ValueError: the command line is malformed.
    """
    var parsed = getopt(argv(), "work,found,pat,patc,first,count,jobs,modes")
    var opts = parsed[1]
    for k in ["work", "found", "pat", "patc"]:
        if k not in opts:
            print(f"fuzz_diff: --{k} is required")
            return
    var first = opts.get("first").unwrap_or("1").parse_int().unwrap_or(1)
    var count = opts.get("count").unwrap_or("2000").parse_int().unwrap_or(2000)
    var jobs = opts.get("jobs").unwrap_or("8").parse_int().unwrap_or(8)
    var cfg = Config(
        opts["work"],
        opts["found"],
        opts["pat"],
        opts["patc"],
        opts.get("modes").unwrap_or("interp,jit,clif,llvm,wasm").split(","),
        count == 1,
    )
    set_threads(jobs)
    makedirs(cfg.work)?
    makedirs(cfg.found)?
    var t0 = perf_counter()
    var results = par_map([first + k for k in range(count)], lambda s: one(cfg, s))
    var invalid = 0
    var failed = 0
    var counts: dict[str, int] = {}
    var firsts: dict[str, Result] = {}
    for r in results:
        if not r.valid:
            invalid += 1
        if len(r.findings) > 0:
            failed += 1
        for sig in r.findings:
            if sig not in counts:
                counts[sig] = 0
                firsts[sig] = r.clone()
            counts[sig] = counts[sig] + 1
    print(
        f"{len(results)} programs (seeds {first} to {first + count - 1}) in {perf_counter() - t0:.0f} s: {invalid} the reference did not run, {failed} with findings, {len(counts)} signatures",
    )
    for sig in counts.keys():
        var r = firsts[sig]
        var small = minimise(cfg, sig, r)
        var name = cfg.found + "/" + sig_name(sig) + f"-seed{r.seed}"
        write_file(name + ".pat", small)?
        var check_dir = cfg.work + f"/check{r.seed}"
        makedirs(check_dir)?
        var m = check_dir + "/min.pat"
        write_file(m, small)?
        var again = run_program(cfg, r.seed, m, cfg.modes)
        clean(check_dir)
        var lines = [
            f"finding: {sig}",
            f"seed: {r.seed} (tools/fuzz_diff.sh --one {r.seed})",
            f"programs with this finding: {counts[sig]}",
        ]
        for run in again.runs:
            lines.append(f"--- {run.mode}: built {run.built}, status {run.status}")
            lines.append(
                run.out if run.out.byte_len() < 3000 else run.out.byte_slice(0, 3000) + "...",
            )
        write_file(name + ".txt", "\n".join(lines) + "\n")?
        print(f"  {counts[sig]:5} {sig}  ->  {name}.pat ({len(small.split("\n"))} lines)")
