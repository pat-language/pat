# Les traits

## Pourquoi les traits

En Python, le polymorphisme des opérateurs passe par des méthodes au nom conventionnel — `__add__`, `__eq__` — dont l'effet est lié au nom par magie. Pat préfère les déclarations explicites (comme vu dans l'introduction avec `operator +`) : un opérateur est une méthode d'un **trait**, et un trait est un contrat nommé. Il n'y a pas non plus de bloc `impl` à part, comme en Rust : un trait ne s'implémente que dans le corps du type lui-même (avec le décorateur `@trait`), ce qui rend la cohérence évidente par construction — on ne peut pas implémenter un trait étranger pour un type étranger.

Le polymorphisme statique, lui, passe par les bornes des génériques (chapitre précédent) : `def add_all[T: Add + Clone](...)` accepte tout type qui implémente `Add` et `Clone`, vérifié à la compilation.

## Définir un trait, l'implémenter

Un trait déclare une signature de méthode ; le type l'implémente dans son corps avec `@trait(Nom)` :

```pat
"""A trait, an impl, a call."""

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

def main():
    """Run."""
    var s = Square(3.0)
    print(s.area())  # 9.0
```

Dans la signature du trait, `self` désigne le type qui implémente (`Self`). Une méthode sans `@trait` dans le corps d'une classe est une méthode ordinaire (inherente) ; seules les méthodes d'un trait portent le décorateur.

## Méthodes statiques : `@staticmethod`, et le trait `Default`

Une méthode sans `self`, décorée `@staticmethod`, est une **méthode statique** : une fonction du type, appelée sur le type — `P.diag(3)` — y compris à l'intérieur des méthodes du type lui-même ; `P.diag` seul est sa valeur fonction. La méthode statique d'un type générique est générique sur les paramètres du type : `Bag.of(5)` est un `Bag[int]`, ou explicitement `Box.make[int](5)`. L'appeler sur une instance est une erreur qui nomme la bonne forme : « `make` est une méthode statique de `C` : appelez-la sur le type, `C.make(...)` ».

Une signature de trait sans `self` est une **fonction statique** du trait. `Default` est celle qui est intégrée : `default() -> Self`, la valeur zéro ou vide d'un type. Les types intégrés l'ont — `int` 0, `float` 0.0, `bool` false, `str` "", `char`, une liste, un dict ou un ensemble vide, `Option` None, un tuple d'éléments `Default`. Une classe ou un enum l'implémente avec `@trait(Default) @staticmethod def default() -> C` (`@clone` et `@copy` ne la dérivent pas). Dans le code générique, `V.default()` fonctionne avec la borne `V: Default` et se résout à la compilation, comme toute autre borne.

```pat
"""Static methods and the Default trait."""

@clone
class P:
    """A point.

    x: abscissa.
    y: ordinate.
    """
    x: int
    y: int

    @staticmethod
    def diag(n: int) -> P:
        """On the diagonal.

        n: the coordinate.
        returns: (n, n).
        """
        return P(n, n)

    @trait(Default)
    @staticmethod
    def default() -> P:
        """The origin.

        returns: (0, 0).
        """
        return P(0, 0)

class Box[T]:
    """A box.

    item: the content.
    """
    item: T

    @staticmethod
    def make(x: own T) -> Box[T]:
        """A box of one.

        x: the item.
        returns: the box.
        """
        return Box(x)

def zero[V: Default]() -> V:
    """V's default value.

    returns: V.default().
    """
    return V.default()

def main():
    """Run."""
    var p = P.diag(3)  # appelée sur le type
    print(p.x, p.y)  # 3 3
    var b = Box.make[int](5)  # argument de type explicite sur une méthode statique
    print(b.item)  # 5
    var i: int = zero()  # les types intégrés ont Default
    var s: str = zero()
    var o: Option[int] = zero()
    print(i, f"[{s}]", o)  # 0 [] None
    var q: P = zero()  # l'implémentation propre à la classe
    print(q.x, q.y)  # 0 0
```

```sh
$ pat run --interp traits.pat
3 3
5
0 [] None
0 0
```

## Les opérateurs sont des traits

Chaque opérateur se désugarise en une recherche de méthode de trait ; une implémentation manquante est une erreur de compilation qui nomme l'opérateur et les deux types. Les principaux :

| Opérateur | Trait | Déclaration |
|---|---|---|
| `a + b`, `a - b` | `Add[Rhs]`, `Sub[Rhs]` | `operator +(self, rhs: Rhs) -> Self` |
| `a * b`, `a / b`, `a % b`, `a ** b` | `Mul`, `Div`, `Mod`, `Pow` | `operator *` |
| `-a`, `~a` | `Neg`, `BitNot` | `operator -(self)` |
| `a == b`, `a != b` | `Eq` | `operator ==(self, other) -> bool` (`!=` par défaut) |
| `a < b` et `>`, `<=`, `>=` | `Ord` | `operator <(self, other) -> bool` |
| `a[i]`, `a[i] = v` | `Index[I]`, `IndexMut[I]` | `operator [](self, i: I) -> T` |
| `x in c` | `Contains[T]` | `def contains(self, item: T) -> bool` |
| `f(args)` | `Call` | `operator ()(self, ...)` |

Le type du membre droit participe au choix de l'implémentation — le multiple dispatch, réduit aux opérateurs (l'héritage de Julia évoqué dans l'introduction) : ici `+` entre deux vecteurs, et `*` entre un vecteur et un flottant sont deux implémentations différentes du même opérateur `*`/`+` selon `Rhs` :

