# pat language — VS Code extension

Syntax highlighting for `.pat` files, **Format Document** through `patfmt`,
and the **pat language server** (`pat-lsp`): diagnostics on every edit (the
docstring lint, type and borrow errors, across the program's modules), hover
(a name's type; a function's signature and docstring summary), and go to
definition across files.

## Requirements

`patfmt` and `pat-lsp` on the PATH (`/usr/local/bin`), or set `pat.toolPath`
to the directory holding them (for example the repository's
`target/debug`). Build and deploy them with:

```sh
cargo build --release
cp target/release/pat target/release/patc target/release/patfmt target/release/pat-lsp /usr/local/bin/
```

A `.pat` file is formatted on every save, with a ruler at column 100 (the
width `patfmt` breaks long lines at): the extension sets these defaults for
pat files. To turn format-on-save off, override it in `settings.json`:

```json
"[pat]": { "editor.formatOnSave": false }
```

## Run (development)

1. Open this directory (`editors/vscode/`) in VS Code.
2. Press `F5` to launch an Extension Development Host window.
3. Open any `.pat` file from the pat repository.

## Install (package)

```sh
cd editors/vscode
npx --yes @vscode/vsce package   # produces pat-language-0.5.0.vsix
code --install-extension pat-language-0.5.0.vsix
```

Then reload VS Code and open a `.pat` file.

## Notes

- The workspace `.vscode/settings.json` must NOT associate `*.pat` with
  `python` — that pulls in Pylance diagnostics, which do not apply to pat.
- Markdown: ` ```pat ` code blocks are colored with the pat grammar in the editor.
- CamelCase identifiers are highlighted as types (pat convention: types and
  enum variants are CamelCase).
