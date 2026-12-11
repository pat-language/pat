// Checks the pat.toolPath handling of extension.js under plain node, with
// `vscode`, `vscode-languageclient/node` and `child_process.spawn` stubbed.
// Run: node editors/vscode/test/toolpath.js  (exit 0 when every check holds)

"use strict";

const assert = require("assert");
const Module = require("module");
const path = require("path");
const child_process = require("child_process");

const spawned = [];
child_process.spawn = (cmd, args) => {
    spawned.push(cmd);
    throw new Error("spawn stubbed");
};

let setting = "";
const errors = [];
const clients = [];
const vscodeStub = {
    workspace: { getConfiguration: () => ({ get: () => setting }) },
    window: { showErrorMessage: (msg) => (errors.push(msg), Promise.resolve(undefined)) },
    languages: { registerDocumentFormattingEditProvider: (_lang, p) => ((vscodeStub.provider = p), { dispose() {} }) },
    commands: { executeCommand() {} },
    env: { openExternal() {} },
    Uri: { parse: (s) => s },
};
class LanguageClient {
    constructor(_id, _name, serverOptions) {
        clients.push(serverOptions.run.command);
    }
    start() {
        return Promise.resolve();
    }
    stop() {}
}
const load = Module._load;
Module._load = function (request, parent, isMain) {
    if (request === "vscode") return vscodeStub;
    if (request === "vscode-languageclient/node") return { LanguageClient, TransportKind: { stdio: 0 } };
    return load.call(this, request, parent, isMain);
};

const ext = require("../extension.js");
const pkg = require("../package.json");

async function main() {
    // package.json: machine scope, no untrusted workspaces.
    assert.strictEqual(pkg.contributes.configuration.properties["pat.toolPath"].scope, "machine");
    assert.deepStrictEqual(pkg.capabilities.untrustedWorkspaces, { supported: false });

    // checkToolPath
    assert.deepStrictEqual(ext.checkToolPath(""), { dir: "" });
    assert.deepStrictEqual(ext.checkToolPath(undefined), { dir: "" });
    const abs = path.resolve("/opt/pat/bin");
    assert.deepStrictEqual(ext.checkToolPath(abs), { dir: abs });
    for (const bad of ["tools", "./tools", "../x", "~/bin", "bin/../tools"]) {
        const r = ext.checkToolPath(bad);
        assert.ok(r.error && r.error.includes("pat.toolPath"), `refused: ${bad}`);
    }
    assert.strictEqual(ext.toolCommand("", "patfmt"), "patfmt");
    assert.strictEqual(ext.toolCommand(abs, "patfmt"), path.join(abs, "patfmt"));

    // A relative value (as a hostile repository would set): no tool runs.
    setting = "tools";
    const ctx = { subscriptions: [] };
    ext.activate(ctx);
    assert.strictEqual(clients.length, 0, "pat-lsp is not started");
    assert.strictEqual(errors.length, 1);
    assert.ok(errors[0].includes("pat.toolPath") && errors[0].includes("not an absolute path"), errors[0]);
    await assert.rejects(ext.formatText("x = 1\n", "tools"), /pat\.toolPath/);
    const edits = await vscodeStub.provider.provideDocumentFormattingEdits({ getText: () => "x = 1\n" });
    assert.deepStrictEqual(edits, []);
    assert.ok(errors.some((m) => m.startsWith("patfmt: ") && m.includes("pat.toolPath")));
    assert.strictEqual(spawned.length, 0, "nothing spawned for a relative pat.toolPath");

    // An absolute value: pat-lsp is started from it, patfmt is run from it.
    setting = abs;
    ext.activate({ subscriptions: [] });
    assert.deepStrictEqual(clients, [path.join(abs, "pat-lsp")]);
    await ext.formatText("x = 1\n", abs).catch(() => {});
    assert.deepStrictEqual(spawned, [path.join(abs, "patfmt")]);

    // Empty: the PATH.
    setting = "";
    ext.activate({ subscriptions: [] });
    assert.strictEqual(clients[1], "pat-lsp");

    console.log("toolpath: all checks passed");
}

main().catch((e) => {
    console.error(e);
    process.exit(1);
});
