"""std.toml's cases: valid documents of each kind TOML 1.0.0 has, and
invalid ones, after toml-test's (github.com/toml-lang/toml-test)
categories. Each case prints its value as JSON or its error; the
expected lines are cases.expected beside this file."""

from std.json import json_dumps
from std.toml import toml_loads

VALID = [
    (
        "spec example",
        "# This is a TOML document\n\ntitle = \"TOML Example\"\n\n[owner]\nname = \"Tom Preston-Werner\"\ndob = 1979-05-27T07:32:00-08:00\n\n[database]\nenabled = true\nports = [ 8000, 8001, 8002 ]\ndata = [ [\"delta\", \"phi\"], [3.14] ]\ntemp_targets = { cpu = 79.5, case = 72.0 }\n\n[servers]\n\n[servers.alpha]\nip = \"10.0.0.1\"\nrole = \"frontend\"\n\n[servers.beta]\nip = \"10.0.0.2\"\nrole = \"backend\"\n",
    ),
    ("empty", ""),
    ("blank lines and comments", "\n  \t\n# only a comment\n   # another\n"),
    ("crlf", "a = 1\r\n[t]\r\nb = \"x\"\r\n"),
    ("no final line break", "a = 1"),
    (
        "keys",
        "bare_key = 1\nbare-key = 2\n1234 = 3\n\"127.0.0.1\" = 4\n\"ʎǝʞ\" = 5\n'quoted \"value\"' = 6\n\"\" = 7\n3.14159 = \"pi\"\n",
    ),
    (
        "dotted keys",
        "name = \"Orange\"\nphysical.color = \"orange\"\nphysical.shape = \"round\"\nsite.\"google.com\" = true\n fruit . flavor = \"banana\"\n",
    ),
    (
        "dotted keys out of order",
        "apple.type = \"fruit\"\norange.type = \"fruit\"\napple.skin = \"thin\"\n",
    ),
    (
        "basic strings",
        "s = \"I'm a string. \\\"You can quote me\\\". Name\\tJos\\u00E9\\nLocation\\tSF.\"\nescapes = \"\\b\\t\\n\\f\\r\\\"\\\\\"\nbig = \"\\U0001F600 \\u03B4\"\ntab = \"a\tb\"\n",
    ),
    (
        "literal strings",
        "winpath = 'C:\\Users\\nodejs\\templates'\nquoted = 'Tom \"Dubs\" Preston-Werner'\nregex = '<\\i\\c*\\s*>'\n",
    ),
    (
        "multi-line basic strings",
        "s1 = \"\"\"\nRoses are red\nViolets are blue\"\"\"\ns2 = \"\"\"\nThe quick brown \\\n\n\n  fox jumps over \\\n    the lazy dog.\"\"\"\ns3 = \"\"\"Here are two quotation marks: \"\". Simple enough.\"\"\"\ns4 = \"\"\"\"This,\" she said, \"is just a pointless statement.\"\"\"\"\ns5 = \"\"\"\"\"five\"\"\"\"\"\ncrlf = \"\"\"a\r\nb\"\"\"\n",
    ),
    (
        "multi-line literal strings",
        "regex2 = '''I [dw]on't need \\d{2} apples'''\nlines = '''\nThe first newline is\ntrimmed in raw strings.\n   All other whitespace\n   is preserved.\n'''\nquot15 = '''Here are fifteen quotation marks: \"\"\"\"\"\"\"\"\"\"\"\"\"\"\"'''\napos = ''''That,' she said, 'is still pointless.''''\n",
    ),
    (
        "integers",
        "a = +99\nb = 42\nc = 0\nd = -17\ne = 1_000\nf = 5_349_221\ng = 1_2_3_4_5\nh = 0xDEADBEEF\ni = 0xdead_beef\nj = 0o01234567\nk = 0o755\nl = 0b11010110\nm = 9223372036854775807\nn = -9223372036854775808\no = 0x7FFFFFFFFFFFFFFF\np = +0\nq = -0\n",
    ),
    (
        "floats",
        "a = +1.0\nb = 3.1415\nc = -0.01\nd = 5e+22\ne = 1e06\nf = -2E-2\ng = 6.626e-34\nh = 224_617.445_991_228\ni = inf\nj = +inf\nk = -inf\nl = -0.0\nm = 0e0\nn = 1e1_0\n",
    ),
    ("nan", "a = nan\nb = +nan\nc = -nan\n"),
    ("booleans", "t = true\nf = false\n"),
    (
        "offset date-times",
        "odt1 = 1979-05-27T07:32:00Z\nodt2 = 1979-05-27T00:32:00-07:00\nodt3 = 1979-05-27T00:32:00.999999-07:00\nodt4 = 1979-05-27 07:32:00Z\nlower = 1987-07-05t17:45:00z\n",
    ),
    (
        "local dates and times",
        "ldt1 = 1979-05-27T07:32:00\nldt2 = 1979-05-27T00:32:00.999999\nld1 = 1979-05-27\nlt1 = 07:32:00\nlt2 = 00:32:00.999999\nleap = 2000-02-29\nedge = [0001-01-01, 9999-12-31 23:59:59Z]\nleap_second = 1990-12-31T23:59:60Z\n",
    ),
    ("date-like strings", "s = \"1979-05-27T07:32:00Z\"\n"),
    (
        "arrays",
        "integers = [ 1, 2, 3 ]\ncolors = [ \"red\", \"yellow\", \"green\" ]\nnested_arrays_of_ints = [ [ 1, 2 ], [3, 4, 5] ]\nnested_mixed_array = [ [ 1, 2 ], [\"a\", \"b\", \"c\"] ]\nnumbers = [ 0.1, 0.2, 0.5, 1, 2, 5 ]\ncontributors = [\n  \"Foo Bar <foo@example.com>\",\n  { name = \"Baz Qux\", email = \"bazqux@example.com\", url = \"https://example.com/bazqux\" }\n]\nintegers3 = [\n  1,\n  2, # this is ok\n]\nempty = [ ]\nempty2 = [\n# only a comment\n]\n",
    ),
    (
        "inline tables",
        "name = { first = \"Tom\", last = \"Preston-Werner\" }\npoint = { x = 1, y = 2 }\nanimal = { type.name = \"pug\" }\nempty = {}\nnested = { a = { b = { c = [ { d = 1 } ] } } }\nspaces = {a=1,b=2}\n",
    ),
    (
        "tables",
        "[table-1]\nkey1 = \"some string\"\nkey2 = 123\n\n[table-2]\nkey1 = \"another string\"\nkey2 = 456\n\n[dog.\"tater.man\"]\ntype.name = \"pug\"\n\n[ j . \"ʞ\" . 'l' ]\nx = 1\n",
    ),
    (
        "implicit super-tables",
        "# [x] you\n# [x.y] don't\n# [x.y.z] need these\n[x.y.z.w] # for this to work\n\n[x] # defining a super-table afterward is ok\n",
    ),
    ("table after its sub-table", "[a.b]\nc = 1\n\n[a]\nd = 2\n"),
    (
        "sub-table of dotted keys",
        "[fruit]\napple.color = \"red\"\napple.taste.sweet = true\n\n[fruit.apple.texture]\nsmooth = true\n",
    ),
    (
        "arrays of tables",
        "[[products]]\nname = \"Hammer\"\nsku = 738594937\n\n[[products]]  # empty table within the array\n\n[[products]]\nname = \"Nail\"\nsku = 284758393\n\ncolor = \"gray\"\n",
    ),
    (
        "nested arrays of tables",
        "[[fruits]]\nname = \"apple\"\n\n[fruits.physical]  # subtable\ncolor = \"red\"\nshape = \"round\"\n\n[[fruits.varieties]]  # nested array of tables\nname = \"red delicious\"\n\n[[fruits.varieties]]\nname = \"granny smith\"\n\n\n[[fruits]]\nname = \"banana\"\n\n[[fruits.varieties]]\nname = \"plantain\"\n",
    ),
    ("comments after values", "a = 1 # one\nb = [ # open\n  2, # two\n] # close\n[t] # table\n"),
]

