# La propriété (ownership) et les emprunts

## Pourquoi pas de ramasse-miettes

Deux langages président à la naissance de Pat, et ils divergent précisément sur la gestion de la mémoire. En Python, chaque nom est une référence vers un objet, et c'est un ramasse-miettes (GC) qui libère la mémoire quand plus aucune référence n'existe — pratique, mais avec un coût à l'exécution et des pauses imprévisibles. En Rust, il n'y a pas de ramasse-miettes : chaque valeur a exactement un propriétaire, et c'est le compilateur qui vérifie les règles, si bien qu'à l'exécution il n'y a aucun coût de comptage de références.

Pat choisit la voie du crabe : pas de ramasse-miettes, un propriétaire unique par valeur, et un vérificateur d'emprunts (le borrow checker) qui contrôle tout à la compilation. Les emprunts, eux, coûtent zéro à l'exécution : ce sont de simples pointeurs, aucun comptage n'est tenu.

La règle d'or :

> Toute valeur a exactement un propriétaire. Quand le bloc du propriétaire se termine, la valeur est détruite (son `drop(own self)` s'exécute, si elle en définit un). Les destructions ont aussi lieu pendant le déroulement d'une exception.

L'ordre de destruction dans un bloc est l'inverse de l'ordre de déclaration, et `del x` détruit la valeur tout de suite (la liaison devient inutilisable).

## Emprunter sans copier : la référence partagée

En Python, `b = a` donne deux noms pour le même objet. En Pat, ce n'est pas la même chose pour une valeur qui n'est pas copiable : `b = a` crée un **emprunt partagé** (shared borrow) — un alias en lecture seule — et `a` reste le propriétaire.

```pat
"""Borrow: a shared borrow is not a copy."""

def total(prices: list[int]) -> int:
    """Sum a list of prices.

    prices: the prices to add up.
    returns: their sum.
    """
    var sum = 0
    for p in prices:
        sum += p
    return sum

def main():
    """Run."""
    var cart = [20, 6, 42]

    view = cart  # emprunt partagé : pas une copie
    print(total(view))  # 68
    print(total(cart))  # 68 — cart est toujours utilisable
```

Passer une valeur à une fonction sans `var` ou `own` crée le même emprunt partagé : dans `total(prices: list[int])`, le paramètre est un emprunt en lecture seule de la liste de l'appelant, qui reste propriétaire. On peut créer autant d'emprunts partagés que l'on veut — mais aucun ne permet d'écrire :

```pat
"""Borrow: a shared borrow is read-only."""

def main():
    """Run."""
    var l = [1, 2]
    v = l
    v.append(3)  # ERREUR
```

```sh
$ pat run --interp ownership.pat
ownership.pat:7:5: error: cannot call mutating method `append` on a shared borrow of `v` (bound at line 6)
  help: clone it (`v.clone()`) or bind an owned value with `var`
```

NB : pour les types simples (`int`, `float`, `bool`, `char` — les types `Copy`), `b = a` copie bel et bien la valeur : il n'y a pas de pointeur du tout, la copie est une poignée de mots dans un registre. Convertir un flottant en entier avec `int(x)` panique si la valeur sort de la plage de `int` ou vaut NaN (« panic: RuntimeError: integer overflow ») ; la famille `saturating_int` de `std.math` donne le `as` de Rust (valeur saturée, NaN devient 0) et `round_half_away` son `f64::round` (2.5 devient 3.0, -2.5 devient -3.0).

## `var` : la liaison mutable et l'emprunt mutable

Une liaison déclarée avec `var` est **mutable** : on peut la réaffecter et, si elle possède sa valeur, la modifier en place (`x.append(...)`, `x.champ = ...`). Une liaison ordinaire (`x = ...`) est immutable.

Un paramètre déclaré sans `var` ne peut pas être réaffecté : `n = n + 1` échoue (« cannot assign to immutable binding `n` (a parameter) ») — on copie dans un local d'un autre nom (`var n2 = n`), ou on déclare le paramètre `n: var int` pour changer la valeur de l'appelant. Une fonction lie chaque nom une seule fois : un `var`, une variable de boucle, un nom de motif (`case`, `except ... as`), un paramètre de lambda ou de compréhension ne peut pas réutiliser le nom d'un paramètre ou d'un local du même bloc ou d'un bloc englobant (« `n` is already bound in this function (the parameter `n`) ») ; deux blocs frères — les deux branches d'un `if`, deux boucles successives — lient chacun leur propre nom. Un local peut porter le nom d'un built-in, d'une fonction de la std ou d'un nom importé : dans la fonction, c'est le local qui gagne, sans avertissement. Le nom d'une définition de son propre module est accepté avec un avertissement.

Pour modifier une valeur empruntée, il faut un **emprunt mutable**, noté `var` devant le type du paramètre :

```pat
def extend(l1: var list[int], l2: list[int]):
    """Add all the elements of l2 to l1.

    l1: the list that will be extended (mutable borrow).
    l2: the list that provides the new elements (shared borrow).
    """
    for i in l2:
        l1.append(i)
```

La règle : à un instant donné, il existe soit plusieurs emprunts partagés, soit un seul emprunt mutable — jamais les deux. Deux emprunts mutables du même nom sont une erreur de compilation :

```pat
"""Mutable borrows: one at a time."""

def mv(a: var list[int], b: var list[int]):
    """Use two lists.

    a: first.
    b: second.
    """
    a.append(len(b))

def main():
    """Run."""
    var l = [1]
    mv(l, l)  # ERREUR : l est emprunté deux fois en mutable
```

```sh
$ pat run --interp ownership.pat
ownership.pat:14:11: error: cannot use `l`: it is mutably borrowed
```

En revanche `extend(l, [len(l)])` est accepté : `len(l)` lit `l` en entier et renvoie un `int` (une valeur `Copy`), ce n'est pas un emprunt qui dure. C'est `extend(l, l)` qui serait l'erreur usuelle — le second argument emprunte `l` pendant que le premier l'emprunte en mutable (« cannot mutably borrow `l`: it is already borrowed by a call »).

Une **lambda** peut aussi prendre un paramètre `var` : `lambda var l: l.append(3)` prend `l` comme un emprunt mutable auprès de l'appelant, exactement comme le `l: var list[int]` d'un `def` — le corps de la lambda peut appeler des méthodes `var self` sur `l`. Les paramètres simples et `var` se mélangent (`lambda var l, n: l.append(n)`).

**Les types fonction portent les modes de leurs paramètres**, écrits comme un `def` les écrit : `fn(var list[int]) -> int`. Un `def` ou une lambda convient à un type fonction seulement si le mode de chaque paramètre correspond — `def bump(c: var Ctr) -> int` convient à `fn(var Ctr) -> int`, pas à `fn(Ctr) -> int` (l'erreur montre le type à écrire) — donc une lambda avec un paramètre `var` convient à `fn(var T)`, pas à `fn(T)` :

```pat
"""Lambdas with var parameters: a mutable borrow from the caller."""

def apply1(f: fn(var list[int]), l: var list[int]):
    """Apply a one-argument function to l.

    f: the function; its type carries the mode: fn(var list[int]).
    l: the list, mutably borrowed.
    """
    f(l)

def apply2(f: fn(var list[int], int), l: var list[int], n: int):
    """Apply a two-argument function to l and n.

    f: the function.
    l: the list, mutably borrowed.
    n: the value.
    """
    f(l, n)

def main():
    """Run."""
    var g = [1, 2]
    apply1(lambda var l: l.append(3), g)
    print(g)  # [1, 2, 3]
    apply2(lambda var l, n: l.append(n), g, 9)
    print(g)  # [1, 2, 3, 9]
    var h: fn(var list[int]) = lambda var l: l.append(0)
    apply1(h, g)
    print(g)  # [1, 2, 3, 9, 0]
```

```sh
$ pat run --interp ownership.pat
[1, 2, 3]
[1, 2, 3, 9]
[1, 2, 3, 9, 0]
```

Un builtin qui prend une fonction (`map`, `filter`, une clé de tri, `fold`) l'appelle avec des **copies** des éléments, donc ses écritures seraient perdues : il refuse une fonction avec un paramètre `var`, même à travers une variable — écrivez la boucle à la place :

```pat
"""A builtin calls its function with copies: a var function is refused."""

def main():
    """Run."""
    var xs = [1, 2, 3]
    var f = lambda var x: x * 2
    print(xs.map(f))  # ERROR: even through a variable
```

```sh
$ pat run --interp ownership.pat
ownership.pat:7:18: error: `f` takes a `var` parameter, and this builtin calls it with copies (its writes would be lost): write the loop, calling `f(xs[i])` on each place
```

## `move` : transférer la propriété

Le mot clé `move` transfère la propriété : après `moved = move cart`, c'est `moved` le propriétaire et `cart` est « déplacée » (moved) — toute utilisation ultérieure est une erreur de compilation. Le mot clé `own`, placé devant le type d'un paramètre, déclare que la fonction **consomme** l'argument. Le appelé le tient comme une locale `var` tient la sienne : il peut appeler ses méthodes mutantes, assigne ses champs, ou lui donne une nouvelle valeur (l'ancienne est alors détruite), et il est détruit à la fin du corps de l'appelé sauf si celui-ci le transmet (le stocke, le rend, le passe à un autre paramètre `own`) :

```pat
"""Ownership: move transfers ownership."""

def total(prices: list[int]) -> int:
    """Sum a list of prices.

    prices: the prices to add up.
    returns: their sum.
    """
    var sum = 0
    for p in prices:
        sum += p
    return sum

def fuse(l1: var list[int], l2: own list[int]):
    """Add all the elements of l2 to l1, consuming l2.

    l1: the list that will be extended.
    l2: the list that provides the new elements (consumed).
    """
    for i in l2:
        l1.append(i)

def main():
    """Run."""
    var cart = [20, 6, 42]
    var a = [1, 2]
    var b = [3, 4]
    fuse(a, b)  # b est consommée ici (paramètre `own`)
    print(a)  # [1, 2, 3, 4]
    # print(b)            # ERREUR : use of moved value `b`
    moved = move cart  # transfert direct
    print(total(moved))  # 68
    # print(cart)         # ERREUR : use of moved value `cart`
```

Le compilateur signale la première utilisation après le déplacement, avec la correction suggérée :

```sh
$ pat run --interp ownership.pat
ownership.pat:30:11: error: use of moved value `b`
  help: clone it if you need it again (`b.clone()`)
```

Une méthode peut consommer son receveur de la même façon : `def into_items(own self) -> list[int]: return move self.items` — après `b.into_items()`, `b` est déplacée et ne peut plus être utilisée.

## `clone` : la copie profonde

`.clone()` renvoie une copie profonde et indépendante : pour une liste, chaque élément est copié ; pour une classe, chaque champ (les classes ont `Clone` via `@clone` ou le généré) ; un élément `Copy` est lui-même. C'est la troisième façon de partager une valeur, quand on a vraiment besoin de deux propriétaires :

```pat
var cart = [20, 6, 42]
view = cart  # emprunt partagé, gratuit
var copy = cart.clone()  # copie propre, indépendante
copy.append(10)  # cart inchangé
moved = move cart  # transfert de propriété
```

Attention à la règle de stockage : **stocker une valeur dans un conteneur, un champ ou un résultat exige une valeur possédée** (une valeur fraîche, un `Copy`, `move x` ou `x.clone()`). Stocker une partie d'une autre valeur est une erreur, avec la correction suggérée :

```pat
"""Storing a part of a value."""

class Pair:
    """A pair.

    a: first.
    b: second.
    """
    a: list[int]
    b: list[int]

def main():
    """Run."""
    var p = Pair([1], [2])
    var q = Pair(p.a, p.b)  # ERREUR
    print(q)
```

```sh
$ pat run --interp ownership.pat
ownership.pat:15:18: error: storing a part of `p` in `Pair(...)` would share it
  help: write `.clone()` for a copy
```

Pour vider une liste sans copier, on la déplace élément par élément : `for x in move xs:` — la boucle prend la liste et la variable possède chaque élément à son tour — et `xs.extend(move ys)` déplace les éléments d'une liste sur l'autre :

```pat
"""Moving a list element by element."""

def main():
    """Run."""
    var baskets = [[1.5, 2.5], [3.0]]
    var all: list[float] = []
    for b in move baskets:
        all.extend(move b)
    print(all)  # [1.5, 2.5, 3.0]
```

## `-> ref T` : retourner un emprunt

Une fonction qui renvoie `-> ref T` renvoie un emprunt, pas une valeur possédée. Les durées de vie sont élidées (inutile de les nommer) : pour une méthode, le résultat emprunte au `self` ; pour une fonction, il emprunte à chaque paramètre (sauf `own`). Exemple :

```pat
"""Returning a borrow."""

def first(xs: list[str]) -> ref str:
    """The first element.

    xs: the list.
    returns: a shared borrow of its first element.
    """
    return xs[0]

def main():
    """Run."""
    var xs = ["a", "b"]
    var f = first(xs)
    xs.append("c")  # ERREUR : xs est emprunté par f
    print(f)
```

```sh
$ pat run --interp ownership.pat
ownership.pat:15:5: error: cannot mutably borrow `xs`: it is already borrowed by `f`
```

Mais un emprunt se termine à sa **dernière utilisation**, pas à la fin du bloc (durées de vie non lexicales) : après le `print(f)`, `xs` est de nouveau libre. Avec la fonction `first` ci-dessus, ce code est accepté :

```pat
var xs = ["a", "b"]
var f = first(xs)
print(f)  # a — dernière utilisation de f
xs.append("c")  # OK
print(xs)  # [a, b, c]
```

À l'intérieur du corps, la valeur retournée doit être un des paramètres (ou une place à l'intérieur, comme `xs[0]`) : retourner une variable locale serait une erreur, elle ne survivrait pas à l'appel.

