# Les modules et les paquets

## Un programme, plusieurs fichiers

Un **module** est un fichier `.pat`. Un programme, c'est le fichier d'entrée donné à `pat run` / `patc` — et, transitivement, tous les fichiers qu'il importe. Voici un petit projet de trois fichiers, une boutique :

```
shop/
  main.pat      # l'entrée
  cart.pat      # le panier
  prices.pat    # le catalogue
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

## Importer : `import` et `from ... import ...`

Trois formes d'import :

- `import cart` charge `cart.pat` et lie le nom `cart` — l'alias par défaut est le **dernier composant** du chemin. On atteint ensuite `cart.Cart`, `cart.total`, etc. ;
- `import prices as p` lie explicitement l'alias `p` (ici `p.catalog`, une variable globale du module `prices`, vue à travers l'alias) ;
- `from std.math import sqrt` lie directement le nom `sqrt`. `std.*` est la bibliothèque standard : ce n'est jamais un fichier, et ses modules s'importent avec les mêmes formes (`import std.math`, puis `math.sqrt`). Importer un module de `std` qui n'existe pas, ou un nom que pat ne définit pas (`from std.process import turlututu`), est une erreur de compilation à la ligne de l'import. `from std.X import n` n'accepte que les noms que `X` définit dans ses propres sources : un nom qui appartient à un autre module de `std` est la même erreur, en nommant ce module (`from std.process import argv` : « it is in std.args »). Un module ne voit que ses propres définitions, les builtins, std et les noms qu'il importe lui-même : un nom qu'un autre module définit ou importe n'est pas transmis aux importateurs de ce module — l'utiliser est une erreur de compilation à l'usage, en nommant le module d'où l'importer, comme le `NameError` de Python.

On lit bien dans la sortie que les modules s'initialisent **dans l'ordre des dépendances** : `prices` (importé par `cart`) s'exécute avant `cart`, et l'entrée s'exécute en dernier — chaque module exactement une fois, même importé par deux chemins (`prices` est importé par `cart` et par l'entrée : « prices loaded » n'apparaît qu'une fois). Seul le `main` de l'entrée s'exécute : celui de `prices.pat` est ignoré.

Les modules de `std` qu'un programme importe s'initialisent **avant ceux du programme** : une instruction de haut niveau qui appelle dans `std` trouve les liaisons de niveau module de `std` déjà en place. Une **conversion numérique d'un littéral** — `uint64(0x8000000000000000)`, `int32(-1)`, `float32(1.5)` — est une constante, repliée à chaque lecture comme le littéral qu'elle vaut ; une variable globale de type à largeur fixe (`var COUNT = uint64(0)`) est un simple mot en mémoire de données, dont la lecture est un chargement :

```pat
"""Top-level bindings: std initializes first, conversions of literals are constants."""

from std.random import chacha8

NEG_ZERO = uint64(0x8000000000000000)
var COUNT = uint64(0)
var FIRST = chacha8(uint64(7)).randrange(0, 100, 32)

def main():
    """Read the constant, change the var global."""
    print(FIRST, NEG_ZERO >> uint64(63))
    COUNT += uint64(41)
    print(COUNT)
```

```sh
$ pat run --interp globals.pat
14 1
41
$ pat run globals.pat
14 1
41
```

(`var FIRST = chacha8(...)` appelle dans `std.random` au niveau haut : les liaisons de `std` sont déjà en place, l'appel réussit. `NEG_ZERO >> uint64(63)` vaut 1, le bit de signe.)

Chaque fichier a sa docstring de module (obligatoire, comme vu dans l'introduction), et un fichier est un seul module, quel que soit le chemin qui l'importe.

Un **alias de type** s'importe comme n'importe quel autre nom défini par un module : `from m import Limit` lie `Limit`, et `import m` atteint `m.Limit`. L'alias désigne le même type dans le module importateur, les noms à l'intérieur signifiant ce qu'ils signifient dans le module de l'alias. Ici `m.pat` définit `type Limit = int[ge=1, le=100]`, et l'entrée l'importe des deux façons :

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

## Les espaces de noms : deux modules, les mêmes noms

Deux modules peuvent définir les mêmes noms — ici deux `Vec2` et deux `origin` — chacun joignable à travers son propre module :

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

`m.x` désigne le `x` du module lié à `m` — dans une expression, dans un type (`flat.Vec2`, `list[pol.Vec2]`) et dans un motif (`case m.Some(...)`) ; `m.x` où le module ne définit pas `x` est une erreur. À l'intérieur d'un module, ses propres noms se lisent sans qualification. Un nom défini dans plusieurs modules se lie sous son nom qualifié (`polar.Vec2`) dans les modules importés, tandis que l'entrée garde son nom ; `print` affiche toujours le nom déclaré (`Vec2(...)`), donc la sortie d'un programme ne dépend pas des autres modules qu'il importe. Le serveur de langage résout chaque usage vers la définition de son propre module.

## `private` : les noms propres à un module

Une liaison de niveau module déclarée `private` — ici le taux de TVA — n'existe que pour son propre module : `from prices import VAT` et `p.VAT` sont des erreurs de compilation, tandis que le module lui-même l'utilise sans qualification :

```pat
"""The shop's entry."""

