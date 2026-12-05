# The std.stats reference values: the cases of examples/stats.pat computed
# by R (base stats, vegan, GUniFrac, ape), written to
# tests/stats_expected.txt as `label value` lines.
#
#   Rscript tools/stats_refs.R            (from the repository root)
#
# R 4.6.2, vegan 2.7.6, GUniFrac 1.8, ape 5.8 made the checked-in file.

suppressMessages({
  .libPaths(c(path.expand("~/.local/R/library"), .libPaths()))
  library(vegan)
  library(GUniFrac)
  library(ape)
})

out <- character()
show <- function(label, x) out <<- c(out, sprintf("%s %s", label, format(x, digits = 15)))
show_test <- function(label, r, est = TRUE, ci = TRUE) {
  show(paste0(label, ".statistic"), unname(r$statistic))
  show(paste0(label, ".p"), r$p.value)
  if (!is.null(r$parameter)) {
    show(paste0(label, ".df"), unname(r$parameter[1]))
    if (length(r$parameter) > 1) show(paste0(label, ".df2"), unname(r$parameter[2]))
  }
  if (est && !is.null(r$estimate)) show(paste0(label, ".estimate"), unname(r$estimate[length(r$estimate)]))
  if (ci && !is.null(r$conf.int)) {
    show(paste0(label, ".lo"), r$conf.int[1])
    show(paste0(label, ".hi"), r$conf.int[2])
  }
}

x <- c(5.1, 4.9, 6.2, 5.8, 6.0, 5.5, 5.3, 6.4, 5.9, 5.7)
y <- c(6.3, 6.8, 5.9, 7.1, 6.6, 6.9, 7.4, 6.1, 6.7, 7.0, 6.5)
z <- c(4.2, 5.0, 4.8, 5.6, 4.4, 5.2)
b2 <- c(5.4, 5.0, 6.1, 6.3, 6.2, 5.6, 5.95, 6.5, 6.45, 5.85)
xt <- c(1, 2, 2, 3, 4, 4, 4, 5, 6, 7)
yt <- c(3, 4, 4, 5, 6, 6, 7, 8, 8, 9, 9)
la <- ((1:60 * 37) %% 101) / 10
lb <- ((1:55 * 53) %% 103) / 10 + 0.05

show("pnorm.a", pnorm(-3.2))
show("pnorm.b", pnorm(8, lower.tail = FALSE))
show("qnorm.a", qnorm(0.975))
show("qnorm.b", qnorm(1e-10))
show("pt", pt(2.1, 7))
show("qt", qt(0.995, 4.5))
show("pchisq", pchisq(30, 10, lower.tail = FALSE))
show("qchisq", qchisq(0.95, 3))
show("pf", pf(3.2, 4, 20, lower.tail = FALSE))
show("qf", qf(0.99, 2, 9))
show("pbeta", pbeta(0.3, 2.5, 4))
show("qbeta", qbeta(0.1, 2, 3))
show("pgamma", pgamma(2.5, 3, 1.5))
show("dbinom", dbinom(3, 10, 0.3))
show("pbinom", pbinom(3, 10, 0.3))
show("dpois", dpois(4, 2.5))
show("ppois", ppois(4, 2.5))
show("dhyper", dhyper(3, 10, 7, 8))
show("phyper", phyper(3, 10, 7, 8))

show("mean", mean(x))
show("var", var(x))
show("sd", sd(x))
show("median", median(y))
for (k in 1:9) show(paste0("quantile.type", k), unname(quantile(x, 0.3, type = k)))
show("iqr", IQR(y))
show("mad", mad(y))
show("cor.pearson", cor(x, b2))
show("cor.spearman", cor(x, b2, method = "spearman"))
show("cor.kendall", cor(xt, xt, method = "kendall"))

