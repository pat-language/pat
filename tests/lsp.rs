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
        Lsp::spawn(Command::new(env!("CARGO_BIN_EXE_pat-lsp")).stderr(Stdio::inherit()))
    }

    /// The server with PAT_LSP_LOG=1, its stderr (a line per analysis)
    /// written to `log`.
    fn start_logged(log: &Path) -> Lsp {
        let file = std::fs::File::create(log).unwrap();
        Lsp::spawn(Command::new(env!("CARGO_BIN_EXE_pat-lsp")).env("PAT_LSP_LOG", "1").stderr(file))
    }

    fn spawn(cmd: &mut Command) -> Lsp {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("cannot start pat-lsp");
        let stdout = child.stdout.take().unwrap();
        Lsp { child, reader: BufReader::new(stdout), next_id: 1 }
    }

    /// Initialized.
    fn ready(mut self) -> Lsp {
        let id = self.request("initialize", json!({"processId": null, "rootUri": null, "capabilities": {}}));
        let mut notes = Vec::new();
        let _ = self.response(id, &mut notes);
        self.notify("initialized", json!({}));
        self
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "pat", "version": 1, "text": text}}));
    }

    fn stop(mut self) {
        let mut notes = Vec::new();
        let id = self.request("shutdown", json!(null));
        let _ = self.response(id, &mut notes);
        self.notify("exit", json!(null));
        drop(self.child.stdin.take());
        let _ = self.child.wait();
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
    let p = patc::paths::canonical(p).unwrap();
    if cfg!(windows) {
        return patc::paths::uri_of_windows_path(p.to_str().unwrap()).unwrap();
    }
    format!("file://{}", p.display())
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

/// A scratch directory of its own for a test.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pat_lsp_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A file 1,000 levels deep is one diagnostic (the parser's nesting
/// limit), and the server answers the hover that follows.
#[test]
fn a_deep_file_is_a_diagnostic_and_the_server_goes_on() {
    let dir = scratch("deep");
    let entry = dir.join("deep.pat");
    let text = format!("\"\"\"Deep.\"\"\"\n\nx = {}1{}\nprint(x)\n", "(".repeat(1000), ")".repeat(1000));
    std::fs::write(&entry, &text).unwrap();
    let uri = file_uri(&entry);
    let mut lsp = Lsp::start().ready();
    lsp.open(&uri, &text);
    let diags = lsp.diagnostics_for(&uri);
    assert_eq!(diags.len(), 1, "{:?}", diags);
    let msg = diags[0]["message"].as_str().unwrap();
    assert!(msg.contains("nesting deeper than 64 levels"), "{}", msg);
    let id = lsp.request("textDocument/hover", json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 0}}));
    let mut notes = Vec::new();
    let r = lsp.response(id, &mut notes);
    assert!(r.get("result").is_some() && r.get("error").is_none(), "{}", r);
    lsp.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Ten quick edits are analysed once, after they stop (the PAT_LSP_LOG
/// lines count the analyses: the opening's and the edits').
#[test]
fn quick_edits_are_analysed_once() {
    let dir = scratch("debounce");
    let entry = dir.join("edits.pat");
    let text = "\"\"\"Edits.\"\"\"\n\nprint(1)\n";
    std::fs::write(&entry, text).unwrap();
    let uri = file_uri(&entry);
    let log = dir.join("stderr.txt");
    let mut lsp = Lsp::start_logged(&log).ready();
    lsp.open(&uri, text);
    assert!(lsp.diagnostics_for(&uri).is_empty());
    for v in 2..12 {
        let edited = format!("\"\"\"Edits.\"\"\"\n\nprint({})\n", v);
        lsp.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": v}, "contentChanges": [{"text": edited}]}));
    }
    // the last edit is an error: its diagnostic is the edits' analysis
    lsp.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 12}, "contentChanges": [{"text": "\"\"\"Edits.\"\"\"\n\nprint(nosuch)\n"}]}),
    );
    let diags = lsp.diagnostics_for(&uri);
    assert_eq!(diags.len(), 1, "{:?}", diags);
    lsp.stop();
    let lines = std::fs::read_to_string(&log).unwrap();
    let analyses = lines.lines().filter(|l| l.starts_with("pat-lsp: analysis ")).count();
    assert_eq!(analyses, 2, "{}", lines);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file above 2 MiB is not analysed: one diagnostic names the limit.
