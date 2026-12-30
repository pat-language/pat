# pat for Visual Studio Code

Language support for [pat](https://pat-lang.org), a compiled language with
Python-like syntax and Rust-style ownership:

- **Syntax highlighting** for `.pat` files, and for `pat` code blocks in
  Markdown.
- **Formatting** with `patfmt`: Format Document, and on every save by
  default, with a ruler at column 100 (the width `patfmt` breaks lines at).
- **The pat language server** (`pat-lsp`):
  - diagnostics on every edit: type and borrow errors across the
    program's modules, and the docstring lint;
  - hover: a name's type, a function's signature and the summary of its
    docstring;
  - go to definition across files, the standard library included.

## Requirements

The extension runs pat's own tools, `patfmt` and `pat-lsp`. Install pat
from a [release](https://github.com/pat-language/pat/releases/latest):

```sh
tar xzf pat-<version>-<platform>.tar.gz
export PATH="$PWD/pat-<version>-<platform>/bin:$PATH"
```

Archives exist for macOS on Apple silicon and Linux x86-64; on other
platforms, Windows included, build pat from source (`cargo build
--release` in a clone of <https://github.com/pat-language/pat>). The
extension finds the tools on
the PATH, or in the directory set in the `pat.toolPath` setting (for
example the `bin/` of an extracted release). When it cannot start them, it
offers a link to the releases.

## Windows

The extension works on Windows 10 and 11 (x86-64) with `patfmt.exe` and
`pat-lsp.exe`: highlighting, formatting (a file keeps its line ends),
diagnostics, hover and go to definition, as on the other systems. Put the
directory that holds them on the PATH, or in `pat.toolPath`, for example
`"pat.toolPath": "C:\\pat\\target\\release"`.

In a terminal, `pat check`, `pat fmt` and `pat new` work, and programs run
in pat's interpreter: `pat run --interp hello.pat`. Compiling programs
(`pat run` without `--interp`, `pat build`) is not supported on Windows
yet; inside WSL (Windows Subsystem for Linux) pat is complete, with the
Linux archive.

## Settings

| Setting | Default | Meaning |
|---|---|---|
| `pat.toolPath` | empty (the PATH) | absolute path of the directory holding `patfmt` and `pat-lsp` |

`pat.toolPath` is a user (machine) setting: a workspace's
`.vscode/settings.json` cannot set it, so a repository cannot choose the
programs the extension runs. A value that is not an absolute path is
refused with a message, and the tools are not run. The extension is
disabled in workspaces that VS Code has not marked as trusted.

To turn format-on-save off for pat files, in `settings.json`:

```json
"[pat]": { "editor.formatOnSave": false }
```

## Develop the extension

1. Open `editors/vscode/` of the pat repository in VS Code.
2. Run `npm install`, then press `F5` to launch an Extension Development
   Host window.
3. Open any `.pat` file.

Package it with `npx @vscode/vsce package`, which writes
`pat-language-<version>.vsix`; install that with
`code --install-extension pat-language-<version>.vsix`.

## License

Licensed under either of the Apache License, Version 2.0 or the MIT
license, at your option.
