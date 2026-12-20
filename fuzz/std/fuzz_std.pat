"""The std parsers' fuzzer (run by tools/fuzz_std.sh): seeded mutants of
each parser's seed inputs, each run by the parser's harness in every
mode; a crash, an AddressSanitizer report, a timeout, memory past the
limit, a panic or outputs that differ between modes is a finding, saved
minimised under the found directory.

usage: fuzz_std --work DIR --found DIR --harness DIR --pat PAT
                [--parsers a,b] [--cases N] [--seed S] [--jobs J]
                [--modes interp,clif,llvm] [--data FILE]

The work directory holds `seeds/<parser>/` and `bin/<mode>/<parser>`
(the harnesses compiled by tools/fuzz_std.sh); the cases are written
under `cases/<parser>/`.
"""

from std.args import argv, getopt
from std.hash import fnv1a64
from std.random import Rng, pcg32
from std.task import par_map, set_threads

# seconds a run may take before it counts as a timeout
TIMEOUT = 5
# the maximum resident memory of a run, in bytes: 1 GB, 2 GB under
# AddressSanitizer (its shadow memory and quarantine)
MEMORY = 1 << 30
MEMORY_ASAN = 2 << 30
# the most cases a finding's minimisation runs
MIN_TRIES = 400

@clone
class Config:
    """What a run is asked to do.

    work: the work directory (seeds, compiled harnesses, cases).
    found: where findings are saved.
    harness: the directory of the harnesses' sources (the interpreter's).
    pat: the `pat` binary.
    data: the fixed data file of the tabix harness.
    modes: the modes run.
    seed: the mutations' seed.
    """
    work: str
    found: str
    harness: str
    pat: str
    data: str
    modes: list[str]
    seed: int

@clone
class Run:
    """One run of a harness on a case.

    mode: the mode.
    status: the exit status (128 + the signal's number when one ended it).
    out: the standard output.
    err: the standard error, the timing lines left out.
    rss: the maximum resident memory, in bytes.
    secs: the wall time, in seconds.
    """
    mode: str
    status: int
    out: str
    err: str
    rss: int
    secs: float

@clone
class Case:
    """A input run in every mode, and what it showed.

    parser: the parser.
    index: the case's number (with the seed, it makes the case again).
    path: the case's file.
    runs: one run a mode.
    findings: the findings' signatures (empty when it passed).
    """
    parser: str
    index: int
    path: str
    runs: list[Run]
    findings: list[str]

def quote(s: str) -> str:
    """A word quoted for /bin/sh.

    s: the word.
    returns: it in single quotes.
    """
    return "'" + s.replace("'", "'\\''") + "'"

def command(cfg: Config, mode: str, parser: str, input: str) -> list[str]:
    """The command that runs a parser's harness on a case in a mode.

    cfg: the run's configuration.
    mode: interp, clif or llvm.
    parser: the parser.
    input: the case's file.
    returns: the command's words.
    """
    var words: list[str] = []
    if mode == "interp":
        words = [cfg.pat, "run", "--interp", cfg.harness + "/" + parser + ".pat", input]
    else:
        words = [cfg.work + "/bin/" + mode + "/" + parser, input]
    if parser == "tabix":
        words.append(cfg.data)
    return words

def run_one(cfg: Config, mode: str, parser: str, input: str) -> Run:
    """Run a harness on a case under `timeout` and `/usr/bin/time -l`,
    its output to files beside the case.

    cfg: the run's configuration.
    mode: the mode.
    parser: the parser.
    input: the case's file.
    returns: the run.
    """
    var out = input + "." + mode + ".out"
    var err = input + "." + mode + ".err"
    var words = [quote(w) for w in command(cfg, mode, parser, input)]
    var sh = (
        "ASAN_OPTIONS=detect_leaks=0:quarantine_size_mb=16:malloc_context_size=5 /usr/bin/time -l timeout -s KILL "
        + str(TIMEOUT)
        + " "
        + " ".join(words)
        + " > "
        + quote(out)
        + " 2> "
        + quote(err)
    )
    var t0 = perf_counter()
    var status = -1
    match run_process(["/bin/sh", "-c", sh + "; echo $? > " + quote(input + "." + mode + ".status")]):
        case Ok(p):
            status = p.status
        case Err(e):
            return Run(mode, -1, "", "cannot run: " + str(e), 0, 0.0)
    var secs = perf_counter() - t0
    match read_file(input + "." + mode + ".status"):
        case Ok(t):
            match t.trim().parse_int():
                case Some(s):
                    status = s
                case None:
                    pass
        case Err(_):
            pass
    # the case's path is blurred: a trial case of the minimisation has
    # another
    var text = decode(out).replace(input, "CASE")
    var etext = decode(err).replace(input, "CASE")
    var rss = 0
    var kept: list[str] = []
    var timing = false
    for line in etext.split("\n"):
        if line.contains("maximum resident set size"):
            match line.trim().split(" ")[0].parse_int():
                case Some(n):
                    rss = n
                case None:
                    pass
            timing = true
        elif line.contains(" real ") and line.contains(" user ") and line.contains(" sys"):
            timing = true
        elif not timing:
            kept.append(line)
    return Run(mode, status, text, "\n".join(kept), rss, secs)

