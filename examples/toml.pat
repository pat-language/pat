"""std.toml: a server's configuration file read into a Json value.

Reads a configuration with tables, dotted keys, an array of tables,
inline tables, multi-line strings, numbers in four bases and a date,
reads its values through Json's accessors, and refuses malformed
texts (each error names its line and column).
"""

from std.toml import toml_loads

CONFIG = "# the server's configuration\ntitle = \"notebook server\"\nstarted = 2026-12-13T09:30:00+01:00\n\n[server]\nsocket = \"/run/notebook.sock\"\nmode = 0o660\nworkers = 4\ntimeout.read = 30.5\ntimeout.write = 1e1\n\n[server.limits]\nmax_body = 16_777_216\nmask = 0xff_ff\nflags = 0b1010\n\n[[users]]\nname = \"ada\"\nroles = [\"admin\", \"write\"]\n\n[[users]]\nname = \"bob\"\nroles = [\n  \"read\",  # read only\n]\nhome = { dir = 'C:\\Users\\bob', quota = inf }\n\n[motd]\ntext = \"\"\"\nWelcome, \\\n  friend.\nTabs:\\there.\"\"\"\nraw = '''\nno \\escapes '' here'''\n"

BAD = [
    "a = 1\na = 2\n",
    "[t]\n[t]\n",
    "p = { x = 1 }\np.y = 2\n",
    "n = 9223372036854775808\n",
    "s = \"\\q\"\n",
    "a = 1 b = 2\n",
    "d = 2026-02-29\n",
    "x = [1, 2\n",
]

def main() throws ValueError:
    """Read the configuration, then the malformed texts.

    throws ValueError: the configuration is refused.
    """
    var c = toml_loads(CONFIG)
    print(c)
    print(f"title {c.get("title").unwrap().as_str().unwrap()}")
    print(f"started {c.get("started").unwrap().as_str().unwrap()}")
    var server = c.get("server").unwrap()
    print(f"mode {server.get("mode").unwrap().as_int().unwrap()}")
    print(f"read timeout {server.get("timeout").unwrap().get("read").unwrap().as_float().unwrap()}")
    var limits = server.get("limits").unwrap()
    print(f"max body {limits.get("max_body").unwrap().as_int().unwrap()}")
    print(f"mask {limits.get("mask").unwrap().as_int().unwrap()}")
    for u in c.get("users").unwrap().as_list().unwrap():
        var roles = u.get("roles").unwrap().as_list().unwrap()
        print(f"user {u.get("name").unwrap().as_str().unwrap()}: {len(roles)} roles")
    var home = c.get("users").unwrap().at(1).unwrap().get("home").unwrap()
    print(home)
    print(c.get("motd").unwrap().get("text").unwrap().as_str().unwrap())
    print(c.get("motd").unwrap().get("raw").unwrap().as_str().unwrap())
    for t in BAD:
        try:
            print(toml_loads(t))
        except ValueError as e:
            print(f"refused: {e.message()}")
