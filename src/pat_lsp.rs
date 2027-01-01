//! `pat-lsp` — the pat language server (Language Server Protocol over
//! stdio): diagnostics on every edit, hover, go-to-definition,
//! completion, rename; edits arrive incrementally. The
//! analysis is `patc::lsp`; this file is the protocol plumbing.
//!
//! Each open document is analyzed as the entry of a program (its
//! imports resolve from its directory or an ancestor); the editor's
//! buffers override the files on disk.
//!
//! - Each analysis runs on a thread of its own with a stack of
//!   ANALYSIS_STACK; a panic in it is one diagnostic on the file, and
//!   the server goes on.
//! - Edits are analysed once they stop for DEBOUNCE; the requests reuse
//!   the analysis of the documents as they are, when there is one.
//! - A document above MAX_FILE bytes is not analysed: one diagnostic
//!   says so.
//! - `PAT_LSP_LOG=1` writes a line to stderr for each analysis.

use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::Notification as _;
use lsp_types::request::Request as _;
use lsp_types::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The stack of an analysis's thread: the parser's nesting limit keeps
/// every stage well inside it.
const ANALYSIS_STACK: usize = 64 << 20;
/// The quiet time after an edit before the document is analysed.
const DEBOUNCE: Duration = Duration::from_millis(150);
/// The largest document analysed, in bytes (2 MiB).
const MAX_FILE: usize = 2 << 20;

fn main() {
    if std::env::args().nth(1).is_some_and(|a| a == "--version") {
        println!("{}", patc::version_line("pat-lsp"));
        return;
    }
    let (connection, io_threads) = Connection::stdio();
    let caps = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::INCREMENTAL)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".to_string()]),
            ..Default::default()
        }),
        rename_provider: Some(OneOf::Left(true)),
        ..Default::default()
    };
    let caps_json = serde_json::to_value(caps).unwrap();
    let init = match connection.initialize(caps_json) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("pat-lsp: initialize failed: {}", e);
            return;
        }
    };
    let _ = init;
    let mut server = Server {
        docs: HashMap::new(),
        uris: HashMap::new(),
        published: HashMap::new(),
        last_good: HashMap::new(),
        generation: 0,
        cache: HashMap::new(),
        pending: HashMap::new(),
        analyses: 0,
        log: std::env::var_os("PAT_LSP_LOG").is_some_and(|v| v == "1"),
    };
    loop {
        // the next message, or the end of the quiet time of an edit
        let next = match server.pending.values().min() {
            Some(due) => connection.receiver.recv_timeout(due.saturating_duration_since(Instant::now())).map_err(|e| e.is_timeout()),
            None => connection.receiver.recv().map_err(|_| false),
        };
        let msg = match next {
            Ok(m) => m,
            Err(true) => {
                for out in server.analyse_due() {
                    let _ = connection.sender.send(Message::Notification(out));
                }
                continue;
            }
            Err(false) => break,
        };
        match msg {
            Message::Request(req) => {
                if connection.handle_shutdown(&req).unwrap_or(true) {
                    break;
                }
                let resp = server.request(req);
                let _ = connection.sender.send(Message::Response(resp));
            }
            Message::Notification(n) => {
                for out in server.notification(n) {
                    let _ = connection.sender.send(Message::Notification(out));
                }
            }
            Message::Response(_) => {}
        }
    }
    // the writer thread ends when the connection (its channel) is
    // dropped: drop it before joining the I/O threads
    drop(connection);
    let _ = io_threads.join();
}

struct Server {
    /// open documents: path → text
    docs: HashMap<PathBuf, String>,
    /// the URI the editor gave each open document, by its canonical path
    /// (Windows only: one file has several, `file:///C:/a` and
    /// `file:///c%3A/a`, and the editor knows its own)
    uris: HashMap<PathBuf, Url>,
    /// per entry: the files diagnostics were published for (cleared
    /// on the next analysis)
    published: HashMap<PathBuf, HashSet<PathBuf>>,
    /// per document: its last analysis that resolved (completion uses it
    /// while the buffer does not parse)
    last_good: HashMap<PathBuf, Rc<patc::lsp::Analysis>>,
    /// counts the changes to the open documents: an analysis made at the
    /// current generation is current
    generation: u64,
    /// per entry: its latest analysis and the generation it was made at
    cache: HashMap<PathBuf, (u64, Rc<patc::lsp::Analysis>)>,
    /// edited documents not analysed yet: when their quiet time ends
    pending: HashMap<PathBuf, Instant>,
    /// the analyses made (the PAT_LSP_LOG lines number them)
    analyses: u64,
    log: bool,
}