```pat
"""Operators are traits; the Rhs type dispatches."""

@copy
@clone
class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec2, other: Vec2) -> Vec2:
        """Add two vectors component-wise.

        other: the vector to add.
        returns: the component-wise sum.
        """
        return Vec2(self.x + other.x, self.y + other.y)

    @trait(Mul[float])
    operator *(self: Vec2, k: float) -> Vec2:
        """Scale a vector by a float.

        k: the scale factor.
        returns: the vector scaled by k.
        """
        return Vec2(self.x * k, self.y * k)

def main():
    """Run."""
    var a = Vec2(1.0, 2.0)
    var b = Vec2(3.0, 4.0)
    var c = a + b
    var d = a * 2.5
    print(c.x, c.y)  # 4.0 6.0
    print(d.x, d.y)  # 2.5 5.0
```

Sans implémentation, l'opérateur n'existe pas :

```pat
"""Missing operator impl."""

class P:
    """A point without operators.

    x: the abscissa.
    """
    x: int

def main():
    """Run."""
    var a = P(1)
    var b = P(2)
    print(a + b)  # ERREUR
```

```sh
$ pat run --interp traits.pat
traits.pat:14:11: error: no operator `+` for P and P
```

## `Display` : un affichage sur mesure

Par défaut, `print` affiche une classe structurellement : `Point(x = 1, y = 2)`. En implémentant le trait `Display` — exactement `@trait(Display) def fmt(self) -> str` — on choisit la représentation ; elle sert à `print`, aux f-strings et à `str()`, y compris quand la valeur est dans une liste ou un champ d'une autre classe :

```pat
"""Display: structural by default, custom with fmt."""

class Point:
    """A point of the plane.

    x: the abscissa.
    y: the ordinate.
    """
    x: int
    y: int

class Name:
    """A named point.

    label: its label.
    p: its point.
    """
    label: str
    p: Point

    @trait(Display)
    def fmt(self) -> str:
        """The label and the coordinates.

        returns: "label(x, y)".
        """
        return f"{self.label}({self.p.x}, {self.p.y})"

def main():
    """Run."""
    print(Point(1, 2))
    print(Name("origin", Point(0, 0)))
    print([Point(1, 2), Point(3, 4)])
```

```sh
$ pat run --interp traits.pat
Point(x = 1, y = 2)
origin(0, 0)
[Point(x = 1, y = 2), Point(x = 3, y = 4)]
```

## Bornes et traits : le polymorphisme statique

À l'intérieur d'une fonction générique, la borne fait office de contrat : dans `add_all[T: Add + Clone]`, l'expression `acc + x` se résout à travers la déclaration du trait `Add`, et `.clone()` à travers `Clone`. Au site d'appel, le type déduit doit satisfaire la borne — sinon l'erreur nomme le type et la borne :

```pat
"""Bound checked at the call site."""

@copy
@clone
class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec2, other: Vec2) -> Vec2:
        """Add two vectors component-wise.

        other: the vector to add.
        returns: the component-wise sum.
        """
        return Vec2(self.x + other.x, self.y + other.y)

class Tag:
    """A tag without Add.

    name: its name.
    """
    name: str

def add_all[T: Add + Clone](xs: list[T]) -> T:
    """Sum a list of Add values.

    xs: the values to add; at least one.
    returns: their sum, left to right.
    """
    var acc = xs[0].clone()
    for x in xs[1:]:
        acc = acc + x
    return acc

def main():
    """Run."""
    print(add_all([Vec2(1.0, 2.0), Vec2(3.0, 4.0)]).x)  # 4.0
    print(add_all([Tag("a"), Tag("b")]))  # ERREUR
```

```sh
$ pat run --interp traits.pat
traits.pat:44:11: error: type Tag does not satisfy the bound `T: Add`
```

Les erreurs font partie du contrat. Quand la méthode d'un trait déclare `throws E`, un appel à travers la borne peut lever `E` : la fonction générique l'attrape ou la déclare, comme pour tout appel. À l'inverse, un type dont l'implémentation lève une erreur que son trait ne déclare pas s'utilise seul, mais ne satisfait pas la borne : le code générique ne verrait pas venir l'erreur.

## Égalité et appartenance : `Eq`, `Contains`

`==` est l'opérateur du trait `Eq` ; `!=` en découle par défaut (`not (a == b)`). Et `x in c` se désugarise en `Contains` : pour une liste, chaque élément est comparé avec `==` — donc avec l'`Eq` du type de l'élément :

```pat
"""Eq and in."""

@copy
@clone
class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    @trait(Eq)
    operator ==(self: Vec2, other: Vec2) -> bool:
        """Vectors are equal when both components are.

        other: the vector to compare with.
        returns: true when both components are equal.
        """
        return self.x == other.x and self.y == other.y

def main():
    """Run."""
    var a = Vec2(1.0, 2.0)
    var b = Vec2(1.0, 2.0)
    print(a == b, a != b)  # true false
    print(a in [Vec2(9.0, 9.0), b])  # true
```

Les traits intégrés les plus utiles : `Copy` et `Clone` (chapitre sur la propriété), `Drop` (`drop(own self)`), `Display`, `Default` (un `default() -> Self` statique, la valeur zéro ou vide du type — ci-dessus), `Len` (derrière `len(x)`), `Error` (`def message(self) -> str`, requis pour `raise` — chapitre sur les erreurs), l'itérateur (`def next(var self) -> Option[T]`, structurel, sans `@trait`), et `Send`/`Sync` pour la concurrence. Les objets de trait (`ref Display`) ne sont pas en v1 : le polymorphisme reste statique, via les génériques et les bornes.
