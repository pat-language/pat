# Les tableaux de données : `std.dataframe` et `std.parquet`

## Pourquoi un data frame

Le traitement des données sous forme de tableau est plus efficace avec une **représentation mémoire en colonnes entières** : chaque colonne est un bloc contigu d'un seul type, et filtrer, agréger ou joindre portent sur des colonnes entières, en mémoire, en parallèle. C'est le modèle de R (`data.frame`) et d'Apache Arrow, popularisé par pandas et polars. Pat l'adopte avec `std.dataframe` : un `DataFrame` est un ensemble de `Column` nommées de même longueur, chaque colonne d'un type (`int`, `float`, `str`, `bool`), lue dans un CSV et requêtée par des verbes inspirés de dplyr. Les noyaux chauds sont en C dans le runtime, parallélisés sur le pool de tâches (chapitre concurrence) : sur le banc 10 M de lignes de `bench/dataframe/`, `patc --release` tient à un petit facteur près de polars sur chaque opération.

## Lire et inspecter un CSV

`read_df(path)` lit un CSV avec ligne d'en-tête et **infère le type de chaque colonne** (int, puis float, sinon str) ; les textes `nan`, `-nan`, `inf`, `infinity` sont lus comme des flottants, signe compris. `print(df)` montre les 10 premières lignes en tableau ; `schema()`, `height`, `names` donnent la forme ; `column("...")` rend la colonne (`Option`, donc `.unwrap()` ou `match`) :

```pat
"""std.dataframe: read a CSV, inspect, pull a column out."""

from std.dataframe import column, read_df

def main() throws IoError, ValueError:
    """Write a small CSV, read it back, look inside.

    throws IoError: the CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
        [
            ["order", "customer", "category", "amount", "qty"],
            ["1", "ada", "books", "42.50", "2"],
            ["2", "grace", "books", "18.00", "1"],
            ["3", "ada", "games", "60.00", "1"],
            ["4", "linus", "games", "25.00", "3"],
        ],
        ',',
    )?
    var df = read_df("sales.csv")
    print(df.schema())
    print(df.height, df.names)
    print(df)
    var amounts = df.column("amount").unwrap().floats()
    print(amounts, sum(amounts))
    remove("sales.csv")?
```

```sh
$ pat run --interp df_basics.pat
[order: int, customer: str, category: str, amount: float, qty: int]
4 [order, customer, category, amount, qty]
order  customer  category  amount  qty
1      ada       books     42.5    2  
2      grace     books     18.0    1  
3      ada       games     60.0    1  
4      linus     games     25.0    3  
4 rows x 5 cols
[42.5, 18.0, 60.0, 25.0] 145.5
```

(`write_csv` et `remove` sont des noms du prelude, comme `read_csv`.) Une colonne se lit aussi cellule par cellule : `.kind`, `.len()`, `.cell(i)`, `.texts()`, ou d'un coup `.floats()` pour une colonne numérique. `read_df(path, only = ["amount"])` ne lit que les colonnes demandées (élagage à la lecture). `columns()` rend toutes les colonnes d'un coup. Les deux contiennent les lignes du frame ; le champ `cols` est le stockage qui se trouve derrière, qu'un frame filtré ou trié partage avec sa source. Une colonne n'a pas de valeur nulle : un champ CSV vide est une cellule manquante, stockée comme NaN dans une colonne numérique (une colonne int qui en a une devient float) et comme `""` dans une colonne de chaînes.

## Requêter : expressions et verbes

Une requête se construit avec des **expressions** (`DfExpr`) : `column("amount") * column("qty")`, des comparaisons `.gt(...)` / `.lt(...)` / `.eq(...)`, des littéraux `lit_i(...)` / `lit_f(...)` / `lit_s(...)` / `lit_b(...)`, la négation `~e`, et des agrégations `.sum()` `.mean()` `.count()` `.min()` `.max()` `.median()` `.sd()` `.variance()` nommées par `.alias("...")`. Les comparaisons sont des méthodes : `column("amount") > lit_i(20)` est une erreur de compilation qui nomme `.gt`. Les **verbes** chaînent et rendent chacun un nouveau frame : `filter(e)`, `select(exprs)`, `with_column(name, e)`, `agg(keys, exprs)` (group-by + résumé en un), `sort(by, descending)`, `sort_values(keys, descending)` pour plusieurs clés, `head(n)`, `join(other, on, how)`, `drop_columns(names)` :