## `drop` et `with` : libérer à coup sûr

Une classe peut définir un destructeur `def drop(own self)`, exécuté à la fin du bloc propriétaire — et pendant le déroulement d'une exception. Seule cette signature est un destructeur : un `drop` dont le seul paramètre est son récepteur pris comme `self` ou `var self` est une erreur de compilation à son `def` (« a destructor is `def drop(own self)`; give this method another name if it is not one »). C'est le RAII de C++/Rust :

```pat
class Res:
    """A resource that says when it is dropped.

    name: what it is called.
    """
    name: str

    def drop(own self):
        """Say it goes."""
        print(f"drop {self.name}")
```

Le mot clé `with` garantit la libération d'une ressource même en cas d'exception (il se ramène à une portée + `try/finally` + drop) — une panique n'exécute aucun `finally`, mais elle exécute les drops. Avec la classe `Res` ci-dessus :

```pat
"""With: the resource is released at the end of the block."""

from std.fs import open

def main() throws IoError:
    """Run.

    throws IoError: the file cannot be written.
    """
    var r = Res("r1")
    with var f = open("cart.txt", "w"):
        f.write("hello")
        var r2 = Res("r2")
    print("after with")
    del r
    print("after del")
```

```sh
$ pat run ownership.pat
drop r2
after with
drop r1
after del
```

