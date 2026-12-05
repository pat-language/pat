# La bibliothèque standard

## Le prelude et les conventions

Une partie de la bibliothèque est **importée d'office** dans chaque module — le *prelude* : `print`, `len`, `range`, `type`, `list`, `dict`, `set`, `Option`/`Some`/`None`, `Result`/`Ok`/`Err`, `Arc`, `Mutex`, plus les fonctions usuelles de Python (`abs`, `min`, `max`, `sum`, `round`, `sorted`, `any`, `all`, `enumerate`, `zip`). Aucun `import` n'est nécessaire pour elles.

Trois conventions traversent toute la bibliothèque :

- **Les erreurs déclarées** se propagent avec `throws` (chapitre sur les erreurs), et `?` déballe un `Result` — `open(...)?`, `read_csv(path)?` — en levant son `Err` sur place.
- **Les recherches qui peuvent échouer rendent un `Option`** : `dict.get`, `Regex.find`, le `recv` d'un canal. On en tire la valeur avec `.unwrap()`, `.unwrap_or(defaut)`, ou un `match` (chapitre sur les enums). `?` ne s'applique pas à un `Option`.
- **Chaque fonction publique est documentée** dans la source du module, `runtime/std/<module>.pat` : paramètres, résultat, erreurs.

## `std.fs` — fichiers et répertoires

```pat
"""std.fs: files and directories."""

from std.fs import exists, file_size, is_file, list_dir, read_file, remove, write_file

def main() throws IoError:
    """Write, read back, inspect, list, remove.

    throws IoError: a file operation failed.
    """
    write_file("notes.txt", "apple\nbread\n")?
    print(exists("notes.txt"), is_file("notes.txt"))
    print(file_size("notes.txt")?)
    print(read_file("notes.txt")?)
    print(list_dir(".")?.contains("notes.txt"))
    remove("notes.txt")?
    print(exists("notes.txt"))
```

```sh
$ pat run --interp std_fs.pat
true true
12
apple
bread

true
false
```

`write_file` / `read_file` échangent tout le texte d'un coup ; `open(path, mode)` rend un `File` (un `Result`) que l'on écrit ligne à ligne et qui se ferme tout seul à la fin de son bloc (RAII, chapitre sur la propriété) — et un `File` est un itérateur : `for line in f:` lit un fichier de n'importe quelle taille en mémoire constante. Autour : `exists`, `is_file`, `is_dir`, `file_size`, `mtime`, `list_dir` (trié), `mkdir`/`makedirs`, `rename`, `remove`, `getcwd`.

## `std.json` — le texte JSON

`std.json` lit et écrit le JSON **avec le même texte que Python**, en pat pur — même résultat dans l'interpréteur et les modes compilés. La valeur parsée est un enum, `Json` (`JsonNull`, `JsonBool`, `JsonInt`, `JsonFloat`, `JsonStr`, `JsonArray`, `JsonObject`) ; ses accesseurs rendent des copies (`get`, `at`, `as_int`, `as_str`, `as_list`, `as_dict`, chacune `None` pour une autre variante) :

```pat
"""std.json: read and write JSON text, Python's format."""

from std.json import Json, json_dumps, json_loads

def main() throws ValueError:
    """Parse, read, build, print.

    throws ValueError: the JSON text is malformed.
    """
    var doc = json_loads("{\"name\": \"ada\", \"tags\": [\"a\", \"b\"], \"age\": 36}")
    var obj = doc.as_dict().unwrap()
    print(obj["name"].as_str().unwrap(), obj["age"].as_int().unwrap())
    print(obj["tags"].as_list().unwrap().len())
    print(obj.get("missing").is_none())

    var built = JsonObject(
        {"name": JsonStr("ada"), "tags": JsonArray([JsonStr("a"), JsonStr("b")])},
    )
    print(json_dumps(built, sort_keys = true))
    print(json_dumps(built, indent = 2, sort_keys = true))
```

```sh
$ pat run --interp std_json.pat
ada 36
2
true
{"name": "ada", "tags": ["a", "b"]}
{
  "name": "ada",
  "tags": [
    "a",
    "b"
  ]
}
```

`json_loads` lève un `ValueError` au format de Python, avec ligne, colonne et position du caractère (`Expecting value: line 1 column 1 (char 0)`). `json_dumps(v, indent, ensure_ascii, sort_keys, separators)` écrit le texte de Python, y compris avec `indent` pour un pretty-print.

## `std.re` — expressions rationnelles

Des **expressions rationnelles POSIX étendues** (ERE), compilées par la bibliothèque C : `regex(pattern)` rend un `Result[Regex, ValueError]`, puis `matches`, `find` (première occurrence, `Option`), `groups` (les parenthèses), `find_all`, `replace`, `split` :

```pat
"""std.re: POSIX extended regular expressions."""

from std.re import regex

def main() throws ValueError:
    """Compile once, search, capture, replace.

    throws ValueError: a pattern failed to compile.
    """
    var re = regex("([0-9]+)x([0-9]+)")?
    var m = re.groups("screen 1920x1080 fullscreen").unwrap()
    print(m)
    print(re.find("a 12x34 and 345"))
    print(regex("a+")?.find_all("a aa b aaa"))
    print(regex("[0-9]+")?.replace("a1b22c333", "#"))
    print(regex(",")?.split("a,b,,c"))
    print(regex("^[0-9]+$")?.matches("42"), regex("^[0-9]+$")?.matches("4x"))
```

