//! `type_desc(x)`: the static type of an expression as text, with every
//! user class and enum it reaches spelled out (a framework's view of a
//! handler's or a model's type: patapi validates JSON bodies and writes
//! OpenAPI schemas from it).
//!
//! The text is lines. The first is the type (`fmt_type`'s spelling:
//! `fn(int, User) -> list[User]`, `Option[str]`, `Pair[int, str]`). Each
//! further line defines one class or enum the type reaches, once, in the
//! order first reached:
//!
//! ```text
//! class User: id: int, name: str, tags: list[str]
//! enum Shape: Circle(float), Square(float, float), Empty
//! ```
//!
//! A generic class or enum is named and defined at its arguments
//! (`class Pair[int, str]: first: int, second: str`). A class without
//! fields is `class Name:`. A field with a default ends in ` = ` and the
//! default as JSON when it is a literal (`tags: list[str] = []`, `n: int
//! = 0`, `name: str = "x"`, `best: Option[T] = null`; a unit enum
//! variant is its name as a string; `set()`, `list()` are `[]`, `dict()`
//! `{}`), ` = ?` for any other expression. A
//! field with constraints (`age: int[ge=0]`, through an `Option`) has
//! them after its type as a JSON object: `age: int @{"ge":0}`.
//! `type_desc(Name)` of a class's or an enum's name describes that type
//! (a framework's `response_model`). The compiled modes replace the call by the
//! string once the program's types are concrete (after generic functions
//! are instantiated); the argument is not evaluated.

use crate::check::{fmt_type, ExprTypes, Type};
use crate::mir::{MirBlock, MirModule, MirStmt, MirStmtKind};
use crate::mir_expr::{MirExpr, MirExprKind};
use std::collections::HashMap;

/// A type without its qualifiers (`own`, `ref`), deeply.
fn plain(t: &Type) -> Type {
    match t {
        Type::Own(x) | Type::Ref(x) | Type::MutRef(x) => plain(x),
        Type::List(x) => Type::List(Box::new(plain(x))),
        Type::Set(x) => Type::Set(Box::new(plain(x))),
        Type::Option(x) => Type::Option(Box::new(plain(x))),
        Type::Dict(k, v) => Type::Dict(Box::new(plain(k)), Box::new(plain(v))),
        Type::Result(a, b) => Type::Result(Box::new(plain(a)), Box::new(plain(b))),
        Type::Tuple(ts) => Type::Tuple(ts.iter().map(plain).collect()),
        Type::Class(n, a) => Type::Class(n.clone(), a.iter().map(plain).collect()),
        Type::Enum(n, a) => Type::Enum(n.clone(), a.iter().map(plain).collect()),
        Type::Function(ps, r) => Type::Function(ps.iter().map(plain).collect(), Box::new(plain(r))),
        other => other.clone(),
    }
}

/// `t` with its type parameters replaced.
fn subst(t: &Type, m: &HashMap<String, Type>) -> Type {
    match t {
        Type::TypeParam(n) => m.get(n).cloned().unwrap_or_else(|| t.clone()),
        Type::Own(x) => subst(x, m),
        Type::Ref(x) => subst(x, m),
        Type::MutRef(x) => subst(x, m),
        Type::List(x) => Type::List(Box::new(subst(x, m))),
        Type::Set(x) => Type::Set(Box::new(subst(x, m))),
        Type::Option(x) => Type::Option(Box::new(subst(x, m))),
        Type::Dict(k, v) => Type::Dict(Box::new(subst(k, m)), Box::new(subst(v, m))),
        Type::Result(a, b) => Type::Result(Box::new(subst(a, m)), Box::new(subst(b, m))),
        Type::Tuple(ts) => Type::Tuple(ts.iter().map(|x| subst(x, m)).collect()),
        Type::Class(n, a) => Type::Class(n.clone(), a.iter().map(|x| subst(x, m)).collect()),
        Type::Enum(n, a) => Type::Enum(n.clone(), a.iter().map(|x| subst(x, m)).collect()),
        Type::Function(ps, r) => Type::Function(ps.iter().map(|x| subst(x, m)).collect(), Box::new(subst(r, m))),
        other => other.clone(),
    }
}

/// The description of a type (the module doc's format).
pub fn describe(t: &Type, types: &ExprTypes) -> String {
    let t = plain(t);
    let mut lines = vec![fmt_type(&t)];
    let mut seen: Vec<String> = Vec::new();
    let mut todo = vec![t];
    while let Some(t) = todo.pop() {
        let mut nested = Vec::new();
        reach(&t, types, &mut seen, &mut lines, &mut nested);
        // first reached, first defined: visit the parts in order
        nested.reverse();
        todo.extend(nested);
    }
    lines.join("\n")
}