Ici `r2` est détruit à la fin du bloc `with`, `f` (le fichier) est fermé au même moment (un texte qui n'a pas pu être écrit y lève son `IoError`), et `del r` détruit `r1` immédiatement. Si l'expression du `with` est un `Result[T, E]`, le `with` déballe le `Ok` — un `Err` lève l'erreur sur place, comme le fait `open` en Python.

## `Copy` et `Clone` : ce qui se copie tout seul

Les types scalaires (`int`, `float`, `bool`, `char`) sont `Copy` : l'affectation et le passage d'argument copient la valeur, il n'y a aucun emprunt. Une classe peut devenir `Copy` elle-même avec le décorateur `@copy` (tous ses champs doivent être `Copy`) :

```pat
"""A @copy class is copied on assignment."""

@copy
class Point:
    """A point of the plane.

    x: the abscissa.
    y: the ordinate.
    """
    x: float
    y: float

def main():
    """Run."""
    var p = Point(1.0, 2.0)
    q = p  # copie : p reste utilisable
    print(p.x, q.x)  # 1.0 1.0
```

Sans `@copy`, une classe est une valeur possédée (une boîte) : `q = p` est un emprunt partagé, `q = p.clone()` est une copie profonde (les classes ont `Clone`, dérivable avec `@clone`).

## La propriété partagée : `Rc[T]` et `Arc[T]`

Jusqu'ici une valeur a un seul propriétaire. Il arrive qu'une valeur doive appartenir à plusieurs endroits à la fois — typiquement une donnée en lecture seule (un catalogue, un arbre de configuration) que plusieurs fonctions se partagent sans la copier. C'est le rôle de `Rc[T]` (*reference counting*) : `Rc(x)` enveloppe la valeur, `.clone()` crée une autre poignée sur **la même** valeur (le compteur de références monte d'un cran), et la valeur est détruite quand la dernière poignée disparaît. La poignée se déréférence vers la valeur : `cart.len()`, `cart[0]`, l'itération, l'affichage marchent directement :