def decode(path: str) -> str:
    """A file's text, ill-formed UTF-8 replaced ("" when it cannot be
    read).

    path: the file.
    returns: its text.
    """
    match read_bytes(path):
        case Ok(b):
            return decode_utf8_lossy(b)
        case Err(_):
            return ""

def first_line_with(text: str, word: str) -> str:
    """The first line of a text holding a word.

    text: the text.
    word: the word.
    returns: the line, trimmed ("" when none holds it).
    """
    for line in text.split("\n"):
        if line.contains(word):
            return line.trim()
    return ""

def stable(s: str) -> str:
    """A message with its digits and paths blurred, so the same fault on
    other inputs gets the same signature.

    s: the message.
    returns: the blurred message, at most 80 characters.
    """
    var out: list[str] = []
    for c in s:
        if c >= '0' and c <= '9':
            if len(out) == 0 or out[-1] != "#":
                out.append("#")
        else:
            out.append(str(c))
    var t = "".join(out)
    if len(t) > 80:
        t = t[:80]
    return t

def classify(parser: str, runs: list[Run]) -> list[str]:
    """The findings a case's runs show.

    parser: the parser (parquet's interpreter mode is not compared).
    runs: one run a mode.
    returns: their signatures.
    """
    var found: list[str] = []
    for r in runs:
        var limit = MEMORY if r.mode == "interp" else MEMORY_ASAN
        if promised(parser, r):
            pass
        elif r.secs >= float(TIMEOUT) - 0.2 or r.status == 137:
            found.append("timeout:" + r.mode)
        elif r.err.contains("AddressSanitizer"):
            var line = first_line_with(r.err, "ERROR: AddressSanitizer")
            var kind = line
            var at = line.find("AddressSanitizer: ")
            if at >= 0:
                kind = line[at + 18:].split(" ")[0]
            found.append(
                "asan:" + r.mode + ":" + kind + ":" + stable(first_line_with(r.err, "#1 ")),
            )
        elif r.err.contains("panic:"):
            found.append("panic:" + r.mode + ":" + stable(first_line_with(r.err, "panic:")))
        elif r.status >= 128 or r.status < 0:
            found.append("crash:" + r.mode + ":" + str(r.status))
        elif r.status != 0:
            found.append(
                "exit:" + r.mode + ":" + str(r.status) + ":" + stable(r.err.trim().split("\n")[-1]),
            )
        if r.rss > limit:
            found.append("memory:" + r.mode)
    # outputs compared between the modes that ended cleanly or with the
    # panic the API promises (its message part of the output)
    var clean = [i for i in range(len(runs)) if (runs[i].status == 0 or promised(parser, runs[i])) and not (parser == "parquet" and runs[i].mode == "interp")]
    for k in range(1, len(clean)):
        if shown(runs[clean[k]]) != shown(runs[clean[0]]):
            found.append("diff:" + runs[clean[0]].mode + "-" + runs[clean[k]].mode)
    return found

def promised(parser: str, r: Run) -> bool:
    """Did a run end with the panic its API promises: `format`'s
    ValueError for a spec that does not apply (the fmt harness)?

    parser: the parser.
    r: the run.
    returns: whether it did, in time.
    """
    return (
        parser == "fmt"
        and r.status != 0
        and r.status < 128
        and r.secs < float(TIMEOUT) - 0.2
        and first_line_with(r.err, "panic:").starts_with("panic: ValueError: ")
    )

