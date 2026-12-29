# La bibliothèque standard

## Le prelude et les conventions

Une partie de la bibliothèque est **importée d'office** dans chaque module — le *prelude* : `print`, `len`, `range`, `type`, `list`, `dict`, `set`, `Option`/`Some`/`None`, `Result`/`Ok`/`Err`, `Arc`, `Mutex`, plus les fonctions usuelles de Python (`abs`, `min`, `max`, `sum`, `round`, `sorted`, `any`, `all`, `enumerate`, `zip`). Aucun `import` n'est nécessaire pour elles. Deux lecteurs à la compilation n'en demandent pas non plus : `embed_str("path")` et `embed_bytes("path")` embarquent le contenu d'un fichier dans le programme, lu quand il est compilé — un logo, une page, une configuration par défaut dans un seul exécutable. Le chemin est un littéral de chaîne, et le fichier doit être l'un des fichiers du programme : dans le répertoire le plus proche au-dessus de la source qui appelle qui contient un `pat.toml` — ainsi le module d'une dépendance embarque depuis le projet de cette dépendance, et non depuis celui du programme principal — ou, sans `pat.toml`, dans le répertoire du fichier d'entrée (celui de la source qui appelle quand elle se trouve ailleurs), les liens symboliques résolus avant le contrôle, si bien qu'un lien interne qui pointe dehors est refusé. `embed_str` prend du texte UTF-8, `embed_bytes` n'importe quels octets. Un fichier absent, un fichier hors de ce répertoire (`"../secret"`, `"/etc/passwd"`), un chemin qui n'est pas un littéral, ou `embed_str` d'octets qui ne sont pas de l'UTF-8 est une erreur de compilation : compiler un programme ne lit aucun autre fichier de la machine, c'est ainsi qu'un playground compile le programme d'un visiteur.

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

