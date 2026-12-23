# Les figures : `std.plot`

## Pourquoi un module de tracés

Pour voir un résultat, on trace une figure. `std.plot` le fait **en pat pur** : le même programme produit les mêmes octets dans l'interpréteur et dans tous les modes compilés, en SVG (un texte qu'on peut versionner et comparer), en PNG et en PDF. La galerie `docs/plot/index.md` (générée par `docs/plot/gallery.pat`) montre chaque tracé avec son code ; le design est dans `docs/design/plot.md`.

## Une première figure

Une figure se construit en trois temps : on crée un `Figure(width, height)` en pixels, on récupère des **axes** (`add_axes()`), on y ajoute des **couches** (méthodes `scatter`, `line`, `hist`...), puis on **attache** les axes à la figure — `attach` prend l'axe en `own`, il est déplacé dedans, donc on dessine d'abord, on attache ensuite. `savefig(path)` écrit le fichier (`.svg`, `.png` ou `.pdf`) :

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

Chaque méthode de couche ajoute une `Layer` à `ax.layers` (d'où le `counts` ici) : courbes et points (`line`, `scatter` — `color_by` pour colorer par groupes, `marker` et `shape_by` pour la forme des points, `errorbar`, `ribbon`, `regplot` avec sa bande, `hexbin`, `axhline`/`axvline`), distributions (`hist`, `density`, `ridges`, `box`, `violin`, `compare` pour une accolade de significativité), et encore barres, heatmap, radar, courbes de survie (KM)... Les titres et libellés d'axes se posent par `set_title`, `set_xlabel`, `set_ylabel`, l'échelle par `set_scale(x = "log")`, la légende par `show_legend()` ; les mots-clés de chaque couche sont documentés dans sa docstring.

## Facettes

`fig.facet(labels)` découpe les données : un panneau par étiquette distincte, dans l'ordre d'apparition, l'étiquette dans un bandeau au-dessus (le `facet_wrap` de ggplot2). `ax.rows` contient les indices des observations du panneau ; on les prend dans chaque colonne, on dessine, on attache :

```pat
"""std.plot: one panel per site."""

from std.plot import Figure

def main() throws IoError, ValueError:
    """Split three columns by site and draw each part.

    throws IoError: the file cannot be written.
    throws ValueError: bad input.
    """
    var site = ["Lyon", "Lyon", "Paris", "Paris", "Nice", "Nice"]
    var day = [1.0, 2.0, 1.0, 2.0, 1.0, 2.0]
    var count = [3.0, 5.0, 8.0, 6.0, 2.0, 4.0]
    var fig = Figure(900, 350)
    var panels = fig.facet(site)
    for var ax in move panels:
        ax.line([day[i] for i in ax.rows], [count[i] for i in ax.rows])
        print(ax.strip, ax.rows)
        fig.attach(ax)
    fig.axes[0].set_title("Counts by site")
    fig.axes[0].set_xlabel("day")
    fig.savefig("plot_facet.svg")
    remove("plot_facet.svg")?
```

```sh
$ pat run --interp plot_facet.pat
Lyon [0, 1]
Paris [2, 3]
Nice [4, 5]
```

Les panneaux partagent leurs bornes, leurs couleurs et une seule légende, et seuls ceux du bord portent les graduations ; `scales = "free"`, `"free_x"` ou `"free_y"` donne à chacun ses propres bornes, et `cols` fixe le nombre de colonnes. Le titre, les libellés d'axes, les bornes, l'échelle et les graduations se posent sur un panneau et valent pour la grille.

## Annotations et graduations

`text(x, y, s)` écrit à un point des données, `annotate(s, xy, xytext)` ajoute une flèche du texte vers `xy` ; `segment` et `arrow` tracent des traits, `axvspan` et `axhspan` des bandes colorées. `set_xticks(at, labels)` et `set_yticks` choisissent les graduations, `set_xtick_angle(60.0)` incline les noms longs :

```pat
"""std.plot: a line, a shaded band, a text, an arrow, named ticks."""

from std.fs import read_bytes
from std.plot import Figure

def main() throws IoError, ValueError:
    """Draw, annotate, save a PDF.

    throws IoError: the file cannot be written.
    throws ValueError: bad input.
    """
    var fig = Figure(640, 420)
    var ax = fig.add_axes()
    ax.axvspan(2.0, 3.0, color = 0x4C9A6A, alpha = 0.15)
    ax.line([0.0, 1.0, 2.0, 3.0, 4.0], [0.0, 1.0, 5.0, 2.0, 1.0])
    ax.annotate("peak", (2.0, 5.0), (0.8, 4.5))
    ax.text(2.5, 0.3, "treated", bold = true)
    ax.set_xticks([0.0, 2.0, 4.0], ["start", "day 2", "day 4"])
    fig.attach(ax)
    fig.savefig("plot_notes.pdf")
    print(fig.svg().contains("day 2"), read_bytes("plot_notes.pdf")?[0:4])
    remove("plot_notes.pdf")?
```

```sh
$ pat run --interp plot_notes.pat
true [37, 80, 68, 70]
```

Les bornes automatiques comprennent les annotations ; avec des bornes explicites (`set_xlim`), un texte dont le point est dehors n'est pas dessiné, et un trait est coupé au bord du panneau. Le PDF est vectoriel et son texte se sélectionne.

## Résumé

- `Figure(w, h)` → `add_axes()`, `subplots(r, c)` ou `facet(labels)` → dessiner (`scatter`, `line`, `hist`, ...) → `attach(ax)` (qui déplace l'axe) → `savefig("...svg" | "...png" | "...pdf")` ; `fig.svg()` rend le texte.
- Même sortie octet par octet dans l'interpréteur et les modes compilés, SVG, PNG et PDF ; thèmes et palettes réglables, couleurs `0xRRGGBB`.
- La galerie `docs/plot/` montre tous les tracés avec leur code.
