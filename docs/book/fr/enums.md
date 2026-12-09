# Les enums et le filtrage de motifs (`match`)

## Pourquoi un type somme

Les noms « produit » et « somme » viennent des **types algébriques** (*algebraic data types*) : on compte les valeurs possibles d'un type comme on développe une expression algébrique. Un type à champs `a: A, b: B` a |A| × |B| valeurs possibles — un **produit** (d'où « type produit » pour une `class`, un tuple, un enregistrement). Une union de variantes `Circle(float) | Rect(float, float) | Empty` en a |float| + |float|² + 1 — une **somme** (d'où « type somme », ou union étiquetée, pour un `enum`).

Une `class` est donc un **type produit** : une valeur regroupe tous ses champs en même temps. Il manque un autre cas : une valeur qui est **l'une ou l'autre** de plusieurs possibilités — une forme qui est un cercle, un rectangle ou rien ; un résultat qui est un succès ou un échec. C'est le **type somme**, déclaré par `enum` (comme en Rust ; Python n'en a pas dans le langage, seulement un module `enum`).

La stdlib l'utilise déjà abondamment : `Option[T]` est un enum à deux variantes, `Some(T)` et `None`, et `Result[T, E]` en a deux autres, `Ok(T)` et `Err(E)` — d'où le `match` du chapitre sur les erreurs.

## Déclarer un enum

Un enum déclare ses **variantes**, chacune avec zéro, un ou plusieurs champs (les « payloads »). Chaque variante se décrit dans la docstring de l'enum (une variante non décrite produit un avertissement). Une variante sans champ s'utilise telle quelle, sans parenthèses ; une variante avec champs se construit comme un appel :

```pat
"""Enums: a sum type with payloads, methods, display, equality."""

enum Shape:
    """A shape.

    Circle: a circle, by its radius.
    Rect: a rectangle, by width and height.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Empty

    def area(self) -> float:
        """The shape's area.

        returns: the area.
        """
        return match self:
            case Circle(r): 3.0 * r * r
            case Rect(w, h): w * h
            case Empty: 0.0

def main():
    """Construct, display, compare."""
    var s = Circle(2.0)
    print(s, s.area())
    print(Rect(3.0, 4.0), Empty)
    print(Circle(2.0) == s, Circle(2.0) == Circle(3.0), Empty == Empty)
```

```sh
$ pat run --interp enum_doc.pat
Circle(2.0) 12.0
Rect(3.0, 4.0) Empty
true false true
```

Quelques propriétés, sans rien déclarer de plus : l'affichage montre la variante et son payload (`Circle(2.0)`, `Empty`) ; l'égalité `==` est **structurelle** (deux valeurs sont égales si elles ont la même variante et des payloads égaux) ; et l'enum accepte des méthodes comme une classe — ici `area()` fait un `match` sur `self`. Un enum peut aussi être générique (chapitre sur les génériques) et implémenter un trait (chapitre sur les traits).

## `match` : la première branche qui convient

`match` compare une valeur à des **motifs**, de haut en bas, et exécute la première branche qui convient. Deux formes : la **statement**, où chaque `case` a un bloc d'instructions ; et l'**expression**, où chaque `case` rend une valeur sur sa ligne et le `match` entier est cette valeur :

```pat
"""Match: statements, guards, tuples, nesting, wildcards, bool."""

enum Shape:
    """A shape.

    Circle: a circle, by its radius.
    Rect: a rectangle, by width and height.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Empty

def describe(s: Shape) -> str:
    """Describe a shape with a match statement.

    s: the shape.
    returns: a one-line description.
    """
    var out = ""
    match s:
        case Circle(r) if r > 10.0:
            out = "big circle"
        case Circle(r):
            out = f"circle r={r}"
        case Rect(w, h):
            out = f"rect {w}x{h}"
        case Empty:
            out = "empty"
    return out

def sign(n: int) -> str:
    """A number's sign, by a guard.

    n: the number.
    returns: the word.
    """
    return match n:
        case k if k < 0: "negative"
        case 0: "zero"
        case _: "positive"

def main():
    """Run every form."""
    print(describe(Circle(20.0)), describe(Circle(1.0)), describe(Rect(2.0, 3.0)), describe(Empty))
    print(sign(-4), sign(0), sign(9))
    var pair = (2, "two")
    var named = match pair:
        case (1, s): "one " + s
        case (n, s): str(n) + " " + s
    print(named)
    var flag = match true:
        case true: 1
        case false: 0
    print(flag)
    var nested = match (Circle(2.0), 5):
        case (Circle(r), n) if n > 3: f"circle {r} with {n}"
        case (_, n): "other " + str(n)
    print(nested)
```

```sh
$ pat run --interp match_forms.pat
big circle circle r=1.0 rect 2.0x3.0 empty
negative zero positive
2 two
1
circle 2.0 with 5
```