/// One error diagnostic at the start of `path`.
fn one_diagnostic(path: &Path, message: String) -> patc::lsp::Analysis {
    let d = patc::lsp::Diag { path: path.to_path_buf(), line: 1, col: 1, len: 1, level: patc::lsp::Level::Error, message };
    patc::lsp::Analysis { diagnostics: vec![d], program: None, hir: None, types: vec![] }
}

/// The text of a panic's payload.
fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "a panic".to_string()
    }
}

#[cfg(unix)]
fn path_of(uri: &Url) -> Option<PathBuf> {
    uri.to_file_path().ok()
}

#[cfg(unix)]
fn url_of(path: &Path) -> Option<Url> {
    Url::from_file_path(patc::paths::canonical_or_same(path)).ok()
}

#[cfg(windows)]
fn path_of(uri: &Url) -> Option<PathBuf> {
    patc::paths::windows_path_of_uri(uri.as_str()).map(PathBuf::from)
}

#[cfg(windows)]
fn url_of(path: &Path) -> Option<Url> {
    Url::parse(&patc::paths::uri_of_windows_path(patc::paths::canonical_or_same(path).to_str()?)?).ok()
}

/// A 1-based line, a 1-based column and a length, in characters, as the
/// protocol's range on the text (UTF-16 code units).
fn range_of(text: &str, line: usize, col: usize, len: usize) -> Range {
    let l = line.saturating_sub(1);
    let c = col.saturating_sub(1);
    let start = patc::lsp::utf16_col(text, l, c) as u32;
    let end = patc::lsp::utf16_col(text, l, c + len.max(1)) as u32;
    Range { start: Position { line: l as u32, character: start }, end: Position { line: l as u32, character: end } }
}

/// The protocol's position on the text (UTF-16 code units) as pat's
/// (characters).
fn pos_of(text: &str, p: Position) -> patc::lsp::Pos {
    patc::lsp::Pos { line: p.line as usize, character: patc::lsp::char_col(text, p.line as usize, p.character as usize) }
}

/// The editor's buffers as a reader: a file's text when it is open.
fn reader(docs: &HashMap<PathBuf, String>) -> impl Fn(&Path) -> Option<String> + '_ {
    move |p: &Path| {
        let want = patc::paths::canonical_or_same(p);
        docs.iter().find(|(k, _)| patc::paths::canonical_or_same(k) == want).map(|(_, t)| t.clone())
    }
}

impl Server {
    /// A file's URI: the editor's own when the document is open.
    fn url_of(&self, path: &Path) -> Option<Url> {
        self.uris.get(&patc::paths::canonical_or_same(path)).cloned().or_else(|| url_of(path))
    }

    /// A file's text: the editor's buffer when it is open, else the
    /// file's.
    fn text_of(&self, path: &Path) -> String {
        reader(&self.docs)(path).or_else(|| std::fs::read_to_string(path).ok()).unwrap_or_default()
    }

    /// The analysis of `entry` with the documents as they are: the
    /// cached one when nothing changed since it was made.
    fn analyze(&mut self, entry: &Path) -> Rc<patc::lsp::Analysis> {
        if let Some((generation, a)) = self.cache.get(entry) {
            if *generation == self.generation {
                return a.clone();
            }
        }
        let a = Rc::new(self.analyze_now(entry));
        self.cache.insert(entry.to_path_buf(), (self.generation, a.clone()));
        a
    }

    /// Analyze `entry` on a thread of ANALYSIS_STACK: a document above
    /// MAX_FILE is not analysed, and a panic is a diagnostic.
    fn analyze_now(&mut self, entry: &Path) -> patc::lsp::Analysis {
        let size = match self.docs.get(entry) {
            Some(text) => text.len(),
            None => std::fs::metadata(entry).map(|m| m.len() as usize).unwrap_or(0),
        };
        if size > MAX_FILE {
            return one_diagnostic(
                entry,
                format!("this file is {} bytes: pat-lsp analyses files up to 2 MiB ({} bytes), so it is not checked here (run `pat check`)", size, MAX_FILE),
            );
        }
        self.analyses += 1;
        if self.log {
            eprintln!("pat-lsp: analysis {} of {}", self.analyses, entry.display());
        }
        let docs = &self.docs;
        let run = std::thread::scope(|s| {
            let worker = std::thread::Builder::new()
                .name("analysis".to_string())
                .stack_size(ANALYSIS_STACK)
                .spawn_scoped(s, move || patc::lsp::analyze(entry, &reader(docs)));
            match worker {
                Ok(h) => h.join().map_err(|p| format!("pat-lsp's analysis of this file failed ({}): please report it", panic_text(&*p))),
                Err(e) => Err(format!("pat-lsp cannot start an analysis: {}", e)),
            }
        });
        run.unwrap_or_else(|message| one_diagnostic(entry, message))
    }