```pat
"""std.dataframe: filter, compute a column, group and aggregate, sort."""

from std.dataframe import column, lit_i, read_df

def main() throws IoError, ValueError:
    """Query the sales CSV.

    throws IoError: the CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
        [
            ["order", "customer", "category", "amount", "qty"],
            ["1", "ada", "books", "42.50", "2"],
            ["2", "grace", "books", "18.00", "1"],
            ["3", "ada", "games", "60.00", "1"],
            ["4", "linus", "games", "25.00", "3"],
            ["5", "grace", "books", "9.99", "2"],
        ],
        ',',
    )?
    var df = read_df("sales.csv")

    var big = df.filter(column("amount").gt(lit_i(20)))
    var with_total = big.with_column("total", column("amount") * column("qty"))
    var q = with_total.agg(
        ["category", "customer"],
        [
            column("total").sum().alias("spent"),
            column("order").count().alias("orders"),
            column("amount").max().alias("max_order"),
        ],
    )
    q = q.sort("spent", descending = true)
    print(q)
    remove("sales.csv")?
```

```sh
$ pat run --interp df_query.pat
category  customer  spent  orders  max_order
books     ada       85.0   1       42.5     
games     linus     75.0   1       25.0     
games     ada       60.0   1       60.0     
3 rows x 5 cols
```

Ici : on garde les commandes de plus de 20, on ajoute une colonne `total = amount * qty`, on groupe par catégorie et client en agrégeant (somme, compte, max), on trie par `spent` décroissant. Un tri est stable (les lignes de clés égales gardent leur ordre) et place NaN à la fin, dans les deux sens. Arithmétique : int op int reste int (`/` est une division flottante), un mélange numérique passe en float, `+` sur des chaînes concatène, les comparaisons rendent des booléens (une colonne int se compare à un littéral float comme des flottants). Une colonne manquante ou un type incompatible lève un `ValueError` déclarée.

## Joindre deux tableaux

`join(other, on, how)` joint sur une colonne clé ; `how` vaut `"inner"` (par défaut), `"left"`, `"right"` ou `"outer"`, avec les lignes et l'ordre du `merge` de pandas ; on enchaîne souvent `select` (projection), `drop_columns`, `head` :

```pat
"""std.dataframe: join two frames on a key, select, head."""

from std.dataframe import column, lit_i, read_df

def main() throws IoError, ValueError:
    """Join sales with a category dimension.

    throws IoError: a CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
        [
            ["order", "category", "amount"],
            ["1", "books", "42.50"],
            ["2", "games", "60.00"],
            ["3", "books", "9.99"],
        ],
        ',',
    )?
    write_csv("cats.csv", [["category", "rayon"], ["books", "librairie"], ["games", "jeux"]], ',')?
    var sales = read_df("sales.csv")
    var cats = read_df("cats.csv")
    var j = sales.join(cats, "category", "inner").drop_columns(["category"])
    print(j.sort("order", descending = false).head(2))
    print(j.filter(column("amount").gt(lit_i(20))).height)
    remove("sales.csv")?
    remove("cats.csv")?
```

```sh
$ pat run --interp df_join.pat
order  amount  rayon    
1      42.5    librairie
2      60.0    jeux     
2 rows x 3 cols
2
```

Une ligne sans correspondance a des cellules manquantes dans les colonnes de l'autre frame : NaN dans une colonne numérique, `""` dans une colonne de chaînes (une colonne bool devient `"true"`, `"false"`, `""`). `is_na()` teste une cellule, `fillna(e)` la remplit ; `sort_values` prend un sens par clé :

