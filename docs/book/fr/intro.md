# Introduction à Pat

## Méta-introduction

Pat a commencé comme un projet expérimental ayant pour but de tester les limites d'un agent autonome sur un contexte très ambitieux, la création d'un nouveau langage. 

Au fur et à mesure du développement de Pat, le fait de repenser plusieurs mécanismes de Rust ou de Python est apparu très attractif. Pat n'est pas le seul langage à revendiquer cette double parenté, Mojo est un autre exemple. À l'heure actuelle, comparer Pat à Mojo est difficile car Pat reste une expérimentation alors que Mojo est un langage stable. 

Voici les principales différences:
- Mojo privilégie l'efficacité, Pat privilégie la clarté:
  - La destruction est opérée dès la dernière utilisation en Mojo, en fin de bloc (notamment de bloc `with:`) pour Pat (un emprunt, lui, prend fin dès sa dernière utilisation),
  - Mojo marque un move (changement de propriétaire) par le suffixe `^`, Pat utilise le mot clé `move`,
- Mojo a une préférence matérielle pour l'exécution et s'exécute nativement sur les GPUs qu'il supporte, Pat n'a pas de préférence matérielle mais dispose de `std.gpu` pour la gestion GPU (wgpu au-dessus de Vulkan, Metal et DX12).
- Pat est neutre, n'est pas la propriété d'une structure commerciale et restera ainsi. Mojo est la propriété de Modular et donc de Qualcomm.
- Mojo se veut comme une extension naturelle de Python, Pat se veut proche de Python mais change certains points pour obtenir une meilleure pureté grammaticale: ainsi le `None` de Python a deux rôles que Pat distingue : `none` (en minuscules, comme les types de base `int`, `float`, `bool` et les valeurs canoniques `true` et `false`) pour « rien », valeur et type, et `None` pour l'`Option` vide,
- Mojo reprend les fonctions typiques Python comme `__add__()`, `__init__()`, alors que Pat préfère éviter les fonctions magiques (dont l'effet est lié au nom par convention) pour leur préférer des déclarations explicites : `operator +()`.
- Mojo est sous licence Apache 2.0 (avec les exceptions LLVM), Pat sous licence [à déterminer].

Les deux langages se ressemblent sur de nombreux points:
- Ils sont l'un et l'autre compilés,
- ils utilisent la notion de propriété (ownership),
- ils sont fortement typés avec de nombreux types spécifiques (`Float32` en Mojo, `float32` en Pat),
- les classes avec leurs attributs [à compléter]

## Introduction

Pat est pensé comme étant un langage de dialogue entre IA et humain et aussi comme un langage efficace. Il hérite des avantages de plusieurs langages établis:
- la lisibilité (donc la syntaxe) et le traitement d'erreur de Python,
- le typage et l'appartenance (ownership) de Rust (pour l'excellence de la gestion mémoire),
- la praticité et le parallélisme de Go pour les threads, ainsi que la discipline de présentation du code,
- certaines notions de multiple dispatch de Julia (réduite aux opérateurs).

Il est d'emblée pensé comme un langage pourvu d'un compilateur (`patc`) et d'un exécuteur (`pat`). Le compilateur a pour but de créer les programmes ; `pat run` exécute directement un source en le compilant à la volée (JIT), ce qui permet de tester des concepts et de saisir le fonctionnement du langage, notamment l'introspection, ce qui est très agréable dans Python. Un interpréteur (`pat run --interp`), sensiblement plus lent, sert de référence : c'est le témoin du comportement attendu du langage.

## Hello world

```pat
print("Hello world!")
```

La syntaxe est très similaire à Python, les chaînes de caractères sont délimitées par des guillemets simples ou doubles, préférentiellement doubles, triples guillemets si la chaîne est multiligne. Une limite de syntaxe : du code imbriqué plus profondément que 64 niveaux est une erreur d'analyse qui nomme la limite, dans tous les outils (`pat run`, `patc`, le serveur de langage) ; le code le plus profond de la bibliothèque standard, des exemples et des projets compagnons imbrique 24 niveaux. 

Les chaînes de caractères de taille 1 entourées de guillemets simples sont de type caractère (et non type chaîne de caractères).

## Lancer un programme Pat

