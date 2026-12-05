# La concurrence

## Deux modèles, deux époques

Python a le GIL : un seul thread exécute du code Python à la fois, la concurrence s'y fait par threads d'I/O ou en contournant le GIL. Go fait l'inverse : des goroutines légères, lancées par `go f()`, qui s'exécutent en parallèle sur un pool de threads, sans GIL, et des canaux pour se parler.

Pat adopte les deux modèles de Go, et les distingue nettement :

- les **tâches** (`spawn`, `std.task`) : du parallélisme réel sur le pool de threads, pour le calcul gourmand en CPU ;
- les **futurs** (`async`/`await`, `std.future`) : de la concurrence coopérative sur une boucle d'événements, pour l'I/O (réseau, fichiers, timers) — attendre ne bloque aucun thread.

Les deux modèles se parlent : une tâche s'attend sans bloquer avec `await`, et un futur délègue du travail bloquant au pool avec `spawn_blocking`.

## Les tâches : `spawn` et le pool de threads

`spawn` est un mot clé, pas une fonction : `spawn f(args)` évalue les arguments tout de suite, met l'appel dans la file du pool, et retourne une poignée `Task[T]`. Le type `T` est le type de retour de `f`. `t.join()` bloque la tâche courante jusqu'au résultat — et **re-lève l'erreur** si la tâche a échoué (section « Erreurs » plus bas).

```pat
"""Tasks: spawn, join, par_map."""

from std.task import par_map, set_threads

def fib(n: int) -> int:
    """A CPU-bound function.

    n: the index of the Fibonacci number, from 0.
    returns: fib(n), computed naively (slow on purpose).
    """
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def square(x: int) -> int:
    """Square a number.

    x: the number.
    returns: x * x.
    """
    return x * x

def main():
    """Run tasks on the pool, then join them."""
    set_threads(4)
    var t1 = spawn fib(30)
    var t2 = spawn fib(31)
    print(t1.join() + t2.join())

    var xs = [1, 2, 3, 4, 5, 6, 7, 8]
    print(par_map(xs, square))
    print(par_map(xs, lambda x: x * x))
```

```sh
$ pat run --interp tasks.pat
2178309
[1, 4, 9, 16, 25, 36, 49, 64]
[1, 4, 9, 16, 25, 36, 49, 64]
```

Quelques règles du pool :

