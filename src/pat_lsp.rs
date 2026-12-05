//! `pat-lsp` — the pat language server (Language Server Protocol over
//! stdio): diagnostics on every edit, hover, go-to-definition,
//! completion, rename; edits arrive incrementally. The
//! analysis is `patc::lsp`; this file is the protocol plumbing.
//!
//! Each open document is analyzed as the entry of a program (its
//! imports resolve from its directory or an ancestor); the editor's
//! buffers override the files on disk.

use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::Notification as _;
use lsp_types::request::Request as _;
use lsp_types::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

fn main() {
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
    let mut server = Server { docs: HashMap::new(), published: HashMap::new(), last_good: HashMap::new() };
    for msg in &connection.receiver {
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
    /// per entry: the files diagnostics were published for (cleared
    /// on the next analysis)
    published: HashMap<PathBuf, HashSet<PathBuf>>,
    /// per document: its last analysis that resolved (completion uses it
    /// while the buffer does not parse)
    last_good: HashMap<PathBuf, patc::lsp::Analysis>,
}

fn path_of(uri: &Url) -> Option<PathBuf> {
    uri.to_file_path().ok()
}

fn url_of(path: &Path) -> Option<Url> {
    Url::from_file_path(path.canonicalize().unwrap_or_else(|_| path.to_path_buf())).ok()
}

fn range_of(line: usize, col: usize, len: usize) -> Range {
    let l = line.saturating_sub(1) as u32;
    let c = col.saturating_sub(1) as u32;
    Range { start: Position { line: l, character: c }, end: Position { line: l, character: c + len.max(1) as u32 } }
}

impl Server {
    fn reader(&self) -> impl Fn(&Path) -> Option<String> + '_ {
        move |p: &Path| {
            let want = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            self.docs.iter().find(|(k, _)| k.canonicalize().unwrap_or_else(|_| (*k).clone()) == want).map(|(_, t)| t.clone())
        }
    }

    fn analyze(&self, entry: &Path) -> patc::lsp::Analysis {
        let read = self.reader();
        patc::lsp::analyze(entry, &read)
    }

    /// Analyze `entry` and build the publishDiagnostics notifications:
    /// one per file of the program (files that had diagnostics last
    /// time and have none now get an empty list).
    fn diagnostics(&mut self, entry: &Path) -> Vec<Notification> {
        let a = self.analyze(entry);
        let mut by_file: HashMap<PathBuf, Vec<Diagnostic>> = HashMap::new();
        if let Some(p) = &a.program {
            for m in &p.modules {
                by_file.entry(m.path.canonicalize().unwrap_or_else(|_| m.path.clone())).or_default();
            }
        }
        by_file.entry(entry.canonicalize().unwrap_or_else(|_| entry.to_path_buf())).or_default();
        for d in &a.diagnostics {
            let key = d.path.canonicalize().unwrap_or_else(|_| d.path.clone());
            by_file.entry(key).or_default().push(Diagnostic {
                range: range_of(d.line, d.col, d.len),
                severity: Some(match d.level {
                    patc::lsp::Level::Error => DiagnosticSeverity::ERROR,
                    patc::lsp::Level::Warning => DiagnosticSeverity::WARNING,
                }),
                source: Some("patc".to_string()),
                message: d.message.clone(),
                ..Default::default()
            });
        }
        let entry_key = entry.canonicalize().unwrap_or_else(|_| entry.to_path_buf());
        let previous = self.published.remove(&entry_key).unwrap_or_default();
        for old in previous {
            by_file.entry(old).or_default();
        }
        self.published.insert(entry_key, by_file.keys().cloned().collect());
        let mut out = Vec::new();
        for (path, diags) in by_file {
            if let Some(uri) = url_of(&path) {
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
                        self.docs.insert(path.clone(), p.text_document.text);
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
                        return self.diagnostics(&path);
                    }
                }
            }
            notification::DidSaveTextDocument::METHOD => {
                if let Ok(p) = serde_json::from_value::<DidSaveTextDocumentParams>(n.params) {
                    if let Some(path) = path_of(&p.text_document.uri) {
                        return self.diagnostics(&path);
                    }
                }
            }
            notification::DidCloseTextDocument::METHOD => {
                if let Ok(p) = serde_json::from_value::<DidCloseTextDocumentParams>(n.params) {
                    if let Some(path) = path_of(&p.text_document.uri) {
                        self.docs.remove(&path);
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
                    let pos = patc::lsp::Pos { line: tdp.position.line as usize, character: tdp.position.character as usize };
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
                    let pos = patc::lsp::Pos { line: tdp.position.line as usize, character: tdp.position.character as usize };
                    let loc = patc::lsp::definition(&a, &path, pos)?;
                    let uri = url_of(&loc.path)?;
                    Some(GotoDefinitionResponse::Scalar(Location { uri, range: range_of(loc.line, loc.col, loc.len) }))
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
                        let pos = patc::lsp::Pos { line: tdp.position.line as usize, character: tdp.position.character as usize };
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
                let pos = patc::lsp::Pos { line: tdp.position.line as usize, character: tdp.position.character as usize };
                match patc::lsp::rename(&a, &path, pos, &p.new_name) {
                    Ok(edits) => {
                        let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
                        for e in edits {
                            if let Some(uri) = url_of(&e.path) {
                                changes.entry(uri).or_default().push(TextEdit {
                                    range: range_of(e.line, e.col, e.len),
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
