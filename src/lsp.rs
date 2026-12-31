//! The language server's analysis (the protocol plumbing is in the
//! `pat-lsp` binary): a program is loaded from an entry file with the
//! editor's buffers overriding the disk, linted, linked and checked;
//! the diagnostics, the hover text (a name's type, a function's
//! signature and docstring summary) and the definition sites come from
//! the loaded program, the linked HIR and the checker's name types.

use crate::ast::{Param, ParamKind, Stmt, StmtKind, TypeExpr};
use crate::hir::{HirFunc, HirModule, HirStmt, HirStmtKind};
use crate::lexer::{Span, TokenKind};
use crate::modules::{self, Program, Reader};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

/// A diagnostic in a file: 1-based line and column, a length in
/// characters (at least 1).
#[derive(Debug, Clone)]
pub struct Diag {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub level: Level,
    pub message: String,
}

/// The result of analyzing an entry file.
pub struct Analysis {
    pub diagnostics: Vec<Diag>,
    pub program: Option<Program>,
    pub hir: Option<HirModule>,
    /// the checker's name types: (span, type text)
    pub types: Vec<(Span, String)>,
}

/// A source position: 0-based line and character (the protocol's).
#[derive(Debug, Clone, Copy)]
pub struct Pos {
    pub line: usize,
    pub character: usize,
}

/// A location: a file, 1-based line and column, a length in characters.
#[derive(Debug, Clone)]
pub struct Loc {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub len: usize,
}

/// A diagnostic placed on a line: when its message names something in
/// backticks that appears on that line, point at that name.
fn refine(mut d: Diag, program_src: Option<&str>) -> Diag {
    let Some(src) = program_src else { return d };
    let Some(line_text) = src.lines().nth(d.line.saturating_sub(1)) else { return d };
    let mut names = d.message.split('`').skip(1).step_by(2);
    while let Some(name) = names.next() {
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        // the whole word only
        let mut from = 0;
        while let Some(i) = line_text[from..].find(name) {
            let at = from + i;
            let before_ok = at == 0 || !line_text[..at].chars().last().map_or(false, |c| c.is_alphanumeric() || c == '_');
            let after = &line_text[at + name.len()..];
            let after_ok = after.chars().next().map_or(true, |c| !(c.is_alphanumeric() || c == '_'));
            if before_ok && after_ok {
                d.col = line_text[..at].chars().count() + 1;
                d.len = name.chars().count();
                return d;
            }
            from = at + name.len();
        }
    }
    d
}

fn span_len(src: &str, sp: Span) -> usize {
    let end = sp.end.min(src.len()).max(sp.start);
    src.get(sp.start..end).map(|s| s.chars().count()).unwrap_or(0).max(1)
}

/// Analyze the program whose entry is `entry`.
pub fn analyze(entry: &Path, read: Reader) -> Analysis {
    let mut diagnostics = Vec::new();
    let program = match modules::load_program_auto(entry, read) {
        Ok(p) => p,
        Err(e) => {
            let src = read(&e.path).or_else(|| std::fs::read_to_string(&e.path).ok());
            let d = Diag {
                path: e.path.clone(),
                line: e.line.max(1),
                col: e.col.max(1),
                len: 1,
                level: Level::Error,
                message: e.message,
            };
            diagnostics.push(refine(d, src.as_deref()));
            return Analysis { diagnostics, program: None, hir: None, types: vec![] };
        }
    };
    for m in &program.modules {
        for d in crate::lint::check_module(&m.ast) {
            diagnostics.push(Diag {
                path: m.path.clone(),
                line: d.line.max(1),
                col: d.col.max(1),
                len: 1,
                level: match d.level {
                    crate::lint::Level::Error => Level::Error,
                    crate::lint::Level::Warning => Level::Warning,
                },
                message: d.message,
            });
        }
    }
    let linked = match modules::link(&program) {
        Ok(h) => h,
        Err(e) => {
            let src = program.modules.iter().find(|m| m.path == e.path).map(|m| m.src.as_str());
            let d = Diag {
                path: e.path.clone(),
                line: e.line.max(1),
                col: e.col.max(1),
                len: 1,
                level: Level::Error,
                message: e.message,
            };
            diagnostics.push(refine(d, src));
            return Analysis { diagnostics, program: Some(program), hir: None, types: vec![] };
        }
    };
    // the runtime library, as in `pat run` / `pat check`: the std modules
    // the program names are appended (their spans carry a library file
    // id), so `from std.plot import Figure` resolves
    let hir = match crate::codegen::with_runtime_library(&linked) {
        Ok(h) => h,
        Err(e) => {
            diagnostics.push(Diag { path: entry.to_path_buf(), line: 1, col: 1, len: 1, level: Level::Error, message: e });
            linked
        }
    };
    match crate::check::check_with_types(&hir).and_then(|types| crate::codegen::check_promises(&hir, None).map(|_| types)) {
        Ok(types) => Analysis { diagnostics, program: Some(program), hir: Some(hir), types },
        Err(e) => {
            let (path, len) = match crate::codegen::library_index_of_file(e.span.file) {
                Some(i) => (crate::codegen::runtime_source_path(i), span_len(crate::codegen::RUNTIME_LIBRARY[i].1, e.span)),
                None => match program.modules.get(e.span.file) {
                    Some(m) => (m.path.clone(), span_len(&m.src, e.span)),
                    None => (entry.to_path_buf(), 1),
                },
            };
            diagnostics.push(Diag {
                path,
                line: e.span.line.max(1),
                col: e.span.col.max(1),
                len,
                level: Level::Error,
                message: e.message,
            });
            Analysis { diagnostics, program: Some(program), hir: Some(hir), types: vec![] }
        }
    }
}

/// The identifier at a position of a source text: (name, span, preceded
/// by a dot).
pub fn identifier_at(src: &str, pos: Pos) -> Option<(String, Span, bool)> {
    let tokens = crate::lexer::lex(src).ok()?;
    let line = pos.line + 1;
    for (i, t) in tokens.iter().enumerate() {
        if t.span.line != line {
            continue;
        }
        if let TokenKind::Ident(name) = &t.kind {
            let start = t.span.col - 1;
            let len = name.chars().count();
            if pos.character >= start && pos.character < start + len {
                let after_dot = i > 0 && matches!(tokens[i - 1].kind, TokenKind::Dot);
                return Some((name.clone(), t.span, after_dot));
            }
        }
    }
    None
}

fn type_text(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Constrained { base, constraints } => {
            format!("{}[{}]", type_text(base), constraints.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join(", "))
        }
        TypeExpr::Name(n) => n.clone(),
        TypeExpr::Const(v) => v.to_string(),
        TypeExpr::Expr(e) => crate::ast::const_text(e),
        TypeExpr::Generic { name, args } => {
            format!("{}[{}]", name, args.iter().map(type_text).collect::<Vec<_>>().join(", "))
        }
        TypeExpr::Ref(i) => format!("ref {}", type_text(i)),
        TypeExpr::MutRef(i) => format!("var {}", type_text(i)),
        TypeExpr::Own(i) => format!("own {}", type_text(i)),
        TypeExpr::Tuple(e) => format!("({})", e.iter().map(type_text).collect::<Vec<_>>().join(", ")),
        TypeExpr::Function { params, throws, ret } => {
            let mut t = format!("fn({})", params.iter().map(type_text).collect::<Vec<_>>().join(", "));
            if !throws.is_empty() {
                t.push_str(&format!(" throws {}", throws.iter().map(type_text).collect::<Vec<_>>().join(", ")));
            }
            if let Some(r) = ret {
                t.push_str(&format!(" -> {}", type_text(r)));
            }
            t
        }
    }
}