show_test("t.welch", t.test(x, y), est = FALSE)
out <- c(out, sprintf("t.welch.estimate %s", format(mean(x) - mean(y), digits = 15)))
show_test("t.student", t.test(x, y, var.equal = TRUE), est = FALSE)
out <- c(out, sprintf("t.student.estimate %s", format(mean(x) - mean(y), digits = 15)))
show_test("t.one", t.test(x, mu = 5))
show_test("t.paired", t.test(x, b2, paired = TRUE))
show_test("t.less", t.test(x, y, alternative = "less"), est = FALSE)
out <- c(out, sprintf("t.less.estimate %s", format(mean(x) - mean(y), digits = 15)))

show_test("w.exact", wilcox.test(x, y, conf.int = TRUE))
show_test("w.ties", suppressWarnings(wilcox.test(xt, yt)))
show_test("w.large", wilcox.test(la, lb))
show_test("w.greater", wilcox.test(y, x, alternative = "greater", conf.int = TRUE))
show_test("v.exact", wilcox.test(z, mu = 4.85, conf.int = TRUE))
show_test("v.paired", suppressWarnings(wilcox.test(x, b2, paired = TRUE)))
show_test("v.large", suppressWarnings(wilcox.test(la, mu = 5)))

vals <- c(x, y, z)
grp <- factor(c(rep("x", length(x)), rep("y", length(y)), rep("z", length(z))))
show_test("kruskal", kruskal.test(vals, grp))
show_test("anova", oneway.test(vals ~ grp, var.equal = TRUE))
show_test("anova.welch", oneway.test(vals ~ grp, var.equal = FALSE))

show_test("fisher", fisher.test(matrix(c(12, 3, 5, 10), 2)))
show_test("fisher.less", fisher.test(matrix(c(12, 3, 5, 10), 2), alternative = "less"))
show_test("fisher.rxc", fisher.test(matrix(c(3, 1, 2, 1, 4, 2, 2, 0, 5), 3)))
show_test("chisq.yates", suppressWarnings(chisq.test(matrix(c(12, 3, 5, 10), 2))))
show_test("chisq.2x3", chisq.test(matrix(c(20, 30, 15, 10, 25, 20), 2)))
show_test("chisq.gof", chisq.test(c(18, 22, 30, 30)))
b <- binom.test(7, 20)
show("binom.statistic", unname(b$statistic)); show("binom.p", b$p.value)
show("binom.estimate", unname(b$estimate)); show("binom.lo", b$conf.int[1]); show("binom.hi", b$conf.int[2])

show_test("cor.test.pearson", cor.test(x, b2))
show_test("cor.test.spearman", cor.test(x, b2, method = "spearman", exact = FALSE))
show_test("cor.test.kendall", suppressWarnings(cor.test(xt, b2, method = "kendall", exact = FALSE)))

show_test("ks", ks.test(x, y))
show_test("ks.ties", ks.test(xt, yt))
show_test("ks.greater", ks.test(x, y, alternative = "greater"))

ps <- c(0.01, 0.02, 0.03, 0.04, 0.05, 0.2, 0.5, 0.001)
for (m in c("BH", "BY", "bonferroni", "holm", "hochberg")) {
  adj <- p.adjust(ps, method = m)
  for (i in seq_along(adj)) show(paste0("p_adjust.", m, ".", i), adj[i])
}

comp <- c(10, 0, 5, 85)
cz <- ifelse(comp == 0, 0.5, comp)
clr <- log(cz) - mean(log(cz))
for (i in seq_along(clr)) show(paste0("clr.", i), clr[i])
D <- length(cz)
for (i in 1:(D - 1)) show(paste0("ilr.", i), sqrt((D - i) / (D - i + 1)) * log(cz[i] / exp(mean(log(cz[(i + 1):D])))))
alr <- log(cz[1:3] / cz[4])
for (i in seq_along(alr)) show(paste0("alr.", i), alr[i])

