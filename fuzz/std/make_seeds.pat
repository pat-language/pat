"""Write the seed inputs of the std parsers' fuzzer (tools/fuzz_std.sh)
under the directory given as the first argument, one directory a parser.
The repository's own test data adds more (tools/fuzz_std.sh copies it)."""

from std.args import argv
from std.dataframe import read_df
from std.parquet import write_parquet

def put(dir: str, name: str, text: str) throws IoError:
    """Write one text seed.

    dir: the parser's seed directory.
    name: the file's name.
    text: its contents.
    throws IoError: it cannot be written.
    """
    makedirs(dir)?
    write_file(dir + "/" + name, text)?

def texts(root: str) throws IoError:
    """The text parsers' seeds.

    root: the seeds' directory.
    throws IoError: a file cannot be written.
    """
    var j = root + "/json"
    put(
        j,
        "object.json",
        "{\"a\": [1, 2.5, -3e-7, true, false, null], \"b\": {\"c\": \"d\\u00e9\\ud83d\\ude00\\n\"}}",
    )
    put(
        j,
        "numbers.json",
        "[0, -0, 1e400, -1E-400, 18446744073709551616, 9223372036854775807, -9223372036854775808, 0.1, 1.5e+20]",
    )
    put(j, "nested.json", "[[[[[[[[[[{\"k\": [[[[[]]]]]}]]]]]]]]]]")
    put(
        j,
        "strings.json",
        "[\"\", \"\\\"\\\\\\/\\b\\f\\n\\r\\t\", \"é漢字\", \"\\ud800\", \"\\udc00x\"]",
    )
    put(j, "special.json", "  [NaN, Infinity, -Infinity, {\"a\": 1, \"a\": 2}]  ")
    var y = root + "/yaml"
    put(
        y,
        "block.yaml",
        "a: 1\nb:\n  - x\n  - y: [1, 2, {c: d}]\n  - |\n    text\n    more\n  - >-\n    folded\n    line\nc: &x {k: v}\nd: *x\ne: !!str 12\nf: 'it''s'\ng: \"\\u00e9\\x41\\N\"\n",
    )
    put(
        y,
        "docs.yaml",
        "%YAML 1.2\n---\n- 1\n- 0x1f\n- 0o17\n- .inf\n- ~\n...\n--- !!map\n? [a]\n: b\n---\nplain\n  folded\n",
    )
    put(y, "merge.yaml", "base: &b {x: 1, y: 2}\nm:\n  <<: *b\n  y: 3\nyes: on\nt: 1:30\nn: 012\n")
    put(
        y,
        "tags.yaml",
        "%TAG !e! tag:example.com,2000:\n---\n- !e!foo bar\n- !<tag:yaml.org,2002:str> baz\n- !!s%C3%A9q [1]\n- !!binary aGVsbG8=\n",
    )
    var t = root + "/toml"
    put(
        t,
        "config.toml",
        "# a configuration\ntitle = \"x\"\nwhen = 1979-05-27T07:32:00-08:00\n[server]\nports = [8000, 8001]\nlimits = { cpu = 79.5, mem = 0x7fff_ffff }\ntimeout.read = 1e3\n[server.alpha]\nip = '10.0.0.1'\n[[users]]\nname = \"a\"\n[[users]]\nname = \"b\"\nroles = [\n  \"r\", # c\n]\n",
    )
    put(
        t,
        "strings.toml",
        "a = \"\\b\\t\\n\\f\\r\\\"\\\\\\u00e9\\U0001F600\"\nb = 'C:\\x'\nc = \"\"\"\nline \\\n  more\"\"\"\"\nd = '''\nraw ''\n'''\n\"q k\" = 1\n'l k' = 2\n",
    )
    put(
        t,
        "values.toml",
        "i = [+99, -17, 0, 1_000, 0xDEAD_beef, 0o755, 0b1101, 9223372036854775807, -9223372036854775808]\nf = [+1.0, -0.01, 5e+22, 6.626e-34, 224_617.445_991, inf, -inf, nan, -0.0]\nd = [1979-05-27, 07:32:00.5, 1979-05-27 07:32:00Z, 1979-05-27t00:32:00.999999]\nb = [true, false]\nn = [[[[{a = [{}]}]]]]\n",
    )
    put(
        t,
        "tables.toml",
        "[a.b.c]\nz = 1\n[a]\nb.d = 2\n[x.y]\n[x]\n[[p.q]]\n[p.q.r]\n[[p.q]]\nfruit.apple.color = \"red\"\n[fruit2]\napple.color = 'red'\n[fruit2.apple.texture]\nsmooth = true\n",
    )
    var c = root + "/csv"
    put(
        c,
        "simple.csv",
        "a,b,c\n1,2,3\n\"x, y\",\"he said \"\"hi\"\"\",z\r\n\n\"multi\nline\",\t,\n",
    )
    put(c, "unclosed.csv", "a,\"b\nc,d\ne\n")
    put(c, "tabs.csv", "a\tb\t\"c\td\"\n\"\"\t\"\"\"\"\té\n")
    var r = root + "/re"
    put(r, "digits.re", "([0-9]+)-([a-z]*)\nab 12-cd 345- é 6-x\n")
    put(r, "alt.re", "(a|bé)+x?$\nababéx\n")
    put(r, "class.re", "[[:alpha:]][^[:space:]]{1,3}\nhello wörld\n")
    put(r, "empty.re", "x*\nxaxx\n")
    put(r, "bounds.re", "^(ab){2,3}|c{0,1}[]a-]\n]ababab-c\n")
    var d = root + "/datetime"
    put(
        d,
        "forms.txt",
        "2023-01-15\n20230115\n2021-W01-1\n2021W017\n12:34\n12:34:56.789\n123456\n2023-01-15T12:34:56+02:00\n2023-01-15 24:00\n2023-01-15T12:34:56.123456Z\n2023-01-15T01:02:03,5-05:30:15\n0001-01-01\n9999-12-31T23:59:59.999999\n",
    )
    var k = root + "/codec"
    put(k, "b64.txt", "aGVsbG8gd29ybGQ=")
    put(k, "b64url.txt", "_-8_-w")
    put(k, "hex.txt", "DEADbeef0001")
    put(k, "utf8.txt", "héllo wörld 漢字 😀")
    var n = root + "/numbers"
    put(
        n,
        "numbers.txt",
        "0\n-17\n+42\n 7 \n9223372036854775807\n-9223372036854775808\n9223372036854775808\n1.5\n-0.0\n1e308\n1e309\n4.9e-324\n.5\n5.\ninf\n-Infinity\nnan\n0x10\n1_000\n٣\n",
    )