```pat
"""std.dataframe: a left join, its missing cells, several sort keys."""

from std.dataframe import column, lit_f, read_df

def main() throws IoError, ValueError:
    """Keep every order, matched or not.

    throws IoError: a CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "orders.csv",
        [["customer", "amount"], ["ada", "42.5"], ["bob", "7"], ["ada", "60"], ["grace", "18"]],
        ',',
    )?
    write_csv("rates.csv", [["customer", "discount"], ["ada", "0.1"], ["grace", "0.2"]], ',')?
    var j = read_df("orders.csv").join(read_df("rates.csv"), "customer", how = "left")
    print(j.sort_values(["discount", "amount"], [false, true]))
    print(j.filter(~column("discount").is_na()).height)
    var full = j.with_column("discount", column("discount").fillna(lit_f(0.0)))
    print(
        full.agg(
            ["customer"],
            [column("amount").median().alias("median"), column("discount").max().alias("discount")],
        ),
    )
    remove("orders.csv")?
    remove("rates.csv")?
```

```sh
$ pat run --interp df_missing.pat
customer  amount  discount
ada       60.0    0.1     
ada       42.5    0.1     
grace     18.0    0.2     
bob       7.0     nan     
4 rows x 3 cols
3
customer  median  discount
ada       51.25   0.1     
bob       7.0     0.0     
grace     18.0    0.2     
3 rows x 3 cols
```

## Écrire : CSV et parquet

`write_df(df, path)` écrit un frame en CSV — séparé par des tabulations quand le chemin finit par `.tsv` ou `.tab`, une cellule NaN écrite comme un champ vide, que `read_df` relit comme NaN. Pour le **parquet** (le format colonne compressé d'Arrow, lecture bien plus rapide en lecture répétée), `std.parquet` offre `write_parquet(df, path)` et `read_parquet(path)` — **modes compilés et `pat run`** : `patc` lie automatiquement la bibliothèque du shim, `pat run` la charge (l'interpréteur, `pat run --interp`, lève une `IoError`) :

```pat
"""std.parquet: write a frame to parquet and read it back (compiled modes, pat run)."""

from std.dataframe import read_df, read_parquet, write_parquet

def main() throws IoError, ValueError:
    """CSV -> frame -> parquet -> frame, compare.

    throws IoError: a file cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
        [
            ["order", "customer", "amount"],
            ["1", "ada", "42.50"],
            ["2", "grace", "18.00"],
            ["3", "ada", "60.00"],
        ],
        ',',
    )?
    var df = read_df("sales.csv")
    write_parquet(df, "sales.parquet")
    var back = read_parquet("sales.parquet")
    print(back.schema())
    print(back.height, back == df)
    remove("sales.csv")?
    remove("sales.parquet")?
```

```sh
$ pat run df_parquet.pat
[order: int, customer: str, amount: float]
3 true
```

L'aller-retour CSV → parquet → frame rend le même schéma et la même frame (`back == df` est vrai) : parquet conserve les types (int64/int32 → int, float64/float32 → float, utf8 → str, bool → bool) ; un champ null ou un autre type Arrow lève un `ValueError`.

## Résumé

- `read_df(path)` lit un CSV (en-tête, types inférés — `nan`/`inf` compris —, `only = [...]` pour élaguer) ; `write_df` l'écrit. Une cellule NaN est manquante, comme dans pandas : les agrégations (`sum`, `mean`, `count`, `min`, `max`, `median`, `sd`, `variance`) la sautent, `sort` la place à la fin, `is_na` et `fillna` la trouvent et la remplissent, et `describe` la laisse de côté. `std.parquet` ajoute `read_parquet`/`write_parquet`, modes compilés et `pat run`.
- Un `DataFrame` se lit par `schema()`, `height`, `names`, `column(name) -> Option[Column]`, `columns()`, `print(df)` (10 premières lignes).
- Les requêtes sont des `DfExpr` (`column`, opérateurs, `.gt`..., `lit_*`, agrégations `.sum()...` + `.alias`) posées dans les verbes `filter`, `select`, `with_column`, `agg`, `sort`, `sort_values`, `head`, `join`, `drop_columns` — chaque verbe rend un nouveau frame.
- Les erreurs sont déclarées : `IoError` pour les fichiers, `ValueError` pour une colonne manquante ou un type incompatible.