```pat
"""Rc: one value, several owners, on a single thread."""

from std.sync import Rc

def describe(items: Rc[list[str]]) -> str:
    """Name the items.

    items: the shared list.
    returns: its items joined.
    """
    var s = ""
    for x in items:
        if s == "":
            s = x
        else:
            s = s + ", " + x
    return s

def main():
    """Two handles on the same value."""
    var cart = Rc(["apple", "bread"])
    var copy = cart.clone()  # another handle, not a copy of the list
    print(describe(copy))
    print(describe(cart))
    print(cart.len(), cart[0])  # the Rc derefs to the list
```

```sh
$ pat run --interp rc.pat
apple, bread
apple, bread
2 apple
```

`Rc` est **mono-thread** : elle ne peut pas traverser vers une tâche (voir le chapitre concurrence). Son jumeau multi-thread est `Arc[T]`, au compteur de références atomique — même usage, mais la poignée peut être partagée entre threads :

```pat
"""Arc: shared ownership across threads (Rc's multi-thread sibling)."""

from std.sync import Arc

def total(xs: Arc[list[int]]) -> int:
    """Sum a shared list.

    xs: the list behind the Arc.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Two handles; both can cross to a task (chapitre concurrence)."""
    var shared = Arc([1, 2, 3])
    var other = shared.clone()
    print(total(other))
    print(total(shared))
    print(shared)
```