def binaries(root: str) throws IoError, ValueError:
    """The compressed and binary formats' seeds.

    root: the seeds' directory.
    throws IoError: a file cannot be written.
    throws ValueError: the parquet seed's frame cannot be read.
    """
    var gzd = root + "/gzip"
    makedirs(gzd)?
    var g = gz_open(gzd + "/small.gz", "w")?
    g.write("line one\nline two é\n\nlast without newline")?
    g.close()
    var b = gz_open(gzd + "/small.bgzf", "bgzf")?
    b.write("a\tb\nc\td\n")?
    b.close()
    write_file(gzd + "/plain.txt", "not compressed\nat all\n")?
    var bz = root + "/bgzf"
    makedirs(bz)?
    var w = gz_open(bz + "/small.bgzf", "bgzf")?
    for i in range(50):
        w.write(f"chr1\t{i * 10}\trecord {i}\n")?
    w.close()
    var pq = root + "/parquet"
    makedirs(pq)?
    write_file(pq + "/frame.csv", "i,f,s,b\n1,1.5,x,true\n-2,NaN,é,false\n3,0.25,,true\n")?
    var df = read_df(pq + "/frame.csv")
    write_parquet(df, pq + "/frame.parquet")
    remove(pq + "/frame.csv")?

def main() throws IoError, ValueError:
    """Write every seed under the first argument.

    throws IoError: a file cannot be written.
    throws ValueError: the parquet seed's frame cannot be read.
    """
    var root = argv()[0]
    texts(root)
    binaries(root)
