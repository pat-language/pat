args <- commandArgs(trailingOnly = TRUE)
lib <- args[1]
library(data.table)

best_of <- function(fn, reps = 3) {
  best <- Inf
  for (i in seq_len(reps)) {
    t <- system.time(fn())
    best <- min(best, unname(t["elapsed"]))
  }
  round(best, 3)
}

ops <- list()

if (lib == "data.table") {
  ops$read_csv <- best_of(function() nrow(fread("/tmp/dfbench/data.csv")))
  dt <- fread("/tmp/dfbench/data.csv")
  ops$read_parquet <- NA  # no arrow pkg installed: CSV only
  ops$filter <- best_of(function() dt[amount > 500 & qty >= 3, .N])
  ops$groupby <- best_of(function() nrow(dt[, .(n = .N, s = sum(amount), q = mean(qty)), by = category][order(-s)]))
  dim <- data.table(category = paste0("cat_", letters[1:10]), discount = 0.05 * 0:9)
  ops$join <- best_of(function() dt[dim, on = "category"][amount > 0, .N])
  ops$sort_head <- best_of(function() nrow(dt[order(-amount)][1:100]))
  ops$expr_groupby <- best_of(function() nrow({ dt[, total := amount * qty]; dt[total > 1000, .(s = sum(total), n = .N), by = region] }))
  ops$write_parquet <- NA
} else if (lib == "dplyr") {
  library(dplyr, warn.conflicts = FALSE)
  df <- readr::read_csv("/tmp/dfbench/data.csv", show_col_types = FALSE)
  ops$read_csv <- best_of(function() nrow(readr::read_csv("/tmp/dfbench/data.csv", show_col_types = FALSE)))
  ops$read_parquet <- NA
  ops$filter <- best_of(function() nrow(filter(df, amount > 500, qty >= 3)))
  ops$groupby <- best_of(function() nrow(df %>% group_by(category) %>% summarise(n = n(), s = sum(amount), q = mean(qty)) %>% arrange(desc(s))))
  dim <- tibble(category = paste0("cat_", letters[1:10]), discount = 0.05 * 0:9)
  ops$join <- best_of(function() nrow(inner_join(df, dim, by = "category") %>% filter(amount > 0)))
  ops$sort_head <- best_of(function() nrow(df %>% arrange(desc(amount)) %>% head(100)))
  ops$expr_groupby <- best_of(function() nrow(df %>% mutate(total = amount * qty) %>% filter(total > 1000) %>% group_by(region) %>% summarise(s = sum(total), n = n())))
  ops$write_parquet <- NA
}

parts <- vapply(seq_along(ops), function(i) {
  v <- ops[[i]]
  if (is.na(v)) sprintf('"%s": null', names(ops)[i]) else sprintf('"%s": {"s": %s}', names(ops)[i], v)
}, character(1))
cat(sprintf('{"lib": "%s", "ops": {%s}}\n', lib, paste(parts, collapse = ", ")))
