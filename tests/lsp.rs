//! A scripted Language Server Protocol session against the `pat-lsp`
//! binary: open examples/modules.pat (no diagnostics), edit an error in
//! (one diagnostic at the right range), hover `geo.dot` (signature +
//! summary), go to the definition of `Circle` (shapes/circle.pat).

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

struct Lsp {
    child: Child,
    reader: BufReader<std::process::ChildStdout>,
    next_id: i64,
}

impl Lsp {
    fn start() -> Lsp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pat-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("cannot start pat-lsp");
        let stdout = child.stdout.take().unwrap();
        Lsp { child, reader: BufReader::new(stdout), next_id: 1 }
    }

    fn send(&mut self, msg: Value) {
        let text = msg.to_string();
        let stdin = self.child.stdin.as_mut().unwrap();
        write!(stdin, "Content-Length: {}\r\n\r\n{}", text.len(), text).unwrap();
        stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn read(&mut self) -> Value {
        let mut len = 0usize;
        loop {
            let mut line = String::new();
            self.reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length: ") {
                len = v.parse().unwrap();
            }
        }
        let mut buf = vec![0u8; len];
        self.reader.read_exact(&mut buf).unwrap();
        serde_json::from_slice(&buf).unwrap()
    }

    /// Read until the response to `id` (notifications are collected).
    fn response(&mut self, id: i64, notes: &mut Vec<Value>) -> Value {
        loop {
            let m = self.read();
            if m.get("id").and_then(|v| v.as_i64()) == Some(id) {
                return m;
            }
            notes.push(m);
        }
    }

    /// Read the next publishDiagnostics for `uri`.
    fn diagnostics_for(&mut self, uri: &str) -> Vec<Value> {
        loop {
            let m = self.read();
            if m.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics")
                && m["params"]["uri"].as_str() == Some(uri)
            {
                return m["params"]["diagnostics"].as_array().cloned().unwrap_or_default();
            }
        }
    }
}

fn file_uri(p: &Path) -> String {
    format!("file://{}", p.canonicalize().unwrap().display())
}