    /// A text change to an open document: its analyses are stale.
    fn changed(&mut self) {
        self.generation += 1;
    }

    /// Analyze the edited documents whose quiet time has ended, and
    /// publish their diagnostics.
    fn analyse_due(&mut self) -> Vec<Notification> {
        let now = Instant::now();
        let due: Vec<PathBuf> = self.pending.iter().filter(|(_, t)| **t <= now).map(|(p, _)| p.clone()).collect();
        let mut out = Vec::new();
        for p in due {
            self.pending.remove(&p);
            out.extend(self.diagnostics(&p));
        }
        out
    }

    /// Analyze `entry` and build the publishDiagnostics notifications:
    /// one per file of the program (files that had diagnostics last
    /// time and have none now get an empty list).
    fn diagnostics(&mut self, entry: &Path) -> Vec<Notification> {
        let a = self.analyze(entry);
        let mut by_file: HashMap<PathBuf, Vec<Diagnostic>> = HashMap::new();
        if let Some(p) = &a.program {
            for m in &p.modules {
                by_file.entry(patc::paths::canonical_or_same(&m.path)).or_default();
            }
        }
        by_file.entry(patc::paths::canonical_or_same(entry)).or_default();
        let mut texts: HashMap<PathBuf, String> = HashMap::new();
        for d in &a.diagnostics {
            let key = patc::paths::canonical_or_same(&d.path);
            let text = texts.entry(key.clone()).or_insert_with(|| self.text_of(&d.path));
            let range = range_of(text, d.line, d.col, d.len);
            by_file.entry(key).or_default().push(Diagnostic {
                range,
                severity: Some(match d.level {
                    patc::lsp::Level::Error => DiagnosticSeverity::ERROR,
                    patc::lsp::Level::Warning => DiagnosticSeverity::WARNING,
                }),
                source: Some("patc".to_string()),
                message: d.message.clone(),
                ..Default::default()
            });
        }
        let entry_key = patc::paths::canonical_or_same(entry);
        let previous = self.published.remove(&entry_key).unwrap_or_default();
        for old in previous {
            by_file.entry(old).or_default();
        }
        self.published.insert(entry_key, by_file.keys().cloned().collect());
        let mut out = Vec::new();
        for (path, diags) in by_file {
            if let Some(uri) = self.url_of(&path) {
                let params = PublishDiagnosticsParams { uri, diagnostics: diags, version: None };
                out.push(Notification::new(notification::PublishDiagnostics::METHOD.to_string(), params));
            }
        }
        out
    }

