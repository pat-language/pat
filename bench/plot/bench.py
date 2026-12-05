"""Benchmark the Python plotting libraries on the same scientific graphs.

usage: /usr/bin/python3 bench.py <pyplot|seaborn|plotly|bokeh|altair>

Data comes from gen.py (already loaded, untimed). Each op times
plot+save, best of 3, and records the output file's size in bytes.
Prints one JSON line: {"lib":..., "version":..., "peak_rss_mb":...,
"ops": {op: {"s":..., "bytes":...}}}; an op a library cannot do is null.
"""

import json
import os
import resource
import sys
import time

LIB = sys.argv[1]
D = "/tmp/plotbench"
OUT = f"{D}/out_{LIB}"

ops = {}


def timeit(name, fn, reps=3):
    best = None
    nbytes = None
    for _ in range(reps):
        t0 = time.perf_counter()
        nbytes = fn()
        dt = time.perf_counter() - t0
        best = dt if best is None else min(best, dt)
    ops[name] = {"s": round(best, 3), "bytes": nbytes} if nbytes is not None else None


def fsize(path):
    return os.path.getsize(path) if os.path.exists(path) else 0


import numpy as np

DATA = {k: np.load(f"{D}/{k}.npy") for k in ["line1m", "scatter", "hist", "heat"]}
LINE = DATA["line1m"]
SC = DATA["scatter"]
HIST = DATA["hist"]
HEAT = DATA["heat"]


def bench_pyplot():
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    version = matplotlib.__version__

    def line_png():
        fig, ax = plt.subplots(figsize=(12, 8), dpi=100)
        ax.plot(LINE[0], LINE[1], lw=0.5)
        ax.set_title("noisy sine, 1M points")
        fig.savefig(f"{OUT}_line.png")
        plt.close(fig)
        return fsize(f"{OUT}_line.png")

    def scatter_png():
        fig, ax = plt.subplots(figsize=(12, 8), dpi=100)
        ax.scatter(SC[0], SC[1], c=SC[2], s=2, cmap="coolwarm")
        fig.savefig(f"{OUT}_scatter.png")
        plt.close(fig)
        return fsize(f"{OUT}_scatter.png")

    def hist_png():
        fig, ax = plt.subplots(figsize=(12, 8), dpi=100)
        ax.hist(HIST, bins=100)
        fig.savefig(f"{OUT}_hist.png")
        plt.close(fig)
        return fsize(f"{OUT}_hist.png")

    def heat_png():
        fig, ax = plt.subplots(figsize=(10, 8), dpi=100)
        ax.imshow(HEAT, cmap="viridis", origin="lower")
        fig.savefig(f"{OUT}_heat.png")
        plt.close(fig)
        return fsize(f"{OUT}_heat.png")

    def panels_png():
        fig, axs = plt.subplots(2, 2, figsize=(14, 10), dpi=100)
        axs[0, 0].plot(LINE[0][::100], LINE[1][::100], lw=0.8)
        axs[0, 1].scatter(SC[0], SC[1], c=SC[2], s=2, cmap="coolwarm")
        axs[1, 0].hist(HIST, bins=100)
        axs[1, 1].imshow(HEAT, cmap="viridis", origin="lower")
        fig.savefig(f"{OUT}_panels.png")
        plt.close(fig)
        return fsize(f"{OUT}_panels.png")

    def line_svg():
        fig, ax = plt.subplots(figsize=(12, 8))
        ax.plot(LINE[0], LINE[1], lw=0.5)
        fig.savefig(f"{OUT}_line.svg")
        plt.close(fig)
        return fsize(f"{OUT}_line.svg")

    def line_pdf():
        fig, ax = plt.subplots(figsize=(12, 8))
        ax.plot(LINE[0], LINE[1], lw=0.5)
        fig.savefig(f"{OUT}_line.pdf")
        plt.close(fig)
        return fsize(f"{OUT}_line.pdf")

    timeit("line_png", line_png)
    timeit("scatter_png", scatter_png)
    timeit("hist_png", hist_png)
    timeit("heat_png", heat_png)
    timeit("panels_png", panels_png)
    timeit("line_svg", line_svg)
    timeit("line_pdf", line_pdf)
    return version


def bench_seaborn():
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    import seaborn as sns

    version = sns.__version__

    def line_png():
        fig, ax = plt.subplots(figsize=(12, 8), dpi=100)
        sns.lineplot(x=LINE[0], y=LINE[1], ax=ax, lw=0.5)
        fig.savefig(f"{OUT}_line.png")
        plt.close(fig)
        return fsize(f"{OUT}_line.png")

    def scatter_png():
        fig, ax = plt.subplots(figsize=(12, 8), dpi=100)
        sns.scatterplot(x=SC[0], y=SC[1], hue=SC[2], ax=ax, s=4, legend=False)
        fig.savefig(f"{OUT}_scatter.png")
        plt.close(fig)
        return fsize(f"{OUT}_scatter.png")

    def hist_png():
        fig, ax = plt.subplots(figsize=(12, 8), dpi=100)
        sns.histplot(HIST, bins=100, ax=ax)
        fig.savefig(f"{OUT}_hist.png")
        plt.close(fig)
        return fsize(f"{OUT}_hist.png")

    def heat_png():
        fig, ax = plt.subplots(figsize=(10, 8), dpi=100)
        sns.heatmap(HEAT, cmap="viridis", ax=ax, xticklabels=False, yticklabels=False)
        fig.savefig(f"{OUT}_heat.png")
        plt.close(fig)
        return fsize(f"{OUT}_heat.png")

    def line_svg():
        fig, ax = plt.subplots(figsize=(12, 8))
        sns.lineplot(x=LINE[0], y=LINE[1], ax=ax, lw=0.5)
        fig.savefig(f"{OUT}_line.svg")
        plt.close(fig)
        return fsize(f"{OUT}_line.svg")

    timeit("line_png", line_png)
    timeit("scatter_png", scatter_png)
    timeit("hist_png", hist_png)
    timeit("heat_png", heat_png)
    timeit("line_svg", line_svg)
    return version


