# Changelog

## Unreleased

- Works on Windows: `patfmt.exe` and `pat-lsp.exe` are found on the PATH
  or in `pat.toolPath`; the README says what pat does there.

## 0.7.11

- Published with pat v0.7.11, by the release's tag.

## 0.7.10

- Published with pat v0.7.10, by the release's tag.

## 0.7.9

- Published with pat v0.7.9, by the release's tag.

## 0.7.8

- Published with pat v0.7.8, by the release's tag.

## 0.7.7

- `pat.toolPath` is a machine setting: a workspace's `.vscode/settings.json`
  can no longer set it.
- A `pat.toolPath` that is not an absolute path is refused with a message
  naming the setting, and neither `patfmt` nor `pat-lsp` is run.
- The extension declares that it does not support untrusted workspaces.
- Published with pat v0.7.7, by the release's tag.

## 0.7.6

- Published with pat v0.7.6, by the release's tag.

## 0.7.5

- Published with pat v0.7.5, by the release's tag.

## 0.7.4

- Published with pat v0.7.4; from now on the extension takes the version
  of each pat release.

## 0.7.3

- First release on the Visual Studio Code Marketplace and Open VSX, with
  pat v0.7.3.
- Syntax highlighting for `.pat` files and for `pat` blocks in Markdown.
- Formatting with `patfmt`, on save by default.
- The pat language server: diagnostics, hover, go to definition.
- When `patfmt` or `pat-lsp` cannot be started, a message offers the
  releases page and the `pat.toolPath` setting.