#[test]
fn a_file_above_the_size_limit_is_not_analysed() {
    let dir = scratch("size");
    let entry = dir.join("big.pat");
    let mut text = String::from("\"\"\"Big.\"\"\"\n\n");
    while text.len() < 3 << 20 {
        text.push_str("x = 1  # a line of padding to make the file large enough\n");
    }
    std::fs::write(&entry, &text).unwrap();
    let uri = file_uri(&entry);
    let mut lsp = Lsp::start().ready();
    lsp.open(&uri, &text);
    let diags = lsp.diagnostics_for(&uri);
    assert_eq!(diags.len(), 1, "{:?}", diags);
    let msg = diags[0]["message"].as_str().unwrap();
    assert!(msg.contains("up to 2 MiB (2097152 bytes)"), "{}", msg);
    lsp.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `drop` taking only `self` or `var self` is a diagnostic at its
/// `def`: the destructor is `drop(own self)`.
#[test]
fn a_receiver_only_drop_without_own_is_a_diagnostic() {
    let dir = scratch("drop_receiver");
    let entry = dir.join("d.pat");
    let text = "\"\"\"D.\"\"\"\n\nclass V:\n    \"\"\"V.\n\n    n: n.\n    \"\"\"\n    n: int\n\n    def drop(var self):\n        \"\"\"Go.\"\"\"\n        print(self.n)\n\nprint(V(1).n)\n";
    std::fs::write(&entry, text).unwrap();
    let uri = file_uri(&entry);
    let mut lsp = Lsp::start().ready();
    lsp.open(&uri, text);
    let diags = lsp.diagnostics_for(&uri);
    assert_eq!(diags.len(), 1, "{:?}", diags);
    let msg = diags[0]["message"].as_str().unwrap();
    assert!(msg.contains("a destructor is `def drop(own self)`; give this method another name if it is not one"), "{}", msg);
    assert_eq!(diags[0]["range"]["start"]["line"].as_u64(), Some(9));
    lsp.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Ranges are in UTF-16 code units, the protocol's: a diagnostic after an
/// emoji (two units, one character) starts two units on, and a go-to-
/// definition at the last unit of a name after the emoji finds it.
#[test]
fn ranges_count_utf16_units() {
    let dir = scratch("utf16");
    let entry = dir.join("u.pat");
    let text = "\"\"\"U.\"\"\"\n\nvalue = 1\nprint(\"\u{1F600}\", nosuch)\nprint(\"\u{1F600}\", value)\n";
    std::fs::write(&entry, text).unwrap();
    let uri = file_uri(&entry);
    let mut lsp = Lsp::start().ready();
    lsp.open(&uri, text);
    let diags = lsp.diagnostics_for(&uri);
    assert_eq!(diags.len(), 1, "{:?}", diags);
    // `nosuch` is character 11 of its line, unit 12
    assert_eq!(diags[0]["range"]["start"]["character"].as_u64(), Some(12), "{:?}", diags);
    assert_eq!(diags[0]["range"]["end"]["character"].as_u64(), Some(18), "{:?}", diags);
    let id = lsp.request("textDocument/definition", json!({"textDocument": {"uri": uri}, "position": {"line": 4, "character": 16}}));
    let mut notes = Vec::new();
    let r = lsp.response(id, &mut notes);
    assert_eq!(r["result"]["range"]["start"]["line"].as_u64(), Some(2), "{}", r);
    lsp.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The forms in which an editor writes one file's URI. VS Code escapes
/// the drive's colon and writes its letter in lower case.
fn uri_forms(p: &Path) -> Vec<String> {
    let p = patc::paths::canonical(p).unwrap();
    let p = p.to_str().unwrap();
    if cfg!(windows) {
        let uri = patc::paths::uri_of_windows_path(p).unwrap();
        let (drive, rest) = uri.strip_prefix("file:///").unwrap().split_once(':').unwrap();
        let low = drive.to_lowercase();
        return vec![uri.clone(), format!("file:///{}%3A{}", low, rest), format!("file:///{}%3a{}", drive, rest), format!("file:///{}:{}", low, rest)];
    }
    vec![format!("file://{}", p.replace(' ', "%20").replace('é', "%C3%A9"))]
}

/// A project in a directory whose name holds a space and an accent, its
/// files with `\n` or `\r\n` line ends: diagnostics under the editor's own
/// URI, hover, definition in another file and in the standard library, and
/// the formatter on the same files.
#[test]
fn a_path_with_a_space_and_an_accent() {
    let dir = scratch("été d'un projet");
    std::fs::create_dir_all(dir.join("mes formes")).unwrap();
    std::fs::write(dir.join("pat.toml"), "[package]\nname = \"demo\"\nentry = \"main.pat\"\n").unwrap();
    let geo = "\"\"\"Shapes.\"\"\"\n\ndef twice(n: int) -> int:\n    \"\"\"Double.\n\n    n: the number.\n    returns: 2n.\n    \"\"\"\n    return n * 2\n";
    let main = "\"\"\"é.\"\"\"\n\nfrom geo import twice\nfrom std.stats import mean\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var n: int = \"été\"\n    print(twice(n), mean([1.0]))\n";
    let good = main.replace("\"été\"", "21");
    for ends in ["\n", "\r\n"] {
        let on_disk = |text: &str| text.replace('\n', ends);
        std::fs::write(dir.join("geo.pat"), on_disk(geo)).unwrap();
        std::fs::write(dir.join("main.pat"), on_disk(&good)).unwrap();
        for (uri, geo_uri) in uri_forms(&dir.join("main.pat")).into_iter().zip(uri_forms(&dir.join("geo.pat"))) {
            let mut lsp = Lsp::start().ready();
            lsp.open(&uri, &on_disk(main));
            let diags = lsp.diagnostics_for(&uri);
            assert_eq!(diags.len(), 1, "{}: {:?}", uri, diags);
            assert_eq!(diags[0]["range"]["start"]["line"].as_u64(), Some(7), "{:?}", diags);
            lsp.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": on_disk(&good)}]}));
            assert_eq!(lsp.diagnostics_for(&uri), Vec::<Value>::new(), "{}", uri);

            let line = good.lines().position(|l| l.contains("print(")).unwrap();
            let at = |what: &str| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": good.lines().nth(line).unwrap().find(what).unwrap()}});
            let mut notes = Vec::new();
            let id = lsp.request("textDocument/hover", at("twice"));
            let r = lsp.response(id, &mut notes);
            let md = r["result"]["contents"]["value"].as_str().unwrap_or("");
            assert!(md.contains("def twice(n: int) -> int") && md.contains("Double."), "{}", r);

            // a file that is not open: its canonical URI
            let id = lsp.request("textDocument/definition", at("twice"));
            let r = lsp.response(id, &mut notes);
            assert_eq!(r["result"]["uri"].as_str(), Some(uri_forms(&dir.join("geo.pat"))[0].as_str()), "{}", r);
            assert_eq!(r["result"]["range"]["start"]["line"].as_u64(), Some(2));

            let id = lsp.request("textDocument/definition", at("mean"));
            let r = lsp.response(id, &mut notes);
            let std_uri = r["result"]["uri"].as_str().unwrap_or("");
            assert!(std_uri.starts_with("file:///") && std_uri.ends_with(".pat") && std_uri.contains("/std/"), "{}", r);

            // opened, the other file goes by the editor's URI
            lsp.open(&geo_uri, &on_disk(geo));
            assert_eq!(lsp.diagnostics_for(&geo_uri), Vec::<Value>::new());
            let id = lsp.request("textDocument/definition", at("twice"));
            let r = lsp.response(id, &mut notes);
            assert_eq!(r["result"]["uri"].as_str(), Some(geo_uri.as_str()), "{}", r);
            lsp.stop();
        }

        // the formatter, on the file and on the buffer
        let messy = good.replace("var n: int = 21", "var n : int=21");
        let file = dir.join("main.pat");
        let formatted = good.replace('\n', if cfg!(windows) { ends } else { "\n" });
        std::fs::write(&file, on_disk(&messy)).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_patfmt")).arg("-w").arg(&file).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), formatted);
        let mut child = Command::new(env!("CARGO_BIN_EXE_patfmt")).arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(on_disk(&messy).as_bytes()).unwrap();
        assert_eq!(String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap(), formatted);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
