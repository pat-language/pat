# Benchmark R's graphics systems on the same scientific graphs.
#
# usage: Rscript bench.R <base|lattice|ggplot2>
#
# Data comes from gen.py (CSV copies; hist/heat are generated in R with
# a fixed seed). Each op times plot+device-close, best of 3, and records
# the output file's size. Prints one JSON line; peak RSS is measured
# externally with /usr/bin/time -l.

args <- commandArgs(trailingOnly = TRUE)
LIB <- args[1]
D <- "/tmp/plotbench"
OUT <- paste0(D, "/out_", LIB)

ops <- list()
timeit <- function(name, fn, reps = 3) {
  best <- Inf
  nb <- 0
  ok <- TRUE
  for (i in seq_len(reps)) {
    res <- tryCatch({
      tt <- system.time(v <- fn())[["elapsed"]]
      list(t = tt, v = v)
    }, error = function(e) NULL)
    if (is.null(res)) {
      ok <- FALSE
      break
    }
    best <- min(best, res$t)
    nb <- res$v
    if (best > 5) break # slow ops (raw 1M-point plots) run once
  }
  ops[[name]] <<- if (ok && is.finite(best)) list(s = round(best, 3), bytes = nb) else NULL
}

fsize <- function(p) if (file.exists(p)) as.numeric(file.info(p)$size) else 0

line <- read.csv(paste0(D, "/line1m.csv"), header = FALSE)
# R's graphics systems render raw 1M-point lines to the Quartz png device
# very slowly (base: 206 s at 100k; lattice: killed after 16 min at 1M), so
# every line op uses a 100k-point decimation; the doc notes this.
line100k <- line[seq(1, 1e6, by = 10), ]
sc <- read.csv(paste0(D, "/scatter.csv"), header = FALSE)
set.seed(42)
hv <- rnorm(10000000)
g <- 1000
hm <- outer(1:g, 1:g, function(i, j) sin(i / 159) * cos(j / 159))