Il y a trois manières de lancer un programme Pat : la boucle interactive (REPL), le compilateur JIT (à la volée) — la REPL n'est que le JIT en boucle interactive —, et le compilateur.

### L'interpréteur

Avec la boucle interactive (le moyen le plus simple de tester une instruction) :
```sh
pat
pat 0.7.10 — interactive, compiled in memory (ctrl-D to exit)
>>> print("Hello world!")
Hello world!
>>> 
```

En mode exécution:
```sh
cat << EOF > helloworld.pat
"""Hello world"""

print("Hello world!")
EOF
pat run --interp helloworld.pat
```

A la différence de la boucle interactive, un programme Pat complet est enrichi d'un chaine de documentation du programme (qui est obligatoire en Pat) la permière ligne `"""Hello world"""`. 

Cet interpréteur est intéressant pour tester les éléments du langage mais il n'offre aucune optimisation et n'est utilisé que comme référence du langage et pour des tests à petite échelle. Le compilateur à la volée, ci-dessous est vivement recommandé.

### Le compilateur à la volée

Ce mode ressemble beaucoup à l'interpréteur en mode exécution.

```sh
pat run helloworld.pat
```

Il utilise une compilation, mais très rapide et sans création d'un binaire. Les performances du compilateur à la volée (ou JIT) sont nettement supérieures à celle de l'interpréteur. 

### Produire un exécutable

Pat contrairement à Python est un langage compilé. La production d'un exécutable offre de nombreux avantages (optimisation maximale, encapsulation du code, obfuscation des sources) et est recommandé en production pour Pat.

```sh
patc helloworld.pat -o helloworld
./helloworld
```

## Types de base

Contrairement à Python, Pat est statiquement typé : le type de chaque variable est connu avant l'exécution. Le typage est en général implicite, on utilise = pour l'affectation (les tests utilisant ==):

```pat
a = 'a'
b = "Hello world!"
c = 2
d = 3.0
```

Ici a est un type caractère (avec guillemet simple), b, un type chaîne de caractères (écriture canonique avec guillemet double, guillemet simple toléré pour les chaînes de longueur plus grande que 1), c est un entier et d un flottant (float 64 par défaut). Convertir un flottant en entier avec `int(x)` panique si la valeur sort de la plage de `int` ou vaut NaN (« panic: RuntimeError: integer overflow »). Sans argument, `int()`, `float()`, `bool()` et `str()` sont les valeurs vides de Python — `0`, `0.0`, `false` et `""` (de même `list()`, `set()` et `dict()`) ; ce sont les mêmes valeurs que `T.default()` (chapitre sur les traits).

Comme Rust, par défaut, les variables ne sont pas mutables. Dans l'exemple ci-dessus, les quatre variables sont constantes, il n'est pas possible de changer leur valeur.

Une variable mutable se déclare par var:

```pat
var x = 2

x += 1
# x += 0.1 serait une erreur car x est un entier (int)
print(x)
```

## Types composés

Les deux types composés principaux sont les listes (ou tableaux extensibles - growable arrays) et les dictionnaires (ou mappings).

```pat
l = [0, 1, 2]

var d = {'a': "Anatole", 'b': "Bernard"}
```

Ces types composés font l'objet d'une déclaration implicite. Le source exemple ci-dessus est équivalent à:

```pat
l: list[int] = [0, 1, 2]

var d: dict[char, str] = {'a': "Anatole", 'b': "Bernard"}
```

De fait il est interdit de faire une liste avec des types différents ou un dictionnaire avec des types incohérents.

Il existe également plusieurs types composés avec la même règle de cohérence:

```pat
# les sets
s = {"chat", "chien", "tortue"}

# les tuples
t = (0, 1)
```

Les types composés se comportent comme en python, on peut ajouter un élément (si la variable est mutable, déclarée avec `var`, bien entendu):

```pat
var l = [0, 1, 2]

l.append(3)
assert l == [0, 1, 2, 3]

var s = {"chat", "chien", "tortue"}

s.add("poule")
# un set est non-ordonné aussi l'assertion suivante est vraie
assert s == {"tortue", "chien", "poule", "chat"}

s.add("poule")
# un set ne contient pas d'éléments en double donc rajouter "poule" ne fait rien
assert s == {"tortue", "chien", "poule", "chat"}
```