- `set_threads(n)` fixe la taille du pool, **avant sa première tâche** (ensuite c'est une panique) ; sans appel, la taille vient de la variable d'environnement `PAT_THREADS`, sinon du nombre de CPU.
- `par_map(xs, f)` répartit la liste sur le pool et rend les résultats **dans l'ordre de la liste** ; la première erreur d'un worker est re-levée.
- Abandonner une `Task` sans `join()` la **détache** : elle tourne jusqu'au bout, et si elle échoue l'échec est rapporté à la fin du programme (voir plus bas).

## Les canaux : `Channel[T]`

Un canal est une file entre tâches : `Channel(capacity)` la crée, `.clone()` donne une autre poignée sur la même file (c'est ainsi qu'une tâche spawnée la partage). La capacité borne les éléments en attente — `Channel(0)` n'a pas de borne. Les éléments d'un canal doivent être `Send` (section suivante).

- `send(x)` met `x` dans la file (un `own T` : la valeur move dedans), en bloquant tant que la file est pleine ;
- `recv()` rend l'élément le plus ancien, en bloquant tant que la file est vide et ouverte ; une fois la file fermée et vidée, elle rend `None` ;
- `try_recv()` rend l'élément le plus ancien ou `None` s'il n'y en a pas, sans bloquer ;
- `close()` interdit les envois ultérieurs ; les récepteurs vident ce qui est en file, puis reçoivent `None` ;
- `len()` compte les éléments en file.

Le schéma classique est un pool de workers qui tirent des travaux et rendent leurs résultats, remis dans l'ordre par un collecteur :

```pat
"""A worker pool: results carry their index, put back in order."""

from std.sync import Channel

class Job:
    """A number to square.

    index: its place in the input.
    value: the number.
    """
    index: int
    value: int

class Square:
    """A job's result.

    index: the job's place in the input.
    value: the square.
    """
    index: int
    value: int

def worker(jobs: Channel[Job], done: Channel[Square]):
    """Square every job pulled from `jobs`, send each result as it is done.

    jobs: the jobs.
    done: their results.
    """
    while true:
        match jobs.recv():
            case Some(j):
                done.send(Square(j.index, j.value * j.value))
            case None:
                return

def main():
    """Feed four workers, collect the results back in the input's order."""
    var jobs: Channel[Job] = Channel(4)
    var done: Channel[Square] = Channel(0)
    var ts: list[Task[none]] = []
    for i in range(4):
        ts.append(spawn worker(jobs.clone(), done.clone()))
    for i in range(12):
        jobs.send(Job(i, i))
    jobs.close()
    for t in move ts:
        t.join()
    done.close()
    var out: list[int] = []
    for i in range(12):
        out.append(0)
    while true:
        match done.recv():
            case Some(s):
                out[s.index] = s.value
            case None:
                break
    print(out)
```

```sh
$ pat run --interp pool.pat
[0, 1, 4, 9, 16, 25, 36, 49, 64, 81, 100, 121]
```

Les résultats arrivent dans **n'importe quel ordre** (les workers avancent à leur rythme), c'est pourquoi chaque résultat porte son `index` : le collecteur le remet à sa place. Ici `jobs` est borné à 4 : si les workers ralentissent, `send` bloque le producteur — c'est la **contre-pression** (backpressure) de la file bornée.

Une tâche bloquée dans `send` ou `recv` ne bloque pas le pool : tant qu'elle attend, sa place est prise par un autre thread du pool qui exécute les tâches en file, donc des workers bloqués sur un canal vide ne peuvent pas empêcher la tâche qui le remplira de tourner.

## Les futurs : la boucle d'événements

Pour l'I/O, attendre ne devrait pas coûter un thread. Une fonction `async def f(...) -> T` n'exécute rien à l'appel : elle retourne un `Future[T]`. `await fut` attend le résultat sans bloquer de thread — et re-jette l'erreur déclarée du futur. Depuis du code synchrone, `block_on(fut)` fait tourner une boucle d'événements jusqu'au résultat. `gather([f1, f2, ...])` lance des futurs en concurrence et rend leurs résultats **dans l'ordre des futurs**, ou la première erreur.

```pat
"""Futures: cooperative concurrency for I/O-bound work."""

from std.future import block_on, gather, sleep, yield_now

async def fetch(name: str, seconds: float) -> str:
    """A fake fetch: a short sleep is the round trip.

    name: the address.
    seconds: the round-trip time.
    returns: the page body.
    """
    await sleep(seconds)
    print("awake:", name)
    return "<html>GET " + name + "</html>"

def triangle(n: int) -> int:
    """1 + 2 + ... + n, yielding at every step.

    n: the last term.
    returns: the sum.
    """
    var s = 0
    for i in range(1, n + 1):
        s += i
        yield_now()
    return s

async def triangle_of(n: int) -> int:
    """triangle as a future.

    n: the last term.
    returns: the sum.
    """
    return triangle(n)

def main():
    """Gather fetches and interleaved computations."""
    print(block_on(gather([fetch("slow", 0.06), fetch("fast", 0.02)])))
    print(block_on(gather([triangle_of(10), triangle_of(100), triangle_of(1000)])))
```

```sh
$ pat run --interp futures.pat
awake: fast
awake: slow
[<html>GET slow</html>, <html>GET fast</html>]
[55, 5050, 500500]
```

Deux observations sur cette sortie. D'abord `awake: fast` précède `awake: slow` : les timers se déclenchent par échéance, pas par ordre d'enregistrement — mais la liste rendue par `gather` garde **l'ordre des arguments** (`slow` d'abord). Ensuite, `triangle` est une fonction ordinaire qui appelle `yield_now()` à chaque étape : les futurs sont à pile propre (stackful), le `yield` traverse tous les appels emboîtés, et les trois triangles avancent en s'entrelçant — d'où `[55, 5050, 500500]` dans l'ordre.

`std.net` et `std.http` exposent leurs sockets et requêtes sous forme de futurs (`await l.accept()`, `await http_get(url)`) : c'est tout l'intérêt du modèle, des dizaines d'attentes réseau sur un seul thread.