INVALID = [
    ("duplicate key", "name = \"Tom\"\nname = \"Pradyun\"\n"),
    ("duplicate quoted key", "spelling = \"favorite\"\n\"spelling\" = \"favourite\"\n"),
    ("key then dotted key", "a = 1\na.b = 2\n"),
    ("table defined twice", "[fruit]\napple = \"red\"\n\n[fruit]\norange = \"orange\"\n"),
    ("table over a key", "[fruit]\napple = \"red\"\n\n[fruit.apple]\ntexture = \"smooth\"\n"),
    ("table over dotted keys", "[fruit]\napple.color = \"red\"\n\n[fruit.apple]\nx = 1\n"),
    ("dotted keys into a defined table", "[a.b.c]\nz = 9\n\n[a]\nb.c.t = 9\n"),
    ("table header twice around a sub-table", "[a]\nb.c = 1\n\n[a.x]\n\n[a]\n"),
    (
        "inline table extended by a key",
        "[product]\ntype = { name = \"Nail\" }\ntype.edible = false\n",
    ),
    (
        "inline table extended by a header",
        "[product]\ntype.name = \"Nail\"\n\n[product.type]\nedible = false\n",
    ),
    ("inline table then its sub-table", "a = {}\n[a.b]\n"),
    ("array then a sub-table", "a = [{}]\n[a.b]\n"),
    ("dotted key into an array of tables", "[[t.a]]\n[t]\na.x = 1\n"),
    ("dotted key through an array", "a = [1]\na.b = 2\n"),
    ("key twice in an inline table", "a = { b = 1, b = 2 }\n"),
    ("array of tables over an array", "fruits = []\n\n[[fruits]]\n"),
    ("table over an array of tables", "[[a]]\n[a]\n"),
    ("array of tables over a table", "[a]\n[[a]]\n"),
    ("integer beyond 64 bits", "a = 9223372036854775808\n"),
    ("integer below 64 bits", "a = -9223372036854775809\n"),
    ("hex beyond 64 bits", "a = 0x8000000000000000\n"),
    ("leading zero", "a = 01\n"),
    ("signed hex", "a = +0xff\n"),
    ("capital prefix", "a = 0X1F\n"),
    ("double underscore", "a = 1__000\n"),
    ("trailing underscore", "a = 1_\n"),
    ("leading dot", "a = .5\n"),
    ("trailing dot", "a = 1.\n"),
    ("exponent without digits", "a = 1e\n"),
    ("capital inf", "a = Inf\n"),
    ("capital true", "a = True\n"),
    ("bad escape", "a = \"\\x41\"\n"),
    ("escape of a later TOML", "a = \"\\e\"\n"),
    ("surrogate escape", "a = \"\\uD800\"\n"),
    ("escape beyond Unicode", "a = \"\\U00110000\"\n"),
    ("short unicode escape", "a = \"\\u12\"\n"),
    ("backslash then space in a single-line string", "a = \"a\\ \nb\"\n"),
    ("control character in a string", "a = \"a\x01b\"\n"),
    ("delete in a literal string", "a = 'ab'\n"),
    ("control character in a comment", "a = 1 # \0\n"),
    ("bare carriage return", "a = 1\rb = 2\n"),
    ("line break in a string", "a = \"a\nb\"\n"),
    ("unterminated string", "a = \"abc\n"),
    ("unterminated multi-line string", "a = \"\"\"abc\n"),
    ("six quotes closing", "a = \"\"\"x\"\"\"\"\"\"\n"),
    ("multi-line key", "\"\"\"k\"\"\" = 1\n"),
    ("missing line break", "a = 1 b = 2\n"),
    ("missing line break after a header", "[a] b = 1\n"),
    ("text after a string", "a = \"x\" y\n"),
    ("key without a value", "a =\n"),
    ("value without a key", "= 1\n"),
    ("key without =", "a\n"),
    ("line break in an inline table", "a = { b = 1,\n c = 2 }\n"),
    ("trailing comma in an inline table", "a = { b = 1, }\n"),
    ("array without its comma", "a = [ 1 2 ]\n"),
    ("unclosed array", "a = [ 1, 2\n"),
    ("empty array element", "a = [ 1, , 2 ]\n"),
    ("unclosed header", "[a\nb = 1\n"),
    ("empty header", "[]\n"),
    ("header with a trailing dot", "[a.]\n"),
    ("spaced array of tables brackets", "[[a] ]\n"),
    ("bare word value", "a = hello\n"),
    ("February 29 of a common year", "a = 1999-02-29\n"),
    ("hour 24", "a = 24:00:00\n"),
    ("second 61", "a = 2006-01-01T00:00:61Z\n"),
    ("date-time without seconds", "a = 1979-05-27T07:32Z\n"),
    ("date without leading zeros", "a = 1979-5-27\n"),
    ("offset on a local time", "a = 07:32:00Z\n"),
    ("offset without minutes", "a = 1979-05-27T07:32:00+07\n"),
    ("fraction without digits", "a = 07:32:00.\n"),
]

def show(name: str, text: str):
    """Print a case's value as JSON, or its error.

    name: the case.
    text: its TOML.
    """
    print(f"== {name}")
    try:
        print(json_dumps(toml_loads(text), ensure_ascii = false))
    except ValueError as e:
        print(f"ERROR: {e.message()}")

def deep(name: str, text: str):
    """Print a deep case's JSON length, or its error.

    name: the case.
    text: its TOML.
    """
    print(f"== {name}")
    try:
        print(json_dumps(toml_loads(text)).byte_len())
    except ValueError as e:
        print(f"ERROR: {e.message()}")

def main():
    """Run every case, then the nesting limit's."""
    for c in VALID:
        show(c[0], c[1])
    show("byte order mark", str(char(65279)) + "a = 1\n")
    for c in INVALID:
        show(c[0], c[1])
    deep("511 nested arrays", "a = " + "[" * 511 + "]" * 511 + "\n")
    deep("512 nested arrays", "a = " + "[" * 512 + "]" * 512 + "\n")
    deep("512 nested tables", "[" + ".".join(["t"] * 512) + "]\n")
    deep("600 nested inline tables", "a = " + "{b = " * 600 + "1" + "}" * 600 + "\n")