def shown(r: Run) -> str:
    """What a run showed: its output, and the panic line it ended with.

    r: the run.
    returns: the text compared between the modes.
    """
    return r.out + "\n" + first_line_with(r.err, "panic:")

def spliced(a: list[uint8], i: int, piece: list[uint8], j: int) -> list[uint8]:
    """Bytes with a range replaced, Python's `a[:i] + piece + a[j:]`.

    a: the bytes.
    i: the range's start.
    piece: what replaces it.
    j: the range's end.
    returns: the new bytes.
    """
    var out = a[:i]
    out.extend(piece.clone())
    out.extend(a[j:])
    return out

def mutant(rng: var Rng, seeds: list[list[uint8]], tokens: list[str]) -> list[uint8]:
    """A mutant of a seed: one to eight mutations stacked.

    rng: the generator.
    seeds: the parser's seeds.
    tokens: words of the parser's syntax to insert.
    returns: the mutant's bytes.
    """
    var data = seeds[rng.randrange(0, len(seeds))].clone()
    var n = rng.randint(1, 8)
    for _ in range(n):
        var k = rng.randrange(0, 10)
        var size = len(data)
        if size == 0:
            data.append(uint8(rng.randrange(0, 256)))
            continue
        var at = rng.randrange(0, size)
        if k == 0:
            # flip a bit
            data[at] = data[at] ^ uint8(1 << rng.randrange(0, 8))
        elif k == 1:
            # a byte set to an interesting value
            var vals = [
                0,
                255,
                127,
                128,
                10,
                13,
                9,
                34,
                92,
                58,
                91,
                123,
                48,
                57,
                45,
                0xC3,
                0xE2,
                0xF0,
            ]
            data[at] = uint8(vals[rng.randrange(0, len(vals))])
        elif k == 2:
            # random bytes inserted
            var m = rng.randint(1, 4)
            for _ in range(m):
                data.insert(at, uint8(rng.randrange(0, 256)))
        elif k == 3:
            # a range deleted
            var end = min(size, at + rng.randint(1, max(1, size // 8)))
            data = spliced(data, at, [], end)
        elif k == 4:
            # a range repeated elsewhere
            var end = min(size, at + rng.randint(1, 64))
            var piece = data[at:end]
            var to = rng.randrange(0, size + 1)
            data = spliced(data, to, piece, to)
        elif k == 5:
            # a piece of another seed spliced in
            var other = seeds[rng.randrange(0, len(seeds))]
            if len(other) > 0:
                var start = rng.randrange(0, len(other))
                var end = min(len(other), start + rng.randint(1, 128))
                data = spliced(data, at, other[start:end], at)
        elif k == 6:
            # truncated
            data = data[:at]
        elif k == 7:
            # a token of the syntax inserted
            var t = encode_utf8(tokens[rng.randrange(0, len(tokens))])
            data = spliced(data, at, t, at)
        elif k == 8:
            # a 1-, 2-, 4- or 8-byte little-endian field set to an extreme
            var width = [1, 2, 4, 8][rng.randrange(0, 4)]
            var v = [0, 255, 128, 127][rng.randrange(0, 4)]
            for j in range(width):
                if at + j < size:
                    data[at + j] = uint8(v if j == width - 1 or v == 0 or v == 255 else 255)
        else:
            # a byte incremented or decremented (a length or a count)
            data[at] = uint8((int(data[at]) + (1 if rng.randrange(0, 2) == 0 else 255)) % 256)
    if len(data) > 1 << 20:
        data = data[:1 << 20]
    return data

def tokens_of(parser: str) -> list[str]:
    """Words of a parser's syntax, which byte mutations rarely make.

    parser: the parser.
    returns: the words.
    """
    var common = [
        "\n",
        "\r\n",
        "\t",
        " ",
        "\\",
        "\"",
        "'",
        "é",
        " ",
        "\0",
        "9999999999999999999999",
        "-",
    ]
    if parser == "json":
        common.extend(
            [
                "[",
                "]",
                "{",
                "}",
                ":",
                ",",
                "null",
                "true",
                "1e999",
                "-0.0e-0",
                "\\u",
                "\\ud800",
                "\\u00e9",
                "NaN",
                "Infinity",
            ],
        )
        return common
    if parser == "yaml":
        common.extend(
            [
                ": ",
                "- ",
                "? ",
                "&a ",
                "*a",
                "!!str ",
                "!!int ",
                "!!map ",
                "!<x> ",
                "%TAG ! x\n",
                "%YAML 1.2\n",
                "---\n",
                "...\n",
                "|-\n",
                ">+2\n",
                "<<: ",
                "{",
                "}",
                "[",
                "]",
                "#",
                "\\x",
                "\\U0001F600",
                "%C3%A9",
                "~",
                "0x",
                "0o",
                ".inf",
            ],
        )
        return common
    if parser == "toml":
        common.extend(
            [
                "=",
                ".",
                "[",
                "]",
                "[[",
                "]]",
                "{",
                "}",
                ",",
                "\"",
                "'",
                "\"\"\"",
                "'''",
                "\\",
                "\\u00e9",
                "\\U0001F600",
                "#",
                "\r\n",
                "true",
                "inf",
                "nan",
                "0x",
                "0o",
                "0b",
                "_",
                "e+",
                "1979-05-27",
                "T07:32:00",
                " 07:32:00.999",
                "Z",
                "-08:00",
                "a.b.c",
            ],
        )
        return common
    if parser == "csv":
        common.extend([",", "\"\"", "\",\"", "\n\"", "\"\n"])
        return common
    if parser == "re":
        common.extend(
            [
                "(",
                ")",
                "[",
                "]",
                "[[:alpha:]]",
                "[^",
                "{2,3}",
                "{0,255}",
                "*",
                "+",
                "?",
                "|",
                "^",
                "$",
                ".",
                "\\1",
                "[:",
                ":]",
                "[=a=]",
                "[.a.]",
            ],
        )
        return common
    if parser == "datetime":
        common.extend(
            [
                "T",
                ":",
                "Z",
                "+",
                ".",
                ",",
                "W",
                "24:00",
                "00",
                "99",
                "-W53-7",
                "+14:00",
                "-23:59:59.999999",
            ],
        )
        return common
    if parser == "codec":
        common.extend(["=", "==", "+", "/", "_", "A", "z", "0", "f", "G"])
        return common
    if parser == "numbers":
        common.extend(["e", "E", "+", ".", "inf", "nan", "_", "0x", "1e-400", "٣", " "])
        return common
    if parser == "npy":
        common.extend(
            [
                "'descr': ",
                "'<f8'",
                "'|u1'",
                "'<i4'",
                "'<f2'",
                "'fortran_order': True",
                "'shape': ",
                "(",
                ")",
                ", ",
                ",)",
                "()",
                "0, ",
                "4611686018427387904",
                "9223372036854775807",
                "2305843009213693952, ",
            ],
        )
        return common
    if parser == "zip":
        common.extend(
            ["PK\x03\x04", "PK\x01\x02", "PK\x05\x06", "PK\x06\x06", "PK\x06\a", "\x01\0"],
        )
        return common
    if parser == "fmt":
        common.extend(
            [
                "<",
                ">",
                "^",
                "=",
                "+",
                "#",
                "0",
                ",",
                "_",
                ".",
                "d",
                "x",
                "X",
                "b",
                "o",
                "c",
                "e",
                "f",
                "g",
                "%",
                "s",
                "int\n",
                "float\n",
                "uint64\n",
                "float16\n",
                "1e308",
                "-0.0",
                "nan",
                "1114112",
            ],
        )
        return common
    return common

def seeds_of(dir: str) -> list[list[uint8]] throws IoError:
    """A parser's seeds.

    dir: its seed directory.
    returns: their bytes, by name.
    throws IoError: the directory cannot be read.
    """
    var out: list[list[uint8]] = []
    for name in list_dir(dir)?:
        if is_file(dir + "/" + name):
            out.append(read_bytes(dir + "/" + name)?)
    return out

def case_seed(cfg: Config, parser: str, index: int) -> uint64:
    """The generator seed of one input: the run's seed, the parser and the
    case's number, so a case is made again alone.

    cfg: the run's configuration.
    parser: the parser.
    index: the case's number.
    returns: the seed.
    """
    var h = fnv1a64(encode_utf8(f"{cfg.seed}:{parser}:{index}"))
    return h

def run_case(cfg: Config, parser: str, index: int, path: str) -> Case:
    """Run a case in every mode.

    cfg: the run's configuration.
    parser: the parser.
    index: the case's number.
    path: the case's file.
    returns: the case and its findings.
    """
    var runs: list[Run] = []
    for m in cfg.modes:
        runs.append(run_one(cfg, m, parser, path))
    var found = classify(parser, runs)
    return Case(parser, index, path, runs, found)

def still(cfg: Config, parser: str, sig: str, data: list[uint8], path: str) -> bool:
    """Whether a smaller case still shows a finding.

    cfg: the run's configuration.
    parser: the parser.
    sig: the finding's signature.
    data: the smaller case.
    path: where to write it.
    returns: true when its runs show the same signature.
    """
    match write_bytes(path, data):
        case Ok(_):
            pass
        case Err(_):
            return false
    var c = run_case(cfg, parser, -1, path)
    return sig in c.findings

def minimise(cfg: Config, parser: str, sig: str, data: list[uint8], path: str) -> list[uint8]:
    """Delete byte ranges, halving their size, while the finding stays.

    cfg: the run's configuration.
    parser: the parser.
    sig: the finding's signature.
    data: the failing case.
    path: where the trial cases are written.
    returns: the smallest case found.
    """
    var best = data.clone()
    var tries = 0
    # a timeout costs its whole limit at each try
    var budget = 12 if sig.starts_with("timeout") else MIN_TRIES
    var chunk = max(1, len(best) // 2)
    while chunk >= 1 and tries < budget:
        var i = 0
        var removed = false
        while i < len(best) and tries < budget:
            var trial = spliced(best, i, [], min(len(best), i + chunk))
            tries += 1
            if still(cfg, parser, sig, trial, path):
                best = move trial
                removed = true
            else:
                i += chunk
        if not removed:
            if chunk == 1:
                break
            chunk = chunk // 2
    return best

def without_mode(sig: str) -> str:
    """A signature without its mode (`panic:clif:x` is `panic:x`, any
    `diff:...` is `diff`).

    sig: the signature.
    returns: the kind and the rest.
    """
    var parts = sig.split(":")
    if parts[0] == "diff":
        # outputs that differ: one finding a case, whichever modes differ
        return "diff"
    if len(parts) < 2:
        return sig
    return parts[0] + ":" + ":".join(parts[2:])

def sig_name(sig: str) -> str:
    """A signature as part of a file name.

    sig: the signature.
    returns: its letters and digits, others as `_`, at most 60.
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
    return t[:60] if len(t) > 60 else t

def report(cfg: Config, c: Case, sig: str, small: list[uint8], original: int) -> str:
    """A finding's description.

    cfg: the run's configuration.
    c: the case that showed it (its runs on the minimised input).
    sig: the signature.
    small: the minimised input.
    original: the original input's size in bytes.
    returns: the text.
    """
    var lines = [
        f"parser: {c.parser}",
        f"finding: {sig}",
        f"reproduce: tools/fuzz_std.sh -p {c.parser} -s {cfg.seed} --case {c.index}",
        f"input: {len(small)} bytes minimised from {original}",
    ]
    for r in c.runs:
        lines.append(f"--- {r.mode}: status {r.status}, {r.secs:.2f} s, {r.rss // (1 << 20)} MB")
        var out = r.out if r.out.byte_len() < 2000 else r.out.byte_slice(0, 2000) + "..."
        var err = r.err if r.err.byte_len() < 4000 else r.err.byte_slice(0, 4000) + "..."
        lines.append("stdout:")
        lines.append(out)
        lines.append("stderr:")
        lines.append(err)
    return "\n".join(lines) + "\n"

def fuzz_parser(cfg: Config, parser: str, cases: int, only: int) throws IoError:
    """Fuzz one parser: its cases in parallel, then each new finding
    minimised and saved.

    cfg: the run's configuration.
    parser: the parser.
    cases: how many cases.
    only: a single case's number to run again (-1: all of them).
    throws IoError: the seeds cannot be read or a finding written.
    """
    var seeds = seeds_of(cfg.work + "/seeds/" + parser)
    if len(seeds) == 0:
        print(f"{parser}: no seeds")
        return
    var tokens = tokens_of(parser)
    var dir = cfg.work + "/cases/" + parser
    makedirs(dir)?
    var indexes = [i for i in range(cases)] if only < 0 else [only]
    var t0 = perf_counter()
    var results = par_map(indexes, lambda i: run_mutant(cfg, parser, i, seeds, tokens, dir))
    var counts: dict[str, int] = {}
    var first: dict[str, Case] = {}
    var failed = 0
    for c in results:
        if len(c.findings) > 0:
            failed += 1
        for sig in c.findings:
            if sig not in counts:
                counts[sig] = 0
                first[sig] = c.clone()
            counts[sig] = counts[sig] + 1
    print(
        f"{parser}: {len(results)} cases in {perf_counter() - t0:.0f} s, {failed} with findings, {len(counts)} signatures",
    )
    makedirs(cfg.found + "/" + parser)?
    # one finding a fault: the same signature in several modes of one
    # case is minimised once
    var done: list[str] = []
    for sig in counts.keys():
        var c = first[sig]
        var key = f"{c.index}:{without_mode(sig)}"
        if key in done:
            continue
        done.append(key)
        var data = read_bytes(c.path)?
        var trial = c.path + ".min"
        var small = minimise(cfg, parser, sig, data, trial)
        write_bytes(trial, small)?
        var again = run_case(cfg, parser, c.index, trial)
        var name = (
            cfg.found
            + "/"
            + parser
            + "/"
            + sig_name(sig)
            + "-"
            + f"{fnv1a64(small):016x}"[:8]
        )
        write_bytes(name + ".bin", small)?
        write_file(
            name + ".txt",
            report(cfg, again, sig, small, len(data)) + f"cases with this finding: {counts[sig]}\n",
        )?
        print(f"  {counts[sig]:5} {sig}  ->  {name}.bin ({len(small)} bytes)")

def run_mutant(
    cfg: Config,
    parser: str,
    index: int,
    seeds: list[list[uint8]],
    tokens: list[str],
    dir: str,
) -> Case:
    """Make one input and run it; its files are removed when it passes.

    cfg: the run's configuration.
    parser: the parser.
    index: the case's number.
    seeds: the parser's seeds.
    tokens: words of its syntax.
    dir: the parser's input directory.
    returns: the input.
    """
    var rng = pcg32(case_seed(cfg, parser, index))
    var data = mutant(rng, seeds, tokens)
    var path = dir + f"/case-{index}"
    match write_bytes(path, data):
        case Ok(_):
            pass
        case Err(e):
            return Case(parser, index, path, [], ["exit:driver:cannot write the input: " + str(e)])
    var c = run_case(cfg, parser, index, path)
    if len(c.findings) == 0:
        remove(path)
    for m in cfg.modes:
        for ext in [".out", ".err", ".status"]:
            remove(path + "." + m + ext)
    return c

def main() throws IoError, ValueError:
    """Parse the command line and fuzz each parser asked for.

    throws IoError: a file cannot be read or written.
    throws ValueError: the command line is malformed.
    """
    var parsed = getopt(argv(), "work,found,harness,pat,parsers,cases,seed,jobs,modes,data,case")
    var opts = parsed[1]
    for k in ["work", "found", "harness", "pat"]:
        if k not in opts:
            print(f"fuzz_std: --{k} is required")
            return
    var parsers = opts.get("parsers").unwrap_or("json,yaml,toml,csv,gzip,bgzf,tabix,re,datetime,codec,numbers,parquet,npy,zip,fmt,value").split(
        ",",
    )
    var cases = opts.get("cases").unwrap_or("2000").parse_int().unwrap_or(2000)
    var seed = opts.get("seed").unwrap_or("1").parse_int().unwrap_or(1)
    var jobs = opts.get("jobs").unwrap_or("8").parse_int().unwrap_or(8)
    var only = opts.get("case").unwrap_or("-1").parse_int().unwrap_or(-1)
    set_threads(jobs)
    var cfg = Config(
        opts["work"],
        opts["found"],
        opts["harness"],
        opts["pat"],
        opts.get("data").unwrap_or(""),
        opts.get("modes").unwrap_or("interp,clif,llvm").split(","),
        seed,
    )
    for p in parsers:
        fuzz_parser(cfg, p, cases, only)
