# Modules and packages

## One program, several files

A **module** is a `.pat` file. A program is the entry file given to `pat run` / `patc` — and, transitively, every file it imports. Here is a small three-file project, a shop:

```
shop/
  main.pat      # the entry point
  cart.pat      # the cart
  prices.pat    # the catalog
```

```pat
"""The catalog: item prices, and the VAT rate (private to this module)."""

private VAT: float = 0.2

var catalog: dict[str, float] = {"apple": 0.5, "bread": 1.2}

def price_with_vat(item: str) -> float:
    """The price of an item, VAT included.

    item: the item's name.
    returns: its price with VAT.
    """
    return catalog[item] * (1.0 + VAT)

print("prices loaded")

def main():
    """This main is ignored: only the entry's main runs."""
    print("prices main ran")
```

```pat
"""The shopping cart."""

import prices

class Cart:
    """A shopping cart.

    items: the items, in order.
    """
    items: list[str] = []

    def add(var self, item: str):
        """Add an item to the cart.

        item: the item's name.
        """
        self.items.append(item)

    def total(self) -> float:
        """The cart's total, VAT included.

        returns: the sum of the items' prices.
        """
        var t = 0.0
        for i in self.items:
            t += prices.price_with_vat(i)
        return t

print("cart loaded")
```

```pat
"""The shop's entry: build a cart and print its total."""

import cart
import prices as p
from std.math import sqrt

def main():
    """Run."""
    var c = cart.Cart()
    c.add("apple")
    c.add("bread")
    c.add("apple")
    print(c.total())
    print(len(p.catalog), sqrt(2.25))
```

```sh
$ cd shop && pat run --interp main.pat
prices loaded
cart loaded
2.64
2 1.5
```

## Importing: `import` and `from ... import ...`

Three import forms:

- `import cart` loads `cart.pat` and binds the name `cart` — the default alias is the **last component** of the path. You then reach `cart.Cart`, `cart.total`, etc.;
- `import prices as p` explicitly binds the alias `p` (here `p.catalog`, a global variable of the `prices` module, seen through the alias);
- `from std.math import sqrt` binds the name `sqrt` directly. `std.*` is the standard library: it is never a file, and its modules are imported with the same forms (`import std.math`, then `math.sqrt`). Importing a std module that does not exist, or a name pat does not define (`from std.process import turlututu`), is a compile error at the import line. `from std.X import n` accepts only the names `X` defines in its own sources: a name that belongs to another std module is the same error, naming that module (`from std.process import argv`: "it is in std.args"). A module sees only its own definitions, the builtins, std and the names it imports itself: a name another module defines or imports is not passed on to that module's importers — using it is a compile error at the use, naming the module to import it from, as Python's `NameError`.

The output clearly shows that modules initialize **in dependency order**: `prices` (imported by `cart`) runs before `cart`, and the entry runs last — each module exactly once, even when imported through two paths (`prices` is imported by `cart` and by the entry: "prices loaded" appears only once). Only the entry's `main` runs: the one in `prices.pat` is ignored.

Each file has its module docstring (mandatory, as seen in the introduction), and a file is a single module, whatever path imports it.

A **type alias** is imported like any other name a module defines: `from m import Limit` binds `Limit`, and `import m` reaches `m.Limit`. The alias names the same type in the importing module, with the names inside it meaning what they mean in the alias's own module. Here `m.pat` defines `type Limit = int[ge=1, le=100]`, and the entry imports it both ways:

```pat
"""Module m: a type alias."""

type Limit = int[ge=1, le=100]

var top: Limit = 100
```

```pat
"""Import a type alias like any other name."""

import m
from m import Limit

def clamp(x: Limit) -> Limit:
    """Clamp x into [1, 100].

    x: the value.
    returns: x, bounded.
    """
    if x < 1:
        return 1
    if x > 100:
        return 100
    return x

def main():
    """Run."""
    var a: Limit = 42
    var b: m.Limit = clamp(500)
    print(a, b, m.top)  # 42 100 100
```

```sh
$ pat run --interp main.pat
42 100 100
```

## Namespaces: two modules, the same names

Two modules can define the same names — here two `Vec2` and two `origin` — each reachable through its own module:

```pat
"""Flat vectors."""

class Vec2:
    """A 2D vector in cartesian form.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

var origin = Vec2(0.0, 0.0)
```

```pat
"""Polar vectors: the same names as flat, in their own namespace."""

class Vec2:
    """A 2D vector in polar form.

    r: the radius.
    t: the angle, in radians.
    """
    r: float
    t: float

var origin = Vec2(0.0, 0.0)
```

```pat
"""Two modules defining the same names."""

import flat
import polar as pol

def main():
    """Run."""
    var a: flat.Vec2 = flat.Vec2(3.0, 4.0)
    var p: pol.Vec2 = pol.Vec2(2.0, 0.5)
    print(a.x, a.y, p.r, p.t)
    print(flat.origin.x, pol.origin.r)
```

```sh
$ pat run --interp main.pat
3.0 4.0 2.0 0.5
0.0 0.0
```

`m.x` designates the `x` of the module bound to `m` — in an expression, in a type (`flat.Vec2`, `list[pol.Vec2]`) and in a pattern (`case m.Some(...)`); `m.x` where the module defines no `x` is an error. Inside a module, its own names are read unqualified. A name defined in several modules is bound under its qualified name (`polar.Vec2`) in the importing modules, while the entry keeps its plain name; `print` always shows the declared name (`Vec2(...)`), so a program's output does not depend on the other modules it imports. The language server resolves each use to the definition of its own module.

