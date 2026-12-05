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

"use strict";

const { spawn } = require("child_process");
const path = require("path");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");

let client = null;

/// Run `tool args...` with `input` on stdin; resolves to {code, stdout, stderr}.
function runTool(toolPath, tool, args, input) {
    const exe = toolPath ? path.join(toolPath, tool) : tool;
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
    const server = toolPath() ? path.join(toolPath(), "pat-lsp") : "pat-lsp";
    const serverOptions = {
        run: { command: server, transport: TransportKind.stdio },
        debug: { command: server, transport: TransportKind.stdio },
    };
    const clientOptions = {
        documentSelector: [{ scheme: "file", language: "pat" }],
    };
    client = new LanguageClient("pat", "pat language server", serverOptions, clientOptions);
    const RELEASES = "https://github.com/pat-language/pat/releases/latest";
    client.start().catch(async (e) => {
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
    });
    context.subscriptions.push({ dispose: () => client && client.stop() });
}

function deactivate() {
    return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate, formatText };