Le pont entre les deux modèles : une `Task[T]` est un `Future[T]`, donc `await t` attend une tâche du pool sans bloquer la boucle ; et `spawn_blocking(expr)` pousse du travail bloquant sur le pool depuis un futur, à attendre ensuite :

```pat
"""spawn_blocking: blocking work on the pool, awaited from a future."""

from std.future import block_on
from std.task import spawn_blocking

def fib(n: int) -> int:
    """A CPU-bound function.

    n: the index of the Fibonacci number, from 0.
    returns: fib(n), computed naively (slow on purpose).
    """
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

async def compute() -> int:
    """Push fib(32) to the pool, await it without blocking the loop.

    returns: fib(32).
    """
    var t = spawn_blocking(fib(32))
    return await t

def main():
    """Bridge the two models."""
    print(block_on(compute()))
```

```sh
$ pat run --interp bridge.pat
2178309
```

## Ce qui peut traverser : `Send` — et partager un état

Une tâche s'exécute sur un autre thread : le compilateur exige que tout ce que l'expression spawnée utilise soit **`Send`**. `Send` est un trait automatique, et la plupart des valeurs le sont déjà : les scalaires (`int`, `float`, `bool`, `char`), `str`, les collections (`list`, `dict`, `set`), `Option`, `Result`, les tuples, `Arc`, `Mutex`, `RwLock`, `Channel`, `Atomic`, les tâches, les futurs et les fonctions. Une classe l'est si tous ses champs le sont — une classe de données simples traverse donc sans rien faire :

```pat
"""A plain class is Send: its fields cross to the task."""

class Point:
    """A point in the plane.

    x: the horizontal coordinate.
    y: the vertical coordinate.
    """
    x: int
    y: int

def dist2(p: Point) -> int:
    """The squared distance to the origin.

    p: the point.
    returns: x*x + y*y.
    """
    return p.x * p.x + p.y * p.y

def main():
    """Send a Point to a task."""
    var t = spawn dist2(Point(3, 4))
    print(t.join())
```

```sh
$ pat run --interp send_class.pat
25
```

Les seules valeurs qui ne le sont pas : **`Rc`** (compteur de références mono-thread), **les gardes de verrou** et **`ptr[T]`** (pointeur brut) — trois notions introduites au chapitre sur la propriété. Le compilateur refuse le spawn avec une erreur qui indique la réparation :

```pat
"""A non-Send value cannot cross to a task."""

from std.sync import Rc

def use_it(xs: Rc[list[int]]) -> int:
    """Sum a shared list.

    xs: the list.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Spawn with an Rc."""
    var rc = Rc([1, 2, 3])
    var t = spawn use_it(rc)
    print(t.join())
```

```sh
$ pat run --interp not_send.pat
not_send.pat:19:13: error: `rc` is not Send (Rc[list[int]]): spawned work cannot use it on another thread — share it through Arc/Mutex, or clone the data
```

Deux réparations, selon que la tâche a besoin d'une **copie** ou d'un **partage**. Pour une copie, déplacer une valeur `Send` dans la tâche avec `move` — ici une simple liste, qui est `Send` :

```pat
"""Send fixed: move the data into the task."""

def total(xs: list[int]) -> int:
    """Sum a list.

    xs: the list.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Move a plain list into the task."""
    var xs = [1, 2, 3]
    var t = spawn total(move xs)
    print(t.join())
```

```sh
$ pat run --interp send_fixed.pat
6
```

Pour un partage, passer par `Arc` (le jumeau multi-thread de `Rc`), qui est `Send` : on clone la poignée, pas la donnée, et l'appelant garde la sienne :

```pat
"""Send fixed: share through Arc, which is Send."""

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
    """Clone the Arc handle into the task."""
    var shared = Arc([1, 2, 3])
    var t = spawn total(shared.clone())
    print(t.join())
    print(shared)
```

```sh
$ pat run --interp send_arc.pat
6
[1, 2, 3]
```

Quand l'état partagé est **mutable**, on l'enferme dans un `Mutex` derrière l'`Arc` (les deux vus au chapitre propriété) : chaque tâche clone la poignée `Arc`, verrouille, modifie à travers le garde, et le garde déverrouille à sa libération (`del g`, fin de bloc) :