## `private`: names private to a module

A module-level binding declared `private` — here the VAT rate — exists only for its own module: `from prices import VAT` and `p.VAT` are compile errors, while the module itself uses it unqualified:

```pat
"""The shop's entry."""

from prices import VAT

def main():
    """Run."""
    print(VAT)  # ERROR: VAT is private in module prices
```

```sh
$ pat run --interp main.pat
main.pat:3:1: error: name `VAT` of module `prices` is private
```

(With the alias, the same `p.VAT` access produces: `name `VAT` of module `p` is private`.)

## Import errors

A name the module does not define is an error at import:

```pat
"""The shop's entry."""

import cart
from cart import nope

def main():
    """Run."""
    print(nope)
```

```sh
$ pat run --interp main.pat
main.pat:4:1: error: `cart` has no name `nope`
```

Importing a name that the module itself defines is an error too — import it under another name:

```pat
"""The shop's entry."""

import prices as p
from prices import catalog

var catalog = 1

def main():
    """Run."""
    print(catalog)
```

```sh
$ pat run --interp main.pat
main.pat:4:1: error: `catalog` is imported from `prices` and defined in this module (import it under another name: `catalog as ...`)
```

Finally, an import cycle is refused:

```pat
"""A."""

import b
```

```pat
"""B."""

import a
```

```sh
$ pat run --interp a.pat
b.pat:3:1: error: import cycle: a.pat -> b.pat -> a.pat
```

## Packages: `pat.toml` and dependencies

Beyond the program's directory, a **project** is a directory with a `pat.toml` manifest:

```
demo/
  pat.toml            # the manifest
  src/
    main.pat          # the entry (entry = "src/main.pat")
```

```toml
[package]
name = "shop"
entry = "src/main.pat"

[dependencies]
geo   = { path = "../geo/src" }   # a directory (project or plain module folder)
patty = { github = "pat-language/patty", tag = "v0.1.0" }   # a git repository (pat 0.7.4+)
```

`import geo.vectors` then resolves to `<geo>/vectors.pat` — that is `../geo/src/vectors.pat` here — and the bound alias is the last component, `vectors`:

```pat
"""The geo package's vectors."""

class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

var origin = Vec2(0.0, 0.0)
```

```pat
"""The shop's entry, using the geo dependency."""

import geo.vectors

def main():
    """Run."""
    var v = vectors.Vec2(3.0, 4.0)
    print(v.x, v.y, vectors.origin.x)
```

```sh
$ cd shop && pat run --interp src/main.pat
3.0 4.0 0.0
```

A dependency is a directory (`path`) or a git repository (`git = "<url>"` or `github = "owner/repo"`, with `tag`, `rev` or `branch`); pat fetches git dependencies on the first build and records their exact commits in `pat.lock`, committed with the project. There is no central registry: a package is its repository. A path dependency of the project replaces a git dependency of the same name anywhere in the graph, to work on a library locally. A dependency's `pat.toml` brings its own dependencies (transitively), and the same name bound to two different directories is an error. Inside `<geo>`, the package's modules import each other by their bare names (`import vectors`). The tools find the project from the file you give them: the closest `pat.toml` in the file's directory or above — `patc file.pat`, `pat run file.pat` and the language server thus resolve a project's imports.

### Auditing dependencies: `pat audit`

Before trusting a dependency — or a new version of one — `pat audit` reports what the code of the project and of every package it depends on is able to do. It runs offline: it reads `pat.toml`, `pat.lock` and the cache as they are, and fetches, builds and runs nothing (a git dependency missing from the cache is an error that says to run `pat fetch`). Each package's section names its source — the project's directory, a path dependency's directory, or a git dependency's URL, version and locked commit, with whether the cached source matches the lock — then lists the capabilities its code uses, each use with its `file:line:col`: `process` and `pty` (starting, waiting for, signaling another program), `net` (sockets), `fs-read` and `fs-write`, `env-read` and `env-write`, `gpu`, `ffi` (`extern "C"` declarations and foreign code), `unsafe` blocks, and `native` (`[native]` sections). A use through another package's function is reported as indirect, with the call path. The table of what gives each capability is in `spec/tooling.md`.

```sh
$ pat audit
app (the project)
  source: /tmp/a/app
  modules: 1
  capabilities: net, fs-read
    net:
      main.pat:12:13  connect
    fs-read (indirect):
      main.pat:11:11 calls load -> lib: src/lib.pat:13:12  read_file

lib (dependency)
  source: git /tmp/a/lib v1.0.2 (commit 92db1742…); the cached source matches the lock
  modules: 1
  capabilities: process, fs-read
    process:
      src/lib.pat:22:12  run_process
    fs-read:
      src/lib.pat:13:12  read_file
```

`pat audit --diff OLD_LOCK` reports only the capabilities each package gained or lost since another lock file — read it before accepting an update:

```sh
$ git show HEAD~1:pat.lock > /tmp/old.lock
$ pat update
$ pat audit --diff /tmp/old.lock
```

`pat audit --deny process,net` prints the report, then exits 1 with one `denied: <package> uses <capability>: <where>  <what>` line per use on stderr when a dependency — not the project itself — uses a denied capability; that is the CI check. `--json` prints the same report as data. Two limits: a method called by its operator (`a + b`) and a method on a type-parameter receiver are not followed; and for the project, only the files under the entry's directory are read (`tests/`, `bench/` are left out).