`write_file` / `read_file` échangent tout le texte d'un coup ; `open(path, mode)` — `open(path)` lit, comme `open(path, "r")` — rend un `File` (un `Result`) que l'on écrit ligne à ligne et qui se ferme tout seul à la fin de son bloc (RAII, chapitre sur la propriété) — et un `File` est un itérateur : `for line in f:` lit un fichier de n'importe quelle taille en mémoire constante. Autour : `exists`, `is_file`, `is_dir`, `file_size`, `mtime`, `file_mode`, `list_dir` (trié), `mkdir`/`makedirs`, `rename`, `remove`, `remove_tree` (un répertoire et tout ce qu'il contient, le `shutil.rmtree` de Python), `readlink`, `realpath`, `chmod`, `glob(pattern)` (le `glob.glob` de Python), `getcwd`, `read_head` (les premiers octets d'un gros fichier) et `read_bytes`/`write_bytes`. L'`IoError` d'une opération en échec nomme l'opération, le chemin et la raison du système (`read /etc/shadow: Permission denied (os error 13)`) ; une ligne lue depuis un fichier finit à `\n` ou `\r\n`, l'un ou l'autre retiré, et le `fileno()` d'un `File` donne le descripteur sous-jacent, pour une boucle `poll` ou le `pass_fds` d'un enfant.

Le texte lu depuis l'extérieur du programme — les lectures d'un `File`, l'entrée standard, la sortie d'un processus, une socket, `csv_reader`, gzip — est décodé en UTF-8 avec chaque séquence mal formée remplacée par U+FFFD, comme le `errors="replace"` de Python ; le texte valide est inchangé, donc le texte d'une chaîne est toujours de l'UTF-8 bien formé. Seul `read_file` refuse ces octets avec une `IoError` ; `read_bytes` les donne tels quels.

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

NB : c'est de l'ERE POSIX, pas la syntaxe PCRE de Python — pas de `\d` (utiliser `[0-9]` ou la classe POSIX `[[:digit:]]`), pas de modificateurs inline ; l'unité est le caractère UTF-8 (`é+` convient pour `éé`). Un motif correspond à chaque octet du texte, un NUL inclus (`[a-z]+` trouve `abc` et `x` dans `"abc\0x"`), et un nom de classe inconnu (`[[:foo:]]`) fait renvoyer à `regex()` une `ValueError` qui le nomme.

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

`run_process(argv)` lance un programme, attend sa fin, et rend son code de sortie, sa sortie standard et sa sortie d'erreur ; `start_process(argv)` le lance avec des pipes pour causer avec lui (`send`, `read_line`, `poll`, `wait`), ou, avec `pipes = false`, le laisse lire et écrire là où le programme le fait, comme un shell ; `stdin`, `stdout` et `stderr` lui donnent des fichiers ouverts (`stdout = log, stderr = log`), dont le programme continue de se servir après lui ; `env_var(name)` lit une variable d'environnement. `std.process` fonctionne dans l'interpréteur comme dans les modes compilés :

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

`run_process` prend un `timeout` (secondes) qui tue le groupe de processus de l'enfant quand il expire ; `start_process` et `run_process` prennent `pass_fds`, les descripteurs que l'enfant hérite en plus de ses trois flux standards, et `pipe()`, `fdopen(fd, mode)` et `close_fd(fd)` passent à un enfant un descripteur que rien d'autre n'hérite — un ticket à usage unique, par exemple.

## `std.net` et `std.http` — le réseau sur la boucle d'événements

Pas de threads d'I/O dédiés : `listen(host, port)` et `connect(host, port)` rendent des sockets dont `accept`, `read`, `write` sont des **futurs** à `await`er — tout cela sur la boucle d'événements du chapitre concurrence, des dizaines d'attentes sur un seul thread. `listen_unix(path, mode)` et `connect_unix(path)` font pareil sur une socket de domaine Unix, où `Conn.peer_uid()` et `getuid()` disent à un serveur quel utilisateur local s'est connecté ; `Conn.peer_addr()` et `local_addr()` donnent l'adresse de chaque bout sur toute socket. `conn.set_timeout(seconds)` borne chaque lecture et écriture qui suit : celle qui attend plus longtemps lève `IoError("read: timed out")`.

Tous les modes sauf wasm ont aussi TLS, sur les mêmes sockets et la même boucle d'événements : `tls_connect(host, port, ca_file)` vérifie le certificat du serveur contre les CA du système (la vérification est toujours active), `tls_upgrade(conn, host)` fait passer une connexion existante en TLS en cours de flux (STARTTLS), et `tls_listen(host, port, cert_file, key_file)` sert du TLS avec un certificat.

`std.http` est un client HTTP/1.1 écrit en pat par-dessus : `http_request(method, url, headers, body, timeout, max_redirects, ca_file, to_file)` fait une requête et rend sa réponse de tout statut (un 404 est une réponse, pas une erreur), suit les redirections, et avec `to_file` écrit le corps dans un fichier au fur et à mesure — un téléchargement prend la mémoire d'un buffer, pas celle du corps. `http_get(url)` rend le corps d'une réponse 2xx en texte.

## Référence des modules

Chaque module s'importe de la même façon — `from std.X import ...` — et chaque fonction publique est documentée dans la source du module, `runtime/std/<module>.pat` ; l'API complète de chaque module est spécifiée dans `spec/stdlib.md`. Un `Result` pour ce qui peut échouer, un `Option` pour ce qui peut manquer. Les modules qui ont leur propre chapitre (data frames, figures, GPU, propriété, concurrence) renvoient à ce chapitre.

### `std.io` — entrées-sorties console

`print(args...)` écrit une ligne entière, séparée par des espaces et terminée par un saut de ligne (les `end=` et `sep=` de Python sont des erreurs de compilation : construire le texte d'abord) ; `eprint` écrit sur stderr, stdout vidé d'abord ; `flush()` envoie sur la sortie standard ce que `print` a écrit (bufferisée par lignes sur un terminal, par blocs vers un pipe ou un fichier) ; `read_line() -> Result[str, IoError]` lit une ligne de stdin ; `stdin()` donne l'entrée standard comme un `File`, donc `for line in stdin()` lit jusqu'à la fin, lignes vides comprises ; `exit(code)` termine le programme sur-le-champ avec ce statut, après avoir vidé stdout, stderr et les fichiers ouverts. La plupart sont des noms du prelude.

### `std.collections` — `list[T]`, `dict[K, V]`, `set[T]`

Les méthodes des trois types de conteneurs. `list` : `append`, `extend`, `get` (un `Option`), `pop`, `insert`, `reserve`, `clear`, `swap`, `sort`, `contains`, `iter`, `map`, `filter`, `fold`, l'indexation `a[i]` et le tranchage `a[i:j]`. `dict` : `set`, `get` (un `Option`), `contains`, `keys`, `values`, `items`, `remove`, `clear`, la lecture `d[k]` (panique avec `KeyError` si absente) ; le type des clés doit être `Hash + Eq`. `set` : le littéral `{1, 2}`, `add`, `contains`, `remove`, `len`.

### `std.str` et `std.char` — le texte

`str` : `len`, `+` et `==`, `s * n`, le tranchage `s[i:j]` (en points de code), `s[i]` rend un `char`, `split`, `join`, `contains`, `starts_with`/`ends_with`, `trim`/`trim_start`/`trim_end`, `lower`/`upper`, `replace`, `isdigit`/`isalpha`/`isalnum`/`isspace`/`isupper`/`islower` (ASCII), `parse_float` (un `Option[float]`), `reversed`, `format(x, spec)` — plus les textes flottants de Rust `rust_display`, `rust_exp`, `rust_debug` (module `std.floatfmt`). `char` : le littéral `'a'` (exactement un caractère), le constructeur `char(x)`, `str(c)`, `c + d -> str`, `c in s`, et les mêmes classifications (`c.isdigit()`).

### `std.option` et `std.result` — `Option[T]` et `Result[T, E]`

`Option` : `is_some`/`is_none`, `unwrap` (panique sur `None`), `expect`, `unwrap_or`, `take`, `map`, `and_then`, `or_else`. `Result` : `is_ok`/`is_err`, `unwrap`, `unwrap_or`, `map`, `map_err`, `and_then`, et `?` — retour anticipé sur `Err`, en convertissant l'erreur via `From`. Voir les chapitres enums et erreurs.

### Itérateurs — `Iterator[T]`

Une fonction déclarée `-> Iterator[T]` qui `yield` rend un générateur. `next(var self) -> Option[T]` exécute le corps jusqu'au prochain `yield` (donc `for x in gen` fonctionne), plus `throw` (lever à la position du `yield`) et `close`. Voir le chapitre générateurs.

### `std.args` — la ligne de commande

`argv() -> list[str]` — les arguments du processus, sans le nom du programme. `getopt(args, valued)` découpe une ligne de commande comme le getopt de glibc : options n'importe où, lettres courtes groupées (`-2s13`), argument d'une option valuée accolé (`-s13`) ou suivant, `--name` un drapeau long, `--name=v` sa valeur, `--` termine les options. Elle rend les drapeaux rencontrés, les arguments des options valuées et les arguments restants, dans l'ordre ; une option valuée sans argument lève un `ValueError`.

### `std.sync`, `std.task` et `std.future` — état partagé, tâches, futurs

`Arc[T]`/`Rc[T]` (partage compté), `Mutex[T]`/`RwLock[T]` (le verrou se débloque à la chute du guard ; empoisonnement en cas de panique), `Channel[T]` (une file entre tâches : `send`, `recv`, `close` ; `Channel(0)` est non bornée), `Atomic`. `spawn(f) -> Task[T]` exécute `f` sur le pool de threads (sans GIL) ; `join()` bloque et relance l'exception d'une tâche en échec ; `await task` attend sans bloquer de thread. `async def f(...) -> T` rend un `Future[T]` ; `block_on(fut)` exécute un futur sur la boucle d'événements ; `gather(futs)` en exécute plusieurs en parallèle. `Event()` est un drapeau que des futurs attendent sans scruter : `set()` réveille tout futur en attente de son `wait()`, `clear()` l'efface, `is_set()` le teste (l'`asyncio.Event` de Python). Voir les chapitres propriété et concurrence.

### `std.csv` — fichiers texte délimités

`read_csv(path, sep) -> Result[list[list[str]], IoError]` lit tous les enregistrements (un champ entre guillemets peut s'étendre sur plusieurs lignes, les lignes vides sont ignorées, les fins CRLF acceptées) ; `write_csv(path, rows, sep)` écrit une ligne `csv_join` par rangée ; `csv_split`/`csv_join` gèrent un seul enregistrement. Pour un fichier de n'importe quelle taille en mémoire constante, le lecteur fluxant `csv_reader` (module `std.csvreader`) donne `for rec in r` — linéaire en son entrée, même quand un guillemet n'est jamais fermé (il va jusqu'à la fin du fichier en une seule passe).

### `std.gzip` et `std.bgzf` — fichiers compressés

`gz_open(path, mode) -> Result[GzFile, IoError]` : `"r"` lit du gzip, du BGZF (le gzip par blocs des `.vcf.gz`, conteneur du BAM) ou du texte brut, depuis un fichier ou un pipe ; `"w"` écrit du gzip, `"bgzf"` écrit du BGZF. Un `GzFile` est un itérateur de lignes (`read_line`, `next`, `read`, `write`, `close`) avec un accès en place à la ligne en cours (`line_text`, `line_slice`, `line_byte`, `skip_line`) pour un parseur qui garde quelques lignes parmi beaucoup. `std.bgzf` ajoute l'accès aléatoire : `bgzf_open` → `BgzfReader` avec `tell`/`seek` sur les offsets virtuels d'htslib, et `tabix_open` → `Tabix.fetch(chrom, beg, end)` pour les requêtes de région sur l'index `.tbi`. `gzip(b)` et `gunzip(b)` compressent et décompressent des octets en mémoire, sans fichier.

### `std.yaml` — le texte YAML

`yaml_loads(text)` et `yaml_loads_all(text)` lisent du YAML 1.2 dans le `Json` de `std.json` (YAML et JSON partagent donc leurs accesseurs), `pyyaml = true` lit comme le `safe_load` de PyYAML ; `yaml_dumps(v)` écrit du YAML en bloc. Les alias se déploient en au plus 10 000 nœuds plus 100 par nœud du propre texte du document — au-delà, `yaml_loads` lève sa `ValueError` (un texte « billion laughs » échoue aussitôt).

### `std.toml` — le texte TOML

`toml_loads(text)` lit un document TOML 1.0.0 dans le `Json` de `std.json`, donc TOML, YAML et JSON partagent leurs accesseurs ; un document invalide lève sa `ValueError`, en nommant la ligne et la colonne. Tout TOML 1.0.0 est vérifié contre l'ensemble de toml-test — tables, tableaux de tables, tables en ligne, dates et heures lues comme leur texte.

### `std.zip` — archives zip

`zip_open(path)` lit une archive zip sur place, le `zipfile` de Python en lecture : `entries()`/`names()` listent ses entrées, `read(name)` rend les octets d'une entrée, `read_text(name)` son texte, `open(name)` la fluxe. Entrées stockées et deflatées, tailles ZIP64, taille et CRC-32 de chaque entrée vérifiés à la lecture de son dernier octet ; une archive plus grande que la mémoire se lit une entrée à la fois. Dans tous les modes, wasm compris.

### `std.array` — tableaux natifs

Les fonctions sur `ndarray[T, N]` : `matmul`, `inv`, `eigh`, la puissance de matrice `a ** n`, et les fichiers NumPy `save_npy` / `load_npy` / `map_npy`.

### `std.pty` — un programme sur un pseudo-terminal

Modes compilés, macOS et Linux : `start_pty(argv, cols = 80, rows = 24, cwd = "")` → un `Pty` avec son `pid`, à lire et écrire comme le fait un émulateur de terminal avec un shell — le programme mène sa propre session, reçoit SIGWINCH au redimensionnement et SIGINT sur ^C.

### `std.python` — embarquer Python

`py_run(code) -> Result[none, ValueError]` exécute des instructions dans le `__main__` de Python (l'état persiste entre les appels) ; `py_eval(expr) -> Result[str, ValueError]` évalue une expression et rend `str()` de sa valeur ; `py_set_array(name, a)` copie un `ndarray` dans un nouveau tableau NumPy lié à `name`. Modes compilés, avec CPython lié.

### `std.ptr` — pointeurs bruts et FFI

`ptr[T]` est brut et non possédé (`null()`, `is_null`, comparaison d'adresses) ; `own ptr[T]` est possédé, libéré à la chute, et transmis au paramètre `own ptr` d'une fonction C sans double libération. Indexation `p[i]` / `p[i] = v` ; `p.read_volatile(i)` / `p.write_volatile(i, v)` font exactement un accès de la largeur de l'élément, pour les registres d'un périphérique ; `p.to_bytes(n)` copie les `n` premiers octets d'un `ptr[uint8]` dans une nouvelle `list[uint8]` d'un coup ; avec `PAT_DEBUG_PTR=1`, les programmes compilés vérifient d'abord que le pointeur n'est pas null. La mémoire vient de `alloc(n)` pendant l'exécution, ou de `static_alloc(n, align = N)`, valeur d'une liaison au niveau du module : une mémoire mise à zéro qui fait partie du programme, à l'alignement demandé ; `ptr_of(TABLE)` est l'adresse d'une liste ou d'une chaîne constante d'un module, sur place. Une classe `@c_layout` est une structure C en mémoire, dont les champs se lisent et s'écrivent sur place à travers un `ptr[C]` (`p[0].esr`, `p[0].x[3] = v`) ; `size_of(C)` et `offset_of(C, "champ")` donnent ses nombres. Voir le chapitre propriété.

### `std.dataframe`, `std.table` et `std.parquet`

Data frames en colonnes, lecture parallèle de gros fichiers délimités, entrées-sorties parquet. Une cellule NaN est manquante, comme dans pandas : les agrégations la sautent et `write_df` l'écrit comme un champ vide, séparé par des tabulations pour un chemin `.tsv`/`.tab`. `sort`, `sort_values` (plusieurs clés) et `join` (`inner`, `left`, `right`, `outer`) donnent les lignes de pandas, dans l'ordre de pandas. Voir la [page data tables](/book/dataframe).

### `std.plot`

Figures scientifiques, SVG, PNG et PDF. Voir la [page figures](/book/plot).

### `std.stats` — statistiques

Descriptives : `mean`, `variance`/`sd`, `median`, `quantile`, `iqr`, `mad`, `rank`, `cor` (pearson, spearman, kendall). Distributions avec les noms et les queues de R : `dnorm pnorm qnorm`, `pt qt`, `pchisq qchisq`, `pf qf`, `pbeta qbeta pgamma`, `dbinom pbinom`, `dpois ppois`, `dhyper phyper`. Les tests rendent un `TestResult` (`statistic`, `p`, `df`, `estimate`, `lo`, `hi`, `method`, `alternative`) : `t_test` (Welch par défaut), `wilcoxon_test`, `kruskal_test`, `anova_oneway`, `fisher_test`, `chisq_test`, `chisq_gof`, `binom_test`, `cor_test`, `ks_test`, `permanova`. Plus `p_adjust` (`"BH"`, `"BY"`, `"bonferroni"`, `"holm"`, ...), les transforms composés et les distances. Chaque fonction correspond à sa référence (R 4.6, vegan, scipy) sur des cas enregistrés.

### `std.datetime` — dates, heures et durées

Le module `datetime` de Python avec la sémantique et le texte de Python, en pat pur : `Date`, `Time`, `DateTime`, `TimeDelta`, construits par leurs champs (par position ou par nom) ; `make_date`, `make_time`, `make_datetime`, `make_timedelta` vérifient les bornes avec les messages `ValueError` de Python.

### `std.crypto` — hachages, MAC, mots de passe, base64, hasard

Les octets sont des `list[uint8]` (le `bytes` de Python) ; `encode_utf8` / `decode_utf8` convertissent le texte. Hachages : `sha256`, `sha256_hex`, `sha512`, `sha512_hex` (FIPS 180-4), `blake2b` (avec clé, donc un MAC). `hmac_sha256` (RFC 2104, le HS256 des JWT) ; `compare_digest` pour une comparaison en temps constant. Signatures : Ed25519 (RFC 8032) — `ed25519_keypair()`, `ed25519_keypair_from_seed(seed)`, `ed25519_sign(secret, msg)`, `ed25519_verify(public, msg, sig)` — et ECDSA sur NIST P-256 avec SHA-256 (ES256, les passkeys WebAuthn), vérification seule : `p256_verify(public, msg, sig)`, `p256_verify_der` pour la forme ASN.1 DER, `p256_public_key_from_xy(x, y)`. Argon2 (RFC 9106) : `argon2` (tag brut), `argon2id_hash` (la chaîne PHC), `argon2_verify`. Base64 (RFC 4648) : `b64encode`/`b64decode` ; `hexlify`/`unhexlify`. `random_bytes(n)` depuis le système d'exploitation (les tirages semés sont dans `std.random`). Les mêmes octets dans l'interpréteur et tous les modes compilés.

### `std.random` — générateurs semables

Un générateur est un `Rng` dont les tirages sont ceux de rand 0.8 de Rust au bit près, dans tous les modes : `chacha8(seed)`, `chacha12(seed)`, `chacha20(seed)`, `chacha_from_key(key)`, `pcg32(seed)`, `os_seed()` depuis le système. Tirages : `next_u32`/`next_u64`, `random() -> float`, `uniform(a, b)`, `randrange(a, b)`, `gen_bool(p)`, `choose(xs)`, `shuffle(xs)`, `sample(n, k)`.

### `std.hash` — SipHash et FNV-1a

Des `Hasher` donnant les hachages 64 bits du `Hasher` de Rust : `siphasher13(k0, k1)` (le `DefaultHasher` de Rust), `siphasher24(k0, k1)`, `fnv1a64_hasher()`. `write(data)`, `write_u8` à `write_u64`, `write_str`, `finish() -> uint64`, `clone()`.

### `std.gpu`

Calcul GPU via wgpu. Voir la [page GPU](/book/gpu).

### Types d'erreur intégrés

Ce n'est pas un module : ce sont les types d'erreur que toute la bibliothèque partage. Tout type implémentant le `trait Error` (une méthode `message()`) peut être `raise`. Deux sortes — les **erreurs déclarées** `IoError` et `ValueError`, listées dans le `throws` d'une fonction, propagées avec `?` et attrapées par `try` ; et les **fautes** (`RuntimeError`, `IndexError`, `KeyError`, `AssertError`, `TypeError`, `NameError`, `AttributeError`, `PoisonError`, `ImportError`), qui ne sont que des paniques, attrapées par aucun `try`. Chaque `Result[..., IoError]` ou `throws ValueError` des modules ci-dessus utilise ces types. Voir le chapitre erreurs.