if (LIB == "base") {
  ver <- paste(R.version$major, R.version$minor, sep = ".")
  timeit("line_png", function() {
    png(paste0(OUT, "_line.png"), width = 1200, height = 800)
    plot(line100k$V1, line100k$V2, type = "l", lwd = 0.5, main = "noisy sine, 1M points")
    dev.off()
    fsize(paste0(OUT, "_line.png"))
  })
  timeit("scatter_png", function() {
    png(paste0(OUT, "_scatter.png"), width = 1200, height = 800)
    plot(sc$V1, sc$V2, col = ifelse(sc$V3 > 0, "red", "blue"), pch = 20, cex = 0.3)
    dev.off()
    fsize(paste0(OUT, "_scatter.png"))
  })
  timeit("hist_png", function() {
    png(paste0(OUT, "_hist.png"), width = 1200, height = 800)
    hist(hv, breaks = 100)
    dev.off()
    fsize(paste0(OUT, "_hist.png"))
  })
  timeit("heat_png", function() {
    png(paste0(OUT, "_heat.png"), width = 1000, height = 800)
    image(hm)
    dev.off()
    fsize(paste0(OUT, "_heat.png"))
  })
  timeit("panels_png", function() {
    png(paste0(OUT, "_panels.png"), width = 1400, height = 1000)
    par(mfrow = c(2, 2))
    plot(line$V1[seq(1, 1e6, by = 100)], line$V2[seq(1, 1e6, by = 100)], type = "l")
    plot(sc$V1, sc$V2, col = ifelse(sc$V3 > 0, "red", "blue"), pch = 20, cex = 0.3)
    hist(hv, breaks = 100)
    image(hm)
    dev.off()
    fsize(paste0(OUT, "_panels.png"))
  })
  timeit("line_svg", function() {
    svg(paste0(OUT, "_line.svg"), width = 12, height = 8)
    plot(line100k$V1, line100k$V2, type = "l", lwd = 0.5)
    dev.off()
    fsize(paste0(OUT, "_line.svg"))
  })
  timeit("line_pdf", function() {
    pdf(paste0(OUT, "_line.pdf"), width = 12, height = 8)
    plot(line100k$V1, line100k$V2, type = "l", lwd = 0.5)
    dev.off()
    fsize(paste0(OUT, "_line.pdf"))
  })
} else if (LIB == "lattice") {
  library(lattice)
  ver <- as.character(packageVersion("lattice"))
  timeit("line_png", function() {
    png(paste0(OUT, "_line.png"), width = 1200, height = 800)
    print(xyplot(V2 ~ V1, data = line100k, type = "l", lwd = 0.5))
    dev.off()
    fsize(paste0(OUT, "_line.png"))
  })
  timeit("scatter_png", function() {
    png(paste0(OUT, "_scatter.png"), width = 1200, height = 800)
    print(xyplot(V2 ~ V1, data = sc, col = ifelse(sc$V3 > 0, "red", "blue"), pch = 20, cex = 0.3))
    dev.off()
    fsize(paste0(OUT, "_scatter.png"))
  })
  timeit("hist_png", function() {
    png(paste0(OUT, "_hist.png"), width = 1200, height = 800)
    print(histogram(~hv, nint = 100))
    dev.off()
    fsize(paste0(OUT, "_hist.png"))
  })
  timeit("heat_png", function() {
    png(paste0(OUT, "_heat.png"), width = 1000, height = 800)
    print(levelplot(hm))
    dev.off()
    fsize(paste0(OUT, "_heat.png"))
  })
  timeit("line_svg", function() {
    svg(paste0(OUT, "_line.svg"), width = 12, height = 8)
    print(xyplot(V2 ~ V1, data = line100k, type = "l", lwd = 0.5))
    dev.off()
    fsize(paste0(OUT, "_line.svg"))
  })
} else if (LIB == "ggplot2") {
  library(ggplot2)
  library(patchwork)
  ver <- as.character(packageVersion("ggplot2"))
  ldf <- data.frame(x = line100k$V1, y = line100k$V2)
  sdf <- data.frame(x = sc$V1, y = sc$V2, c = sc$V3 > 0)
  hdf <- data.frame(v = hv)
  hmdf <- data.frame(v = as.vector(hm))
  timeit("line_png", function() {
    p <- ggplot(ldf, aes(x, y)) + geom_line(lwd = 0.5)
    ggsave(paste0(OUT, "_line.png"), p, width = 12, height = 8, dpi = 100)
    fsize(paste0(OUT, "_line.png"))
  })
  timeit("scatter_png", function() {
    p <- ggplot(sdf, aes(x, y, color = c)) + geom_point(size = 0.3)
    ggsave(paste0(OUT, "_scatter.png"), p, width = 12, height = 8, dpi = 100)
    fsize(paste0(OUT, "_scatter.png"))
  })
  timeit("hist_png", function() {
    p <- ggplot(hdf, aes(v)) + geom_histogram(bins = 100)
    ggsave(paste0(OUT, "_hist.png"), p, width = 12, height = 8, dpi = 100)
    fsize(paste0(OUT, "_hist.png"))
  })
  timeit("heat_png", function() {
    p <- ggplot(hmdf, aes(x = rep(1:g, each = g), y = rep(1:g, g), fill = v)) +
      geom_raster()
    ggsave(paste0(OUT, "_heat.png"), p, width = 10, height = 8, dpi = 100)
    fsize(paste0(OUT, "_heat.png"))
  })
  timeit("panels_png", function() {
    p1 <- ggplot(ldf[seq(1, 1e6, by = 100), ], aes(x, y)) + geom_line(lwd = 0.8)
    p2 <- ggplot(sdf, aes(x, y, color = c)) + geom_point(size = 0.3)
    p3 <- ggplot(hdf, aes(v)) + geom_histogram(bins = 100)
    p4 <- ggplot(hmdf, aes(x = rep(1:g, each = g), y = rep(1:g, g), fill = v)) + geom_raster()
    p <- (p1 + p2) / (p3 + p4)
    ggsave(paste0(OUT, "_panels.png"), p, width = 14, height = 10, dpi = 100)
    fsize(paste0(OUT, "_panels.png"))
  })
  timeit("line_svg", function() {
    p <- ggplot(ldf, aes(x, y)) + geom_line(lwd = 0.5)
    ggsave(paste0(OUT, "_line.svg"), p, width = 12, height = 8)
    fsize(paste0(OUT, "_line.svg"))
  })
  timeit("line_pdf", function() {
    p <- ggplot(ldf, aes(x, y)) + geom_line(lwd = 0.5)
    ggsave(paste0(OUT, "_line.pdf"), p, width = 12, height = 8)
    fsize(paste0(OUT, "_line.pdf"))
  })
} else {
  stop("unknown lib")
}

opj <- paste(vapply(names(ops), function(n) {
  o <- ops[[n]]
  if (is.null(o)) return(sprintf('"%s": null', n))
  sprintf('"%s": {"s": %s, "bytes": %s}', n, format(o$s, digits = 4), format(o$bytes, scientific = FALSE, trim = TRUE))
}, character(1)), collapse = ", ")
cat(sprintf('{"lib": "%s", "version": "%s", "ops": {%s}}\n', LIB, ver, opj))