NB Ces types composites sont décrits dans la stdlib. Ils utilisent des représentations mémoires efficaces (des tableaux) et certaines actions ne sont pas possibles comme retirer un élément d'une liste (à part `l.pop()`) ; dans un ensemble, `s.remove(x)` retire un élément.

## Les fonctions

Les fonctions sont également fortement typées. Leur syntaxe s'apparente à l'information de typage en Python ou type-hint, mais à la différence de python, elle est obligatoire en Pat.

Voici un exemple:

```pat
def double(x: int) -> int:
    """Take an integer and multiply it by two.

    x: an integer
    returns: the double of this integer
    """
    return x * 2
```

On note plusieurs éléments: la fonction déclare le type de ses éléments d'entrées (ici x, de type entier) et déclare son type de sortie, ici int.

Dans cet exemple le corps de la fonction est simplement `return x * 2`. 

La fonction est documentée, c'est à dire que le bloc de définition de la fonction commence par une chaîne multiligne, une docstring comme en python. En Pat, la présence de cette docstring est obligatoire. 


### fonction, mutabilité et références

Les entrées d'une fonction ne sont pas mutables. Il est évidemment possible de déclarer une copie mutable:

```pat
def double(x: int) -> int:
    """Take an integer and multiply it by two.

    x: an integer
    returns: the double of this integer
    """
    var y = x
    y *= 2
    return y
```
NB : dans ce cas précis cette écriture n'a pas d'intérêt, mais pour une transformation plus complexe elle peut rendre l'écriture plus lisible.