    fn notification(&mut self, n: Notification) -> Vec<Notification> {
        match n.method.as_str() {
            notification::DidOpenTextDocument::METHOD => {
                if let Ok(p) = serde_json::from_value::<DidOpenTextDocumentParams>(n.params) {
                    if let Some(path) = path_of(&p.text_document.uri) {
                        if cfg!(windows) {
                            self.uris.insert(patc::paths::canonical_or_same(&path), p.text_document.uri);
                        }
                        self.docs.insert(path.clone(), p.text_document.text);
                        self.changed();
                        self.pending.remove(&path);
                        return self.diagnostics(&path);
                    }
                }
            }
            notification::DidChangeTextDocument::METHOD => {
                if let Ok(p) = serde_json::from_value::<DidChangeTextDocumentParams>(n.params) {
                    if let Some(path) = path_of(&p.text_document.uri) {
                        // each change: a range edit, or the whole text
                        for change in p.content_changes {
                            let text = match change.range {
                                Some(r) => {
                                    let doc = self.docs.get(&path).cloned().unwrap_or_default();
                                    let pos = |p: Position| patc::lsp::Pos { line: p.line as usize, character: p.character as usize };
                                    patc::lsp::apply_change(&doc, pos(r.start), pos(r.end), &change.text)
                                }
                                None => change.text,
                            };
                            self.docs.insert(path.clone(), text);
                        }
                        // analysed once the edits stop for DEBOUNCE
                        self.changed();
                        self.pending.insert(path, Instant::now() + DEBOUNCE);
                    }
                }
            }
            notification::DidSaveTextDocument::METHOD => {
                if let Ok(p) = serde_json::from_value::<DidSaveTextDocumentParams>(n.params) {
                    if let Some(path) = path_of(&p.text_document.uri) {
                        // the files on disk may have changed too
                        self.changed();
                        self.pending.remove(&path);
                        return self.diagnostics(&path);
                    }
                }
            }
            notification::DidCloseTextDocument::METHOD => {
                if let Ok(p) = serde_json::from_value::<DidCloseTextDocumentParams>(n.params) {
                    if let Some(path) = path_of(&p.text_document.uri) {
                        self.docs.remove(&path);
                        self.uris.remove(&patc::paths::canonical_or_same(&path));
                        self.changed();
                        self.pending.remove(&path);
                        self.cache.remove(&path);
                        self.last_good.remove(&path);
                    }
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn request(&mut self, req: Request) -> Response {
        let id: RequestId = req.id.clone();
        match req.method.as_str() {
            request::HoverRequest::METHOD => {
                let p: HoverParams = match serde_json::from_value(req.params) {
                    Ok(p) => p,
                    Err(e) => return Response::new_err(id, -32602, e.to_string()),
                };
                let tdp = p.text_document_position_params;
                let result = path_of(&tdp.text_document.uri).and_then(|path| {
                    let a = self.analyze(&path);
                    let pos = pos_of(&self.text_of(&path), tdp.position);
                    patc::lsp::hover(&a, &path, pos).map(|md| Hover {
                        contents: HoverContents::Markup(MarkupContent { kind: MarkupKind::Markdown, value: md }),
                        range: None,
                    })
                });
                Response::new_ok(id, result)
            }
            request::GotoDefinition::METHOD => {
                let p: GotoDefinitionParams = match serde_json::from_value(req.params) {
                    Ok(p) => p,
                    Err(e) => return Response::new_err(id, -32602, e.to_string()),
                };
                let tdp = p.text_document_position_params;
                let result = path_of(&tdp.text_document.uri).and_then(|path| {
                    let a = self.analyze(&path);
                    let pos = pos_of(&self.text_of(&path), tdp.position);
                    let loc = patc::lsp::definition(&a, &path, pos)?;
                    let uri = self.url_of(&loc.path)?;
                    let range = range_of(&self.text_of(&loc.path), loc.line, loc.col, loc.len);
                    Some(GotoDefinitionResponse::Scalar(Location { uri, range }))
                });
                Response::new_ok(id, result)
            }
            request::Completion::METHOD => {
                let p: CompletionParams = match serde_json::from_value(req.params) {
                    Ok(p) => p,
                    Err(e) => return Response::new_err(id, -32602, e.to_string()),
                };
                let tdp = p.text_document_position;
                let items: Vec<CompletionItem> = path_of(&tdp.text_document.uri)
                    .map(|path| {
                        let fresh = self.analyze(&path);
                        if fresh.hir.is_some() {
                            self.last_good.insert(path.clone(), fresh);
                        }
                        let src = self.docs.get(&path).cloned().unwrap_or_default();
                        let pos = pos_of(&self.text_of(&path), tdp.position);
                        let a = match self.last_good.get(&path) {
                            Some(a) => a,
                            None => return Vec::new(),
                        };
                        patc::lsp::completion(a, &path, &src, pos)
                            .into_iter()
                            .map(|c| CompletionItem {
                                label: c.label,
                                kind: Some(match c.kind {
                                    patc::lsp::CompletionKind::Keyword => CompletionItemKind::KEYWORD,
                                    patc::lsp::CompletionKind::Function => CompletionItemKind::FUNCTION,
                                    patc::lsp::CompletionKind::Class => CompletionItemKind::CLASS,
                                    patc::lsp::CompletionKind::Variable => CompletionItemKind::VARIABLE,
                                    patc::lsp::CompletionKind::Field => CompletionItemKind::FIELD,
                                    patc::lsp::CompletionKind::Method => CompletionItemKind::METHOD,
                                }),
                                detail: if c.detail.is_empty() { None } else { Some(c.detail) },
                                ..Default::default()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Response::new_ok(id, CompletionResponse::Array(items))
            }
            request::Rename::METHOD => {
                let p: RenameParams = match serde_json::from_value(req.params) {
                    Ok(p) => p,
                    Err(e) => return Response::new_err(id, -32602, e.to_string()),
                };
                let tdp = p.text_document_position;
                let Some(path) = path_of(&tdp.text_document.uri) else {
                    return Response::new_err(id, -32602, "not a file".to_string());
                };
                let a = self.analyze(&path);
                let pos = pos_of(&self.text_of(&path), tdp.position);
                match patc::lsp::rename(&a, &path, pos, &p.new_name) {
                    Ok(edits) => {
                        let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
                        for e in edits {
                            if let Some(uri) = self.url_of(&e.path) {
                                let range = range_of(&self.text_of(&e.path), e.line, e.col, e.len);
                                changes.entry(uri).or_default().push(TextEdit {
                                    range,
                                    new_text: p.new_name.clone(),
                                });
                            }
                        }
                        Response::new_ok(id, WorkspaceEdit { changes: Some(changes), ..Default::default() })
                    }
                    Err(msg) => Response::new_err(id, -32602, msg),
                }
            }
            _ => Response::new_err(id, -32601, format!("unsupported request {}", req.method)),
        }
    }
}