```sh
$ pat run --interp std_re.pat
[1920x1080, 1920, 1080]
Some(12x34)
[a, aa, aaa]
a#b#c#
[a, b, , c]
true false
```

NB : c'est de l'ERE POSIX, pas la syntaxe PCRE de Python — pas de `\d` (utiliser `[0-9]` ou la classe POSIX `[[:digit:]]`), pas de modificateurs inline ; l'unité est le caractère UTF-8 (`é+` convient pour `éé`).

## `std.math` et `std.time` — nombres et horloges

`std.math` reprend les fonctions flottantes de Python (`sqrt`, `exp`, `log`, `sin`/`cos`/`tan`, `floor`/`ceil`, `hypot`, `isnan`...) et les constantes `pi`, `e`, `tau`, `inf`, `nan` — ce sont des noms du prelude. `std.time` offre `perf_counter()` (montre monotone, pour mesurer un temps écoulé) et `time_ns()` (horloge murale, nanosecondes depuis l'epoch) :

```pat
"""std.math and std.time: floats, constants, clocks."""

from std.math import floor, pi, sqrt
from std.time import perf_counter, time_ns

def main():
    """Compute and time, without printing the clock itself."""
    print(sqrt(2.0), floor(pi * 10.0), pi)
    var t0 = perf_counter()
    var s = 0
    for i in range(1000):
        s += i
    var elapsed = perf_counter() - t0
    print(s, elapsed >= 0.0, time_ns() > 0)
```

```sh
$ pat run --interp std_math_time.pat
1.4142135623730951 31.0 3.141592653589793
499500 true true
```

## `std.process` — processus enfants et environnement

`run_process(argv)` lance un programme, attend sa fin, et rend son code de sortie, sa sortie standard et sa sortie d'erreur ; `start_process(argv)` le lance avec des pipes pour causer avec lui (`send`, `read_line`, `poll`, `wait`) ; `env_var(name)` lit une variable d'environnement. `std.process` fonctionne dans l'interpréteur comme dans les modes compilés :

```pat
"""std.process: run a child process, read the environment."""

from std.process import env_var, run_process

def main() throws IoError:
    """Echo through a child; read one variable.

    throws IoError: the child could not start.
    """
    var out = run_process(["echo", "hello from sh"], input = "")?
    print(out.status, out.out.trim_end())
    var home = env_var("HOME")
    print(home.is_some(), home.unwrap_or("").len() > 0)
```

```sh
$ pat run std_process.pat
0 hello from sh
true true
```

## `std.net` et `std.http` — le réseau sur la boucle d'événements

Pas de threads d'I/O dédiés : `listen(host, port)` et `connect(host, port)` rendent des sockets dont `accept`, `read`, `write` sont des **futurs** à `await`er, et `http_get(url)` rend le corps d'une réponse 2xx — tout cela sur la boucle d'événements du chapitre concurrence, des dizaines d'attentes sur un seul thread.

## Le reste de la bibliothèque

| module | contenu |
| --- | --- |
| `std.args` | `argv()`, `getopt` (options en ligne de commande) |
| `std.io` | `print`, `eprint`, `read_line` (stdin), `exit(code)` |
| `std.collections` | méthodes de `list`, `dict`, `set` (`append`, `get`, `insert`, `pop`, ...) |
| `std.str`, `std.char` | méthodes de `str` et `char` (`split`, `trim_end`, `upper`, ...), et les textes flottants de Rust (`rust_display`, `rust_exp`, `rust_debug`) |
| `std.option`, `std.result` | `Option` et `Result` (`unwrap`, `unwrap_or`, `is_some`, `map`, ...) |
| `std.sync` | `Arc`, `Rc`, `Mutex`, `RwLock`, `Channel`, `Atomic` (chapitres propriété et concurrence) |
| `std.gzip` | fichiers gzip/BGZF (zlib) |
| `std.array` | tableaux typés natifs |
| `std.task`, `std.future` | pool de threads et boucle d'événements (chapitre concurrence) |
| `std.ptr` | pointeurs bruts, FFI (chapitre propriété) |
| `std.dataframe`, `std.parquet` | tableaux en colonnes, en mémoire ; lecture CSV et parquet |
| `std.plot` | figures scientifiques, SVG et PNG |
| `std.stats` | statistiques, transforms composés, distances |
| `std.datetime` | dates, heures et durées (le `datetime` de Python) |
| `std.random` | générateurs semables ChaCha8/12/20 et Pcg32, les tirages de rand 0.8 au bit près |
| `std.hash` | SipHash-1-3, SipHash-2-4, FNV-1a 64 |
| `std.yaml` | YAML 1.2 vers `Json` (`pyyaml = true` pour la lecture de PyYAML), `yaml_dumps` |
| `std.crypto` | hachages, MAC, mots de passe, base64, hasard (entropie — les tirages semés sont dans `std.random`) |
| `std.python` | embarquer Python (`py_run`, `py_eval`) |
| `std.gpu` | calcul GPU via wgpu (Vulkan, Metal, DX12) |

Chaque module se lit comme les autres : `from std.X import ...`, des fonctions documentées, des `Result` pour ce qui peut échouer, des `Option` pour ce qui peut manquer.