/// Define the classes and enums `t` reaches directly; push the types to
/// visit next.
fn reach(t: &Type, types: &ExprTypes, seen: &mut Vec<String>, lines: &mut Vec<String>, next: &mut Vec<Type>) {
    match t {
        Type::List(x) | Type::Set(x) | Type::Option(x) => next.push((**x).clone()),
        Type::Dict(a, b) | Type::Result(a, b) => {
            next.push((**a).clone());
            next.push((**b).clone());
        }
        Type::Tuple(ts) => next.extend(ts.iter().cloned()),
        Type::Function(ps, r) => {
            next.extend(ps.iter().cloned());
            next.push((**r).clone());
        }
        // a generator: its items' types (it has no fields)
        Type::Class(n, args) if n == "Iterator" => next.extend(args.iter().cloned()),
        Type::Class(n, args) => {
            let name = fmt_type(t);
            if seen.contains(&name) {
                return;
            }
            let Some((tps, fields)) = types.class_defs.get(n) else { return };
            seen.push(name.clone());
            let m: HashMap<String, Type> = tps.iter().cloned().zip(args.iter().cloned()).collect();
            let fs: Vec<(String, Type, Option<String>, Option<String>)> = fields.iter().map(|(f, ft, d, c)| (f.clone(), plain(&subst(ft, &m)), d.clone(), c.clone())).collect();
            let body: Vec<String> = fs
                .iter()
                .map(|(f, ft, d, c)| {
                    let mut text = format!("{}: {}", f, fmt_type(ft));
                    if let Some(c) = c {
                        text.push_str(&format!(" @{}", c));
                    }
                    if let Some(d) = d {
                        text.push_str(&format!(" = {}", d));
                    }
                    text
                })
                .collect();
            let meta = types.class_meta.get(n).map(|m| format!(" @{}", m)).unwrap_or_default();
            lines.push(format!("class {}{}: {}", name, meta, body.join(", ")).trim_end().to_string());
            next.extend(fs.into_iter().map(|(_, ft, _, _)| ft));
        }
        Type::Enum(n, args) => {
            let name = fmt_type(t);
            if seen.contains(&name) {
                return;
            }
            let Some((tps, variants)) = types.enum_defs.get(n) else { return };
            seen.push(name.clone());
            let m: HashMap<String, Type> = tps.iter().cloned().zip(args.iter().cloned()).collect();
            let mut parts = Vec::new();
            for (v, payload) in variants {
                let ps: Vec<Type> = payload.iter().map(|p| plain(&subst(p, &m))).collect();
                if ps.is_empty() {
                    parts.push(v.clone());
                } else {
                    parts.push(format!("{}({})", v, ps.iter().map(fmt_type).collect::<Vec<_>>().join(", ")));
                }
                next.extend(ps);
            }
            let meta = types.enum_meta.get(n).map(|m| format!(" @{}", m)).unwrap_or_default();
            lines.push(format!("enum {}{}: {}", name, meta, parts.join(", ")).trim_end().to_string());
        }
        _ => {}
    }
}

/// A field default's JSON spelling: a literal as JSON (a unit enum
/// variant, a bare name, as its name in quotes), `?` for anything else.
pub fn default_json(e: &crate::ast::Expr) -> String {
    literal_json(e).unwrap_or_else(|| "?".to_string())
}

/// A text as a JSON string.
pub fn json_quote(s: &str) -> String {
    json_str(s)
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn literal_json(e: &crate::ast::Expr) -> Option<String> {
    use crate::ast::ExprKind as K;
    Some(match &e.kind {
        K::Int(i) => i.to_string(),
        K::Float(f) if f.is_finite() => {
            let s = format!("{:?}", f);
            if s.contains('.') || s.contains('e') { s } else { format!("{}.0", s) }
        }
        K::Str { value, fstring: false, .. } => json_str(value),
        K::Char(c) => json_str(&c.to_string()),
        K::Bool(b) => b.to_string(),
        K::None => "null".to_string(),
        K::Name(n) if n == "None" => "null".to_string(),
        K::Paren(inner) => literal_json(inner)?,
        K::Name(n) => json_str(n),
        K::UnaryOp { op: crate::ast::UnOp::Neg, operand } => match &operand.kind {
            K::Int(i) => format!("-{}", i),
            K::Float(f) if f.is_finite() => format!("-{}", literal_json(operand)?),
            _ => return None,
        },
        K::List(xs) | K::Tuple(xs) | K::Set(xs) => {
            let items: Option<Vec<String>> = xs.iter().map(literal_json).collect();
            format!("[{}]", items?.join(","))
        }
        K::Dict(kvs) => {
            let mut items = Vec::new();
            for (k, v) in kvs {
                let key = match &k.kind {
                    K::Str { value, fstring: false, .. } => json_str(value),
                    K::Int(i) => json_str(&i.to_string()),
                    _ => return None,
                };
                items.push(format!("{}:{}", key, literal_json(v)?));
            }
            format!("{{{}}}", items.join(","))
        }
        K::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, K::Name(n) if n == "Some") => literal_json(&args[0])?,
        // an empty collection made by its constructor (`set()`, `list()`, `dict()`)
        K::Call { func, args, keywords } if keywords.is_empty() && args.is_empty() && matches!(&func.kind, K::Name(n) if n == "set" || n == "list") => "[]".to_string(),
        K::Call { func, args, keywords } if keywords.is_empty() && args.is_empty() && matches!(&func.kind, K::Name(n) if n == "dict") => "{}".to_string(),
        _ => return None,
    })
}