fn params_text(params: &[Param]) -> String {
    params
        .iter()
        .map(|p| match &p.kind {
            ParamKind::SelfRef => "self".to_string(),
            ParamKind::SelfMut => "var self".to_string(),
            ParamKind::SelfOwn => "own self".to_string(),
            ParamKind::Normal { name, ty, .. } => match ty {
                Some(t) => format!("{}: {}", name, type_text(t)),
                None => name.clone(),
            },
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `def name(params) -> ret throws E`
pub fn signature(f: &HirFunc) -> String {
    let mut s = format!("{}def {}({})", if f.is_async { "async " } else { "" }, f.name, params_text(&f.params));
    if let Some(r) = &f.ret {
        s.push_str(&format!(" -> {}", type_text(r)));
    }
    if !f.throws.is_empty() {
        s.push_str(&format!(" throws {}", f.throws.iter().map(type_text).collect::<Vec<_>>().join(", ")));
    }
    s
}

fn summary(doc: &Option<String>) -> String {
    doc.as_deref().unwrap_or("").lines().next().unwrap_or("").trim().to_string()
}

fn hover_md(code: &str, doc: &str) -> String {
    if doc.is_empty() {
        format!("```pat\n{}\n```", code)
    } else {
        format!("```pat\n{}\n```\n\n{}", code, doc)
    }
}

/// A program-level item named `name`: (hover text, definition span).
fn item_named(hir: &HirModule, name: &str) -> Option<(String, Span)> {
    for s in &hir.stmts {
        match &s.kind {
            HirStmtKind::FuncDef(f) if f.name == name => return Some((hover_md(&signature(f), &summary(&f.doc)), s.span)),
            HirStmtKind::ClassDef(c) if c.name == name => {
                let fields = c.fields.iter().map(|f| format!("    {}: {}", f.name, type_text(&f.ty))).collect::<Vec<_>>().join("\n");
                let code = if fields.is_empty() { format!("class {}", c.name) } else { format!("class {}:\n{}", c.name, fields) };
                return Some((hover_md(&code, &summary(&c.doc)), s.span));
            }
            HirStmtKind::EnumDef(e) if e.name == name => {
                let vs = e.variants.iter().map(|v| v.name.clone()).collect::<Vec<_>>().join(" | ");
                return Some((hover_md(&format!("enum {}: {}", e.name, vs), &summary(&e.doc)), s.span));
            }
            HirStmtKind::EnumDef(e) if e.variants.iter().any(|v| v.name == name) => {
                return Some((hover_md(&format!("{}.{}", e.name, name), &summary(&e.doc)), s.span));
            }
            HirStmtKind::TraitDef(t) if t.name == name => return Some((hover_md(&format!("trait {}", t.name), &summary(&t.doc)), s.span)),
            HirStmtKind::Binding { name: n, .. } if n == name => return Some((format!("```pat\n{}\n```", name), s.span)),
            HirStmtKind::Extern { fns, .. } => {
                if let Some(f) = fns.iter().find(|f| f.name == name) {
                    let mut code = format!("extern \"C\" fn {}({})", f.name, params_text(&f.params));
                    if let Some(r) = &f.ret {
                        code.push_str(&format!(" -> {}", type_text(r)));
                    }
                    return Some((hover_md(&code, ""), s.span));
                }
            }
            _ => {}
        }
    }
    None
}

/// A method or field named `name` on any class or enum: (hover text,
/// definition span).
fn member_named(hir: &HirModule, name: &str) -> Option<(String, Span)> {
    for s in &hir.stmts {
        let (type_name, methods, fields, type_span) = match &s.kind {
            HirStmtKind::ClassDef(c) => (c.name.as_str(), &c.methods, Some(&c.fields), s.span),
            HirStmtKind::EnumDef(e) => (e.name.as_str(), &e.methods, None, s.span),
            _ => continue,
        };
        for m in methods {
            if let HirStmtKind::FuncDef(f) = &m.kind {
                if f.name == name {
                    return Some((hover_md(&format!("{}.{}", type_name, signature(f)), &summary(&f.doc)), m.span));
                }
            }
        }
        if let Some(fields) = fields {
            if let Some(f) = fields.iter().find(|f| f.name == name) {
                return Some((hover_md(&format!("{}.{}: {}", type_name, f.name, type_text(&f.ty)), ""), type_span));
            }
        }
    }
    None
}

/// The static method `q.name` (`C.make`, lifted to a module-level
/// function of that name): (hover text, definition span).
fn static_named(m: &modules::LoadedModule, hir: &HirModule, name: &str, qualifier: Option<&str>) -> Option<(String, Span)> {
    let q = qualifier?;
    let owner = linked_name(m, hir, q, None);
    item_named(hir, &format!("{}.{}", owner, name))
}

fn loc_of(program: &Program, sp: Span) -> Option<Loc> {
    // a runtime library file: its spans carry a library file id, and its
    // source is the library's (on disk when found, else materialized)
    if let Some(i) = crate::codegen::library_index_of_file(sp.file) {
        return Some(Loc {
            path: crate::codegen::runtime_source_path(i),
            line: sp.line,
            col: sp.col,
            len: span_len(crate::codegen::RUNTIME_LIBRARY[i].1, sp),
        });
    }
    let m = program.modules.get(sp.file)?;
    Some(Loc { path: m.path.clone(), line: sp.line, col: sp.col, len: span_len(&m.src, sp) })
}

/// The hover text for the identifier at `pos` in `file` (a module of
/// the analyzed program).
pub fn hover(a: &Analysis, file: &Path, pos: Pos) -> Option<String> {
    let program = a.program.as_ref()?;
    let (idx, m) = module_view(program, file)?;
    let (name, span, after_dot) = identifier_at(&m.src, pos)?;
    let hir = a.hir.as_ref()?;
    let item = linked_name(&m, hir, &name, qualifier_at(&m.src, pos).as_deref());
    // after a dot: a method or field; else (`geo.dot` on a module alias)
    // a program-level item
    if after_dot {
        // `C.make`: the static method, a module-level `C.make` (src/hir.rs)
        if let Some((text, _)) = static_named(&m, hir, &name, qualifier_at(&m.src, pos).as_deref()) {
            return Some(text);
        }
        if let Some((text, _)) = member_named(hir, &name) {
            return Some(text);
        }
        return item_named(hir, &item).map(|(text, sp)| as_declared(program, text, sp));
    }
    if let Some((text, sp)) = item_named(hir, &item) {
        return Some(as_declared(program, text, sp));
    }
    // a local or a parameter: the checker's type at this use
    let ty = a.types.iter().find(|(sp, _)| sp.file == idx && sp.start == span.start).map(|(_, t)| t.clone())?;
    Some(format!("```pat\n{}: {}\n```", name, in_terms_of(&m.key, &m.imports, &m.ast.stmts, &ty)))
}

/// The definition of the identifier at `pos` in `file`.
pub fn definition(a: &Analysis, file: &Path, pos: Pos) -> Option<Loc> {
    let program = a.program.as_ref()?;
    let (idx, m) = module_view(program, file)?;
    let (name, mut span, after_dot) = identifier_at(&m.src, pos)?;
    // the cursor's span is from a fresh lex (file 0): give it the
    // module's file id so it compares with the HIR's spans
    span.file = idx;
    let hir = a.hir.as_ref()?;
    let item = linked_name(&m, hir, &name, qualifier_at(&m.src, pos).as_deref());
    if after_dot {
        return static_named(&m, hir, &name, qualifier_at(&m.src, pos).as_deref())
            .or_else(|| member_named(hir, &name))
            .or_else(|| item_named(hir, &item))
            .and_then(|(_, sp)| loc_of(program, sp));
    }
    // a local: the nearest enclosing binding before the use
    if let Some(sp) = local_definition(hir, idx, span, &name) {
        return loc_of(program, sp);
    }
    item_named(hir, &item).and_then(|(_, sp)| loc_of(program, sp))
}

/// An item's hover text as its module writes it (`dot(a: Vec2, ...)`, not
/// `geo.dot(a: geo.Vec2, ...)`).
fn as_declared(program: &Program, text: String, def: Span) -> String {
    match crate::codegen::library_index_of_file(def.file) {
        // a std module spells its own names unqualified (it has no imports)
        Some(i) => in_terms_of(&crate::codegen::std_key(i), &Default::default(), &[], &text),
        None => match program.modules.get(def.file) {
            Some(m) => in_terms_of(&m.key, &m.imports, &m.ast.stmts, &text),
            None => text,
        },
    }
}

/// A type's text as module `key` spells it: a name linked under another
/// module's key through that module's alias for it (`geo.Vec2`), its own
/// names unqualified.
fn in_terms_of(key: &str, imports: &std::collections::HashMap<String, String>, stmts: &[Stmt], text: &str) -> String {
    let mut prefixes: Vec<(String, String)> = Vec::new();
    if !key.is_empty() {
        prefixes.push((format!("{}.", key), String::new()));
    }
    for s in stmts {
        if let StmtKind::Import { path, alias } = &s.kind {
            let bound = alias.clone().or_else(|| path.last().cloned()).unwrap_or_default();
            let written = path.join(".");
            let loaded = imports.get(&written).cloned().unwrap_or(written);
            prefixes.push((format!("{}.", loaded), format!("{}.", bound)));
        }
    }
    // the longest key first: `a.b.` before `b.`
    prefixes.sort_by(|x, y| y.0.len().cmp(&x.0.len()));
    let mut out = String::new();
    let mut rest = text;
    'scan: while !rest.is_empty() {
        let at_word = out.chars().last().map_or(true, |c| !(c.is_alphanumeric() || c == '_' || c == '.'));
        if at_word {
            for (from, to) in &prefixes {
                if let Some(r) = rest.strip_prefix(from.as_str()) {
                    out.push_str(to);
                    rest = r;
                    continue 'scan;
                }
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The identifier before the dot of `m.x` when `pos` is on `x`.
fn qualifier_at(src: &str, pos: Pos) -> Option<String> {
    let tokens = crate::lexer::lex(src).ok()?;
    let (_, span, after_dot) = identifier_at(src, pos)?;
    if !after_dot {
        return None;
    }
    let i = tokens.iter().position(|t| t.span.start == span.start)?;
    match &tokens.get(i.checked_sub(2)?)?.kind {
        TokenKind::Ident(q) => Some(q.clone()),
        _ => None,
    }
}

/// The name an identifier of module `m` links under (spec/modules.md):
/// `x` of `alias.x` is the aliased module's `x`, a name bound by `from k
/// import x [as y]` is `k`'s `x`, any other is the module's own; each is
/// qualified (`k.x`) when the program links it so.
fn linked_name(m: &modules::LoadedModule, hir: &HirModule, name: &str, qualifier: Option<&str>) -> String {
    let qualify = |key: &str, x: &str| {
        let q = format!("{}.{}", key, x);
        if !key.is_empty() && item_named(hir, &q).is_some() {
            q
        } else {
            x.to_string()
        }
    };
    for s in &m.ast.stmts {
        match (&s.kind, qualifier) {
            (StmtKind::Import { path, alias }, Some(q)) if alias.as_deref().or(path.last().map(|p| p.as_str())) == Some(q) => {
                return qualify(&m.import_key(&path.join(".")), name);
            }
            (StmtKind::ImportFrom { path, names }, None) => {
                if let Some(n) = names.iter().find(|n| n.alias.as_deref().unwrap_or(&n.name) == name) {
                    // a std name imported without an alias yields to the
                    // module's own definition of the same name
                    if path.first().map(|p| p.as_str()) == Some("std")
                        && n.alias.is_none()
                        && modules::exports_of(&m.ast).contains(&n.name)
                    {
                        return qualify(&m.key, &n.name);
                    }
                    return qualify(&m.import_key(&path.join(".")), &n.name);
                }
            }
            _ => {}
        }
    }
    qualify(&m.key, name)
}

fn module_of<'a>(program: &'a Program, file: &Path) -> Option<(usize, &'a modules::LoadedModule)> {
    let want = crate::paths::canonical_or_same(file);
    program
        .modules
        .iter()
        .enumerate()
        .find(|(_, m)| crate::paths::canonical_or_same(&m.path) == want)
}

/// The runtime library's file `i` as a loaded module (keyed `std.<stem>`),
/// parsed from its source — for a std file opened in the editor.
fn library_module(i: usize, path: &Path) -> Option<modules::LoadedModule> {
    let (_, src) = crate::codegen::RUNTIME_LIBRARY[i];
    let tokens = crate::lexer::lex_file(src, crate::codegen::library_file_id(i)).ok()?;
    let ast = crate::parser::parse(tokens).ok()?;
    Some(modules::LoadedModule {
        path: path.to_path_buf(),
        key: crate::codegen::std_key(i),
        imports: Default::default(),
        ast,
        src: src.to_string(),
    })
}

/// The module `file` opens: a loaded user module, else a runtime library
/// file whose on-disk source is `file` — its file id and the module.
fn module_view<'a>(program: &'a Program, file: &Path) -> Option<(usize, std::borrow::Cow<'a, modules::LoadedModule>)> {
    if let Some((i, m)) = module_of(program, file) {
        return Some((i, std::borrow::Cow::Borrowed(m)));
    }
    let want = crate::paths::canonical_or_same(file);
    for i in 0..crate::codegen::RUNTIME_LIBRARY.len() {
        let p = crate::codegen::runtime_source_path(i);
        if p == file || crate::paths::canonical_or_same(&p) == want {
            let m = library_module(i, file)?;
            return Some((crate::codegen::library_file_id(i), std::borrow::Cow::Owned(m)));
        }
    }
    None
}

/// Is `pos` (a span) at or after `s`? Spans are compared by line, then
/// column, within one file.
fn before_or_at(s: Span, pos: Span) -> bool {
    s.file == pos.file && (s.line < pos.line || (s.line == pos.line && s.col <= pos.col))
}

/// The binding of `name` visible at `use_span`: the last definition
/// (a binding, a loop target, a `with` item, a handler name, a
/// parameter) before the use in the enclosing function / blocks.
fn local_definition(hir: &HirModule, file: usize, use_span: Span, name: &str) -> Option<Span> {
    fn walk(stmts: &[HirStmt], use_span: Span, name: &str, found: &mut Option<Span>) {
        for (i, s) in stmts.iter().enumerate() {
            if !before_or_at(s.span, use_span) {
                break;
            }
            let next_starts_after = stmts.get(i + 1).map(|n| !before_or_at(n.span, use_span)).unwrap_or(true);
            match &s.kind {
                HirStmtKind::FuncDef(f) => {
                    if next_starts_after {
                        // the use is inside this function: params first
                        let mut inner = None;
                        if f.params.iter().any(|p| matches!(&p.kind, ParamKind::Normal { name: n, .. } if n == name)) {
                            inner = Some(s.span);
                        }
                        walk(&f.body, use_span, name, &mut inner);
                        if inner.is_some() {
                            *found = inner;
                        }
                    }
                }
                HirStmtKind::ClassDef(c) => {
                    if next_starts_after {
                        walk(&c.methods, use_span, name, found);
                    }
                }
                HirStmtKind::EnumDef(e) => {
                    if next_starts_after {
                        walk(&e.methods, use_span, name, found);
                    }
                }
                HirStmtKind::Binding { name: n, .. } if n == name => {
                    if s.span.start != use_span.start {
                        *found = Some(s.span);
                    }
                }
                HirStmtKind::For { targets, body, .. } => {
                    if next_starts_after {
                        if targets.iter().any(|t| t == name) {
                            *found = Some(s.span);
                        }
                        walk(body, use_span, name, found);
                    }
                }
                HirStmtKind::While { body, .. } | HirStmtKind::Unsafe { body } => {
                    if next_starts_after {
                        walk(body, use_span, name, found);
                    }
                }
                HirStmtKind::If { body, elifs, orelse, .. } => {
                    if next_starts_after {
                        walk(body, use_span, name, found);
                        for (_, b) in elifs {
                            walk(b, use_span, name, found);
                        }
                        if let Some(b) = orelse {
                            walk(b, use_span, name, found);
                        }
                    }
                }
                HirStmtKind::Try { body, handlers, orelse, finally } => {
                    if next_starts_after {
                        walk(body, use_span, name, found);
                        for h in handlers {
                            if h.name.as_deref() == Some(name) {
                                *found = Some(s.span);
                            }
                            walk(&h.body, use_span, name, found);
                        }
                        for b in orelse.iter().chain(finally.iter()) {
                            walk(b, use_span, name, found);
                        }
                    }
                }
                HirStmtKind::Match { cases, .. } => {
                    if next_starts_after {
                        for c in cases {
                            walk(&c.body, use_span, name, found);
                        }
                    }
                }
                HirStmtKind::Block { stmts: inner, .. } => {
                    if next_starts_after {
                        walk(inner, use_span, name, found);
                    }
                }
                _ => {}
            }
        }
    }
    let mut found = None;
    let stmts: Vec<HirStmt> = hir.stmts.iter().filter(|s| s.span.file == file).cloned().collect();
    walk(&stmts, use_span, name, &mut found);
    // a `with` binds through a Block with a `Binding` inside (lowered):
    // covered by the Binding arm; nothing else to do
    found
}

/// A completion candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    /// a signature or a type, shown next to the label
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompletionKind {
    Keyword,
    Function,
    Class,
    Variable,
    Field,
    Method,
}

const KEYWORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def", "del", "elif",
    "else", "enum", "except", "export", "extern", "false", "finally", "for", "from", "if", "import",
    "in", "lambda", "match", "move", "none", "not", "operator", "or", "own", "panic", "pass", "raise", "ref",
    "return", "spawn", "throws", "trait", "true", "try", "unsafe", "var", "while", "with", "yield",
];

const PRELUDE: &[&str] = &[
    "print", "eprint", "flush", "stdin", "len", "range", "list", "dict", "set", "str", "int", "float", "char", "bool", "type",
    "Some", "None", "Ok", "Err", "block_on", "gather", "spawn_local", "sleep", "spawn_blocking", "par_map", "set_threads", "yield_now", "http_get", "http_request", "tls_connect", "tls_upgrade", "tls_listen",
    "connect", "listen", "connect_unix", "listen_unix", "open", "read_file", "read_bytes", "write_file", "write_bytes", "exists", "remove", "mkdir", "makedirs", "rename", "list_dir", "is_dir", "is_file", "is_link", "stat", "lstat", "file_size", "mtime", "read_head", "realpath", "getcwd", "file_mode", "chmod", "embed_str", "embed_bytes", "argv", "getopt", "perf_counter", "exit", "format", "ndarray", "simd",
    "abs", "min", "max", "sum", "round", "sorted", "any", "all", "enumerate", "zip",
];

/// The builtin methods of a receiver's type (by its type text).
fn builtin_members(type_text: &str) -> Vec<&'static str> {
    let head = type_text.split('[').next().unwrap_or("");
    // the native types' methods (src/stdlib.rs)
    let native: Vec<&'static str> = crate::stdlib::RT_METHODS.iter().filter(|m| m.ty == head).map(|m| m.name).collect();
    if !native.is_empty() {
        return native;
    }
    // the checker's (src/check/sigs.rs, generated from the MIR method
    // tables in src/mir.rs)
    if let Some((_, names)) = crate::check::sigs::method_names().iter().find(|(h, _)| *h == head) {
        return names.clone();
    }
    let fixed: &'static [&'static str] = match head {
        "File" => &["read_line", "read", "read_bytes", "lines", "write", "write_bytes", "close", "fileno", "take"],
        "Conn" => &["read", "write", "read_bytes", "write_bytes", "set_timeout", "peer_uid", "peer_addr", "local_addr", "close"],
        "Listener" => &["accept", "port", "close"],
        "ndarray" => &["shape", "size", "sum", "min", "max", "mean", "argmin", "argmax", "to_list", "clone"],
        _ => &[],
    };
    fixed.to_vec()
}

/// The identifier being typed at `pos` (its prefix up to the cursor)
/// and, after a dot, the receiver's name.
fn typing_at(src: &str, pos: Pos) -> (String, Option<String>) {
    let line = src.lines().nth(pos.line).unwrap_or("");
    let before: String = line.chars().take(pos.character).collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let prefix: String = before.chars().rev().take_while(|c| word(*c)).collect::<Vec<_>>().into_iter().rev().collect();
    let rest = &before[..before.len() - prefix.len()];
    let receiver = rest.strip_suffix('.').map(|r| {
        r.chars().rev().take_while(|c| word(*c)).collect::<Vec<_>>().into_iter().rev().collect::<String>()
    });
    (prefix, receiver.filter(|r| !r.is_empty()))
}

/// The completions at `pos` in `file`, whose current text is `src`:
/// after a dot, the members of the receiver's type when it is known
/// (else every member of the program's classes); otherwise keywords,
/// the program's items, the prelude and the names bound before the
/// cursor in the enclosing function. Filtered by the typed prefix.
pub fn completion(a: &Analysis, file: &Path, src: &str, pos: Pos) -> Vec<Completion> {
    let (prefix, receiver) = typing_at(src, pos);
    let mut out: Vec<Completion> = Vec::new();
    let mut add = |label: &str, kind: CompletionKind, detail: String| {
        if label.starts_with(&prefix) && !out.iter().any(|c| c.label == label) {
            out.push(Completion { label: label.to_string(), kind, detail });
        }
    };
    let hir = a.hir.as_ref();
    let idx = a.program.as_ref().and_then(|p| module_view(p, file).map(|(i, _)| i));
    if let Some(r) = receiver {
        // the receiver's type: the checker's type at its last use before the cursor
        let ty = idx.and_then(|i| {
            a.types
                .iter()
                .filter(|(sp, _)| sp.file == i && sp.line <= pos.line + 1)
                .filter(|(sp, _)| src.get(sp.start..sp.end) == Some(r.as_str()))
                .last()
                .map(|(_, t)| t.clone())
        });
        if let Some(t) = &ty {
            for m in builtin_members(t) {
                add(m, CompletionKind::Method, String::new());
            }
        }
        if let Some(hir) = hir {
            let class = ty.as_deref().map(|t| t.split('[').next().unwrap_or("").to_string());
            for st in &hir.stmts {
                let (name, methods, fields) = match &st.kind {
                    HirStmtKind::ClassDef(c) => (&c.name, &c.methods, Some(&c.fields)),
                    HirStmtKind::EnumDef(e) => (&e.name, &e.methods, None),
                    _ => continue,
                };
                if class.as_ref().map_or(false, |c| c != name) {
                    continue;
                }
                for f in fields.into_iter().flatten() {
                    add(&f.name, CompletionKind::Field, type_text(&f.ty));
                }
                for m in methods {
                    if let HirStmtKind::FuncDef(f) = &m.kind {
                        if !f.name.starts_with("__") {
                            add(&f.name, CompletionKind::Method, signature(f));
                        }
                    }
                }
            }
            // a module alias: its items
            if ty.is_none() {
                for st in &hir.stmts {
                    if let HirStmtKind::FuncDef(f) = &st.kind {
                        add(&f.name, CompletionKind::Function, signature(f));
                    }
                }
            }
        }
        return out;
    }
    for k in KEYWORDS {
        add(k, CompletionKind::Keyword, String::new());
    }
    if let Some(hir) = hir {
        for st in &hir.stmts {
            match &st.kind {
                HirStmtKind::FuncDef(f) => {
                    if !f.name.starts_with("__") {
                        add(&f.name, CompletionKind::Function, signature(f));
                    }
                    // the enclosing function: its parameters and the names
                    // bound before the cursor
                    if Some(st.span.file) == idx && st.span.line - 1 <= pos.line {
                        for p in &f.params {
                            if let ParamKind::Normal { name, ty, .. } = &p.kind {
                                add(name, CompletionKind::Variable, ty.as_ref().map(type_text).unwrap_or_default());
                            }
                        }
                        bound_names(&f.body, pos.line + 1, &mut |n| add(n, CompletionKind::Variable, String::new()));
                    }
                }
                HirStmtKind::ClassDef(c) => add(&c.name, CompletionKind::Class, String::new()),
                HirStmtKind::EnumDef(e) => {
                    add(&e.name, CompletionKind::Class, String::new());
                    for v in &e.variants {
                        add(&v.name, CompletionKind::Class, e.name.clone());
                    }
                }
                HirStmtKind::Binding { name, .. } => add(name, CompletionKind::Variable, String::new()),
                _ => {}
            }
        }
    }
    // the table's functions but those only the MIR emits (`__ndarray1`)
    let table = crate::stdlib::RT_FNS.iter().map(|f| f.name).filter(|n| !n.starts_with("__"));
    for b in PRELUDE.iter().copied().chain(table) {
        add(b, CompletionKind::Function, String::new());
    }
    // the words of the buffer (an analysis may be stale while typing)
    for w in src.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if w.len() > 1 && !w.chars().next().map_or(true, |c| c.is_ascii_digit()) && w != prefix {
            add(w, CompletionKind::Variable, String::new());
        }
    }
    out
}