```sh
$ pat run --interp arc.pat
6
6
[1, 2, 3]
```

Pourquoi les deux ? Le compteur de `Rc` est un simple entier : aucune opération atomique — cloner une poignée et la laisser tomber coûtent quelques nanosecondes. Celui d'`Arc` est **atomique** (une instruction verrouillée du processeur), parce que plusieurs threads le modifient en même temps. Mesuré (10 millions de clone+drop, programme compilé) : sur un seul thread, `Rc` et `Arc` coûtent pareil, environ 5 ns par opération, la ligne de cache restant locale ; à huit tâches qui se partagent le même `Arc`, l'opération monte à environ 76 ns — chaque incrément fait voyager la ligne de cache d'un cœur à l'autre. D'où la règle de choix : le partage reste sur un thread → `Rc` ; il traverse des tâches → `Arc` (souvent avec un `Mutex` dedans). Et dans un programme concurrent, un `Channel` évite fréquemment le partage purement et simplement : on envoie la donnée à la tâche suivante plutôt que de la lui faire partager.

Les cycles de `Arc`/`Rc` qui se référencent mutuellement ne sont pas récupérés (fuite documentée, comme en Rust).

## La mutabilité intérieure : `Mutex[T]` et `RwLock[T]`

Un emprunt partagé est en lecture seule — mais parfois on veut modifier une valeur à travers un emprunt partagé (un compteur partagé entre plusieurs tâches, par exemple). C'est la **mutabilité intérieure** : la valeur est enfermée dans un verrou, et c'est le verrou qui autorise l'écriture sous sa protection. `Mutex(x)` enferme la valeur ; `.lock()` bloque jusqu'à obtenir le garde, qui se déréférence vers la valeur, en mutable (`c.set(c.get() + 1)`, `g.append(...)`) ; le garde déverrouille à sa libération — fin de bloc, `del`, ou fin d'un bloc `with`. `RwLock` distingue les lectures (plusieurs gardes `read()` simultanés) de l'écriture (un seul garde `write()`) :

