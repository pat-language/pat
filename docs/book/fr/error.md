# Le traitement d'erreur

## La voie du Python

Pat recherche l'efficacité de Rust et la lisibilité de Python, ce qui s'avère particulièrement délicat pour le traitement d'erreur tant ces deux langages ont une approche différente sur le sujet: pour Rust le flux d'erreur fait partie du flux standard de la fonction, alors qu'en Python, le flux d'erreur est un flux parallèle à traiter de façon distincte. Un point commun, il existe deux types de fonction: celles susceptibles de générer une erreur et les autres.

En Python, une fonction peut générer une erreur soit parce qu'elle appelle un fonction pouvant générer une erreur, soit parce qu'elle génère explicitement une erreur. 

En Pat, le principe est identique sauf qu'une fonction susceptible de générer une erreur doit le déclarer (ce qui est réminiscent de Java):

```pat
def risky(x: int) -> int throws ValueError:
    """A risky function.

    x: int
    returns: x inverted time 10
    """
    if x == 0:
        raise ValueError("division by zero")
    return 10 / x
```

Une fonction qui appelle `risky()` doit faire quelque chose avec l'erreur vue qu'elle est déclarée, soit déclarer qu'elle même peut générer cette erreur (avec la déclaration `throws`), soit la gérer en contrôlant l'erreur:

```pat
def yolo() -> int throws ValueError:
    """This function launch risky without managing the error

    returns: never returns anything
    throws ValueError: always throws a ValueError
    """
    return risky(0)

def safe() -> int:
    """This function launch risky but catch the error, so it's safe

    returns: always 0
    """
    try:
        return risky(0)
    except ValueError:
        return 0
```

Que se passe-t-il si on ne teste pas la nullité de x ?

```pat
"""I'm about to panic"""

def risky2(x: int) -> int:
    """A risky function.

    x: int
    returns: x inverted time 10.
    """
    return 10 / x

def main():
    """This will panic"""
    risky2(0)
```

Ici l'opérateur `/` génère une RuntimeError qui ne peut être contrôlée. Le code va "paniquer", c'est à dire s'arrêter net avec une erreur.

```sh
$ /tmp/risky2
panic: RuntimeError: division by zero
$
```

NB: on ne peut pas générer ces erreurs soit-même. Par contre il est possible de déclencher une panique avec l'instruction `panic("Hello panicking world!")`. Une fonction qui se termine toujours ainsi, ou par `exit(code)`, se déclare `-> Never` : le compilateur sait alors que rien ne s'exécute après son appel. Une fonction qui ne doit jamais arrêter le programme (un gestionnaire d'interruption, une boucle temps réel) le dit avec le décorateur `@no_panic`, et le compilateur refuse ce qui peut paniquer en elle ou dans tout ce qu'elle appelle, comme un `+` dont il ne peut pas prouver qu'il tient (spec/effects.md ; `@no_alloc` fait de même pour la mémoire).

Voici la liste des erreurs ni gérables ni générables : `RuntimeError`, `IndexError`, `KeyError`, `AssertError`, `TypeError`, `NameError`, `AttributeError`, `PoisonError`, et `ImportError`.

## La voie du crabe

En Rust une fonction avec erreur retourne un `Result[T, Error]` (T représente ici un type générique, c'est à dire n'importe quel type), il faut alors vérifier si le Result contient une erreur ou un résultat avant de pouvoir accéder au vrai type retourné, T. 

En Pat, on peut faire la même chose et en fait la voie de gestion des erreurs Python utilise ce paradigme en sous-jacent.

```pat
def safe(x: int) -> Result[int, ValueError]:
    """Return the invert of x time 10 - or an error if x is null.

    x: the value to be inverted
    returns: a Result holding either the inverted value or a ValueError
    """
    if x == 0:
        return Err(ValueError("division by 0"))
    return Ok(10 / x)
```

Dans cette écriture la classe Result propose deux constructeurs, le constructeur `Ok()` avec le résultat et le constructeur `Err()` si il y a une erreur.

Voici comment utiliser une telle fonction:

```pat
"""Calling a safe inverter"""

def safe(x: int) -> Result[int, ValueError]:
    """Return the invert of x time 10 - or an error if x is null.

    x: the value to be inverted
    returns: a Result holding either the inverted value or a ValueError
    """
    if x == 0:
        return Err(ValueError("division by 0"))
    return Ok(10 / x)

def main():
    """I will safely invert 0"""
    match safe(0):
        case Err(e):
            print(f"I would not say it's an error, I would say it didn't work: {e.message()}")
        case Ok(v):
            # this path is never used
            print(v)
```

## Les résultats optionnels

Certaines fonctions ou opérations peuvent ne pas avoir de résultat tout le temps sans que cela soit associé à une erreur. Typiquement une fonction qui retourne soit quelque chose, soit rien. Imaginons un système boîte au lettre, type message queue:

```pat
class Queue:
    """A message queue."""
    q: list[str] = []

    def add_message(var self, message: str):
        """Add a new message to the queue.

        message: a str
        """
        self.q.append(message)

    def get_message(var self) -> Option[str]:
        """Check the message queue for a new message.

        returns: a message if there is one, None if not.
        """
        if len(self.q) == 0:
            return None
        else:
            return self.q.pop()
```

La fonction intéressante ici est get_message():
- si la queue est vide (`len(self.q)==0`) elle retourne `None`. Attention ici `None` n'est pas l'objet nul (`none`), c'est une option vide,
- si la queue est pleine, elle retourne le dernier terme de la liste : `self.q.pop()` retourne déjà une option, pleine puisque la queue n'est pas vide

Ceci permet de conserver le typage fort de Pat: que la queue soit pleine ou vide, la fonction retourne toujours une option de chaîne de caractère: soit l'option vide, soit l'option contenant la chaîne.

On peut (comme en Rust) déballer une option avec `.unwrap()` si on est certain qu'elle est pleine (déballer un option vide fait paniquer le programme). Ici la fonction `.pop()` retourne déjà une option — `["a"].pop()` vaut `Some(a)`, puis `None` —, donc on peut simplement écrire :

```pat
class Queue:
    """A message queue."""
    q: list[str] = []

    def add_message(var self, message: str):
        """Add a new message to the queue.

        message: a str
        """
        self.q.append(message)

    def get_message(var self) -> Option[str]:
        """Check the message queue for a new message.

        returns: a message if there is one, None if not.
        """
        return self.q.pop()

def main():
    """Populate and consume a queue"""
    var queue = Queue()
    queue.add_message("dog")
    queue.add_message("cat")

    print("What do we have here?")
    while true:
        match queue.get_message():
            case Some(message):
                print(f"Oh we have a {message}!")
            case None:
                print("I'm afraid we don't have anything right now.")
                break
```

C'est la façon très Rustienne d'utiliser les options, on peut également utiliser une façon plus directe qui est parfaitement équivalente:

```pat
while true:
    message = queue.get_message()
    if message.is_none():
        print("I'm afraid we don't have anything right now.")
        break
    else:
        print(f"Oh we have a {message.unwrap()}!")
```









