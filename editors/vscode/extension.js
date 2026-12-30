// pat language — VS Code extension entry point.
//
// - Format Document: the buffer is piped through `patfmt -` (every save
//   with `"[pat]": {"editor.formatOnSave": true}`).
// - Everything else comes from the language server `pat-lsp` (the
//   Language Server Protocol over stdio): diagnostics on every edit,
//   hover (types, signatures, docstring summaries), go to definition
//   across files.
//
// The tools are found on the PATH, or under the `pat.toolPath` directory.
// `pat.toolPath` is a machine setting: only the user sets it, a
// workspace's .vscode/settings.json cannot. A value that is not an
// absolute path is refused and no tool is run.
//
// On Windows the tools are `.exe` files, looked for in the PATH's
// directories here: the system would look in the current directory first,
// which is the workspace's, and a repository would choose the program.

"use strict";

const { spawn } = require("child_process");
const fs = require("fs");
const path = require("path");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");

let client = null;

const SETTING = "pat.toolPath";

/// Check the `pat.toolPath` value. Resolves to {dir} (empty: use the
/// PATH) or {error}, a message naming the setting.
function checkToolPath(value) {
    if (value === undefined || value === null || value === "") {
        return { dir: "" };
    }
    if (typeof value !== "string") {
        return { error: `${SETTING} must be a string holding an absolute directory path; the pat tools are not run.` };
    }
    if (!path.isAbsolute(value)) {
        return {
            error: `${SETTING} is "${value}", which is not an absolute path; the pat tools are not run. Set it to the absolute path of the directory holding patfmt and pat-lsp, or leave it empty to use the PATH.`,
        };
    }
    return { dir: value };
}

/// The command for `tool`: under the checked `pat.toolPath` directory, or
/// the bare name (found on the PATH; on Windows, its file there). Throws
/// the setting's message when the value is refused, and on Windows an
/// error when the PATH has no such tool.
function toolCommand(toolPathValue, tool, platform = process.platform) {
    const r = checkToolPath(toolPathValue);
    if (r.error) {
        throw new Error(r.error);
    }
    if (platform !== "win32") {
        return r.dir ? path.join(r.dir, tool) : tool;
    }
    const exe = `${tool}.exe`;
    if (r.dir) {
        return path.join(r.dir, exe);
    }
    const found = findOnPath(exe, process.env.PATH || "");
    if (!found) {
        throw new Error(`${exe} is not on the PATH`);
    }
    return found;
}

/// The file named `exe` in the first of the PATH's directories that has
/// one, the entries that are not absolute paths left out; undefined when
/// none has.
function findOnPath(exe, value) {
    const dirs = value.split(path.delimiter).map((d) => d.replace(/^"(.*)"$/, "$1"));
    return dirs
        .filter((d) => path.isAbsolute(d))
        .map((d) => path.join(d, exe))
        .find((f) => fs.existsSync(f));
}

/// Run `tool args...` with `input` on stdin; resolves to {code, stdout, stderr}.
function runTool(toolPath, tool, args, input) {
    let exe;
    try {
        exe = toolCommand(toolPath, tool);
    } catch (e) {
        return Promise.resolve({ code: -1, stdout: "", stderr: e.message });
    }
    return new Promise((resolve) => {
        let stdout = "";
        let stderr = "";
        let child;
        try {
            child = spawn(exe, args);
        } catch (e) {
            resolve({ code: -1, stdout: "", stderr: String(e) });
            return;
        }
        child.on("error", (e) => resolve({ code: -1, stdout, stderr: `cannot run ${exe}: ${e.message}` }));
        child.stdout.on("data", (d) => (stdout += d.toString()));
        child.stderr.on("data", (d) => (stderr += d.toString()));
        child.on("close", (code) => resolve({ code, stdout, stderr }));
        child.stdin.end(input === null || input === undefined ? "" : input);
    });
}

/// Format a text with `patfmt -`; resolves to the formatted text, or
/// rejects with the formatter's message.
async function formatText(text, toolPath) {
    const r = await runTool(toolPath, "patfmt", ["-"], text);
    if (r.code !== 0) {
        throw new Error(r.stderr.trim() || `patfmt exited with ${r.code}`);
    }
    return r.stdout;
}

function activate(context) {
    const vscode = require("vscode");
    const toolPath = () => vscode.workspace.getConfiguration("pat").get("toolPath", "");

    // --- formatting (patfmt) ---
    const formatter = vscode.languages.registerDocumentFormattingEditProvider("pat", {
        async provideDocumentFormattingEdits(document) {
            try {
                const formatted = await formatText(document.getText(), toolPath());
                if (formatted === document.getText()) {
                    return [];
                }
                const whole = new vscode.Range(document.positionAt(0), document.positionAt(document.getText().length));
                return [vscode.TextEdit.replace(whole, formatted)];
            } catch (e) {
                vscode.window.showErrorMessage(`patfmt: ${e.message}`, "Download pat").then((pick) => {
                    if (pick === "Download pat") {
                        vscode.env.openExternal(vscode.Uri.parse("https://github.com/pat-language/pat/releases/latest"));
                    }
                });
                return [];
            }
        },
    });
    context.subscriptions.push(formatter);

    // --- the language server (pat-lsp) ---
    const checked = checkToolPath(toolPath());
    if (checked.error) {
        vscode.window.showErrorMessage(checked.error, "Open settings").then((pick) => {
            if (pick === "Open settings") {
                vscode.commands.executeCommand("workbench.action.openSettings", SETTING);
            }
        });
        return;
    }
    const RELEASES = "https://github.com/pat-language/pat/releases/latest";
    const cannotStart = async (e) => {
        const pick = await vscode.window.showErrorMessage(
            `pat-lsp could not start (${e.message}). Install pat and put its bin/ on the PATH, or set pat.toolPath.`,
            "Download pat",
            "Open settings",
        );
        if (pick === "Download pat") {
            vscode.env.openExternal(vscode.Uri.parse(RELEASES));
        } else if (pick === "Open settings") {
            vscode.commands.executeCommand("workbench.action.openSettings", "pat.toolPath");
        }
    };
    let server;
    try {
        server = toolCommand(checked.dir, "pat-lsp");
    } catch (e) {
        cannotStart(e);
        return;
    }
    const serverOptions = {
        run: { command: server, transport: TransportKind.stdio },
        debug: { command: server, transport: TransportKind.stdio },
    };
    const clientOptions = {
        documentSelector: [{ scheme: "file", language: "pat" }],
    };
    client = new LanguageClient("pat", "pat language server", serverOptions, clientOptions);
    client.start().catch(cannotStart);
    context.subscriptions.push({ dispose: () => client && client.stop() });
}

function deactivate() {
    return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate, formatText, checkToolPath, toolCommand, findOnPath };
