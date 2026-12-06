# Book editing rules

The Pat book lives in two places that must stay in sync:

- the source: `docs/book/<lang>/<chapter>.md` (editions `en/` and `fr/`), and
- the patwiki: namespace `/book/`, where page `/book/<slug>` mirrors
  `docs/book/en/<file>.md` (one exception: `generateurs.md` is published as
  `/book/generators`). The wiki currently carries the English edition only;
  the French edition will be published there shortly.

**Rule: whenever a modification, fix or extension of the book is requested,
update both the wiki and the source.** In the repo, apply the change to all
language editions, English (`en/`) **and French (`fr/`)** — the French version
is maintained even while it is not yet published in the wiki; in the wiki,
update the corresponding `/book/` page(s) — Sargon dialect, checked with
`preview_page_diff` before `write_page`. Never update only one side.