/// The names bound by statements starting before `line` (1-based).
fn bound_names(stmts: &[HirStmt], line: usize, f: &mut dyn FnMut(&str)) {
    for s in stmts {
        if s.span.line >= line {
            break;
        }
        match &s.kind {
            HirStmtKind::Binding { name, .. } => f(name),
            HirStmtKind::For { targets, body, .. } => {
                for t in targets {
                    f(t);
                }
                bound_names(body, line, f);
            }
            HirStmtKind::While { body, .. } | HirStmtKind::Unsafe { body } => bound_names(body, line, f),
            HirStmtKind::If { body, elifs, orelse, .. } => {
                bound_names(body, line, f);
                for (_, b) in elifs {
                    bound_names(b, line, f);
                }
                if let Some(b) = orelse {
                    bound_names(b, line, f);
                }
            }
            HirStmtKind::Try { body, handlers, .. } => {
                bound_names(body, line, f);
                for h in handlers {
                    if let Some(n) = &h.name {
                        f(n);
                    }
                    bound_names(&h.body, line, f);
                }
            }
            HirStmtKind::Block { stmts, .. } => bound_names(stmts, line, f),
            _ => {}
        }
    }
}

/// One edit of a rename: the occurrence at (path, 1-based line, column,
/// length in characters).
pub type Edit = Loc;

