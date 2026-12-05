# The stats benchmark in R (base stats, vegan, data.table's fread): the ops
# of bench.pat, best of 3, one JSON line out.
#
#   OMP_NUM_THREADS=1 Rscript bench.R > results/R.json
suppressMessages({
  .libPaths(c(path.expand("~/.local/R/library"), .libPaths()))
  library(vegan)
  library(data.table)
})
best <- function(f, runs = 3) {
  t <- Inf; r <- NULL
  for (i in 1:runs) { t0 <- proc.time()[["elapsed"]]; r <- f(); t <- min(t, proc.time()[["elapsed"]] - t0) }
  list(s = round(t, 3), result = r)
}
ops <- list()
add <- function(name, b) ops[[name]] <<- b

add("read_csv", best(function() nrow(fread("/tmp/statsbench/data.csv"))))
df <- as.data.frame(fread("/tmp/statsbench/data.csv"))
taxa <- grep("^taxon_", names(df), value = TRUE)
m <- as.matrix(df[, taxa])
g <- df$cohort
a <- g == "healthy"; b <- g == "IBD"
add("describe", best(function() {
  s <- 0
  for (tx in taxa[1:100]) for (lv in c("healthy", "IBD")) {
    x <- df[[tx]][g == lv]
    q <- quantile(x, c(0, .25, .5, .75, 1))
    s <- s + length(x) + mean(x) + sd(x) + sum(q)
  }
  signif(s, 10)
}))
add("wilcoxon_5000", best(function() {
  p <- apply(m, 2, function(x) wilcox.test(x[a], x[b], exact = FALSE)$p.value)
  sum(p.adjust(p, "BH") < 0.05)
}))
add("t_5000", best(function() {
  p <- apply(m, 2, function(x) t.test(x[a], x[b])$p.value)
  sum(p.adjust(p, "BH") < 0.05)
}))
add("clr", best(function() {
  l <- log(ifelse(m == 0, 0.5, m))
  c <- l - rowMeans(l)
  signif(sum(abs(c)), 10)
}))
add("shannon", best(function() signif(sum(diversity(m, "shannon")), 10)))
add("bray_curtis", best(function() signif(sum(vegdist(m, "bray")), 10)))
bc <- vegdist(m, "bray")
add("pcoa", best(function() signif(cmdscale(bc, k = 2, eig = TRUE)$eig[1], 10)))
add("permanova_999", best(function() { set.seed(1); signif(adonis2(bc ~ g, permutations = 999)$F[1], 10) }))
add("spearman_1225", best(function() {
  p <- c()
  for (i in 1:49) for (j in (i + 1):50) p <- c(p, cor.test(m[, i], m[, j], method = "spearman", exact = FALSE)$p.value)
  sum(p.adjust(p, "BH") < 0.05)
}))
add("hclust_average", best(function() signif(sum(hclust(bc, "average")$height), 10)))

cat("{\"engine\": \"R ", as.character(getRversion()), "\"", sep = "")
for (n in names(ops)) cat(sprintf(", \"%s\": {\"s\": %s, \"result\": %s}", n, ops[[n]]$s, format(ops[[n]]$result, digits = 10)))
cat("}\n")