```pat
"""Mutex: mutate a shared value through a lock, even single-threaded."""

from std.sync import Mutex, RwLock

def main():
    """A counter behind a Mutex; a record behind an RwLock."""
    var counter = Mutex(0)
    for i in range(5):
        var c = counter.lock()  # the guard derefs to the value
        c.set(c.get() + 1)
    with var c2 = counter.lock():  # released at the end of the with
        print(c2.get())  # 5
    print(counter)  # Mutex(5)

    var rec = RwLock({"hits": 0})
    var r = rec.read()  # several readers at once
    print(r["hits"])
    del r  # a read guard unlocks on drop
    var w = rec.write()  # one writer
    w["hits"] = 3
    del w
    print(rec.read().get()["hits"])  # 3
```

```sh
$ pat run --interp mutex.pat
5
Mutex(5)
0
3
```

Si une tâche panique en tenant un `Mutex` (ou un `RwLock` en écriture), le verrou est **empoisonné** (poisoned) : sa valeur peut être à moitié modifiée, donc un `lock()` / `read()` / `write()` ultérieur panique avec `PoisonError` au lieu de reprendre.

## Les pointeurs bruts : `ptr[T]`

Dernier échappatoire : la mémoire manuelle. `ptr[T]` est un pointeur brut **non propriétaire** vers un bloc de `T` contigus en mémoire. Son usage normal est les tampons passés à du code C (FFI) ou gérés à la main quand une liste ne convient pas. Toute opération dessus — `alloc(n)`, `p[i]`, `p[i] = v`, `p.resize(n)`, `p.free()` — se fait dans un bloc `unsafe`, parce que rien ne vérifie les bornes. L'écriture d'un champ à travers le pointeur fonctionne de même : sur un paramètre `ptr`, `q[i].field = v` et `q[i].field += v` (tout `op=`) écrivent à travers le pointeur, dans le bloc `unsafe` :

```pat
"""ptr[T]: a raw buffer in manual memory, read and written in unsafe."""

def squares(n: int) -> list[int]:
    """The first squares, built in raw memory and copied out.

    n: how many.
    returns: 0, 1, 4, ... (n values).
    """
    var out: list[int] = []
    unsafe:
        var p: ptr[int] = alloc(n)  # room for n ints, zeroed
        for i in range(n):
            p[i] = i * i
        for i in range(n):
            out.append(p[i])
        p.free()  # who allocates, deallocates
    return out

def main():
    """Run."""
    print(squares(6))
```

```sh
$ pat run --interp ptr.pat
[0, 1, 4, 9, 16, 25]
```

Règle : qui alloue, désalloue — `alloc` vient de l'allocateur C, `free()` le lui rend, et on ne mélange jamais les allocateurs. `own ptr[T]` est la version propriétaire : le bloc est libéré au drop, ce qui rend un tampon sûr à passer d'une fonction à l'autre sans `free()` explicite :

```pat
"""own ptr[T]: an owning raw pointer, freed on drop."""

def make_buffer(n: int) -> own ptr[int]:
    """A zeroed buffer of n ints, owned by the caller.

    n: its length.
    returns: the owning pointer.
    """
    unsafe:
        return alloc(n)

def main():
    """The buffer is freed when p's block ends."""
    var p = make_buffer(4)
    unsafe:
        p[0] = 42
        print(p[0])
    print("end of main: p is freed here")
```

```sh
$ pat run --interp own_ptr.pat
42
end of main: p is freed here
```

Les blocs `extern "C"` se déclarent et s'appellent eux aussi dans un bloc `unsafe` : le cœur unsafe, la coquille sûre (safe shell) — on écrit une fonction sûre qui encapsule l'appel.
