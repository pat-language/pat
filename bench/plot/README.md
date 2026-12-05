# Plotting benchmark

Compares the existing scientific plotting libraries on identical graphs,
to inform the design of pat's own graphical layer (see
`docs/design/plot.md`).

```console
$ /usr/bin/python3 gen.py                     # writes /tmp/plotbench data
$ for lib in pyplot seaborn plotly bokeh altair; do /usr/bin/python3 bench.py $lib > results/$lib.json; done
$ for lib in base lattice ggplot2; do /usr/bin/time -l Rscript bench.R $lib > results/$lib.json; done
$ patc bench.pat -o /tmp/plotbench/bench --release && /tmp/plotbench/bench > results/pat.json
```

Needs: `/usr/bin/python3` with matplotlib, seaborn, plotly, bokeh, altair
(`pip install --user matplotlib seaborn plotly bokeh altair numpy`), and
R with lattice (base) and ggplot2 (`install.packages("ggplot2")`).

Ops: a 1M-point line plot, a 200k-point two-class scatter, a histogram of
10M values, a 1000x1000 heatmap, a 2x2 multi-panel figure — each saved to
PNG, plus the line to SVG and PDF, plus HTML for the interactive libs
(plotly/bokeh/altair). Each op times plot+save only (data is loaded once,
untimed), best of 3 (slow ops once), and records the output file's size;
the JSON line also carries peak RSS (Python: `resource`, R: `/usr/bin/time
-l`, stored in `results/<lib>.rss`).

Notes: plotly/bokeh/altair produce HTML (interactive); their static export
needs kaleido/selenium/vl-convert, not installed, so static ops are null
for them. R's base-graphics line ops use a 100k-point decimation (raw
1M-point base plots were killed after 7 minutes in a trial run). bokeh's
histogram op pre-bins with numpy. `bench.pat` is pat's proof of concept:
min/max decimation + SVG emission (0.048 s / 104 KB for the 1M-point
line).