```pat
"""Shared state across tasks: Arc and Mutex."""

from std.sync import Arc, Mutex

def worker(shared: Arc[Mutex[list[int]]], i: int) -> int:
    """Append i * i to the shared list under the lock.

    shared: the list every task appends to, behind its lock.
    i: this task's value.
    returns: the list's length after the append.
    """
    var g = shared.lock()
    g.append(i * i)
    return g.len()

def main():
    """Eight tasks, one shared list."""
    var empty: list[int] = []
    var shared = Arc(Mutex(empty))
    var tasks: list[Task[int]] = []
    for i in range(8):
        var mine = shared.clone()
        tasks.append(spawn worker(mine, i))
    var total = 0
    for t in tasks:
        total += t.join()
    print("lengths summed:", total)
    var g = shared.lock()
    var sum = 0
    for x in g:
        sum += x
    print("sum of squares:", sum)
    del g
```

```sh
$ pat run --interp shared.pat
lengths summed: 36
sum of squares: 140
```

Pour un simple compteur partagé, pas besoin de verrou : `Atomic(x)` est un `int` partagé entre tâches, `.clone()` le partage, et chaque opération est séquentiellement cohérente — `load()`, `store(v)`, `add(d)` (rend la valeur d'avant), `compare_exchange(expected, new)` :

```pat
"""Atomic: a counter shared by many tasks, no lock needed."""

from std.sync import Atomic

def bump(c: Atomic, times: int):
    """Add one to a shared counter, `times` times.

    c: the counter.
    times: the additions.
    """
    for i in range(times):
        c.add(1)

def main():
    """Eight tasks, one counter."""
    var c = Atomic(0)
    var ts: list[Task[none]] = []
    for i in range(8):
        ts.append(spawn bump(c.clone(), 1000))
    for t in move ts:
        t.join()
    print("count:", c.load())
```

```sh
$ pat run --interp atomic.pat
count: 8000
```

Huit tâches, mille ajouts chacune, aucun perdu. Cas particulier des pointeurs bruts : `ptr[T]` n'est pas `Send`, sauf si la classe qui le contient porte le décorateur `@send` — l'auteur affirme alors que la mémoire pointée est en lecture seule et partagée (voir le chapitre propriété).

NB : `Sync` est un auto trait, vérifié à la compilation comme `Send`. Une valeur qu'une tâche lit par emprunt est partagée avec le spawner jusqu'au `join` de la tâche : elle doit être `Sync` (`g is not Sync (GzFile): spawned work would share it with this thread`). `Arc[T]` est `Send` quand `T` est `Send + Sync` — ses clones partagent la valeur entre threads. Le partage en lecture entre threads passe par `Arc[Mutex[T]]`, `Arc[RwLock[T]]`, un `Channel` ou un `Atomic`.

Deux autres règles de portée, vérifiées à la compilation :

- le travail spawné ne peut atteindre une globale que si elle n'est pas `var`, ou si c'est un `Arc`, un `Mutex`, un `RwLock`, un `Channel` ou un `Atomic` — une tâche qui modifierait une globale `var` entrerait en course avec son spawner :

```pat
"""A spawned task cannot mutate a var global."""

var counter = 0

def bump():
    """Increment the global."""
    counter += 1

def main():
    """Spawn the bumper."""
    var t = spawn bump()
    t.join()
```

```sh
$ pat run --interp global.pat
global.pat:11:13: error: spawned work can reach the `var` global `counter` (through `bump`): a task would race with its spawner — pass it as an argument, or make it a Mutex
```

- une tâche nommée partage les valeurs non copiables que son appel lit, jusqu'à son `join()` : `var t = spawn total(xs)` emprunte `xs`, et la modifier avant le `join` est l'erreur d'emprunt habituelle, en nommant `t` :

```pat
"""A spawned task borrows what its call reads, until its join."""

def total(xs: list[int]) -> int:
    """Sum a list.

    xs: the list.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Mutate the list while the task still borrows it."""
    var xs = [1, 2, 3]
    var t = spawn total(xs)
    xs.append(4)
    print(t.join())
```

```sh
$ pat run --interp borrow2.pat
borrow2.pat:18:5: error: cannot mutably borrow `xs`: it is already borrowed by `t`
```

## Erreurs, tâches détachées et interblocage

Une erreur déclarée traverse la frontière de la tâche : `join()` (et `await`) la **re-lève** dans la tâche qui attend, où `try/except` l'attrape normalement :

```pat
"""Errors cross the task boundary: join re-raises."""

def checked_fib(n: int) -> int throws ValueError:
    """A CPU-bound function that can fail.

    n: the index; must not be negative.
    returns: fib(n).
    throws ValueError: n is negative.
    """
    if n < 0:
        raise ValueError("n must be non-negative")
    if n < 2:
        return n
    return checked_fib(n - 1) + checked_fib(n - 2)

def main():
    """Join a failed task inside try/except."""
    var bad = spawn checked_fib(-1)
    try:
        bad.join()
    except ValueError as e:
        print("caught:", e.message())
```

```sh
$ pat run --interp failing.pat
caught: n must be non-negative
```

Une tâche détachée (`t.detach()`) qui échoue est rapportée sur stderr à la fin du programme, dans l'ordre des spawns ; le code de sortie reste celui de `main`. (Un handle de tâche lâché sans `join()` ni `detach()` est une erreur de compilation : « the task `t` … is dropped at the end of its block without `join()` or `detach()` ».)

```pat
"""A detached task that fails is reported at program end."""

def boom() -> int throws ValueError:
    """Always raise.

    returns: never.
    throws ValueError: always.
    """
    raise ValueError("boom")

def main():
    """Spawn the task, detach it, and finish."""
    var t = spawn boom()
    t.detach()
    print("main is done")
```

```sh
$ pat run --interp detached.pat
main is done
detached task failed: ValueError: boom
```

L'interpréteur, qui est la sémantique de référence, exécute les tâches **déterministement** : une exécution n'en exécute qu'une à la fois et ne commute qu'aux points d'attente (`join`, `await`, `recv`/`send` bloquant, `lock`), toujours la plus ancienne tâche prête ; une même exécution imprime donc toujours les mêmes octets. S'il ne reste que des tâches bloquées et aucune prête, c'est un **interblocage**, détecté et nommé :

```pat
"""A deadlock: every task waits, none can run."""

from std.sync import Channel

def waiter(q: Channel[int]):
    """Wait for an item that never comes.

    q: the channel to receive from.
    """
    q.recv()

def main():
    """Spawn two waiters on empty channels, then join."""
    var q1: Channel[int] = Channel(0)
    var q2: Channel[int] = Channel(0)
    var t1 = spawn waiter(q1.clone())
    var t2 = spawn waiter(q2)
    t1.join()
    t2.join()
```

```sh
$ pat run --interp deadlock.pat
panic: RuntimeError: deadlock: main joins task 1 (waiter); task 1 (waiter) receives from an empty channel; task 2 (waiter) receives from an empty channel
```

Les programmes compilés n'ont pas cette détection : un programme interbloqué y attend indéfiniment. Enfin, un `print` depuis des tâches parallèles ne s'entrelace jamais : l'impression tient stdout de sa première valeur à son retour à la ligne.

## Résumé

- `spawn f(args)` lance `f` sur le pool de threads et rend une `Task[T]` ; `t.join()` rend le résultat ou re-lève l'erreur ; `par_map` répartit une liste ; `set_threads(n)` règle le pool avant sa première tâche.
- `Channel[T]` fait communiquer les tâches (`send`/`recv`/`try_recv`/`close`/`len`), avec contre-pression si la file est bornée ; un worker tire, calcule, rend — le collecteur remet les résultats dans l'ordre grâce à leur index.
- `async def` rend un `Future[T]`, `await` l'attend sans bloquer de thread, `block_on`/`gather` les pilotent depuis le monde synchrone, `spawn_blocking` ramène le pool dans un futur.
- Seul du `Send` traverse vers une tâche (`Rc`, les gardes de verrou et `ptr[T]` sont exclus — chapitre propriété) ; un état mutable partagé se met dans `Arc[Mutex[T]]` / `Arc[RwLock[T]]`, un compteur dans `Atomic` ; une tâche nommée emprunte ce que son appel lit jusqu'à son `join`.
- L'interpréteur ordonne les tâches de façon déterministe et détecte les interblocages ; les `print` parallèles ne s'entrelacent pas.