from prices import VAT

def main():
    """Run."""
    print(VAT)  # ERREUR : VAT est privée dans le module prices
```

```sh
$ pat run --interp main.pat
main.pat:3:1: error: name `VAT` of module `prices` is private
```

(Avec l'alias, le même accès `p.VAT` produit : `name `VAT` of module `p` is private`.)

## Les erreurs d'import

Un nom que le module ne définit pas est une erreur à l'import :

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

Importer un nom que le module définit lui-même est une erreur aussi — importez-le sous un autre nom :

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

Enfin, un cycle d'imports est refusé :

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

## Les paquets : `pat.toml` et les dépendances

Au-delà du répertoire du programme, un **projet** est un répertoire avec un manifeste `pat.toml` :

```
demo/
  pat.toml            # le manifeste
  src/
    main.pat          # l'entrée (entry = "src/main.pat")
```

```toml
[package]
name = "shop"
entry = "src/main.pat"

[dependencies]
geo   = { path = "../geo/src" }   # un répertoire (projet ou simple dossier de modules)
patty = { github = "pat-language/patty", tag = "v0.1.0" }   # un dépôt git (pat 0.7.4+)
```

`import geo.vectors` se résout alors en `<geo>/vectors.pat` — c'est-à-dire `../geo/src/vectors.pat` ici — et l'alias lié est le dernier composant, `vectors` :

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

Une dépendance est un répertoire (`path`) ou un dépôt git (`git = "<url>"` ou `github = "owner/repo"`, avec `tag`, `rev` ou `branch`) ; pat récupère les dépendances git au premier build et note leurs commits exacts dans `pat.lock`, versionné avec le projet. Il n'y a pas de registre central : un paquet, c'est son dépôt. Une dépendance à chemin du projet remplace une dépendance git de même nom partout dans le graphe, pour travailler localement sur une bibliothèque. Le `pat.toml` d'une dépendance apporte ses propres dépendances (transitivement), et un même nom lié à deux répertoires différents est une erreur. À l'intérieur de `<geo>`, les modules du paquet s'importent entre eux par leurs noms nus (`import vectors`). Les outils trouvent le projet depuis le fichier qu'on leur donne : le `pat.toml` le plus proche dans le répertoire du fichier ou au-dessus — `patc file.pat`, `pat run file.pat` et le serveur de langage résolvent ainsi les imports d'un projet.

### Auditer les dépendances : `pat audit`

Avant de faire confiance à une dépendance — ou à une nouvelle version d'une dépendance — `pat audit` rapporte ce que le code du projet et celui de chaque paquet dont il dépend est capable de faire. La commande travaille hors ligne : elle lit `pat.toml`, `pat.lock` et le cache tels quels, et ne récupère, ne compile et n'exécute rien (une dépendance git absente du cache est une erreur qui dit de lancer `pat fetch`). La section de chaque paquet nomme sa source — le répertoire du projet, le répertoire d'une dépendance à chemin, ou l'URL, la version et le commit verrouillé d'une dépendance git, avec l'indication de si la source en cache correspond au verrou — puis liste les capacités que son code utilise, chaque utilisation avec son `file:line:col` : `process` et `pty` (démarrer, attendre, signaler un autre programme), `net` (sockets), `fs-read` et `fs-write`, `env-read` et `env-write`, `gpu`, `ffi` (déclarations `extern "C"` et code étranger), les blocs `unsafe`, et `native` (sections `[native]`). Une utilisation via la fonction d'un autre paquet est rapportée comme indirecte, avec le chemin d'appels. Le tableau de ce qui donne chaque capacité est dans `spec/tooling.md`.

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

`pat audit --diff OLD_LOCK` ne rapporte que les capacités que chaque paquet a gagnées ou perdues depuis un autre fichier de verrou — à lire avant d'accepter une mise à jour :

```sh
$ git show HEAD~1:pat.lock > /tmp/old.lock
$ pat update
$ pat audit --diff /tmp/old.lock
```

`pat audit --deny process,net` affiche le rapport, puis quitte avec le statut 1 et une ligne `denied: <package> uses <capability>: <where>  <what>` par utilisation sur stderr quand une dépendance — pas le projet lui-même — utilise une capacité refusée ; c'est la vérification de CI. `--json` affiche le même rapport sous forme de données. Deux limites : une méthode appelée par son opérateur (`a + b`) et une méthode sur un récepteur de type paramétré ne sont pas suivies ; et pour le projet, seuls les fichiers sous le répertoire de l'entrée sont lus (`tests/`, `bench/` sont exclus).