#[test]
fn scripted_session() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let entry = root.join("examples/modules.pat");
    let uri = file_uri(&entry);
    let text = std::fs::read_to_string(&entry).unwrap();
    let mut lsp = Lsp::start();
    let id = lsp.request("initialize", json!({"processId": null, "rootUri": null, "capabilities": {}}));
    let mut notes = Vec::new();
    let init = lsp.response(id, &mut notes);
    assert!(init["result"]["capabilities"]["hoverProvider"].as_bool().unwrap_or(false));
    assert!(init["result"]["capabilities"]["renameProvider"].as_bool().unwrap_or(false));
    assert_eq!(init["result"]["capabilities"]["textDocumentSync"].as_u64(), Some(2)); // incremental
    lsp.notify("initialized", json!({}));

    // open: no diagnostics for the entry
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "pat", "version": 1, "text": text}}),
    );
    let diags = lsp.diagnostics_for(&uri);
    assert!(diags.is_empty(), "{:?}", diags);

    // hover on `dot` in `geo.dot(v, v)`
    let line = text.lines().position(|l| l.contains("geo.dot(v, v)")).unwrap();
    let ch = text.lines().nth(line).unwrap().find("dot(v").unwrap();
    let id = lsp.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": ch}}),
    );
    let r = lsp.response(id, &mut notes);
    let md = r["result"]["contents"]["value"].as_str().unwrap_or("");
    assert!(md.contains("def dot(a: Vec2, b: Vec2) -> float"), "{}", md);
    assert!(md.contains("The dot product."), "{}", md);

    // definition of `Circle`: shapes/circle.pat
    let line = text.lines().position(|l| l.contains("Circle(geo.origin")).unwrap();
    let ch = text.lines().nth(line).unwrap().find("Circle(").unwrap();
    let id = lsp.request(
        "textDocument/definition",
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": ch}}),
    );
    let r = lsp.response(id, &mut notes);
    let def_uri = r["result"]["uri"].as_str().unwrap_or("");
    assert!(def_uri.ends_with("examples/modules/shapes/circle.pat"), "{}", def_uri);
    assert_eq!(r["result"]["range"]["start"]["line"].as_u64(), Some(4));

    // edit an error in: `print(nosuch)` → one diagnostic at its range
    let bad = text.replace("print(circle_area(c), c.center.y)", "print(nosuch_name)");
    let bad_line = bad.lines().position(|l| l.contains("nosuch_name")).unwrap() as u64;
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": bad}]}),
    );
    let diags = lsp.diagnostics_for(&uri);
    assert_eq!(diags.len(), 1, "{:?}", diags);
    assert!(diags[0]["message"].as_str().unwrap().contains("undefined name `nosuch_name`"));
    assert_eq!(diags[0]["range"]["start"]["line"].as_u64(), Some(bad_line));
    assert_eq!(diags[0]["severity"].as_u64(), Some(1));

    // an incremental edit back to the original line: no diagnostics
    let ch = bad.lines().nth(bad_line as usize).unwrap().find("nosuch_name").unwrap() as u64;
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{
            "range": {"start": {"line": bad_line, "character": ch}, "end": {"line": bad_line, "character": ch + 11}},
            "text": "circle_area(c), c.center.y"
        }]}),
    );
    let diags = lsp.diagnostics_for(&uri);
    assert!(diags.is_empty(), "{:?}", diags);

    // completion after `v.`: the Vec2 method len2
    let line = text.lines().position(|l| l.contains("print(v.len2()")).unwrap();
    let ch = text.lines().nth(line).unwrap().find("v.len2").unwrap() + 2;
    let id = lsp.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": ch}}),
    );
    let r = lsp.response(id, &mut notes);
    let labels: Vec<&str> = r["result"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str()).collect();
    assert!(labels.contains(&"len2"), "{:?}", labels);

    // rename the local `v`: four edits in this file
    let id = lsp.request(
        "textDocument/rename",
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": ch - 2}, "newName": "w"}),
    );
    let r = lsp.response(id, &mut notes);
    let edits = r["result"]["changes"][uri.as_str()].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(edits, 4, "{}", r);

    let id = lsp.request("shutdown", json!(null));
    let _ = lsp.response(id, &mut notes);
    lsp.notify("exit", json!(null));
    // close the server's stdin: its reader thread ends at EOF
    drop(lsp.child.stdin.take());
    let _ = lsp.child.wait();
}

/// A @kernel's write to a buffer declared without `var` is a diagnostic
/// at the write (the element's place), naming the buffer and the fix;
/// the file with `var` back has none.
#[test]
fn kernel_write_without_var_at_its_place() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let entry = root.join("examples/gpu/vec_add_kernel.pat");
    let uri = file_uri(&entry);
    let text = std::fs::read_to_string(&entry).unwrap();
    let bad = text.replace("c: var GpuBuffer[float32]", "c: GpuBuffer[float32]");
    assert_ne!(bad, text);
    let line = bad.lines().position(|l| l.trim_start().starts_with("c[i] = a[i] + b[i]")).unwrap();
    let ch = bad.lines().nth(line).unwrap().find("c[i]").unwrap() as u64;
    let mut lsp = Lsp::start();
    let id = lsp.request("initialize", json!({"processId": null, "rootUri": null, "capabilities": {}}));
    let mut notes = Vec::new();
    let _ = lsp.response(id, &mut notes);
    lsp.notify("initialized", json!({}));
    lsp.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "pat", "version": 1, "text": bad}}),
    );
    let diags = lsp.diagnostics_for(&uri);
    assert_eq!(diags.len(), 1, "{:?}", diags);
    let msg = diags[0]["message"].as_str().unwrap();
    assert!(msg.contains("cannot write to the buffer `c`") && msg.contains("declare it `c: var GpuBuffer[float32]`"), "{}", msg);
    assert_eq!(diags[0]["range"]["start"]["line"].as_u64(), Some(line as u64));
    assert_eq!(diags[0]["range"]["start"]["character"].as_u64(), Some(ch));
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": text}]}),
    );
    let diags = lsp.diagnostics_for(&uri);
    assert!(diags.is_empty(), "{:?}", diags);
    let id = lsp.request("shutdown", json!(null));
    let _ = lsp.response(id, &mut notes);
    lsp.notify("exit", json!(null));
    drop(lsp.child.stdin.take());
    let _ = lsp.child.wait();
}
