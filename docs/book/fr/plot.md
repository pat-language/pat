# Les figures : `std.plot`

## Pourquoi un module de tracés

Pour voir un résultat, on trace une figure. `std.plot` le fait **en pat pur** : le même programme produit les mêmes octets dans l'interpréteur et dans tous les modes compilés, en SVG (un texte qu'on peut versionner et comparer) comme en PNG. La galerie `docs/plot/index.md` (générée par `docs/plot/gallery.pat`) montre chaque tracé avec son code ; le design est dans `docs/design/plot.md`.

## Une première figure

Une figure se construit en trois temps : on crée un `Figure(width, height)` en pixels, on récupère des **axes** (`add_axes()`), on y ajoute des **couches** (méthodes `scatter`, `line`, `hist`...), puis on **attache** les axes à la figure — `attach` prend l'axe en `own`, il est déplacé dedans, donc on dessine d'abord, on attache ensuite. `savefig(path)` écrit le fichier (`.svg` ou `.png`) :

```pat
"""std.plot: one figure, a scatter and a line, saved as SVG."""

from std.plot import Figure

def main() throws IoError, ValueError:
    """Draw and save.

    throws IoError: the file cannot be written.
    throws ValueError: bad input.
    """
    var n = 50
    var xs: list[float] = []
    var ys: list[float] = []
    var i = 0
    while i < n:
        xs.append(float(i))
        ys.append(float((i * i) % 23) / 2.0)
        i += 1
    var fig = Figure(640, 480)
    var ax = fig.add_axes()
    ax.scatter(xs, ys, label = "points")
    ax.line(xs, ys, color = 0xFF7F0E, label = "same order")
    ax.set_title("a parabola mod 23")
    ax.set_xlabel("i")
    ax.set_ylabel("y")
    ax.show_legend()
    var nl = ax.layers.len()
    fig.attach(ax)
    fig.savefig("plot_basic.svg")
    print(fig.axes.len(), nl, fig.svg().len())
    remove("plot_basic.svg")?
```

```sh
$ pat run --interp plot_basic.pat
1 2 9386
```

Les couleurs sont des entiers tassés `0xRRGGBB` ; une couche laissée sans `color` prend la couleur suivante de la palette (`fig.set_palette("hue" | "okabe" | "tab10")`), et `colormap("viridis")` etc. rend les 256 couleurs d'une carte. `fig.set_theme("bw" | "grey" | "minimal" | "classic")` change le style ; les champs `fig.base` (taille de police, 14.0) et `fig.scale` (pixels PNG par pixel de figure, 2.0) règlent le rendu. `fig.svg()` rend le texte SVG que `savefig` écrit. `savefig` lève un `ValueError` si aucun axe n'est attaché.

## Grilles de sous-figures

`fig.subplots(rows, cols)` rend une grille d'axes fraîches, en ordre ligne par ligne ; on dessine sur chaque cellule, puis on déplace chaque cellule dans la figure avec `attach`, dans l'ordre de lecture :

```pat
"""std.plot: a 1x2 grid, scatter on the left, histogram on the right."""

from std.plot import Figure

def main() throws IoError, ValueError:
    """Draw a grid, attach every cell, save svg and png.

    throws IoError: a file cannot be written.
    throws ValueError: bad input.
    """
    var n = 100
    var xs: list[float] = []
    var ys: list[float] = []
    var i = 0
    while i < n:
        xs.append(float(i))
        ys.append(float((i * 7) % 31) / 2.0)
        i += 1
    var fig = Figure(900, 400)
    var grid = fig.subplots(1, 2)
    grid[0][0].scatter(xs, ys, label = "points")
    grid[0][0].set_title("scatter")
    grid[0][0].set_xlabel("i")
    grid[0][1].hist(ys, bins = 10, label = "ys")
    grid[0][1].set_title("histogram")
    grid[0][1].show_legend()
    var counts: list[int] = []
    for row in move grid:
        for a in move row:
            counts.append(a.layers.len())
            fig.attach(a)
    fig.savefig("plot_grid.svg")
    fig.savefig("plot_grid.png")
    print(fig.axes.len(), counts, fig.svg().len())
    remove("plot_grid.svg")?
    remove("plot_grid.png")?
```

```sh
$ pat run --interp plot_grid.pat
2 [1, 1] 18551
```

Chaque méthode de couche ajoute une `Layer` à `ax.layers` (d'où le `counts` ici) : courbes et points (`line`, `scatter` — `color_by` pour colorer par groupes, `errorbar`, `ribbon`, `regplot` avec sa bande, `hexbin`, `axhline`/`axvline`), distributions (`hist`, `density`, `ridges`, `box`, `violin`, `compare` pour une accolade de significativité), et encore barres, heatmap, radar, courbes de survie (KM)... Les titres et libellés d'axes se posent par `set_title`, `set_xlabel`, `set_ylabel`, l'échelle par `set_scale(x = "log")`, la légende par `show_legend()` ; les mots-clés de chaque couche sont documentés dans sa docstring.

## Résumé

- `Figure(w, h)` → `add_axes()` ou `subplots(r, c)` → dessiner (`scatter`, `line`, `hist`, ...) → `attach(ax)` (qui déplace l'axe) → `savefig("...svg" | "...png")` ; `fig.svg()` rend le texte.
- Même sortie octet par octet dans l'interpréteur et les modes compilés, SVG et PNG ; thèmes et palettes réglables, couleurs `0xRRGGBB`.
- La galerie `docs/plot/` montre tous les tracés avec leur code.