/// Rename the name at `pos`: a local or a parameter in its function, or
/// a program item (function, class, enum, global) in every module.
/// Fields and methods are not renamed (their uses depend on receiver
/// types the analysis does not always know).
pub fn rename(a: &Analysis, file: &Path, pos: Pos, new_name: &str) -> Result<Vec<Edit>, String> {
    let valid = new_name.chars().next().map_or(false, |c| c.is_alphabetic() || c == '_')
        && new_name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !KEYWORDS.contains(&new_name);
    if !valid {
        return Err(format!("`{}` is not a valid name", new_name));
    }
    let program = a.program.as_ref().ok_or("the program does not parse")?;
    let hir = a.hir.as_ref().ok_or("the program does not resolve")?;
    let (idx, m) = module_view(program, file).ok_or("not a module of the program")?;
    let (name, span, after_dot) = identifier_at(&m.src, pos).ok_or("no name here")?;
    if after_dot || member_named(hir, &name).map_or(false, |_| item_named(hir, &name).is_none()) {
        return rename_member(a, program, hir, idx, &m.src, span, &name, after_dot);
    }
    let mut use_span = span;
    use_span.file = idx;
    let occurrences = |src: &str| -> Vec<Span> {
        crate::lexer::lex(src)
            .map(|ts| {
                ts.into_iter()
                    .enumerate()
                    .filter(|(_, t)| matches!(&t.kind, TokenKind::Ident(n) if *n == name))
                    .map(|(_, t)| t.span)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut edits = Vec::new();
    let len = name.chars().count();
    if local_definition(hir, idx, use_span, &name).is_some() {
        // a local: every occurrence in the enclosing top-level statement
        let top: Vec<&HirStmt> = hir.stmts.iter().filter(|s| s.span.file == idx).collect();
        let at = top.iter().rposition(|s| s.span.line <= use_span.line).ok_or("no enclosing function")?;
        let first = top[at].span.line;
        let last = top.get(at + 1).map(|s| s.span.line).unwrap_or(usize::MAX);
        for sp in occurrences(&m.src) {
            if sp.line >= first && sp.line < last {
                edits.push(Loc { path: m.path.clone(), line: sp.line, col: sp.col, len });
            }
        }
        return Ok(edits);
    }
    // a name two modules define is renamed in neither: the edit is by
    // text, and would reach both
    let shared = hir.stmts.iter().any(|s| match &s.kind {
        HirStmtKind::FuncDef(f) => f.name.ends_with(&format!(".{}", name)),
        HirStmtKind::ClassDef(c) => c.name.ends_with(&format!(".{}", name)),
        HirStmtKind::EnumDef(e) => e.name.ends_with(&format!(".{}", name)) || e.variants.iter().any(|v| v.name.ends_with(&format!(".{}", name))),
        HirStmtKind::TraitDef(t) => t.name.ends_with(&format!(".{}", name)),
        HirStmtKind::Binding { name: n, .. } => n.ends_with(&format!(".{}", name)),
        HirStmtKind::Extern { fns, .. } => fns.iter().any(|f| f.name.ends_with(&format!(".{}", name))),
        _ => false,
    });
    if shared {
        return Err(format!("`{}` is defined in more than one module: rename it by hand", name));
    }
    let (_, def) = item_named(hir, &name).ok_or("no definition to rename")?;
    let in_std = match crate::codegen::library_index_of_file(def.file) {
        Some(_) => true,
        // a module of the library's own sources (runtime/std/, opened
        // as a program's file)
        None => program.modules.get(def.file).is_some_and(|dm| dm.path.parent().is_some_and(|d| d.ends_with("runtime/std"))),
    };
    if in_std {
        return Err(format!("`{}` belongs to the standard library", name));
    }
    // an item: every occurrence in every module that is not a local of
    // the same name
    for (i, dm) in program.modules.iter().enumerate() {
        for sp in occurrences(&dm.src) {
            let mut s2 = sp;
            s2.file = i;
            if local_definition(hir, i, s2, &name).is_none() {
                edits.push(Loc { path: dm.path.clone(), line: sp.line, col: sp.col, len });
            }
        }
    }
    Ok(edits)
}

/// The class (or enum) name of a type's text: `Box[int]` → `Box`.
fn type_head(t: &str) -> &str {
    let t = t.strip_prefix("ref ").or_else(|| t.strip_prefix("var ")).or_else(|| t.strip_prefix("own ")).unwrap_or(t);
    t.split('[').next().unwrap_or(t)
}

/// The type text of the name used at `sp` (the checker's types).
fn type_at(a: &Analysis, file: usize, sp: Span) -> Option<&str> {
    a.types.iter().find(|(s, _)| s.file == file && s.start == sp.start).map(|(_, t)| t.as_str())
}

/// Rename a field or a method: its definition in its class, every
/// `.name` whose receiver has that class's type, and the constructor's
/// keyword arguments. A use whose receiver's type is unknown is
/// refused when another type has a member of the same name (the rename
/// would have to guess).
fn rename_member(
    a: &Analysis,
    program: &Program,
    hir: &HirModule,
    idx: usize,
    src: &str,
    span: Span,
    name: &str,
    after_dot: bool,
) -> Result<Vec<Edit>, String> {
    // a file that does not lex cannot be renamed in: an error, not a
    // rename that silently skips it
    let lex = |src: &str, path: &Path| crate::lexer::lex(src).map_err(|e| format!("{} does not lex ({:?}): fix it before renaming", path.display(), e));
    // the types (classes, enums) with a member of this name, and their
    // statement line ranges in their file
    let mut owners: Vec<(String, usize, usize, usize)> = Vec::new(); // (type, file, first, last)
    let tops: Vec<&HirStmt> = hir.stmts.iter().collect();
    for (i, st) in tops.iter().enumerate() {
        let (tname, has) = match &st.kind {
            HirStmtKind::ClassDef(c) => (
                &c.name,
                c.fields.iter().any(|f| f.name == name)
                    || c.methods.iter().any(|m| matches!(&m.kind, HirStmtKind::FuncDef(f) if f.name == name)),
            ),
            HirStmtKind::EnumDef(e) => (&e.name, e.methods.iter().any(|m| matches!(&m.kind, HirStmtKind::FuncDef(f) if f.name == name))),
            _ => continue,
        };
        if has {
            let last = tops
                .get(i + 1)
                .filter(|n| n.span.file == st.span.file)
                .map(|n| n.span.line)
                .unwrap_or(usize::MAX);
            owners.push((tname.clone(), st.span.file, st.span.line, last));
        }
    }
    // the owner of the member under the cursor
    let owner = if after_dot {
        let toks = lex(src, program.modules.get(idx).map_or(Path::new("the file"), |m| m.path.as_path()))?;
        let at = toks.iter().position(|t| t.span.line == span.line && t.span.col == span.col).ok_or("no name here")?;
        let recv = at.checked_sub(2).map(|i| &toks[i]).ok_or("no receiver")?;
        let mut rs = recv.span;
        rs.file = idx;
        let t = type_at(a, idx, rs).ok_or("the receiver's type is not known here: rename from the definition")?;
        type_head(t).to_string()
    } else {
        owners
            .iter()
            .find(|(_, f, first, last)| *f == idx && span.line > *first && span.line < *last)
            .map(|(t, ..)| t.clone())
            .ok_or("no definition to rename")?
    };
    let (_, def_file, first, last) = owners.iter().find(|(t, ..)| *t == owner).cloned().ok_or("no such member")?;
    let ambiguous = owners.len() > 1;
    let len = name.chars().count();
    let mut edits = Vec::new();
    for (i, dm) in program.modules.iter().enumerate() {
        let toks = lex(&dm.src, &dm.path)?;
        for (k, t) in toks.iter().enumerate() {
            if !matches!(&t.kind, TokenKind::Ident(n) if n == name) {
                continue;
            }
            let edit = Loc { path: dm.path.clone(), line: t.span.line, col: t.span.col, len };
            let prev = k.checked_sub(1).map(|j| &toks[j].kind);
            if matches!(prev, Some(TokenKind::Dot)) {
                // a use: by its receiver's type
                let recv_ty = k.checked_sub(2).and_then(|j| {
                    let mut rs = toks[j].span;
                    rs.file = i;
                    type_at(a, i, rs).map(|t| type_head(t).to_string())
                });
                match recv_ty {
                    Some(t) if t == owner => edits.push(edit),
                    Some(_) => {}
                    None if !ambiguous => edits.push(edit),
                    None => {
                        return Err(format!(
                            "cannot tell the type of the receiver of `.{}` at {}:{} (several types have a `{}`)",
                            name,
                            dm.path.display(),
                            t.span.line,
                            name
                        ))
                    }
                }
                continue;
            }
            // the definition: in the owner's body, `def name` or `name:`
            let in_body = i == def_file && t.span.line > first && t.span.line < last;
            let is_def = matches!(prev, Some(TokenKind::Keyword(crate::lexer::Keyword::Def)))
                || matches!(toks.get(k + 1).map(|n| &n.kind), Some(TokenKind::Colon));
            if in_body && is_def {
                edits.push(edit);
                continue;
            }
            // a constructor keyword: `Owner(..., name = ...)`
            let next_is_eq = matches!(toks.get(k + 1).map(|n| &n.kind), Some(TokenKind::Eq));
            if next_is_eq {
                // find the call's callee: the identifier before the
                // enclosing open parenthesis
                let mut depth = 0i32;
                let mut j = k;
                while j > 0 {
                    j -= 1;
                    match &toks[j].kind {
                        TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth += 1,
                        TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace if depth > 0 => depth -= 1,
                        TokenKind::LParen => break,
                        _ => {}
                    }
                }
                if j > 0 && matches!(&toks[j - 1].kind, TokenKind::Ident(c) if *c == owner) {
                    edits.push(edit);
                }
            }
        }
    }
    Ok(edits)
}

/// The text of a 0-based line (without its line break); empty past the
/// end.
fn line_of(text: &str, line: usize) -> &str {
    text.split('\n').nth(line).map(|l| l.strip_suffix('\r').unwrap_or(l)).unwrap_or("")
}

/// A 0-based column in characters (pat's diagnostics and locations) as
/// the protocol's UTF-16 code units on that line of the text; a column
/// past the line's end counts one unit per character.
pub fn utf16_col(text: &str, line: usize, chars: usize) -> usize {
    let l = line_of(text, line);
    let n = l.chars().count();
    l.chars().take(chars).map(char::len_utf16).sum::<usize>() + chars.saturating_sub(n)
}

/// The protocol's position (UTF-16 code units) as a 0-based column in
/// characters on that line of the text: the character a unit falls in.
pub fn char_col(text: &str, line: usize, units: usize) -> usize {
    let mut u = 0;
    let mut k = 0;
    for c in line_of(text, line).chars() {
        if u + c.len_utf16() > units {
            return k;
        }
        u += c.len_utf16();
        k += 1;
    }
    k + (units - u)
}

/// Apply an editor's change to a text: the range is in the protocol's
/// coordinates (0-based lines, UTF-16 code units).
pub fn apply_change(text: &str, start: Pos, end: Pos, new_text: &str) -> String {
    let offset = |p: Pos| -> usize {
        let mut line_start = 0;
        for (i, l) in text.split_inclusive('\n').enumerate() {
            if i == p.line {
                let mut units = 0;
                for (b, c) in l.char_indices() {
                    if units >= p.character || c == '\n' {
                        return line_start + b;
                    }
                    units += c.len_utf16();
                }
                return line_start + l.len();
            }
            line_start += l.len();
        }
        text.len()
    };
    let (a, b) = (offset(start), offset(end));
    let (a, b) = (a.min(b), a.max(b));
    let mut out = String::with_capacity(text.len() + new_text.len());
    out.push_str(&text[..a]);
    out.push_str(new_text);
    out.push_str(&text[b..]);
    out
}

#[cfg(test)]
mod tests {
    /// Columns in characters and in UTF-16 units: an astral character
    /// (an emoji) is two units, one character.
    #[test]
    fn utf16_columns() {
        let text = "a = 1\ns = \"\u{1F600}\u{e9}\" + x\n";
        assert_eq!(super::utf16_col(text, 0, 4), 4);
        // `+` is character 9, unit 10, on line 1
        assert_eq!(super::utf16_col(text, 1, 9), 10);
        assert_eq!(super::char_col(text, 1, 10), 9);
        // within the emoji's two units: the emoji
        assert_eq!(super::char_col(text, 1, 6), 5);
        // past the end and past the last line
        assert_eq!(super::utf16_col(text, 1, 15), 16);
        assert_eq!(super::char_col(text, 5, 3), 3);
    }

    use super::*;

    /// The language server on the newer forms: no diagnostics; hover and
    /// definition on `P.origin` reach the static method.
    #[test]
    fn new_forms_hover_and_definition() {
        let dir = std::env::temp_dir().join(format!("pat_lsp_forms_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = dir.join("forms.pat");
        let src = FORMS;
        std::fs::write(&entry, src).unwrap();
        let a = analyze(&entry, &|_| None);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let line = src.lines().position(|l| l.contains("var o = P.origin()")).unwrap();
        let ch = src.lines().nth(line).unwrap().find("origin()").unwrap();
        let h = hover(&a, &entry, Pos { line, character: ch }).unwrap();
        assert!(h.contains("def P.origin() -> P") && h.contains("The origin."), "{}", h);
        let d = definition(&a, &entry, Pos { line, character: ch }).unwrap();
        // (a decorated method starts at its decorator)
        assert_eq!(d.line, src.lines().position(|l| l.contains("@staticmethod")).unwrap() + 1);
        // `Box[str]("s")`: the class
        let line = src.lines().position(|l| l.contains("var c = Box[str]")).unwrap();
        let ch = src.lines().nth(line).unwrap().find("Box[").unwrap();
        let h = hover(&a, &entry, Pos { line, character: ch }).unwrap();
        assert!(h.contains("class Box") && h.contains("A box."), "{}", h);
        let d = definition(&a, &entry, Pos { line, character: ch }).unwrap();
        assert_eq!(d.line, src.lines().position(|l| l.contains("class Box")).unwrap() + 1);
        // a function value's type shows its parameters' modes
        let line = src.lines().position(|l| l.contains("    f(o)")).unwrap();
        let h = hover(&a, &entry, Pos { line, character: 4 }).unwrap();
        assert!(h.contains("f: fn(var P) -> none"), "{}", h);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const FORMS: &str = "\"\"\"Forms.\"\"\"\n\nclass P:\n    \"\"\"A point.\n\n    x: abscissa.\n    \"\"\"\n    x: int\n\n    @staticmethod\n    def origin() -> P:\n        \"\"\"The origin.\n\n        returns: it.\n        \"\"\"\n        return P(0)\n\n    def bump(var self):\n        \"\"\"Move right.\"\"\"\n        self.x += 1\n\nclass Box[T = int]:\n    \"\"\"A box.\n\n    item: its item.\n    \"\"\"\n    item: T\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var b: Box = Box(1)\n    var c = Box[str](\"s\")\n    var o = P.origin()\n    var f: fn(var P) -> none = lambda var p: p.bump()\n    f(o)\n    print(o.x, b.item, c.item)\n";

    /// A function that does not keep its `@no_panic` is an error at the
    /// line that breaks it.
    #[test]
    fn a_broken_promise_is_a_diagnostic() {
        let dir = std::env::temp_dir().join(format!("pat_lsp_promise_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = dir.join("p.pat");
        let src = "\"\"\"P.\"\"\"\n\ndef next(n: int) -> int:\n    return n + 1\n\n@no_panic\ndef f(n: int) -> int:\n    return next(n)\n";
        for (src, want) in [(src.to_string(), Some((4, 12))), (src.replace("n + 1", "n % 4"), None)] {
            std::fs::write(&entry, src).unwrap();
            let a = analyze(&entry, &|_| None);
            let error = a.diagnostics.iter().find(|d| d.message.contains("`f` is `@no_panic`, but `+` can overflow"));
            assert_eq!(error.map(|d| (d.line, d.col)), want, "{:?}", a.diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_errors_point_at_the_name() {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/modules.pat");
        let src = std::fs::read_to_string(&entry).unwrap();
        let bad = src.replace("import Circle, area", "import Circles, area");
        let entry2 = entry.clone();
        let read = move |p: &Path| if p == entry2 { Some(bad.clone()) } else { None };
        let a = analyze(&entry, &read);
        assert_eq!(a.diagnostics.len(), 1, "{:?}", a.diagnostics);
        let d = &a.diagnostics[0];
        let line = src.lines().position(|l| l.contains("import Circle, area")).unwrap() + 1;
        assert_eq!(d.line, line);
        assert_eq!(d.col, src.lines().nth(line - 1).unwrap().find("Circle").unwrap() + 1);
        assert_eq!(d.len, "Circles".len());
        assert!(d.message.contains("has no name `Circles`"), "{}", d.message);
    }

    /// Completion: members of the receiver's class after a dot, the
    /// names in scope otherwise; rename: a local in its function, an item
    /// everywhere, members refused; a range change applied in UTF-16.
    #[test]
    fn completion_rename_and_changes() {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/modules.pat");
        let a = analyze(&entry, &|_| None);
        let src = std::fs::read_to_string(&entry).unwrap();
        // `v.l|` on the print line: the Vec2 method len2
        let line = src.lines().position(|l| l.contains("print(v.len2()")).unwrap();
        let ch = src.lines().nth(line).unwrap().find("v.len2").unwrap() + 3;
        let items = completion(&a, &entry, &src, Pos { line, character: ch });
        assert!(items.iter().any(|c| c.label == "len2" && c.kind == CompletionKind::Method), "{:?}", items);
        assert!(items.iter().all(|c| c.label.starts_with('l')), "{:?}", items);
        // a bare prefix: the local `v`, `var`, `print`
        let items = completion(&a, &entry, &src, Pos { line, character: src.lines().nth(line).unwrap().find("print").unwrap() + 1 });
        assert!(items.iter().any(|c| c.label == "print"), "{:?}", items);
        let items = completion(&a, &entry, &src, Pos { line, character: ch - 2 });
        assert!(items.iter().any(|c| c.label == "v" && c.kind == CompletionKind::Variable), "{:?}", items);
        assert!(items.iter().any(|c| c.label == "var" && c.kind == CompletionKind::Keyword), "{:?}", items);
        // rename the local `v`: its binding and its three uses
        let edits = rename(&a, &entry, Pos { line, character: ch - 3 }, "w").unwrap();
        assert_eq!(edits.len(), 4, "{:?}", edits);
        assert!(edits.iter().all(|e| e.path == entry));
        // rename the item `Circle`: its definition and its uses, across files
        let cl = src.lines().position(|l| l.contains("Circle(geo.origin")).unwrap();
        let cc = src.lines().nth(cl).unwrap().find("Circle(").unwrap();
        let edits = rename(&a, &entry, Pos { line: cl, character: cc }, "Ring").unwrap();
        assert!(edits.iter().any(|e| e.path.ends_with("shapes/circle.pat")), "{:?}", edits);
        assert!(edits.iter().filter(|e| e.path == entry).count() >= 2, "{:?}", edits);
        // a method: its definition (geometry.pat) and its use here
        let edits = rename(&a, &entry, Pos { line, character: ch }, "size").unwrap();
        assert!(edits.iter().any(|e| e.path.ends_with("geometry.pat")), "{:?}", edits);
        assert!(edits.iter().any(|e| e.path == entry), "{:?}", edits);
        // a keyword: refused
        assert!(rename(&a, &entry, Pos { line: cl, character: cc }, "class").unwrap_err().contains("not a valid name"));
        // a range change, in UTF-16 code units (é is one, 😀 is two)
        let t = "a = \"é😀\"\nb = 1\n";
        assert_eq!(apply_change(t, Pos { line: 0, character: 7 }, Pos { line: 0, character: 7 }, "x"), "a = \"é😀x\"\nb = 1\n");
        assert_eq!(apply_change(t, Pos { line: 1, character: 4 }, Pos { line: 1, character: 5 }, "22"), "a = \"é😀\"\nb = 22\n");
    }

    /// Renaming a member: only the uses whose receiver has the owner's
    /// type (another class's method of the same name stays), the
    /// definition, `self.field`, the constructor's keyword.
    #[test]
    fn rename_members_by_receiver_type() {
        let dir = std::env::temp_dir().join(format!("pat_lsp_members_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = dir.join("m.pat");
        let src = "\"\"\"M.\"\"\"\n\nclass A:\n    \"\"\"A.\n\n    size: s.\n    \"\"\"\n    size: int\n\n    def area(self) -> int:\n        \"\"\"Area.\n\n        returns: a.\n        \"\"\"\n        return self.size * self.size\n\nclass B:\n    \"\"\"B.\n\n    w: w.\n    \"\"\"\n    w: int\n\n    def area(self) -> int:\n        \"\"\"Area.\n\n        returns: a.\n        \"\"\"\n        return self.w\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = A(size = 3)\n    var b = B(4)\n    print(a.area(), b.area(), a.size)\n";
        std::fs::write(&entry, src).unwrap();
        let a = analyze(&entry, &|_| None);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let line = src.lines().position(|l| l.contains("print(a.area()")).unwrap();
        let ch = src.lines().nth(line).unwrap().find("area()").unwrap();
        // A.area: its def and `a.area()`, not B's
        let edits = rename(&a, &entry, Pos { line, character: ch }, "surface").unwrap();
        assert_eq!(edits.len(), 2, "{:?}", edits);
        let b_def = src.lines().position(|l| l.contains("return self.w")).unwrap();
        assert!(edits.iter().all(|e| e.line < b_def - 5 || e.line == line + 1), "{:?}", edits);
        // A.size: the field, two `self.size`, `a.size`, the keyword `size = 3`
        let ch = src.lines().nth(line).unwrap().find("size)").unwrap();
        let edits = rename(&a, &entry, Pos { line, character: ch }, "side").unwrap();
        assert_eq!(edits.len(), 5, "{:?}", edits);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hover_and_definition_on_the_modules_example() {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/modules.pat");
        let a = analyze(&entry, &|_| None);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let src = std::fs::read_to_string(&entry).unwrap();
        // `geo.dot` on the print line: the function's signature + summary
        let line = src.lines().position(|l| l.contains("geo.dot(v, v)")).unwrap();
        let ch = src.lines().nth(line).unwrap().find("dot(v").unwrap();
        let h = hover(&a, &entry, Pos { line, character: ch }).unwrap();
        assert!(h.contains("def dot(a: Vec2, b: Vec2) -> float"), "{}", h);
        assert!(h.contains("The dot product."), "{}", h);
        // `Circle` on its construction line: defined in shapes/circle.pat
        let line = src.lines().position(|l| l.contains("Circle(geo.origin")).unwrap();
        let ch = src.lines().nth(line).unwrap().find("Circle(").unwrap();
        let d = definition(&a, &entry, Pos { line, character: ch }).unwrap();
        assert!(d.path.ends_with("shapes/circle.pat"), "{:?}", d.path);
        assert_eq!(d.line, 5);
        // a local: `v` on its use → its `var v = ...` line
        let line = src.lines().position(|l| l.contains("print(v.len2()")).unwrap();
        let ch = src.lines().nth(line).unwrap().find("v.len2").unwrap();
        let h = hover(&a, &entry, Pos { line, character: ch }).unwrap();
        assert!(h.contains("v: geo.Vec2"), "{}", h);
        let d = definition(&a, &entry, Pos { line, character: ch }).unwrap();
        assert!(d.path.ends_with("modules.pat"));
        assert_eq!(d.line, line); // `var v = ...` is the previous line (1-based == 0-based + 1 - 1)
    }

    /// A name two modules define: each use reaches its own module's
    /// definition, and rename refuses.
    #[test]
    fn definition_of_a_name_two_modules_define() {
        let d = std::env::temp_dir().join(format!("pat_lsp_same_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let x = "\"\"\"X.\"\"\"\n\n\ndef f() -> int:\n    \"\"\"F.\n\n    returns: 1\n    \"\"\"\n    return 1\n\n\ndef g() -> int:\n    \"\"\"G.\n\n    returns: f()\n    \"\"\"\n    return f()\n";
        let main = "\"\"\"Entry.\"\"\"\n\nimport x\nfrom x import g as xg\n\n\ndef f() -> int:\n    \"\"\"F.\n\n    returns: 2\n    \"\"\"\n    return 2\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f(), x.f(), xg())\n";
        std::fs::write(d.join("x.pat"), x).unwrap();
        std::fs::write(d.join("main.pat"), main).unwrap();
        let entry = d.join("main.pat");
        let a = analyze(&entry, &|_| None);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let line = main.lines().position(|l| l.contains("print(f()")).unwrap();
        let text = main.lines().nth(line).unwrap();
        let at = |needle: &str| Pos { line, character: text.find(needle).unwrap() };
        let def = definition(&a, &entry, at("f(), x")).unwrap();
        assert!(def.path.ends_with("main.pat") && def.line == 7, "{:?}", def);
        let def = definition(&a, &entry, at("f(), xg")).unwrap();
        assert!(def.path.ends_with("x.pat") && def.line == 4, "{:?}", def);
        let def = definition(&a, &entry, at("xg()")).unwrap();
        assert!(def.path.ends_with("x.pat") && def.line == 12, "{:?}", def);
        // inside x.pat, `f` is x's own
        let xline = x.lines().position(|l| l.contains("return f()")).unwrap();
        let ch = x.lines().nth(xline).unwrap().find("f()").unwrap();
        let def = definition(&a, &d.join("x.pat"), Pos { line: xline, character: ch }).unwrap();
        assert!(def.path.ends_with("x.pat") && def.line == 4, "{:?}", def);
        let err = rename(&a, &entry, at("f(), x"), "h").unwrap_err();
        assert!(err.contains("defined in more than one module"), "{}", err);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A std import resolves: `from std.plot import Figure` hovers the
    /// class and go-to-definition opens runtime/std/plot.pat at
    /// `class Figure`; a std file opened in the editor resolves its own
    /// names; rename refuses a std name.
    #[test]
    fn std_imports_resolve_to_the_library() {
        let d = std::env::temp_dir().join(format!("pat_lsp_std_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let main = "\"\"\"Entry.\"\"\"\n\nfrom std.plot import Figure\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var fig = Figure(1100, 650)\n    print(fig.width)\n";
        std::fs::write(d.join("main.pat"), main).unwrap();
        let entry = d.join("main.pat");
        let a = analyze(&entry, &|_| None);
        assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
        let plot = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/std/plot.pat");
        let plot_src = std::fs::read_to_string(&plot).unwrap();
        let class_line = plot_src.lines().position(|l| l == "class Figure:").unwrap() + 1;
        // hover and go-to-definition on the `Figure(` construction
        let line = main.lines().position(|l| l.contains("Figure(1100")).unwrap();
        let ch = main.lines().nth(line).unwrap().find("Figure").unwrap();
        let h = hover(&a, &entry, Pos { line, character: ch }).unwrap();
        assert!(h.contains("class Figure"), "{}", h);
        let def = definition(&a, &entry, Pos { line, character: ch }).unwrap();
        assert_eq!(crate::paths::canonical(&def.path).unwrap(), crate::paths::canonical(&plot).unwrap(), "{:?}", def.path);
        assert_eq!(def.line, class_line, "{:?}", def);
        // on the import line's `Figure` too
        let iline = main.lines().position(|l| l.contains("from std.plot")).unwrap();
        let ich = main.lines().nth(iline).unwrap().find("Figure").unwrap();
        let h = hover(&a, &entry, Pos { line: iline, character: ich }).unwrap();
        assert!(h.contains("class Figure"), "{}", h);
        // a std file opened in the editor: `Figure` in a method's signature
        let sline = plot_src.lines().position(|l| l.contains("fig: var Figure")).unwrap();
        let sch = plot_src.lines().nth(sline).unwrap().find("Figure").unwrap();
        let h = hover(&a, &plot, Pos { line: sline, character: sch }).unwrap();
        assert!(h.contains("class Figure"), "{}", h);
        let def = definition(&a, &plot, Pos { line: sline, character: sch }).unwrap();
        assert_eq!(crate::paths::canonical(&def.path).unwrap(), crate::paths::canonical(&plot).unwrap(), "{:?}", def.path);
        assert_eq!(def.line, class_line, "{:?}", def);
        // rename refuses a std name
        let err = rename(&a, &entry, Pos { line, character: ch }, "Canvas").unwrap_err();
        assert!(err.contains("standard library"), "{}", err);
        let _ = std::fs::remove_dir_all(&d);
    }
}
