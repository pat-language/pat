# Les générateurs (`yield`)

## Pourquoi un générateur

Python a `yield` : une fonction qui « rend » des valeurs une à une, sans fabriquer de liste. Pat l'a aussi. Une fonction déclarée `-> Iterator[T]` et dont le corps contient des `yield` est un **générateur** : l'appel n'exécute rien, il retourne le générateur, un `Iterator[T]` qui retient les arguments de l'appel. Chaque `next()` exécute le corps depuis où il s'était arrêté jusqu'au `yield v` suivant et rend `Some(v)` ; quand le corps se termine, `next()` rend `None`, et le rend encore ensuite.

Rien n'est collecté d'avance : un générateur peut être infini ou plus grand que la mémoire. C'est l'autre moitié de l'histoire des itérateurs (chapitre sur les génériques) — là-bas, une classe avec `next(var self) -> Option[T]` ; ici, une fonction qui produit les valeurs « à la demande ».

## Un premier générateur

```pat
"""Generators: a function that yields, called like any function."""

def numbers(n: int) -> Iterator[int]:
    """The numbers below n.

    n: the bound.
    returns: 0, 1, ... n - 1.
    """
    var i = 0
    while i < n:
        yield i
        i += 1

def squares(n: int) -> Iterator[int]:
    """The squares of the numbers below n, from another generator.

    n: the bound.
    returns: the squares.
    """
    for x in numbers(n):
        yield x * x

def kmers(seq: str, k: int) -> Iterator[str]:
    """The k-mers of a sequence, in order.

    seq: the sequence.
    k: their length.
    returns: each k-mer.
    """
    for i in range(len(seq) - k + 1):
        yield seq[i:i + k]

def main():
    """Run."""
    for x in numbers(3):
        print(x)
    print(list(squares(5)))
    var seen: set[str] = set()
    for m in kmers("ACGTACGT", 3):
        seen.add(m)
    print(len(seen))
    var g = numbers(4)
    print(g.next(), g.next(), g.next(), g.next())
```

```sh
$ pat run --interp gen_basics.pat
0
1
2
[0, 1, 4, 9, 16]
4
Some(0) Some(1) Some(2) Some(3)
```

Un générateur **est un itérateur** : `for`, `list(g)`, `set(g)`, les compréhensions, `x in g` et les paramètres `Iterable[T]` le prennent tels quels. Comme tout itérateur nommé, il se déclare avec `var` (`var g = numbers(4)`) et chaque lecture avance : `g.next()` rend `Some(0)`, `Some(1)`, ... — la quatrième lecture d'un générateur de 4 éléments rendrait `None` s'il y en avait une cinquième. Les générateurs se composent : `squares` itère sur `numbers` et re-yield chaque carré, et `kmers` produit les 3-mers d'une séquence ADN un par un (ici 4 distincts).

## Les erreurs d'un générateur

Le corps déclare ses erreurs avec `throws`, comme toute fonction — mais **l'appel ne lève rien** : l'erreur qui sort du corps ressort du `next()`, du `for`, du `list(g)` qui l'a fait tourner, et c'est là qu'un `try` l'attrape (chapitre sur les erreurs) :

```pat
"""A generator's error comes out of the next() that ran it."""

def checked(xs: list[int]) -> Iterator[int] throws ValueError:
    """The values, until a negative one.

    xs: the values.
    returns: the values before the first negative one.
    throws ValueError: a negative value.
    """
    for x in xs:
        if x < 0:
            raise ValueError("negative: " + str(x))
        yield x

def main():
    """Iterate and catch where the error surfaces."""
    try:
        for x in checked([1, 2, -3, 4]):
            print("checked", x)
    except ValueError as e:
        print("error:", e.message())
```

```sh
$ pat run --interp gen_errors.pat
checked 1
checked 2
error: negative: -3
```

Après l'erreur, le générateur est terminé : ses `next()` suivants rendent `None`.

## Fermeture et nettoyage : `close()`, `throw(e)`