/// The class or enum a name names (a module's own name, or one imported:
/// the type whose name ends in it), when it is not generic.
fn named_type(n: &str, types: &ExprTypes) -> Option<Type> {
    let suffix = format!(".{}", n);
    let pick = |keys: Vec<&String>| -> Option<String> {
        if keys.iter().any(|k| k.as_str() == n) {
            return Some(n.to_string());
        }
        let hits: Vec<&&String> = keys.iter().filter(|k| k.ends_with(&suffix)).collect();
        if hits.len() == 1 { Some(hits[0].to_string()) } else { None }
    };
    if let Some(k) = pick(types.class_defs.keys().collect()) {
        if types.class_defs[&k].0.is_empty() {
            return Some(Type::Class(k, vec![]));
        }
    }
    if let Some(k) = pick(types.enum_defs.keys().collect()) {
        if types.enum_defs[&k].0.is_empty() {
            return Some(Type::Enum(k, vec![]));
        }
    }
    None
}

/// Replace every `type_desc(x)` call of a typed module by its string.
pub fn rewrite(m: &mut MirModule, types: &ExprTypes) {
    for s in m.stmts.iter_mut() {
        stmt(s, types);
    }
}

fn block(b: &mut MirBlock, types: &ExprTypes) {
    for s in b.stmts.iter_mut() {
        stmt(s, types);
    }
}

fn stmt(s: &mut MirStmt, types: &ExprTypes) {
    use MirStmtKind as K;
    match &mut s.kind {
        K::Let { value, .. } | K::LetUnwrap { value, .. } | K::Raise { value } | K::Expr { expr: value } => expr(value, types),
        K::Assign { target, value } | K::AugAssign { target, value, .. } => {
            expr(target, types);
            expr(value, types);
        }
        K::Assert { test, msg } => {
            expr(test, types);
            if let Some(m) = msg {
                expr(m, types);
            }
        }
        K::Return { value } | K::Panic { msg: value } => {
            if let Some(v) = value {
                expr(v, types);
            }
        }
        K::If { cond, body, elifs, orelse } => {
            expr(cond, types);
            block(body, types);
            for (c, b) in elifs.iter_mut() {
                expr(c, types);
                block(b, types);
            }
            if let Some(b) = orelse {
                block(b, types);
            }
        }
        K::While { cond, body } | K::For { iter: cond, body, .. } => {
            expr(cond, types);
            block(body, types);
        }
        K::Try { body, handlers, orelse, finally } => {
            block(body, types);
            for h in handlers.iter_mut() {
                block(&mut h.body, types);
            }
            if let Some(b) = orelse {
                block(b, types);
            }
            if let Some(b) = finally {
                block(b, types);
            }
        }
        K::Block { block: b } | K::Unsafe { body: b } => block(b, types),
        K::FuncDef(f) => block(&mut f.body, types),
        K::OperatorDef { body, .. } => block(body, types),
        K::ClassDef(c) => {
            for s in c.methods.iter_mut() {
                stmt(s, types);
            }
        }
        K::EnumDef(e) => {
            for s in e.methods.iter_mut() {
                stmt(s, types);
            }
        }
        _ => {}
    }
}

fn expr(e: &mut MirExpr, types: &ExprTypes) {
    if let MirExprKind::Call { func, args, keywords } = &e.kind {
        if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == "type_desc") {
            // a class's or an enum's name: that type (`type_desc(UserOut)`)
            let names_a_type = args[0].ty.as_ref().map_or(true, |t| fmt_type(t) == "type");
            if let (MirExprKind::Name(n), true) = (&args[0].kind, names_a_type) {
                if let Some(t) = named_type(n, types) {
                    e.kind = MirExprKind::Str(describe(&t, types));
                    e.ty = Some(Type::Str);
                    return;
                }
            }
            if let Some(t) = args[0].ty.clone() {
                e.kind = MirExprKind::Str(describe(&t, types));
                e.ty = Some(Type::Str);
                return;
            }
        }
    }
    for c in e.children_mut() {
        expr(c, types);
    }
}