r1 <- c(10, 0, 5, 85, 3)
r2 <- c(4, 6, 0, 70, 20)
m2 <- rbind(r1, r2)
show("dist.euclidean", as.numeric(dist(m2)))
show("dist.manhattan", as.numeric(dist(m2, "manhattan")))
show("dist.chebyshev", as.numeric(dist(m2, "maximum")))
show("dist.cosine", 1 - sum(r1 * r2) / sqrt(sum(r1^2) * sum(r2^2)))
show("dist.bray_curtis", as.numeric(vegdist(m2, "bray")))
show("dist.jaccard", as.numeric(vegdist(m2, "jaccard", binary = TRUE)))
show("dist.ruzicka", as.numeric(vegdist(m2, "jaccard")))
show("dist.canberra", as.numeric(vegdist(m2, "canberra")))
show("dist.hellinger", as.numeric(vegdist(decostand(m2, "hellinger"), "euclidean")))
show("dist.chord", as.numeric(vegdist(decostand(m2, "normalize"), "euclidean")))
p1 <- r1 / sum(r1); p2 <- r2 / sum(r2); mm <- (p1 + p2) / 2
kl <- function(p, q) sum(ifelse(p > 0, p * log(p / q), 0))
show("dist.jensen_shannon", sqrt((kl(p1, mm) + kl(p2, mm)) / 2))
c1 <- log(ifelse(r1 == 0, 0.5, r1)); c1 <- c1 - mean(c1)
c2 <- log(ifelse(r2 == 0, 0.5, r2)); c2 <- c2 - mean(c2)
show("dist.aitchison", sqrt(sum((c1 - c2)^2)))
show("dist.minkowski3", as.numeric(dist(m2, "minkowski", p = 3)))

tr <- read.tree(text = "((A:1,B:2):1,(C:1.5,D:0.5):0.5);")
otu <- rbind(a = c(A = 3, B = 0, C = 2, D = 1), b = c(A = 0, B = 4, C = 1, D = 0))
uf <- GUniFrac(otu, tr, alpha = c(0, 0.5, 1))$unifracs
show("unifrac.unweighted", uf["a", "b", "d_UW"])
show("unifrac.weighted", uf["a", "b", "d_1"])

row <- c(10, 1, 1, 2, 5, 0, 2, 1)
show("observed", sum(row > 0))
show("shannon", diversity(row, "shannon"))
show("simpson", diversity(row, "simpson"))
show("invsimpson", diversity(row, "invsimpson"))
show("chao1", unname(estimateR(row)["S.chao1"]))
show("pielou", diversity(row, "shannon") / log(sum(row > 0)))

samples <- rbind(c(10, 0, 5, 85, 3), c(4, 6, 0, 70, 20), c(12, 1, 7, 60, 2),
                 c(0, 9, 1, 40, 30), c(8, 2, 4, 90, 6), c(1, 8, 0, 50, 25))
bc <- vegdist(samples, "bray")
cm <- cmdscale(bc, k = 2, eig = TRUE)
for (i in seq_along(cm$eig)) show(paste0("pcoa.eig.", i), cm$eig[i])
pos <- sum(cm$eig[cm$eig > 0])
show("pcoa.pct.1", 100 * cm$eig[1] / pos)
show("pcoa.pct.2", 100 * cm$eig[2] / pos)
eu <- dist(samples)
for (m in c("average", "complete", "single", "ward.D2")) {
  h <- hclust(eu, method = m)
  hs <- sort(h$height)
  for (k in seq_along(hs)) show(paste0("hclust.", m, ".", k), hs[k])
  g <- cutree(h, 2)
  for (k in seq_along(g)) show(paste0("cutree.", m, ".", k), unname(g[k]))
}
groups <- factor(c("a", "b", "a", "b", "a", "b"))
set.seed(1)
ad <- adonis2(bc ~ groups, permutations = 999)
show("permanova.F", ad$F[1])
show("permanova.R2", ad$R2[1])
show("permanova.p.approx", ad$`Pr(>F)`[1])

show("bw.nrd0", bw.nrd0(y))
show("bw.nrd", bw.nrd(y))
h <- bw.nrd0(y)
for (i in 1:3) {
  at <- c(6.0, 6.5, 7.0)[i]
  show(paste0("kde.", i), mean(dnorm((at - y) / h)) / h)
}

writeLines(out, "tests/stats_expected.txt")
cat(length(out), "reference values\n")