Un générateur s'arrête proprement même quand le consommateur s'en va tôt : un `break` (ou un `return`, ou une erreur) dans la boucle ferme le générateur, et ses blocs `finally` s'exécutent. `close()` fait de même à la main — il lève `GeneratorExit` au `yield` où le générateur attend — et `throw(e)` y lève l'erreur `e` à la place, pour que le corps la gère. C'est le protocole des dépendances de framework (le `yield` de FastAPI) : ouvrir une ressource, la rendre, puis la nettoyer quoi qu'il arrive :

```pat
"""Cleanup: finally runs when the consumer stops early; throw/close drive it."""

class Db:
    """A connection.

    name: its name.
    """
    name: str

    def close(self):
        """Close it."""
        print("closed", self.name)

def guarded(n: int) -> Iterator[int]:
    """Numbers, with a cleanup message when the generator ends or is dropped.

    n: the bound.
    returns: 0 .. n - 1.
    """
    try:
        for i in range(n):
            yield i
    finally:
        print("guarded: cleanup")

def get_db(name: str) -> Iterator[Db] throws ValueError:
    """A dependency: a connection for one request, closed after it.

    name: the connection's name.
    returns: the connection.
    throws ValueError: the request's failure, after the cleanup.
    """
    var db = Db(name)
    print("open", name)
    try:
        yield db
    except ValueError as e:
        print("rollback:", e.message())
        raise e
    finally:
        db.close()

def serve(name: str, fail: bool) throws ValueError:
    """Run a request with its dependency, as a framework does.

    name: the request.
    fail: whether the handler fails.
    throws ValueError: the handler's failure.
    """
    var dep = get_db(name)
    var db = dep.next().unwrap()
    if fail:
        dep.throw(ValueError("handler failed"))
    else:
        print("handled with", db.name)
        dep.close()

def main() throws ValueError:
    """Break early, then two requests.

    throws ValueError: a request that fails.
    """
    for x in guarded(10):
        if x == 2:
            break
        print("guarded", x)
    print("after the loop")
    serve("a", false)
    try:
        serve("b", true)
    except ValueError as e:
        print("request failed:", e.message())
```

```sh
$ pat run --interp gen_close.pat
guarded 0
guarded 1
guarded: cleanup
after the loop
open a
handled with a
closed a
open b
rollback: handler failed
closed b
request failed: handler failed
```

Dans la boucle, le `break` sur `x == 2` ferme le générateur : son `finally` imprime `guarded: cleanup` avant que le programme continue. Dans `serve`, le consommateur pilote la dépendance à la main : `dep.next()` démarre le corps jusqu'au `yield db` ; en cas d'échec du traitement, `dep.throw(...)` lève l'erreur au `yield`, le `except` fait le rollback, le `finally` ferme la connexion dans tous les cas ; sinon `dep.close()` déclenche seulement le nettoyage.

Une limite à connaître : un `return` de générateur ne prend pas de valeur. La cible **wasm** exécute les générateurs comme les autres modes (ses contextes sont commutés par asyncify). En revanche, une boucle `for` posée directement sur l'appel d'un générateur (`for m in kmers(s, 3):`) se compile en la boucle du corps avec le `yield` déroulé — aucun générateur n'est fabriqué, la boucle va aussi vite qu'une boucle écrite à la main.

## Résumé

- Une fonction `-> Iterator[T]` avec des `yield` est un générateur : l'appel rend un `Iterator[T]` sans rien exécuter, chaque `next()` va au `yield` suivant.
- C'est un itérateur : `for`, `list`, `set`, compréhensions, `Iterable[T]` ; nommé, il se déclare `var` et avance à chaque lecture.
- `yield v` est une instruction ; les erreurs du corps sortent du `next()`/`for` qui l'a lancé, attrapables par `try`.
- `break`, `close()` et le drop ferment le générateur (les `finally` tournent) ; `throw(e)` y injecte une erreur — le protocole des dépendances de framework.
- La cible wasm exécute les générateurs (asyncify) ; un `return` de générateur ne prend pas de valeur.