def bench_plotly():
    import plotly.graph_objects as go

    version = go.__version__ if hasattr(go, "__version__") else None
    import plotly

    version = plotly.__version__

    def line_html():
        fig = go.Figure(go.Scatter(x=LINE[0], y=LINE[1], mode="lines", line=dict(width=1)))
        fig.update_layout(width=1200, height=800, title="noisy sine, 1M points")
        fig.write_html(f"{OUT}_line.html", include_plotlyjs="cdn")
        return fsize(f"{OUT}_line.html")

    def scatter_html():
        fig = go.Figure(
            go.Scattergl(x=SC[0], y=SC[1], mode="markers", marker=dict(size=3, color=SC[2], colorscale="Viridis"))
        )
        fig.update_layout(width=1200, height=800)
        fig.write_html(f"{OUT}_scatter.html", include_plotlyjs="cdn")
        return fsize(f"{OUT}_scatter.html")

    def hist_html():
        fig = go.Figure(go.Histogram(x=HIST, nbinsx=100))
        fig.update_layout(width=1200, height=800)
        fig.write_html(f"{OUT}_hist.html", include_plotlyjs="cdn")
        return fsize(f"{OUT}_hist.html")

    def heat_html():
        fig = go.Figure(go.Heatmap(z=HEAT, colorscale="Viridis"))
        fig.update_layout(width=1000, height=800)
        fig.write_html(f"{OUT}_heat.html", include_plotlyjs="cdn")
        return fsize(f"{OUT}_heat.html")

    # static image export needs kaleido, not installed: record null
    timeit("line_html", line_html)
    timeit("scatter_html", scatter_html)
    timeit("hist_html", hist_html)
    timeit("heat_html", heat_html)
    return version


def bench_bokeh():
    from bokeh.io import output_file, save
    from bokeh.plotting import figure
    import bokeh

    version = bokeh.__version__

    def line_html():
        p = figure(width=1200, height=800, title="noisy sine, 1M points")
        p.line(LINE[0], LINE[1], line_width=1)
        output_file(f"{OUT}_line.html")
        save(p)
        return fsize(f"{OUT}_line.html")

    def scatter_html():
        p = figure(width=1200, height=800)
        p.scatter(SC[0], SC[1], size=3, color=["#d62728" if c else "#1f77b4" for c in SC[2].astype(int)][:50000])
        output_file(f"{OUT}_scatter.html")
        save(p)
        return fsize(f"{OUT}_scatter.html")

    def hist_html():
        hist, edges = np.histogram(HIST, bins=100)
        p = figure(width=1200, height=800)
        p.quad(top=hist, bottom=0, left=edges[:-1], right=edges[1:])
        output_file(f"{OUT}_hist.html")
        save(p)
        return fsize(f"{OUT}_hist.html")

    timeit("line_html", line_html)
    timeit("scatter_html", scatter_html)
    timeit("hist_html", hist_html)
    return version


def bench_altair():
    import altair as alt
    import pandas as pd

    version = alt.__version__
    ldf = pd.DataFrame({"x": LINE[0], "y": LINE[1]})
    sdf = pd.DataFrame({"x": SC[0], "y": SC[1], "c": SC[2].astype(int)})
    hdf = pd.DataFrame({"v": HIST})

    def line_html():
        alt.Chart(ldf).mark_line().encode(x="x", y="y").properties(width=1200, height=800).save(f"{OUT}_line.html")
        return fsize(f"{OUT}_line.html")

    def scatter_html():
        alt.Chart(sdf).mark_point(size=4).encode(x="x", y="y", color="c:N").properties(width=1200, height=800).save(f"{OUT}_scatter.html")
        return fsize(f"{OUT}_scatter.html")

    def hist_html():
        alt.Chart(hdf).mark_bar().encode(alt.X("v:Q", bin=alt.Bin(maxbins=100)), y="count()").properties(width=1200, height=800).save(f"{OUT}_hist.html")
        return fsize(f"{OUT}_hist.html")

    timeit("line_html", line_html)
    timeit("scatter_html", scatter_html)
    timeit("hist_html", hist_html)
    return version


BENCHES = {
    "pyplot": bench_pyplot,
    "seaborn": bench_seaborn,
    "plotly": bench_plotly,
    "bokeh": bench_bokeh,
    "altair": bench_altair,
}

version = BENCHES[LIB]()
print(
    json.dumps(
        {
            "lib": LIB,
            "version": version,
            "peak_rss_mb": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss // (1024 * 1024),
            "ops": ops,
        }
    )
)
