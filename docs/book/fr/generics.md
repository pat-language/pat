# Les génériques

## Pourquoi les génériques

En Python, une fonction écrite pour « n'importe quel type » fonctionne par duck typing : elle est compilée une seule fois, et c'est à l'exécution que les types sont vérifiés — une erreur de type n'apparaît que si le programme la traverse. À l'opposé, C++ génère le code des templates à chaque instanciation, mais par une copie textuelle qui gonfle les temps de compilation. Rust, lui, monomorphise : chaque combinaison d'arguments de type produit une copie spécialisée de la fonction, compilée avec le type concret — le code est aussi rapide que du code écrit à la main, et les types sont vérifiés à la compilation.

Pat choisit la voie du crabe : comme Rust, chaque fonction, classe ou enum générique est compilé une fois par combinaison d'arguments de type, avec le paramètre de type à la place du type concret (pas de boîte pour un `int` ou un `float` dans les modes compilés). Il n'y a donc aucun coût à l'exécution — pas de dictionnaire de méthodes à consulter — et tout est vérifié avant l'exécution.

## Paramètres de type : `def identity[T](x: own T) -> T`

Un paramètre de type se déclare entre crochets après le nom de la fonction, et s'utilise comme un type dans la signature et le corps :

```pat
"""Generics: type parameters and inference."""

class Pair[A, B]:
    """A pair of values of different types.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

def identity[T](x: own T) -> T:
    """Return the value unchanged.

    x: any value, taken by ownership.
    returns: the same value, given back.
    """
    return x

def apply_twice[T](x: own T, f: fn(T) -> T) -> T:
    """A function applied twice.

    x: the start.
    f: the function.
    returns: f(f(x)).
    """
    return f(f(x))

def main():
    """Run."""
    var p = Pair(1, "one")
    print(p.first, p.second)                  # 1 one
    print(identity(42))                       # 42
    print(identity("hello"))                  # hello
    print(apply_twice(5, lambda n: n * 3))    # 45
    print(apply_twice("ab", lambda t: t + "!"))  # ab!!
```

Les arguments de type se **déduisent** à l'appel : `identity(42)` instancie `T = int`, `identity("hello")` instancie `T = str`, et le constructeur `Pair(1, "one")` déduit `A = int, B = str`. On peut aussi les écrire explicitement : `identity[int](42)`. Remarquez que `apply_twice` accepte une fonction comme paramètre, avec le type fonction `fn(T) -> T` — ici des lambdas.

Un paramètre de type peut apparaître dans le type d'un paramètre (`x: own T`), dans le type de retour (`-> T`), ou dans les deux — c'est ce qui permet à `identity` de rendre exactement ce qu'elle a reçu, quel que soit le type.

## Classes et enums génériques

Les classes et les enums acceptent eux aussi des paramètres de type. Ici une paire dont les deux valeurs doivent être clonables, avec une méthode qui échange les deux côtés — et dont le type de retour utilise les paramètres dans l'autre ordre, `Pair[B, A]` :

```pat
"""A generic class with a bound, and swap."""

class Pair[A: Clone, B: Clone]:
    """Two values of different types.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

    def swap(self) -> Pair[B, A]:
        """The pair the other way round.

        returns: (second, first).
        """
        return Pair(self.second.clone(), self.first.clone())

def main():
    """Run."""
    var p = Pair(1, "one")
    var q = p.swap()
    print(q.first, q.second)   # one 1
```

La borne `A: Clone` exige que le type instancié possède `.clone()` — c'est elle qui autorise les `.clone()` dans le corps de `swap`. Un enum peut être générique de la même façon : `enum Tree[T]: Leaf | Node(T)`.

## Les bornes (bounds) : `T: Display`, `T: Add`

Sans borne, un paramètre de type n'autorise que ce qui est vrai de tous les types. Pour appeler une méthode ou un opérateur sur `T`, il faut le déclarer avec une **borne**, un trait : `def show[T: Display](x: T)`. Les opérateurs ont leurs traits (`Add` pour `+`, `Mul` pour `*`, etc.) ; plusieurs bornes se séparent par `+` (`T: Mul + Copy`).

```pat
"""Bounds: a trait bound on a type parameter."""

trait Area:
    """Types that have an area."""
    def area(self) -> float

class Square:
    """A square.

    side: its side.
    """
    side: float

    @trait(Area)
    def area(self) -> float:
        """The square's area.

        returns: side times side.
        """
        return self.side * self.side

def show_area[T: Area](x: T) -> float:
    """Print and return the area of any Area value.

    x: the value.
    returns: its area.
    """
    print(x.area())
    return x.area()

def main():
    """Run."""
    print(show_area(Square(3.0)))   # 9.0 puis 9.0
```

Le décorateur `@trait(Area)` déclare l'implémentation du trait pour `Square` — en Pat il n'y a pas de bloc `impl` à part : un trait ne s'implémente que là où le type est défini. Au moment de l'appel, le type déduit doit satisfaire la borne, sinon c'est une erreur de compilation qui nomme le type et la borne :

```pat
"""Bounds: calling with a type that has no impl."""

trait Area:
    """Types that have an area."""
    def area(self) -> float

def show_area[T: Area](x: T) -> float:
    """Return the area.

    x: the value.
    returns: its area.
    """
    return x.area()

def main():
    """Run."""
    print(show_area(3))   # ERREUR : int n'a pas d'implémentation de Area
```