Maintenant, imaginons un travail sur une liste. Codons notre propre `sum` (une fonction de module peut porter le nom d'une fonction du prelude) :

```pat
def sum(l: list[int]) -> int:
    """Sum a list.

    l: a list of integer
    returns: the sum of the list items.
    """
    var s = 0
    for i in l:
        s += i
    return s
```

Contrairement à ce qu'il se passe pour les types simples (int, float, char, bool), Pat va automatiquement passer la valeur de la liste en référence.

Cette référence (un pointeur) est en lecture seule, il est interdit de modifier la liste. Cela aura une importance pour la notion de propriété (ownership) à venir, car s'il est possible de créer autant de référence lecture seule sur une variable, seule une référence mutable peut exister à un moment donné.

Codons maintenant l'équivalent de la fonction python `extend()` qui ajoute une liste à une autre liste:

```pat
def extend(l1: var list[int], l2: list[int]):
    """Add all the elements of l2 to l1.

    l1: the list that will be extended
    l2: the list that provides the new elements (and is not modified)
    """
    for i in l2:
        l1.append(i)
```

Ici on a ajouté le mot clé `var` devant la déclaration de type, ce qui indique une référence mutable.

Il est enfin possible de "consommer" la variable d'entrée, ce qui signifie qu'elle n'est plus utilisable après l'appel de cette fonction, une notion qui deviendra plus claire avec la règle de propriété.

Voici un exemple:

```pat
def fuse(l1: var list[int], l2: own list[int]):
    """Add all the elements of l2 to l1.

    l1: the list that will be extended
    l2: the list that provides the new elements (and is consumed in the process)
    """
    for i in l2:
        l1.append(i)
```

Ici le paramètre l2 voit son type décoré avec le mot clé `own` qui indique que la fonction récupère la propriété de la variable. Le corps est le même que celui d'`extend`, mais l'appel change de sens : après `fuse`, la liste passée en second n'appartient plus à l'appelant.

```pat
var a = [1, 2]
var b = [3, 4]
fuse(a, b)
print(a)  # [1, 2, 3, 4]
# print(b)  # ERREUR : b a été consommée par fuse (use of moved value `b`)
```

### L'obligation de chaîne de documentation (docstring)

La présence d'une chaîne de documentation (docstring), située entre la ligne de définition de la fonction et le corps, avec des guillemets triples comme en Python, est obligatoire dans une fonction Pat (contrairement à Python). Il en va de même pour les classes, les énumérations, les traits et le module lui-même (une docstring en tête de fichier). Cette chaîne doit suivre un schéma simple, un résumé d'une ou plusieurs lignes, puis les arguments de la fonction et sa sortie doivent être expliqués (non par leur type, qui est déjà connu, mais par leur signification par rapport à l'usage de la fonction).

Une docstring absente est une erreur ; un argument ou un résultat non décrit donne seulement un avertissement, et `patfmt` insère le squelette à compléter.

Le seul endroit où une fonction peut se passer de docstring est l'interpréteur en mode libre, c.-à-d. `pat` lancé sans argument.

## Les classes

Les classes Pat sont déclarées par le mot clé `class`. Comme les fonctions, elle font l'objet d'une documentation obligatoire. Le corps de la classe commence par les attributs de la classe:

```pat
class Vec:
    """A bidimensional vector"""
    x: float
    y: float
```
NB: par convention, les classes ont une majuscule, contrairement aux attributs ou aux instances, mais ce n'est pas une obligation.

Le constructeur est construit automatiquement (de futurs constructeurs spécialisés seront acceptés):

```pat
var v1 = Vec(1.0, 0.0)

print(v1.x)
```

Les méthodes de la classe sont implémentées dans le corps, à la suite des attributs:

```pat
"""A test program on vectors"""

class Vec:
    """A bidimensional vector"""
    x: float
    y: float

    def module(self) -> float:
        """Compute the module of the vector.

        returns: the module value
        """
        return (self.x ** 2 + self.y ** 2) ** 0.5

def main():
    """Launch the different tests"""
    v1 = Vec(3.0, 4.0)

    assert v1.module() == 5.0
```

L'occasion de présenter ici plusieurs éléments d'un vrai programme Pat: 
- tout d'abord, l'obligation de documentation qui est mieux illustrée ici: 
  - une documentation de niveau module (la première ligne),
  - une documentation de niveau classe (la ligne sous `class Vec:`),
  - une documentation de niveau méthode (le paragraphe multiligne sous `def module(self) ...`),
  - une documentation de niveau fonction (la ligne sous `def main():`)
- ensuite le fait qu'un programme Pat contient une fonction main(), ce qui est traditionnel dans tous les langages compilés et moins habituel en Python. C'est cette fonction qui est lancée quand on exécute le programme.
- enfin le mot clef `assert` familier aux programmeurs Python qui déclenche une erreur et arrête le programme si le test qui suit est faux. 

## Les opérateurs

Les opérateurs représentent les opérations mathématiques usuelles, adition, soustraction, comparaison, etc. Formellement il s'agit donc d'une fonction, avec une différence de polymorphisme: le signe + par exemple va appeler des fonctions différentes selon les types auxquels on l'applique.

En Python, l'approche repose sur un nom conventionnel `def __add__(self, other)`, ce qui ouvre cette possibilité de polymorphisme, mais via un nouveau nom réservé qui est lié de façon implicite à l'opération.

Pat préfère une définition plus explicite, qui déclare le trait implémenté : `@trait(Add)` sur la ligne au-dessus de `operator +(self, other: Vec) -> Vec`.

On peut donc étendre notre `class Vec` avec cette opérateur:

```pat
"""A test program on vectors"""

class Vec:
    """A bidimensional vector"""
    x: float
    y: float

    def module(self) -> float:
        """Compute the module of the vector.

        returns: the module value
        """
        return (self.x ** 2 + self.y ** 2) ** 0.5

    @trait(Add)
    operator +(self, other: Vec) -> Vec:
        """Vec addition operator.

        other: another Vec
        returns: a new Vec with each coordinate summed.
        """
        return Vec(self.x + other.x, self.y + other.y)

def main():
    """Launch the different tests"""
    v1 = Vec(3.0, 4.0)

    assert v1.module() == 5.0

    v2 = v1 + Vec(1.0, 1.0)

    assert v2 == Vec(4.0, 5.0)
```

Les opérateurs redéfinissables sont `+ - * / // % ** ^ & | << >>`, le moins et le complément à un bit unaires (`-a`, `~a`), les comparaisons `== != < > <= >=`, l'indexation en lecture `a[i]` (`Index`, `operator []`) et en écriture `a[i] = v` (`IndexMut`, `def set`), l'appel `f(args)` (`Call`, `operator ()`) et l'appartenance `x in c` (`Contains`, `def contains`) ; une comparaison qui construit une valeur d'un type quelconque se déclare `Compare` (`operator >[T](self, other: T) -> R`).