Un tuple écrit comme sujet — `match (a, b):` — appartient au `match` et n'est jamais stocké : ses éléments sont lus **en place**, rien n'est cloné, donc faire un `match` sur deux paramètres empruntés ne demande aucune copie (les liaisons empruntent, comme d'habitude) :

```pat
"""A tuple as a match subject reads its elements in place."""

def describe(a: int, b: str) -> str:
    """Describe the pair (a, b), read in place.

    a: the number.
    b: the word.
    returns: the description.
    """
    return match (a, b):
        case (0, s): "zero " + s
        case (n, s): str(n) + " " + s

def main():
    """Run."""
    print(describe(0, "zero"))  # zero zero
    print(describe(2, "two"))  # 2 two
```

```sh
$ pat run --interp match_tuple.pat
zero zero
2 two
```

## Les motifs

Un motif peut être :

- une **constante** : un littéral (`0`, `'A'`, `"fig"`, `true`) — la branche ne convient que si la valeur est égale ;
- le **joker** `_` : convient toujours, sans rien lier ;
- un **nom** : s'il existe une variante de ce nom (`case Empty:`), c'est un motif de variante ; sinon c'est une **liaison**, qui convient toujours et donne la valeur à ce nom (`case (n, s):` lie `n` et `s`, quelle que soit leur casse) ;
- une **variante avec payload** : `case Circle(r):` convient si la valeur est un `Circle`, et lie `r` à son rayon — on « déstructure » la valeur ;
- un **tuple de motifs** : `case (1, s):` — et on peut imbriquer, comme `case (Circle(r), n) if n > 3:` ;
- un motif suivi d'une **garde** `if expr` : la branche ne convient que si la garde est vraie (`case k if k < 0:`).

La règle du nom nu mérite l'attention : `case Empty:` désigne la variante `Empty` parce qu'elle existe ; `case x:` lie la valeur à `x` parce qu'aucune variante ne s'appelle `x`.

## L'exhaustivité

Une expression `match` doit couvrir **toutes** les valeurs de son sujet : chaque variante d'un enum (chacun de `true`/`false` pour un bool), ou un joker `_` non gardé. Sinon, le compilateur refuse le programme en disant quoi ajouter :

```pat
"""A match expression must cover every variant."""

enum Shape:
    """A shape.

    Circle: a circle, by its radius.
    Rect: a rectangle, by width and height.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Empty

def area(s: Shape) -> float:
    """The shape's area.

    s: the shape.
    returns: the area.
    """
    return match s:
        case Circle(r): 3.0 * r * r
        case Rect(w, h): w * h

def main():
    """Run."""
    print(area(Circle(1.0)))
```

```sh
$ pat run --interp nonexhaustive.pat
nonexhaustive.pat:20:12: error: a match expression must cover every value of its subject: add `case _:` (or a case for each variant)
```

La forme statement est contrôlée de la même façon : un `match` en statement doit couvrir toutes les valeurs de son sujet. Pour ne traiter que certains cas et laisser passer les autres, terminez par `case _: pass`. La couverture se vérifie aussi à l'intérieur des tuples, des payloads et des motifs de classe : `case (None, _)` et `case (Some(x), _)` couvrent ensemble toutes les paires.

## `match` sur `Option` et `Result`

`dict.get(k)`, les lectures de fichiers, les parsers renvoient des `Option` ou des `Result` — et se lisent par un `match` à deux branches (les mêmes `Some`/`None`/`Ok`/`Err` vus au chapitre sur les erreurs) :

```pat
"""Match on Option and Result, as returned by dict.get and friends."""

def parse_int(s: str) -> Result[int, str]:
    """Parse a word as an int.

    s: the word.
    returns: Ok of the value, or Err of why not.
    """
    if s == "":
        return Err("empty word")
    var n = 0
    for c in s:
        if c < '0' or c > '9':
            return Err("not a digit: " + c)
        n = n * 10 + int(c) - int('0')
    return Ok(n)

def show(r: Result[int, str]) -> str:
    """Render a parse result.

    r: the result.
    returns: a one-line text.
    """
    return match r:
        case Ok(n): f"ok: {n}"
        case Err(e): f"err: {e}"

def main():
    """Run."""
    var table: dict[str, int] = {"apple": 3}
    for key in ["apple", "fig"]:
        match table.get(key):
            case Some(v):
                print(key, "->", v)
            case None:
                print(key, "-> absent")
    for w in ["42", "4x", ""]:
        print(show(parse_int(w)))
```

```sh
$ pat run --interp match_option.pat
apple -> 3
fig -> absent
ok: 42
err: not a digit: x
err: empty word
```

## Résumé

- `enum` déclare un **type somme** : des variantes, avec ou sans payloads, décrites dans la docstring ; construction par `Variante(...)` ou variante nue ; affichage et `==` structurels ; méthodes possibles.
- `match sujet:` exécute la première branche dont le motif convient — en statement (blocs) ou en expression (une valeur par branche).
- Motifs : constantes, joker `_`, liaisons, variantes avec déstructuration, tuples imbriqués, gardes `if`.
- Une expression `match` est **exhaustive** : toutes les variantes ou un `_`, vérifié à la compilation.
- `Option` et `Result` se filtrent comme n'importe quel enum — le `match` est la lecture naturelle des valeurs qui peuvent manquer ou échouer.