```sh
$ pat run --interp generics.pat
generics.pat:17:11: error: type int does not satisfy the bound `T: Area`
```

À l'intérieur du corps, la borne fait office de contrat : dans `def add[T: Add](a: T, b: T) -> T`, l'expression `a + b` se résout à travers la déclaration du trait `Add`. Si l'appel mélange deux types, l'erreur est la classique incompatibilité de types :

```pat
"""Type mismatch in a generic call."""

def add[T: Add](a: T, b: T) -> T:
    """Add two values of the same type.

    a: the first.
    b: the second.
    returns: a + b.
    """
    return a + b

def main():
    """Run."""
    print(add(1, 2))      # 3
    print(add(1, "a"))    # ERREUR
```

```sh
$ pat run --interp generics.pat
generics.pat:15:18: error: type mismatch: expected int, found str
```

## `Iterable[T]` : itérer sur n'importe quoi

La borne spéciale `Iterable[T]` accepte toute valeur dont la boucle `for` produit des `T` : `list[T]`, `set[T]`, un tuple de `T`, `dict[T, V]` (ses clés), `str` (ses `char`), et tout itérateur de `T` (section suivante). Aucune liste n'est construite pour passer un tel paramètre. Voici une somme qui marche sur une liste d'entiers, un tuple, un ensemble de chaînes :

```pat
"""Iterable: any value you can loop over."""

def total[T: Add](xs: Iterable[T], start: own T) -> T:
    """The sum of xs, from start.

    xs: the values.
    start: the value to add them to.
    returns: the sum.
    """
    var t = move start
    for x in xs:
        t = t + x
    return t

def main():
    """Run."""
    print(total([1, 2, 3], 0))      # 6
    print(total((10, 20), 5))       # 35
    print(total({"a", "b"}, ""))    # "ab" ou "ba" (un set n'est pas ordonné)
```

NB : `start` est déclaré `own T` (possédé) parce qu'avec une liste vide, c'est lui que la fonction retourne — et une valeur empruntée ne peut pas être retournée comme valeur possédée (voir le chapitre sur la propriété).

## Les itérateurs : `next(var self) -> Option[T]`

Une classe (ou un enum) avec une méthode `next(var self) -> Option[T]` est un **itérateur** de `T` : `for x in it` appelle `it.next()` à chaque tour et s'arrête au premier `None`. Rien n'est collecté d'avance, donc un itérateur peut être infini ou plus grand que la mémoire. Chaque passage avance l'itérateur — aussi une variable nommée doit-elle être une liaison `var` — et la boucle le laisse là où elle s'est arrêtée :

```pat
"""Iterator: a class with next()."""

class Countdown:
    """The numbers from a start down to 1.

    left: the next number, 0 when done.
    """
    left: int

    def next(var self) -> Option[int]:
        """The next number.

        returns: it, None after 1.
        """
        if self.left == 0:
            return None
        self.left -= 1
        return Some(self.left + 1)

def main():
    """Run."""
    var c = Countdown(3)
    for x in c:
        print(x)      # 3, 2, 1
    print(list(c))    # [] — le compte à rebours est terminé
```

Un itérateur est aussi un `Iterable[T]` : `list(it)`, `set(it)`, les compréhensions et `x in it` le consomment jusqu'au bout.

## Les paramètres valeur : `K: int`

Un paramètre de type borné par un type scalaire (`int`, un entier à largeur fixe, `bool`, `char`) est un **paramètre valeur** : une valeur fixée à la compilation, utilisable comme une constante dans le corps. Chaque valeur distincte obtient sa propre copie de la fonction, où le paramètre est un littéral — le compilateur peut alors plier les `if K == 32:` et les calculs sur `K`.

```pat
"""Value parameters: a type parameter fixed at compile time."""

def count[K: int](seq: str) -> int:
    """Count the occurrences of the K-th letter of the alphabet in seq.

    seq: the text.
    returns: how many times that letter appears.
    """
    assert K > 0 and K <= 26       # vérifié à la compilation
    var target = char(96 + K)
    var n = 0
    for c in seq:
        if c == target:
            n += 1
    return n

def main():
    """Run."""
    print(count[1]("banana"))    # 3 (les « a »)
    print(count[14]("banana"))   # 2 (les « n »)
    # print(count("banana"))    # ERREUR : K doit être donné explicitement
```

Les valeurs d'un appel s'écrivent entre crochets, comme des constantes : `count[3](seq)`, `count[K + 1](seq)`. Quand tous les paramètres valeur apparaissent dans le type d'un paramètre, l'appel les déduit des arguments : `mul(a, b)` pour des matrices. Une valeur que le type d'aucun paramètre ne mentionne doit être donnée explicitement — `count(seq)` est une erreur :

```sh
$ pat run --interp generics.pat
generics.pat:21:11: error: `count` takes value parameters (K): call it `count[...](...)`
```

Les contraintes (`assert K <= 26`) sont décidées par instance, à la compilation : `count[40]("banana")` est une erreur qui nomme les valeurs :

```sh
$ pat run --interp generics.pat
generics.pat:9:5: error: assert failed at compile time (with K = 40)
```

Côté classes, les paramètres valeur font partie du type : `Matrix[2, 3]` et `Matrix[3, 2]` sont deux types différents (comme le type élément d'une liste, ils viennent d'une annotation ou du type attendu — il n'existe pas de forme constructeur explicite `Matrix[2, 3](...)`), et une instance s'affiche `Matrix[2, 3](...)`.
