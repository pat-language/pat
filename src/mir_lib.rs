//! The typed MIR's list operations as calls of the runtime library
//! written in Pat (runtime/core/list.pat; typed MIR, milestone 4). On a
//! `list[T]` of a known element type, `xs.append(x)`, `xs.pop()`,
//! `xs.get(i)`, `xs.clone()`, `xs[i]`, `xs[i] = v` and `xs[i] op= v`
//! become calls of the library's instance at T (`__list_get__int`): the
//! backends compile them as any call, and the runtime's C list
//! operations go. The interpreter keeps its own lists: its MIR has no
//! library, nothing is rewritten.

use crate::check::Type;
use crate::mir::{instance_name, MirBlock, MirModule, MirStmt, MirStmtKind};
use crate::mir_expr::{MirExpr, MirExprKind};

struct Rewriter<'a> {
    /// is this instance in the module?
    has: &'a dyn Fn(&str) -> bool,
    /// the program's own top-level names (a function `open` of its own
    /// is called, not the library's)
    defined: &'a std::collections::HashSet<String>,
    /// the classes and enums with a `Display` impl (formatted by it)
    display: std::collections::HashSet<String>,
    /// the iterators: each class or enum with a `next(self) ->
    /// Option[T]`, by name: its type parameters and T
    iterators: std::collections::HashMap<String, (Vec<String>, Type)>,
    /// fresh temporaries (`xs[f(i)] += v` evaluates the index once)
    counter: usize,
    /// the loops already versioned (by span): their checked copy is not
    /// versioned again
    versioned: std::collections::HashSet<(usize, usize, usize)>,
    /// the parameters of the function being rewritten (borrowed: a string
    /// parameter is never appended to in place)
    params: std::collections::HashSet<String>,
    /// the program's classes held by reference (not `@copy`): their
    /// fields, by class name (`fuse_place_temps`)
    fields: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// the classes whose instances run no code when they go (no `drop`,
    /// in them or in what their fields hold)
    drop_free: std::collections::HashSet<String>,
}

/// Rewrite the list operations of a typed module whose runtime library
/// has the instances (`has`).
pub fn rewrite(m: &mut MirModule, has: &dyn Fn(&str) -> bool, defined: &std::collections::HashSet<String>, first: usize) {
    let display = m
        .stmts
        .iter()
        .filter_map(|s| {
            let (name, methods) = match &s.kind {
                MirStmtKind::ClassDef(c) => (&c.def.name, &c.methods),
                MirStmtKind::EnumDef(e) => (&e.def.name, &e.methods),
                _ => return None,
            };
            methods
                .iter()
                .any(|m| matches!(&m.kind, MirStmtKind::FuncDef(f) if f.name == "fmt" && crate::ast::decorator_trait(&f.decorators).as_deref() == Some("Display")))
                .then(|| name.clone())
        })
        .collect();
    let iterators = m
        .stmts
        .iter()
        .filter_map(|s| {
            let (name, params, methods) = match &s.kind {
                MirStmtKind::ClassDef(c) => (&c.def.name, &c.def.type_params, &c.methods),
                MirStmtKind::EnumDef(e) => (&e.def.name, &e.def.type_params, &e.methods),
                _ => return None,
            };
            let item = methods.iter().find_map(|m| match &m.kind {
                MirStmtKind::FuncDef(f) if f.name == "next" => match &f.sig {
                    Some(Type::Function(ps, ret)) if ps.is_empty() => match &**ret {
                        Type::Option(t) => Some((**t).clone()),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            })?;
            Some((name.clone(), (params.iter().map(|p| p.name.clone()).collect(), item)))
        })
        .collect();
    let copies = crate::mir_copy::copy_classes(m);
    let fields = m
        .stmts
        .iter()
        .filter_map(|s| match &s.kind {
            MirStmtKind::ClassDef(c) if !copies.contains(&c.def.name) => Some((c.def.name.clone(), c.def.fields.iter().map(|f| f.name.clone()).collect())),
            _ => None,
        })
        .collect();
    let drop_free = drop_free_classes(m);
    let mut r = Rewriter { has, defined, display, iterators, counter: first, versioned: Default::default(), params: Default::default(), fields, drop_free };
    r.stmts(&mut m.stmts);
}

/// See through every Arc, Rc and guard whose value an expression uses
/// (`g[i]`, `g[i] = v`, `r.hits`, `g.len()`, `len(g)`, `for x in g`):
/// the value read by runtime/std/sync.pat, so the operation is the value
/// type's. The wrapper's own methods (`clone`, `get`, `set`) stay.
pub fn deref_sync(m: &mut MirModule) {
    fn see_through(x: &mut MirExpr) {
        let Some((f, inner)) = x.ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::sync_deref_call) else { return };
        let span = x.span;
        let arg = std::mem::replace(x, MirExpr { kind: MirExprKind::None, ty: None, span });
        let ft = Type::Function(vec![arg.ty.clone().unwrap_or(Type::Any)], Box::new(inner.clone()));
        *x = MirExpr {
            kind: MirExprKind::Call { func: Box::new(MirExpr { kind: MirExprKind::Name(f), ty: Some(ft), span }), args: vec![arg], keywords: vec![] },
            ty: Some(inner),
            span,
        };
    }
    fn own_method(x: &MirExpr, name: &str) -> bool {
        match x.ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::sync_of) {
            Some(("Arc" | "Rc", _)) => name == "clone",
            Some((_, _)) => name == "get" || name == "set",
            None => true,
        }
    }
    fn expr(e: &mut MirExpr) {
        for c in e.children_mut() {
            expr(c);
        }
        match &mut e.kind {
            MirExprKind::Index { value, .. } | MirExprKind::Slice { value, .. } => see_through(value),
            MirExprKind::Attr { value, name } if !own_method(value, name) => see_through(value),
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == "len") => see_through(&mut args[0]),
            // `x in g`: the value searched
            MirExprKind::Compare { ops, operands } if ops.len() == 1 && operands.len() == 2 && matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn) => see_through(&mut operands[1]),
            _ => {}
        }
    }
    fn block(b: &mut MirBlock) {
        b.stmts.iter_mut().for_each(stmt);
    }
    fn stmt(s: &mut MirStmt) {
        use MirStmtKind as K;
        match &mut s.kind {
            K::Let { value, .. } | K::LetUnwrap { value, .. } | K::Raise { value } | K::Expr { expr: value } => expr(value),
            K::Assign { target, value } | K::AugAssign { target, value, .. } => {
                expr(target);
                expr(value);
            }
            K::Assert { test, msg } => {
                expr(test);
                if let Some(m) = msg {
                    expr(m);
                }
            }
            K::Return { value } | K::Panic { msg: value } => {
                if let Some(v) = value {
                    expr(v);
                }
            }
            K::FuncDef(f) => block(&mut f.body),
            K::ClassDef(c) => c.methods.iter_mut().for_each(stmt),
            K::EnumDef(e) => e.methods.iter_mut().for_each(stmt),
            // a `with` scope and an `unsafe:` body
            K::OperatorDef { body, .. } | K::Block { block: body } | K::Unsafe { body } => block(body),
            K::If { cond, body, elifs, orelse } => {
                expr(cond);
                block(body);
                for (c, b) in elifs {
                    expr(c);
                    block(b);
                }
                if let Some(b) = orelse {
                    block(b);
                }
            }
            K::While { cond, body } => {
                expr(cond);
                block(body);
            }
            K::For { iter, body, .. } => {
                expr(iter);
                see_through(iter);
                block(body);
            }
            K::Try { body, handlers, orelse, finally } => {
                block(body);
                for h in handlers {
                    block(&mut h.body);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    block(b);
                }
            }
            _ => {}
        }
    }
    m.stmts.iter_mut().for_each(stmt);
}

/// The deep copy `clone_instance` names: its instance, or a program's
/// non-generic class or enum's own function.
fn clone_fn(f: &str, targs: &[Type]) -> String {
    if targs.is_empty() {
        f.to_string()
    } else {
        instance_name(f, targs)
    }
}

/// The runtime library's function for a stdlib prelude function
/// (runtime/std/fs.pat, csv.pat, re.pat, gz.pat, net.pat, sync.pat), by name and argument
/// count.
/// Whether the runtime library has `name` for some argument count, and
/// not for `nargs`: a prelude builtin called with an argument count none
/// of its forms takes (`open` takes 1 or 2, `read_csv` 2).
pub(crate) fn library_fn_lacks_arity(name: &str, nargs: usize) -> bool {
    library_fn(name, nargs).is_none() && (0..=8).any(|n| library_fn(name, n).is_some())
}

fn library_fn(name: &str, nargs: usize) -> Option<&'static str> {
    Some(match (name, nargs) {
        ("open", 1) => "__fs_open_read",
        ("open", 2) => "__fs_open",
        ("read_file", 1) => "__fs_read_file",
        ("read_bytes", 1) => "__fs_read_bytes",
        ("write_file", 2) => "__fs_write_file",
        ("write_bytes", 2) => "__fs_write_bytes",
        ("exists", 1) => "__fs_exists",
        ("set_threads", 1) => "__task_set_threads",
        ("yield_now", 0) => "__future_yield_now",
        ("remove", 1) => "__fs_remove",
        ("mkdir", 1) => "__fs_mkdir",
        ("makedirs", 1) => "__fs_makedirs",
        ("rename", 2) => "__fs_rename",
        ("list_dir", 1) => "__fs_list_dir",
        ("is_dir", 1) => "__fs_is_dir",
        ("is_file", 1) => "__fs_is_file",
        ("is_link", 1) => "__fs_is_link",
        ("stat", 1) => "__fs_stat_path",
        ("lstat", 1) => "__fs_lstat_path",
        ("file_size", 1) => "__fs_file_size",
        ("mtime", 1) => "__fs_mtime",
        ("listen_unix", 1) => "__net_listen_unix",
        ("listen_unix", 2) => "__net_listen_unix_mode",
        ("connect_unix", 1) => "__net_connect_unix",
        ("read_head", 2) => "__fs_read_head",
        ("realpath", 1) => "__fs_realpath",
        ("getcwd", 0) => "__fs_getcwd",
        ("file_mode", 1) => "__fs_file_mode",
        ("chmod", 2) => "__fs_chmod",
        ("read_line", 0) => "__io_read_line",
        ("flush", 0) => "__io_flush",
        ("stdin", 0) => "__io_stdin",
        ("csv_split", 2) => "__csv_split",
        ("csv_join", 2) => "__csv_join",
        ("read_csv", 2) => "__read_csv",
        ("write_csv", 3) => "__write_csv",
        ("regex", 1) => "__regex",
        ("gz_open", 2) => "__gz_open",
        ("connect", 2) => "__net_connect",
        ("listen", 2) => "__net_listen",
        ("getopt", 2) => "__args_getopt",
        _ => return None,
    })
}

/// Does a `break` or a `continue` in these statements leave a loop
/// around them (not one of their own)?
fn exits_loop(ss: &[MirStmt]) -> bool {
    use MirStmtKind as K;
    ss.iter().any(|s| match &s.kind {
        K::Break | K::Continue => true,
        K::If { body, elifs, orelse, .. } => exits_loop(&body.stmts) || elifs.iter().any(|(_, b)| exits_loop(&b.stmts)) || orelse.as_ref().is_some_and(|b| exits_loop(&b.stmts)),
        K::Block { block: body } | K::Unsafe { body } => exits_loop(&body.stmts),
        K::Try { body, handlers, orelse, finally } => {
            exits_loop(&body.stmts)
                || handlers.iter().any(|h| exits_loop(&h.body.stmts))
                || orelse.as_ref().is_some_and(|b| exits_loop(&b.stmts))
                || finally.as_ref().is_some_and(|b| exits_loop(&b.stmts))
        }
        _ => false,
    })
}

/// Does a `break` or a `continue` of an enclosing loop occur in these
/// statements (not one of a loop among them)?
fn has_loop_jump(ss: &[MirStmt]) -> bool {
    use MirStmtKind as K;
    ss.iter().any(|s| match &s.kind {
        K::Break | K::Continue => true,
        K::If { body, elifs, orelse, .. } => has_loop_jump(&body.stmts) || elifs.iter().any(|(_, b)| has_loop_jump(&b.stmts)) || orelse.as_ref().is_some_and(|b| has_loop_jump(&b.stmts)),
        K::Block { block: body } | K::Unsafe { body } => has_loop_jump(&body.stmts),
        K::Try { body, handlers, orelse, finally } => {
            has_loop_jump(&body.stmts)
                || handlers.iter().any(|h| has_loop_jump(&h.body.stmts))
                || orelse.as_ref().is_some_and(|b| has_loop_jump(&b.stmts))
                || finally.as_ref().is_some_and(|b| has_loop_jump(&b.stmts))
        }
        _ => false,
    })
}

/// Each `break` (`continue`) of an enclosing loop in these statements as
/// `flag = 1` (`2`) then `return` (the lifted body's end).
fn lift_jumps(ss: &mut Vec<MirStmt>, flag: &str) {
    use MirStmtKind as K;
    let old = std::mem::take(ss);
    for mut s in old {
        let span = s.span;
        let code = match &s.kind {
            K::Break => Some(1),
            K::Continue => Some(2),
            _ => None,
        };
        if let Some(c) = code {
            let target = MirExpr { kind: MirExprKind::Name(flag.to_string()), ty: Some(Type::Int), span };
            ss.push(MirStmt { kind: K::Assign { target, value: MirExpr { kind: MirExprKind::Int(c), ty: Some(Type::Int), span } }, span });
            ss.push(MirStmt { kind: K::Return { value: None }, span });
            continue;
        }
        match &mut s.kind {
            K::If { body, elifs, orelse, .. } => {
                lift_jumps(&mut body.stmts, flag);
                for (_, b) in elifs.iter_mut() {
                    lift_jumps(&mut b.stmts, flag);
                }
                if let Some(b) = orelse {
                    lift_jumps(&mut b.stmts, flag);
                }
            }
            K::Block { block: body } | K::Unsafe { body } => lift_jumps(&mut body.stmts, flag),
            K::Try { body, .. } => lift_jumps(&mut body.stmts, flag),
            _ => {}
        }
        ss.push(s);
    }
}

/// Does a `with` in these statements close a file where it ends (which
/// may raise after a `return`, a `break` or a `continue` out of it)?
fn closes_files(ss: &[MirStmt]) -> bool {
    use MirStmtKind as K;
    ss.iter().any(|s| match &s.kind {
        K::CloseAtEnd { .. } => true,
        K::If { body, elifs, orelse, .. } => {
            closes_files(&body.stmts) || elifs.iter().any(|(_, b)| closes_files(&b.stmts)) || orelse.as_ref().is_some_and(|b| closes_files(&b.stmts))
        }
        K::While { body, .. } | K::For { body, .. } | K::Block { block: body } | K::Unsafe { body } => closes_files(&body.stmts),
        K::Try { body, handlers, orelse, finally } => {
            closes_files(&body.stmts)
                || handlers.iter().any(|h| closes_files(&h.body.stmts))
                || orelse.as_ref().is_some_and(|b| closes_files(&b.stmts))
                || finally.as_ref().is_some_and(|b| closes_files(&b.stmts))
        }
        _ => false,
    })
}

/// A handler of a `try` starts with `flag = none`: the exit the body had
/// begun (`lift_returns`, `lift_jumps`) was ended by the error.
fn forget_exit(handlers: &mut [crate::mir::MirHandler], flag: MirExpr, none: MirExpr) {
    for h in handlers {
        let set = MirStmtKind::Assign { target: flag.clone(), value: none.clone() };
        h.body.stmts.insert(0, MirStmt { kind: set, span: flag.span });
    }
}

/// Does a `return` of the enclosing function occur in these statements
/// (not in a nested function's)?
fn has_return(ss: &[MirStmt]) -> bool {
    use MirStmtKind as K;
    ss.iter().any(|s| match &s.kind {
        K::Return { .. } => true,
        K::If { body, elifs, orelse, .. } => {
            has_return(&body.stmts) || elifs.iter().any(|(_, b)| has_return(&b.stmts)) || orelse.as_ref().is_some_and(|b| has_return(&b.stmts))
        }
        K::While { body, .. } | K::For { body, .. } | K::Block { block: body } | K::Unsafe { body } => has_return(&body.stmts),
        // a nested try's body is rewritten first: its returns are its
        // flag's, checked after it
        K::Try { handlers, orelse, finally, .. } => {
            handlers.iter().any(|h| has_return(&h.body.stmts))
                || orelse.as_ref().is_some_and(|b| has_return(&b.stmts))
                || finally.as_ref().is_some_and(|b| has_return(&b.stmts))
        }
        _ => false,
    })
}

/// Each `return e` of the enclosing function in these statements as
/// `value = e; flag = true; return` (`with_value`: a return has a value).
fn lift_returns(ss: &mut Vec<MirStmt>, value: &str, flag: &str, with_value: &mut bool) {
    use MirStmtKind as K;
    let old = std::mem::take(ss);
    for mut s in old {
        let span = s.span;
        match &mut s.kind {
            K::Return { value: v } => {
                if let Some(e) = v.take() {
                    *with_value = true;
                    let target = MirExpr { kind: MirExprKind::Name(value.to_string()), ty: Some(Type::Any), span };
                    ss.push(MirStmt { kind: K::Assign { target, value: e }, span });
                }
                let target = MirExpr { kind: MirExprKind::Name(flag.to_string()), ty: Some(Type::Bool), span };
                ss.push(MirStmt { kind: K::Assign { target, value: MirExpr { kind: MirExprKind::Bool(true), ty: Some(Type::Bool), span } }, span });
                ss.push(MirStmt { kind: K::Return { value: None }, span });
                continue;
            }
            K::If { body, elifs, orelse, .. } => {
                lift_returns(&mut body.stmts, value, flag, with_value);
                for (_, b) in elifs.iter_mut() {
                    lift_returns(&mut b.stmts, value, flag, with_value);
                }
                if let Some(b) = orelse {
                    lift_returns(&mut b.stmts, value, flag, with_value);
                }
            }
            K::While { body, .. } | K::For { body, .. } | K::Block { block: body } | K::Unsafe { body } => lift_returns(&mut body.stmts, value, flag, with_value),
            K::Try { handlers, orelse, finally, .. } => {
                for h in handlers.iter_mut() {
                    lift_returns(&mut h.body.stmts, value, flag, with_value);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    lift_returns(&mut b.stmts, value, flag, with_value);
                }
            }
            _ => {}
        }
        ss.push(s);
    }
}

/// Are two expressions of one static type (the right one's `Any`, a
/// literal's unresolved part as `None` in `o == None`, matching any)?
fn type_fits(x: &Type, y: &Type) -> bool {
    match (x, y) {
        (_, Type::Any) => true,
        (Type::Option(p), Type::Option(q)) | (Type::List(p), Type::List(q)) | (Type::Set(p), Type::Set(q)) => type_fits(p, q),
        (Type::Result(p1, p2), Type::Result(q1, q2)) | (Type::Dict(p1, p2), Type::Dict(q1, q2)) => type_fits(p1, q1) && type_fits(p2, q2),
        (Type::Tuple(ps), Type::Tuple(qs)) => ps.len() == qs.len() && ps.iter().zip(qs).all(|(p, q)| type_fits(p, q)),
        (x, y) => x == y,
    }
}

/// May `x in c` search `c`'s typed storage of `elem` for the item `x`?
/// An item of another type (a generic's instance: `def has[T, U](x: T,
/// xs: U)` at a dict and a `list[bool]`) would be converted to `elem`
/// on the way in, so it is searched by the runtime's equality instead,
/// which never equals values of different kinds; an int among floats is
/// widened (`==`'s rule).
fn item_fits(item: &MirExpr, elem: &Type) -> bool {
    let Some(t) = item.ty.as_ref() else { return true };
    let (t, e) = (crate::codegen::strip_qual(t), crate::codegen::strip_qual(elem));
    matches!(t, Type::Any) || type_fits(t, e) || matches!((t, e), (Type::Int, Type::Float))
}

fn same_type(a: &MirExpr, b: &MirExpr) -> bool {
    let fits = type_fits;
    matches!((a.ty.as_ref(), b.ty.as_ref()), (Some(x), Some(y)) if !matches!(crate::codegen::strip_qual(x), Type::Any) && fits(crate::codegen::strip_qual(x), crate::codegen::strip_qual(y)))
}

/// `d`, `d.items()`, `d.keys()` or `d.values()` of a dict named `d`?
fn is_dict_view(e: &MirExpr) -> bool {
    match &e.kind {
        MirExprKind::Name(_) => dict_kv(e).is_some(),
        MirExprKind::Call { func, args, keywords } if args.is_empty() && keywords.is_empty() => matches!(&func.kind,
            MirExprKind::Attr { value, name } if matches!(value.kind, MirExprKind::Name(_)) && dict_kv(value).is_some() && matches!(name.as_str(), "items" | "keys" | "values")),
        _ => false,
    }
}

/// Is this a string?
/// A place reading which twice gives the same value and has no effect:
/// a name, a field of one, an element of one at a name or a literal.
fn pure_place(e: &MirExpr) -> bool {
    match &e.kind {
        MirExprKind::Name(_) => true,
        MirExprKind::Attr { value, .. } => pure_place(value),
        MirExprKind::Index { value, index } => pure_place(value) && matches!(index.kind, MirExprKind::Name(_) | MirExprKind::Int(_)),
        _ => false,
    }
}

/// The program's classes whose instances run no code when they go: no
/// `drop` method, and fields of scalars, strings, other such classes, or
/// lists, sets, dicts, tuples and options of them. A class reached
/// through itself is not one (conservatively).
fn drop_free_classes(m: &MirModule) -> std::collections::HashSet<String> {
    use crate::ast::TypeExpr;
    let classes: Vec<&crate::ast::ClassDef> = m
        .stmts
        .iter()
        .filter_map(|s| match &s.kind {
            MirStmtKind::ClassDef(c) if !c.methods.iter().any(|m| matches!(&m.kind, MirStmtKind::FuncDef(f) if crate::ast::is_destructor(&f.name, &f.params))) => Some(&c.def),
            _ => None,
        })
        .collect();
    fn free(t: &TypeExpr, known: &std::collections::HashSet<String>) -> bool {
        match t {
            TypeExpr::Name(n) => matches!(n.as_str(), "int" | "float" | "bool" | "char" | "str") || crate::num::Num::from_name(n).is_some() || known.contains(n),
            TypeExpr::Generic { name, args } => matches!(name.as_str(), "list" | "set" | "dict" | "Option") && args.iter().all(|a| free(a, known)),
            TypeExpr::Tuple(ts) => ts.iter().all(|a| free(a, known)),
            TypeExpr::Constrained { base, .. } => free(base, known),
            _ => false,
        }
    }
    let mut known = std::collections::HashSet::new();
    loop {
        let more: Vec<String> = classes
            .iter()
            .filter(|c| c.type_params.is_empty() && !known.contains(&c.name) && c.fields.iter().all(|f| free(&f.ty, &known)))
            .map(|c| c.name.clone())
            .collect();
        if more.is_empty() {
            return known;
        }
        known.extend(more);
    }
}

/// Is this a scalar type (a number, a bool, a char)?
fn is_scalar(t: Option<&Type>) -> bool {
    matches!(t.map(crate::codegen::strip_qual), Some(Type::Int | Type::Float | Type::Num(_) | Type::Bool | Type::Char))
}

/// Two expressions that read the same value: names, literals, fields,
/// tuples, elements and calls of them, compared node for node.
fn same_expr(a: &MirExpr, b: &MirExpr) -> bool {
    use MirExprKind as E;
    let all = |xs: &[MirExpr], ys: &[MirExpr]| xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same_expr(x, y));
    match (&a.kind, &b.kind) {
        (E::Name(x), E::Name(y)) => x == y,
        (E::Int(x), E::Int(y)) => x == y,
        (E::Str(x), E::Str(y)) => x == y,
        (E::Char(x), E::Char(y)) => x == y,
        (E::Bool(x), E::Bool(y)) => x == y,
        (E::Attr { value: v, name: n }, E::Attr { value: w, name: m }) => n == m && same_expr(v, w),
        (E::Index { value: v, index: i }, E::Index { value: w, index: j }) => same_expr(v, w) && same_expr(i, j),
        (E::Tuple(xs), E::Tuple(ys)) => all(xs, ys),
        (E::BinOp { op: o, l: l1, r: r1 }, E::BinOp { op: p, l: l2, r: r2 }) => o == p && same_expr(l1, l2) && same_expr(r1, r2),
        (E::Call { func: f, args: xs, keywords: kx }, E::Call { func: g, args: ys, keywords: ky }) => kx.is_empty() && ky.is_empty() && same_expr(f, g) && all(xs, ys),
        _ => false,
    }
}

/// The names an expression reads.
fn names_in(e: &MirExpr, out: &mut Vec<String>) {
    match &e.kind {
        MirExprKind::Name(n) | MirExprKind::Move { name: n } => out.push(n.clone()),
        _ => e.children().into_iter().for_each(|c| names_in(c, out)),
    }
}

/// A number, a boolean, a string or a char: its operators are the
/// language's (no `operator` of the program's runs).
fn scalar(e: &MirExpr) -> bool {
    matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Int | Type::Float | Type::Num(_) | Type::Bool | Type::Str | Type::Char))
}

fn is_str(e: &MirExpr) -> bool {
    matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Str))
}

fn is_list(e: &MirExpr) -> bool {
    matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::List(_)))
}

/// The element type of a set-typed expression.
fn set_elem(e: &MirExpr) -> Option<Type> {
    match crate::codegen::strip_qual(e.ty.as_ref()?) {
        Type::Set(t) => Some((**t).clone()),
        _ => None,
    }
}

/// The key and value types of a dict-typed expression.
fn dict_kv(e: &MirExpr) -> Option<Vec<Type>> {
    match crate::codegen::strip_qual(e.ty.as_ref()?) {
        Type::Dict(k, v) => Some(vec![(**k).clone(), (**v).clone()]),
        _ => None,
    }
}

/// The element type of a list-typed expression.
fn list_elem(e: &MirExpr) -> Option<Type> {
    match crate::codegen::strip_qual(e.ty.as_ref()?) {
        Type::List(t) => Some((**t).clone()),
        _ => None,
    }
}

/// An ndarray expression's element type, as the library instances it
/// (runtime/std/array.pat), and its rank.
fn array_of(e: &MirExpr) -> Option<(Type, i128)> {
    match crate::codegen::strip_qual(e.ty.as_ref()?) {
        Type::Array(t, n) => match **n {
            Type::Const(r) => Some((crate::mir::library_elem(t), r)),
            _ => None,
        },
        _ => None,
    }
}

/// The items of an ndarray subscript: a tuple's, or the one index.
fn subscript_items(index: &MirExpr) -> Option<Vec<MirExpr>> {
    match (&index.kind, index.ty.as_ref().map(crate::codegen::strip_qual)) {
        (MirExprKind::Tuple(items), _) => Some(items.clone()),
        // a tuple held in a name: its fields
        (MirExprKind::Name(_), Some(Type::Tuple(ts))) => Some(
            ts.iter()
                .enumerate()
                .map(|(j, t)| MirExpr {
                    kind: MirExprKind::Index { value: Box::new(index.clone()), index: Box::new(int_lit(j as i128, index.span)) },
                    ty: Some(t.clone()),
                    span: index.span,
                })
                .collect(),
        ),
        (_, Some(Type::Tuple(_))) => None,
        _ => Some(vec![index.clone()]),
    }
}

/// A subscript item `lo:hi` (`__slice(lo, hi)`): its bounds.
fn slice_bounds(e: &MirExpr) -> Option<(MirExpr, MirExpr)> {
    match &e.kind {
        MirExprKind::Call { func, args, .. } if matches!(&func.kind, MirExprKind::Name(n) if n == "__slice") && args.len() == 2 => {
            Some((args[0].clone(), args[1].clone()))
        }
        _ => None,
    }
}

/// An int literal.
fn int_lit(v: i128, span: crate::lexer::Span) -> MirExpr {
    MirExpr { kind: MirExprKind::Int(v), ty: Some(Type::Int), span }
}

/// A list of ints.
fn int_list(items: Vec<MirExpr>, span: crate::lexer::Span) -> MirExpr {
    MirExpr { kind: MirExprKind::List(items), ty: Some(Type::List(Box::new(Type::Int))), span }
}

/// An ndarray shape argument (an int, or a tuple of them) as a list.
fn shape_list(e: &MirExpr) -> Option<MirExpr> {
    match e.ty.as_ref().map(crate::codegen::strip_qual)? {
        Type::Int => Some(int_list(vec![e.clone()], e.span)),
        Type::Tuple(_) => subscript_items(e).map(|items| int_list(items, e.span)),
        _ => None,
    }
}

/// The library's code of an element-wise operator (`__array_op`).
fn array_op_code(op: crate::ast::BinOp) -> Option<i128> {
    use crate::ast::BinOp as B;
    Some(match op {
        B::Add => 0,
        B::Sub => 1,
        B::Mul => 2,
        B::Div => 3,
        B::Mod => 4,
        _ => return None,
    })
}

impl Rewriter<'_> {
    /// `a == b` at their type: a string's `__str_eq`, a container's
    /// instance (runtime/core/value.pat); None for a scalar (native) or the
    /// runtime's.
    fn eq_call(&self, a: MirExpr, b: MirExpr, span: crate::lexer::Span) -> Option<MirExpr> {
        let t = a.ty.as_ref().map(crate::codegen::strip_qual).cloned()?;
        if t == Type::Str {
            return self.call_named("__str_eq".to_string(), vec![a, b], Some(Type::Bool), span);
        }
        if t == Type::Type {
            return self.call_named("__type_eq".to_string(), vec![a, b], Some(Type::Bool), span);
        }
        // two simds: every lane at once, a vector comparison (the
        // lowering's)
        if matches!(t, Type::Simd(..)) {
            return None;
        }
        // two pointers: the same address
        if matches!(t, Type::Ptr(_)) {
            let addr = |p: MirExpr| {
                let f = MirExpr { kind: MirExprKind::Attr { value: Box::new(p), name: "addr".to_string() }, ty: Some(Type::Function(vec![], Box::new(Type::Int))), span };
                MirExpr { kind: MirExprKind::Call { func: Box::new(f), args: vec![], keywords: vec![] }, ty: Some(Type::Int), span }
            };
            return Some(MirExpr { kind: MirExprKind::Compare { ops: vec![crate::ast::CompOp::Eq], operands: vec![addr(a), addr(b)] }, ty: Some(Type::Bool), span });
        }
        let (f, args) = crate::mir::eq_instance(&t)?;
        self.call_named(instance_name(&f, &args), vec![a, b], Some(Type::Bool), span)
    }

    /// `__fmt_value(b, x)`: the formatter of x's type (runtime/std/fmt.pat) —
    /// a scalar's, a container's instance, the type's `Display`, or the
    /// runtime's display of x's box.
    fn fmt_value(&self, b: MirExpr, x: MirExpr, span: crate::lexer::Span) -> MirExpr {
        let t = x.ty.as_ref().map(crate::codegen::strip_qual).cloned().unwrap_or(Type::Any);
        let call = |f: &str, arg: MirExpr| self.call_named(f.to_string(), vec![b.clone(), arg], Some(Type::None), span);
        let typed = |kind: MirExprKind, ty: Type| MirExpr { kind, ty: Some(ty), span };
        let direct = match &t {
            Type::Int => call("__fmt_int", x.clone()),
            Type::Float => call("__fmt_float", x.clone()),
            Type::Bool => call("__fmt_bool", x.clone()),
            Type::Char => call("__fmt_char", x.clone()),
            Type::Str => call("__fmt_str", x.clone()),
            Type::None => call("__fmt_none", x.clone()),
            // a fixed-width integer within `int`: its value
            Type::Num(k) if k.is_int() && *k != crate::num::Num::U64 => {
                let int = MirExprKind::Call { func: Box::new(typed(MirExprKind::Name("int".to_string()), Type::Function(vec![t.clone()], Box::new(Type::Int)))), args: vec![x.clone()], keywords: vec![] };
                call("__fmt_int", typed(int, Type::Int))
            }
            Type::Num(k) if !k.is_int() => call(
                match k {
                    crate::num::Num::F32 => "__fmt_float32",
                    crate::num::Num::F16 => "__fmt_float16",
                    _ => "__fmt_bfloat16",
                },
                x.clone(),
            ),
            Type::Num(crate::num::Num::U64) => call("__fmt_uint64", x.clone()),
            Type::Type => call("__fmt_type_value", x.clone()),
            Type::Class(n, _) | Type::Enum(n, _) if self.display.contains(n) => {
                let fmt = MirExprKind::Attr { value: Box::new(x.clone()), name: "fmt".to_string() };
                let s = MirExprKind::Call { func: Box::new(typed(fmt, Type::Function(vec![], Box::new(Type::Str)))), args: vec![], keywords: vec![] };
                call("__fmt_str", typed(s, Type::Str))
            }
            // a Channel: `Channel(<items queued>)`; an Atomic: `Atomic(<value>)`
            Type::Class(..) if let Some(shared) = crate::mir::shared_of(&t) => match shared {
                (_, Some(item)) => {
                    let f = instance_name("__fmt_chan", &[crate::mir::library_elem(item)]);
                    self.call_named(f, vec![b.clone(), x.clone()], Some(Type::None), span)
                }
                (_, None) => self.call_named("__fmt_atomic".to_string(), vec![b.clone(), x.clone()], Some(Type::None), span),
            },
            // a Mutex or an RwLock: `Mutex(<value>)`; an Arc, an Rc or a
            // guard: the value behind it
            Type::Class(n, _) if let Some((_, held)) = crate::mir::sync_of(&t) => match crate::mir::sync_deref_call(&t) {
                Some((f, inner)) if (self.has)(&f) => {
                    let ft = Type::Function(vec![t.clone()], Box::new(inner.clone()));
                    let v = MirExpr { kind: MirExprKind::Call { func: Box::new(typed(MirExprKind::Name(f), ft)), args: vec![x.clone()], keywords: vec![] }, ty: Some(inner), span };
                    Some(self.fmt_value(b.clone(), v, span))
                }
                Some(_) => None,
                None => {
                    let v = crate::mir::library_elem(held);
                    let name = MirExpr { kind: MirExprKind::Str(n.clone()), ty: Some(Type::Str), span };
                    self.call_named(instance_name("__fmt_lock", &[t.clone(), v]), vec![b.clone(), x.clone(), name], Some(Type::None), span)
                }
            },
            // a class or enum of the program: its generated formatter
            Type::Class(n, args) | Type::Enum(n, args) => {
                let f = crate::codegen::type_formatter_name(n);
                let f = if args.is_empty() { f } else { instance_name(&f, args) };
                self.call_named(f, vec![b.clone(), x.clone()], Some(Type::None), span)
            }
            t => crate::mir::fmt_instance(t).and_then(|(f, args)| self.call_named(instance_name(&f, &args), vec![b.clone(), x.clone()], Some(Type::None), span)),
        };
        direct.unwrap_or_else(|| {
            let boxed = MirExprKind::Call { func: Box::new(typed(MirExprKind::Name("__box".to_string()), Type::Function(vec![t.clone()], Box::new(Type::Int)))), args: vec![x], keywords: vec![] };
            call("__fmt_boxed", typed(boxed, Type::Int)).expect("FMT_CORE is linked (has_fmt)")
        })
    }

    /// `__fmt_value(b, x)` as statements: a tuple of four or more, or a
    /// simd, element by element (`fmt_parts`; x held in a temporary
    /// unless a name), anything else the one call of `fmt_value`.
    fn fmt_stmts(&mut self, b: MirExpr, x: MirExpr, span: crate::lexer::Span, out: &mut Vec<MirStmt>) {
        let t = x.ty.as_ref().map(crate::codegen::strip_qual).cloned().unwrap_or(Type::Any);
        let Some((open, elems, close)) = crate::mir::fmt_parts(&t) else {
            out.push(MirStmt { kind: MirStmtKind::Expr { expr: self.fmt_value(b, x, span) }, span });
            return;
        };
        let x = if matches!(x.kind, MirExprKind::Name(_)) {
            x
        } else {
            self.counter += 1;
            let name = format!("__fmtv{}", self.counter);
            out.push(MirStmt { kind: MirStmtKind::Let { mutable: false, name: name.clone(), value: x.clone() }, span });
            MirExpr { kind: MirExprKind::Name(name), ty: x.ty.clone(), span }
        };
        let text = |me: &Self, s: &str| {
            let lit = MirExpr { kind: MirExprKind::Str(s.to_string()), ty: Some(Type::Str), span };
            let call = me.call_named("__fmt_str".to_string(), vec![b.clone(), lit], Some(Type::None), span).expect("FMT_CORE is linked (has_fmt)");
            MirStmt { kind: MirStmtKind::Expr { expr: call }, span }
        };
        out.push(text(self, open));
        // a simd's lanes: a loop over them (one formatter call, whatever
        // the lane count)
        if let Type::Simd(lane, _) = &t {
            use MirStmtKind as K;
            let typed = |kind: MirExprKind, ty: Type| MirExpr { kind, ty: Some(ty), span };
            self.counter += 1;
            let i = format!("__fmti{}", self.counter);
            let i_e = typed(MirExprKind::Name(i.clone()), Type::Int);
            out.push(MirStmt { kind: K::Let { mutable: true, name: i.clone(), value: int_lit(0, span) }, span });
            let sep = MirStmt {
                kind: K::If {
                    cond: typed(MirExprKind::Compare { ops: vec![crate::ast::CompOp::Gt], operands: vec![i_e.clone(), int_lit(0, span)] }, Type::Bool),
                    body: MirBlock { stmts: vec![text(self, ", ")], drops: vec![] },
                    elifs: vec![],
                    orelse: None,
                },
                span,
            };
            let mut stmts = vec![sep];
            let el = typed(MirExprKind::Index { value: Box::new(x.clone()), index: Box::new(i_e.clone()) }, (**lane).clone());
            self.fmt_stmts(b.clone(), el, span, &mut stmts);
            let incr = typed(MirExprKind::BinOp { op: crate::ast::BinOp::Add, l: Box::new(i_e.clone()), r: Box::new(int_lit(1, span)) }, Type::Int);
            stmts.push(MirStmt { kind: K::Assign { target: i_e.clone(), value: incr }, span });
            let cond = typed(MirExprKind::Compare { ops: vec![crate::ast::CompOp::Lt], operands: vec![i_e, int_lit(elems.len() as i128, span)] }, Type::Bool);
            out.push(MirStmt { kind: K::While { cond, body: MirBlock { stmts, drops: vec![] } }, span });
            out.push(text(self, close));
            return;
        }
        for (i, et) in elems.into_iter().enumerate() {
            if i > 0 {
                out.push(text(self, ", "));
            }
            let el = MirExpr { kind: MirExprKind::Index { value: Box::new(x.clone()), index: Box::new(int_lit(i as i128, span)) }, ty: Some(et), span };
            self.fmt_stmts(b.clone(), el, span, out);
        }
        out.push(text(self, close));
    }

    /// A call of the library's `op` at the element type of `xs` (None
    /// when the module has no such instance).
    fn call(&self, op: &str, elem: &Type, args: Vec<MirExpr>, ty: Option<Type>, span: crate::lexer::Span) -> Option<MirExpr> {
        self.call_named(instance_name(op, std::slice::from_ref(elem)), args, ty, span)
    }

    /// The pieces of a string expression joined by `+` (a call of
    /// `__str_concat*` this rewrite made), or the expression itself.
    fn concat_parts(&self, e: MirExpr) -> Vec<MirExpr> {
        match &e.kind {
            MirExprKind::Call { func, args, .. }
                if matches!(&func.kind, MirExprKind::Name(n) if n == "__str_concat" || n == "__str_concat3" || n == "__str_concat4") =>
            {
                args.iter().filter(|a| !matches!(&a.kind, MirExprKind::Str(s) if s.is_empty())).cloned().collect()
            }
            _ => vec![e],
        }
    }

    /// Is `target` a local string variable a string can be appended to in
    /// place (`__str_append`)? Not a global (another thread may read it),
    /// not a parameter (borrowed: the caller's string).
    fn appendable(&self, target: &MirExpr) -> bool {
        match &target.kind {
            MirExprKind::Name(n) => is_str(target) && !self.defined.contains(n) && !self.params.contains(n) && (self.has)("__str_append"),
            _ => false,
        }
    }

    /// `s = s + ...` as `__str_append(s, the rest joined)`, when the joined
    /// value (a `__str_concat*` call of this rewrite) starts with s.
    fn append_to(&self, target: &MirExpr, value: &MirExpr, span: crate::lexer::Span) -> Option<MirExpr> {
        let MirExprKind::Name(n) = &target.kind else { return None };
        let parts = self.concat_parts(value.clone());
        if parts.len() < 2 || !matches!(&parts[0].kind, MirExprKind::Name(m) if m == n) {
            return None;
        }
        let rest = self.concat(parts[1..].to_vec(), span)?;
        self.call_named("__str_append".to_string(), vec![parts[0].clone(), rest], Some(Type::Str), span)
    }

    /// Strings joined, four at a time from the left (runtime/std/fmt.pat).
    fn concat(&self, parts: Vec<MirExpr>, span: crate::lexer::Span) -> Option<MirExpr> {
        let mut acc: Option<MirExpr> = None;
        let mut rest = parts.into_iter().peekable();
        while rest.peek().is_some() {
            let mut group: Vec<MirExpr> = acc.take().into_iter().collect();
            while group.len() < 4 {
                match rest.next() {
                    Some(p) => group.push(p),
                    None => break,
                }
            }
            let f = match group.len() {
                1 => return Some(group.remove(0)),
                2 => "__str_concat",
                3 => "__str_concat3",
                _ => "__str_concat4",
            };
            acc = Some(self.call_named(f.to_string(), group, Some(Type::Str), span)?);
        }
        acc
    }

    /// A count of a list, dict, set or string (the library's), if the
    /// module has it.
    fn len_call(&self, x: MirExpr, span: crate::lexer::Span) -> Option<MirExpr> {
        let int = Some(Type::Int);
        match crate::codegen::strip_qual(x.ty.as_ref()?).clone() {
            Type::List(e) => self.call("__list_len", &e, vec![x], int, span),
            Type::Set(e) => self.call("__set_len", &e, vec![x], int, span),
            Type::Dict(k, v) => self.call_named(instance_name("__dict_len", &[*k, *v]), vec![x], int, span),
            Type::Str => self.call_named("__str_len".to_string(), vec![x], int, span),
            Type::Array(e, _) => self.call("__array_len", &crate::mir::library_elem(&e), vec![x], int, span),
            _ => None,
        }
    }

    /// `__str_of(x)` at x's type (runtime/std/fmt.pat), if the module has it.
    fn str_of(&self, x: MirExpr, span: crate::lexer::Span) -> Option<MirExpr> {
        let t = x.ty.as_ref().map(crate::codegen::strip_qual).cloned().unwrap_or(Type::Any);
        self.call_named(instance_name("__str_of", &[crate::mir::library_elem(&t)]), vec![x], Some(Type::Str), span)
    }

    /// `a[i, j]` (an element) or `a[i, lo:hi]` (a view) of an ndarray,
    /// at the library's instance.
    fn array_index(&self, a: &MirExpr, index: &MirExpr, ty: Option<Type>, span: crate::lexer::Span) -> Option<MirExpr> {
        let (elem, rank) = array_of(a)?;
        if let Some(i) = unchecked_index(index) {
            return self.call("__array_uget1", &elem, vec![a.clone(), i.clone()], ty, span);
        }
        let items = subscript_items(index)?;
        if items.len() as i128 == rank && items.iter().all(|c| slice_bounds(c).is_none()) {
            let (f, mut args) = self.array_element(a, items, span);
            return self.call(&format!("__array_get{}", f), &elem, args, ty, span);
        }
        let spec = self.array_spec(&items, span);
        self.call("__array_view", &elem, vec![a.clone(), spec], ty, span)
    }

    /// The suffix and the arguments of an element access: `1`, `2`, `3`
    /// with the indices, `n` with a list of them.
    fn array_element(&self, a: &MirExpr, items: Vec<MirExpr>, span: crate::lexer::Span) -> (String, Vec<MirExpr>) {
        if items.len() <= 3 {
            let mut args = vec![a.clone()];
            let n = items.len();
            args.extend(items);
            (n.to_string(), args)
        } else {
            ("n".to_string(), vec![a.clone(), int_list(items, span)])
        }
    }

    /// A subscript's items as `__array_view`'s list: three ints an item.
    fn array_spec(&self, items: &[MirExpr], span: crate::lexer::Span) -> MirExpr {
        let mut spec = Vec::new();
        for c in items {
            match slice_bounds(c) {
                Some((lo, hi)) => spec.extend([int_lit(1, span), lo, hi]),
                None => spec.extend([int_lit(0, span), c.clone(), int_lit(0, span)]),
            }
        }
        int_list(spec, span)
    }

    /// `a[...] = v` of an ndarray: an element stored, or a view's
    /// elements assigned.
    fn array_store(&self, a: &MirExpr, index: &MirExpr, v: MirExpr, span: crate::lexer::Span) -> Option<MirExpr> {
        let (elem, rank) = array_of(a)?;
        if let Some(i) = unchecked_index(index) {
            return self.call("__array_uset1", &elem, vec![a.clone(), i.clone(), v], Some(Type::None), span);
        }
        let items = subscript_items(index)?;
        let none = Some(Type::None);
        if items.len() as i128 == rank && items.iter().all(|c| slice_bounds(c).is_none()) {
            let (f, mut args) = self.array_element(a, items, span);
            args.push(v);
            return self.call(&format!("__array_set{}", f), &elem, args, none, span);
        }
        let spec = self.array_spec(&items, span);
        self.call("__array_assign", &elem, vec![a.clone(), spec, v], none, span)
    }

    /// `l op r` element by element, an operand an ndarray (the other a
    /// scalar in every element).
    fn array_arith(&self, op: crate::ast::BinOp, l: &MirExpr, r: &MirExpr, ty: Option<Type>, span: crate::lexer::Span) -> Option<MirExpr> {
        let code = int_lit(array_op_code(op)?, span);
        match (array_of(l), array_of(r)) {
            (Some((elem, _)), Some(_)) => self.call("__array_binop", &elem, vec![l.clone(), r.clone(), code], ty, span),
            (Some((elem, _)), None) => self.call("__array_binop_s", &elem, vec![l.clone(), r.clone(), code], ty, span),
            (None, Some((elem, _))) => self.call("__array_s_binop", &elem, vec![l.clone(), r.clone(), code], ty, span),
            _ => None,
        }
    }

    /// An ndarray's method, `matmul`, or a constructor (`__ndarray1`,
    /// `__ndarray2`), at the library's instance.
    fn array_call(&self, func: &MirExpr, args: &[MirExpr], ty: Option<Type>, span: crate::lexer::Span) -> Option<MirExpr> {
        match &func.kind {
            MirExprKind::Attr { value, name } => {
                let (elem, _) = array_of(value)?;
                let a = (**value).clone();
                match (name.as_str(), args) {
                    ("shape" | "size" | "clone" | "to_list" | "sum" | "mean" | "min" | "max" | "argmin" | "argmax" | "transpose", []) => {
                        self.call(&format!("__array_{}", name), &elem, vec![a], ty, span)
                    }
                    ("reshape" | "broadcast_to" | "into_shape", [s]) => self.call(&format!("__array_{}", name), &elem, vec![a, shape_list(s)?], ty, span),
                    _ => None,
                }
            }
            MirExprKind::Name(n) if n == "matmul" && !self.defined.contains(n) && args.len() == 2 => {
                let (elem, _) = array_of(&args[0])?;
                self.call("__array_matmul", &elem, args.to_vec(), ty, span)
            }
            // std.math of an ndarray, element by element
            MirExprKind::Name(n) if crate::num::MATH1.contains(&n.as_str()) && !self.defined.contains(n) && args.len() == 1 => {
                let (elem, _) = array_of(&args[0])?;
                let code = crate::num::MATH1.iter().position(|m| m == n)? as i128;
                let f = match elem {
                    Type::Num(crate::num::Num::F32) => "__array_math_f32",
                    Type::Float => "__array_math_f",
                    _ => return None,
                };
                self.call_named(f.to_string(), vec![args[0].clone(), int_lit(code, span)], ty, span)
            }
            MirExprKind::Name(n) if n == "inv" && !self.defined.contains(n) && args.len() == 1 => {
                let (elem, _) = array_of(&args[0])?;
                self.call("__array_inv", &elem, args.to_vec(), ty, span)
            }
            MirExprKind::Name(n) if n == "eigh" && !self.defined.contains(n) && args.len() == 1 => {
                let (elem, _) = array_of(&args[0])?;
                self.call("__array_eigh", &elem, args.to_vec(), ty, span)
            }
            MirExprKind::Name(n) if n == "__ndarray1" && args.len() == 3 => {
                let elem = match crate::codegen::strip_qual(ty.as_ref()?) {
                    Type::Array(t, _) => crate::mir::library_elem(t),
                    _ => return None,
                };
                match args[0].ty.as_ref().map(crate::codegen::strip_qual)? {
                    Type::List(_) => self.call("__array_of_list", &elem, args.to_vec(), ty, span),
                    _ => self.call_named("__array_of_range".to_string(), args[..2].to_vec(), ty, span),
                }
            }
            MirExprKind::Name(n) if n == "__ndarray2" && args.len() == 4 => {
                let elem = match crate::codegen::strip_qual(ty.as_ref()?) {
                    Type::Array(t, _) => crate::mir::library_elem(t),
                    _ => return None,
                };
                self.call("__array_full", &elem, vec![shape_list(&args[0])?, args[1].clone(), args[2].clone()], ty, span)
            }
            _ => None,
        }
    }

    /// A call of the library's instance `name`, if the module has it.
    /// `c.send(x)`, `a.load()`, ...: a Channel's or an Atomic's method
    /// as runtime/std/sync.pat's function (`clone` shares).
    fn shared_call(&self, value: &MirExpr, name: &str, args: &[MirExpr], ty: Option<Type>, span: crate::lexer::Span) -> Option<MirExpr> {
        let t = crate::codegen::strip_qual(value.ty.as_ref()?).clone();
        let mut all = vec![value.clone()];
        all.extend(args.iter().cloned());
        if name == "clone" && args.is_empty() {
            return self.call_named(instance_name("__sync_share", &[t.clone()]), all, ty, span);
        }
        match crate::mir::shared_of(&t)? {
            (_, Some(item)) => {
                let &(_, _, f) = crate::mir::CHAN_OPS.iter().find(|(m, n, _)| *m == name && *n == args.len())?;
                // recv waits, try_recv does not
                match name {
                    "recv" => all.push(int_lit(1, span)),
                    "try_recv" => all.push(int_lit(0, span)),
                    _ => {}
                }
                self.call(f, &crate::mir::library_elem(item), all, ty, span)
            }
            (_, None) => {
                let &(_, _, f) = crate::mir::ATOMIC_OPS.iter().find(|(m, n, _)| *m == name && *n == args.len())?;
                self.call_named(f.to_string(), all, ty, span)
            }
        }
    }

    /// Whether runtime/std/fmt.pat's core (`FMT_CORE`) is linked: the
    /// rewrites of `print` and `__fmt_value` call these functions
    /// without asking again.
    fn has_fmt(&self) -> bool {
        FMT_CORE.iter().all(|n| (self.has)(n))
    }

    fn call_named(&self, name: String, args: Vec<MirExpr>, ty: Option<Type>, span: crate::lexer::Span) -> Option<MirExpr> {
        if !(self.has)(&name) {
            return None;
        }
        let ret = ty.clone().unwrap_or(Type::None);
        let ft = Type::Function(args.iter().map(|a| a.ty.clone().unwrap_or(Type::Any)).collect(), Box::new(ret));
        Some(MirExpr {
            kind: MirExprKind::Call {
                func: Box::new(MirExpr { kind: MirExprKind::Name(name), ty: Some(ft), span }),
                args,
                keywords: vec![],
            },
            ty,
            span,
        })
    }

    /// An expression whose evaluation runs no code of the program's and
    /// changes no dict: literals, names, fields, tuples, list elements,
    /// the operators of numbers, booleans, strings and chars, `o.unwrap()`,
    /// `o.unwrap_or(x)`, the conversions, `min`, `max` and `abs` of them;
    /// and `d.get(k)`, `d[k]` of the one pair `dk` (none for a key).
    fn effect_free(&self, e: &MirExpr, dk: Option<(&MirExpr, &MirExpr)>) -> bool {
        use MirExprKind as E;
        let ef = |x: &MirExpr| self.effect_free(x, dk);
        let the_pair = |d: &MirExpr, k: &MirExpr| dk.is_some_and(|(d0, k0)| same_expr(d, d0) && same_expr(k, k0));
        match &e.kind {
            E::Int(_) | E::Float(_) | E::NumLit(..) | E::Str(_) | E::Char(_) | E::Bool(_) | E::None | E::Name(_) | E::Move { .. } => true,
            E::Attr { value, .. } => ef(value),
            E::Tuple(xs) => xs.iter().all(ef),
            E::BinOp { l, r, .. } => scalar(l) && scalar(r) && ef(l) && ef(r),
            E::UnaryOp { e: x, .. } | E::Not(x) => scalar(x) && ef(x),
            E::BoolOp { values, .. } => values.iter().all(|x| scalar(x) && ef(x)),
            E::Compare { ops, operands } => !ops.iter().any(|o| matches!(o, crate::ast::CompOp::In | crate::ast::CompOp::NotIn)) && operands.iter().all(|x| scalar(x) && ef(x)),
            E::Cond { test, body, orelse } => ef(test) && ef(body) && ef(orelse),
            E::Index { value, index } if dict_kv(value).is_some() => the_pair(value, index),
            E::Index { value, index } => list_elem(value).is_some() && scalar(index) && ef(value) && ef(index),
            E::Call { func, args, keywords } if keywords.is_empty() => match &func.kind {
                E::Attr { value, name } if dict_kv(value).is_some() => name == "get" && args.len() == 1 && the_pair(value, &args[0]),
                E::Attr { value, name } if matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Option(_))) => {
                    matches!((name.as_str(), args.len()), ("unwrap", 0) | ("unwrap_or", 1)) && ef(value) && args.iter().all(ef)
                }
                E::Name(n) if !self.defined.contains(n) && (matches!(n.as_str(), "int" | "float" | "bool" | "abs" | "min" | "max") || crate::num::Num::from_name(n).is_some()) => {
                    args.iter().all(|a| scalar(a) && ef(a))
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Replace the reads of the pair (d, k) in an expression by reads at
    /// its position: `d.get(k)` → `__dict_get_at(d, at)`, `d[k]` →
    /// `__dict_fetch_at(d, key, at)`. Returns how many, None when the
    /// library has not the instances.
    fn reads_at(&self, e: &mut MirExpr, d: &MirExpr, k: &MirExpr, key: &MirExpr, at: &MirExpr, kv: &[Type]) -> Option<usize> {
        let span = e.span;
        let new = match &e.kind {
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && same_expr(&args[0], k) => match &func.kind {
                MirExprKind::Attr { value, name } if name == "get" && same_expr(value, d) => Some(self.call_named(instance_name("__dict_get_at", kv), vec![d.clone(), at.clone()], e.ty.clone(), span)?),
                _ => None,
            },
            MirExprKind::Index { value, index } if same_expr(value, d) && same_expr(index, k) => {
                Some(self.call_named(instance_name("__dict_fetch_at", kv), vec![d.clone(), key.clone(), at.clone()], e.ty.clone(), span)?)
            }
            _ => None,
        };
        if let Some(new) = new {
            *e = new;
            return Some(1);
        }
        let mut n = 0;
        for c in e.children_mut() {
            n += self.reads_at(c, d, k, key, at, kv)?;
        }
        Some(n)
    }

    /// `d[k] = e` or `d[k] op= v` as a store at the pair's position
    /// (`__dict_put_at`), the reads of the pair in e or v at it too; None
    /// when e or v may run code of the program's, or (`must_read`) e does
    /// not read the pair. Returns the statement and how many reads.
    fn store_at(&self, s: &MirStmt, d: &MirExpr, k: &MirExpr, key: &MirExpr, at: &MirExpr, kv: &[Type], must_read: bool) -> Option<(MirStmt, usize)> {
        use MirStmtKind as K;
        let span = s.span;
        let (new, reads) = match &s.kind {
            K::Assign { value, .. } => {
                if !self.effect_free(value, Some((d, k))) {
                    return None;
                }
                let mut v = value.clone();
                let n = self.reads_at(&mut v, d, k, key, at, kv)?;
                if must_read && n == 0 {
                    return None;
                }
                (v, n)
            }
            K::AugAssign { op, value, .. } => {
                if !self.effect_free(value, Some((d, k))) || !matches!(crate::codegen::strip_qual(&kv[1]), Type::Int | Type::Float | Type::Num(_) | Type::Bool | Type::Str | Type::Char) {
                    return None;
                }
                let mut v = value.clone();
                let n = self.reads_at(&mut v, d, k, key, at, kv)?;
                let cur = self.call_named(instance_name("__dict_fetch_at", kv), vec![d.clone(), key.clone(), at.clone()], Some(kv[1].clone()), span)?;
                (MirExpr { kind: MirExprKind::BinOp { op: *op, l: Box::new(cur), r: Box::new(v) }, ty: Some(kv[1].clone()), span }, n + 1)
            }
            _ => return None,
        };
        let call = self.call_named(instance_name("__dict_put_at", kv), vec![d.clone(), key.clone(), at.clone(), new], Some(Type::None), span)?;
        Some((MirStmt { kind: K::Expr { expr: call }, span }, reads))
    }

    /// The leading statements of an `if k in d:` branch rewritten at the
    /// pair's position, while nothing can move the pair: stores of the
    /// pair (in the branch where it is absent, the first appends it and
    /// ends the rewrite), and bindings of other names to values that run
    /// no code of the program's. Returns how many reads and stores.
    fn branch_at(&self, b: &mut MirBlock, d: &MirExpr, k: &MirExpr, key: &MirExpr, at: &MirExpr, kv: &[Type], present: bool) -> Option<usize> {
        use MirStmtKind as K;
        let mut held = vec![];
        names_in(d, &mut held);
        names_in(k, &mut held);
        let mut n = 0;
        for st in b.stmts.iter_mut() {
            match &mut st.kind {
                K::Assign { target, .. } | K::AugAssign { target, .. }
                    if matches!(&target.kind, MirExprKind::Index { value, index } if same_expr(value, d) && same_expr(index, k)) =>
                {
                    if !present && matches!(st.kind, K::AugAssign { .. }) {
                        break;
                    }
                    let Some((new, _)) = self.store_at(st, d, k, key, at, kv, false) else { break };
                    *st = new;
                    n += 1;
                    if !present {
                        break;
                    }
                }
                K::Let { name, value, .. } if !held.contains(name) && self.effect_free(value, Some((d, k))) => n += self.reads_at(value, d, k, key, at, kv)?,
                K::Assign { target: MirExpr { kind: MirExprKind::Name(name), .. }, value } if !held.contains(name) && self.effect_free(value, Some((d, k))) => {
                    n += self.reads_at(value, d, k, key, at, kv)?
                }
                _ => break,
            }
        }
        Some(n)
    }

    /// One probe for an update of a dict's pair (runtime/core/dict.pat,
    /// `__dict_pos`): `d[k] = e` where e reads `d.get(k)` or `d[k]`,
    /// `d[k] op= v`, and `if k in d:` (or `not in`) whose branches start
    /// with stores or reads of the pair. The position is taken once, the
    /// reads and the store are at it; only where nothing between can move
    /// the pair (`effect_free`). The statements to rewrite instead, or
    /// None.
    fn one_probe(&mut self, s: &MirStmt) -> Option<Vec<MirStmt>> {
        use MirStmtKind as K;
        let span = s.span;
        let (d, k) = match &s.kind {
            K::Assign { target, .. } | K::AugAssign { target, .. } => match &target.kind {
                MirExprKind::Index { value, index } => (&**value, &**index),
                _ => return None,
            },
            K::If { cond, elifs, .. } if elifs.is_empty() => match &cond.kind {
                MirExprKind::Compare { ops, operands } if ops.len() == 1 && matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn) && operands.len() == 2 => (&operands[1], &operands[0]),
                _ => return None,
            },
            _ => return None,
        };
        let kv = dict_kv(d)?;
        if !pure_place(d) || !self.effect_free(k, None) || !item_fits(k, &kv[0]) {
            return None;
        }
        let mut out = vec![];
        // the key evaluated once: a temporary unless a name or a literal
        let key = if matches!(k.kind, MirExprKind::Name(_) | MirExprKind::Int(_) | MirExprKind::Str(_) | MirExprKind::Char(_) | MirExprKind::Bool(_)) {
            k.clone()
        } else {
            self.counter += 1;
            let name = format!("__dict_k{}", self.counter);
            out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: k.clone() }, span });
            MirExpr { kind: MirExprKind::Name(name), ty: k.ty.clone(), span: k.span }
        };
        self.counter += 1;
        let at_name = format!("__dict_at{}", self.counter);
        let at = MirExpr { kind: MirExprKind::Name(at_name.clone()), ty: Some(Type::Int), span };
        let pos = self.call_named(instance_name("__dict_pos", &kv), vec![d.clone(), key.clone()], Some(Type::Int), span)?;
        out.push(MirStmt { kind: K::Let { mutable: false, name: at_name, value: pos }, span });
        match &s.kind {
            K::If { cond, body, orelse, .. } => {
                let MirExprKind::Compare { ops, .. } = &cond.kind else { unreachable!() };
                let present = ops[0] == crate::ast::CompOp::In;
                let mut body = body.clone();
                let mut orelse = orelse.clone();
                let mut n = self.branch_at(&mut body, d, k, &key, &at, &kv, present)?;
                if let Some(o) = orelse.as_mut() {
                    n += self.branch_at(o, d, k, &key, &at, &kv, !present)?;
                }
                if n == 0 {
                    return None;
                }
                let op = if present { crate::ast::CompOp::GtEq } else { crate::ast::CompOp::Lt };
                let test = MirExpr { kind: MirExprKind::Compare { ops: vec![op], operands: vec![at.clone(), int_lit(0, span)] }, ty: Some(Type::Bool), span: cond.span };
                out.push(MirStmt { kind: K::If { cond: test, body, elifs: vec![], orelse }, span });
            }
            _ => {
                let must_read = matches!(s.kind, K::Assign { .. });
                let (st, _) = self.store_at(s, d, k, &key, &at, &kv, must_read)?;
                out.push(st);
            }
        }
        Some(out)
    }

    fn block(&mut self, b: &mut MirBlock) {
        self.stmts(&mut b.stmts);
    }

    fn stmts(&mut self, ss: &mut Vec<MirStmt>) {
        let old = self.fuse_place_temps(std::mem::take(ss));
        for s in old {
            self.stmt(s, ss);
        }
    }

    /// `xs[i].f op= v` comes as `let __place = xs[i]` then `__place.f =
    /// __place.f op v`: the element evaluated once and held (retained)
    /// to the end of the block. When reading the place again gives the
    /// same element — `xs[i]` a name path indexed at a name or a literal
    /// (`pure_place`), of a class held by reference, `f` one of its
    /// fields of a scalar type, `v` running nothing (`runs_nothing`), so
    /// nothing between the two reads can change the list, the index or
    /// the element — and the element runs no code when it goes (a
    /// `drop_free` class: the end of the hold cannot be seen), the pair
    /// becomes `xs[i].f = xs[i].f op v`, whose element reads the
    /// backends borrow (lir/lower.rs, lower_recv). The order of what can
    /// be seen stays: the element read (an IndexError) before `v`, which
    /// has no effect of its own.
    fn fuse_place_temps(&self, stmts: Vec<MirStmt>) -> Vec<MirStmt> {
        use MirStmtKind as K;
        let mut out = Vec::with_capacity(stmts.len());
        let mut it = stmts.into_iter().peekable();
        while let Some(s) = it.next() {
            if let (K::Let { name, value: place, .. }, Some(next)) = (&s.kind, it.peek()) {
                if let Some(fused) = self.fused_place(name, place, next) {
                    it.next();
                    out.push(fused);
                    continue;
                }
            }
            out.push(s);
        }
        out
    }

    /// `__place.f = __place.f op v` after `let __place = place`, as
    /// `place.f = place.f op v` (see `fuse_place_temps`); None for any
    /// other pair.
    fn fused_place(&self, tmp: &str, place: &MirExpr, next: &MirStmt) -> Option<MirStmt> {
        if !tmp.starts_with(crate::mir_copy::PLACE_TEMP) || !matches!(place.kind, MirExprKind::Index { .. }) || !pure_place(place) {
            return None;
        }
        let MirExprKind::Index { value: xs, .. } = &place.kind else { return None };
        let Some(Type::Class(class, _)) = list_elem(xs) else { return None };
        let fields = self.fields.get(&class).filter(|_| self.drop_free.contains(&class))?;
        let MirStmtKind::Assign { target, value } = &next.kind else { return None };
        let MirExprKind::Attr { value: recv, name: f } = &target.kind else { return None };
        let MirExprKind::BinOp { op, l, r } = &value.kind else { return None };
        let MirExprKind::Attr { value: recv2, name: f2 } = &l.kind else { return None };
        let is_tmp = |e: &MirExpr| matches!(&e.kind, MirExprKind::Name(n) if n == tmp);
        if !is_tmp(recv) || !is_tmp(recv2) || f != f2 || !fields.contains(f) {
            return None;
        }
        if ![target.ty.as_ref(), l.ty.as_ref(), r.ty.as_ref(), value.ty.as_ref()].into_iter().all(is_scalar) || !self.runs_nothing(r) || mentions(r, tmp) {
            return None;
        }
        let at = |e: &MirExpr| MirExpr { kind: MirExprKind::Attr { value: Box::new(place.clone()), name: f.clone() }, ty: e.ty.clone(), span: e.span };
        let value = MirExpr { kind: MirExprKind::BinOp { op: *op, l: Box::new(at(l)), r: r.clone() }, ty: value.ty.clone(), span: value.span };
        Some(MirStmt { kind: MirStmtKind::Assign { target: at(target), value }, span: next.span })
    }

    /// Does evaluating `e` run nothing that could change a place: no
    /// call, no operator of a class, no move? Literals, names, fields of
    /// the program's classes, elements of lists at an int, and operators
    /// on scalars.
    fn runs_nothing(&self, e: &MirExpr) -> bool {
        let scalar = |x: &MirExpr| is_scalar(x.ty.as_ref());
        match &e.kind {
            MirExprKind::Int(_) | MirExprKind::Float(_) | MirExprKind::NumLit(..) | MirExprKind::Bool(_) | MirExprKind::Char(_) | MirExprKind::Name(_) => true,
            MirExprKind::Attr { value, name } => {
                matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Class(c, _)) if self.fields.get(c).is_some_and(|fs| fs.contains(name)))
                    && self.runs_nothing(value)
            }
            MirExprKind::Index { value, index } => {
                list_elem(value).is_some() && matches!(index.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Int)) && self.runs_nothing(value) && self.runs_nothing(index)
            }
            MirExprKind::UnaryOp { e: x, .. } | MirExprKind::Not(x) => scalar(x) && self.runs_nothing(x),
            MirExprKind::BinOp { l, r, .. } => scalar(l) && scalar(r) && self.runs_nothing(l) && self.runs_nothing(r),
            MirExprKind::Compare { ops, operands } => {
                !ops.iter().any(|o| matches!(o, crate::ast::CompOp::In | crate::ast::CompOp::NotIn)) && operands.iter().all(|x| scalar(x) && self.runs_nothing(x))
            }
            MirExprKind::BoolOp { values, .. } => values.iter().all(|x| scalar(x) && self.runs_nothing(x)),
            _ => false,
        }
    }

    fn stmt(&mut self, mut s: MirStmt, out: &mut Vec<MirStmt>) {
        use MirStmtKind as K;
        let span = s.span;
        if let Some(ss) = self.one_probe(&s) {
            for t in ss {
                self.stmt(t, out);
            }
            return;
        }
        match &mut s.kind {
            K::Let { value, .. } | K::LetUnwrap { value, .. } | K::Raise { value } => self.expr(value),
            // a statement's value is not used: an operation returning none
            // becomes a call of the library's (whose result is not one)
            // `print(a, b)`: formatted into a buffer, written as one line
            K::Expr { expr: MirExpr { kind: MirExprKind::Call { func, args, keywords }, .. } }
                if keywords.is_empty()
                    && self.has_fmt()
                    && matches!(&func.kind, MirExprKind::Name(n) if (n == "print" || n == "eprint") && !self.defined.contains(n)) =>
            {
                let err = matches!(&func.kind, MirExprKind::Name(n) if n == "eprint");
                for a in args.iter_mut() {
                    self.expr(a);
                }
                self.counter += 1;
                let buf_t = Type::Ptr(Box::new(Type::Int));
                let b = MirExpr { kind: MirExprKind::Name(format!("__pb{}", self.counter)), ty: Some(buf_t.clone()), span };
                let MirExprKind::Name(bn) = &b.kind else { unreachable!() };
                let new = self.call_named("__buf_new".to_string(), vec![], Some(buf_t), span).expect("FMT_CORE is linked (has_fmt)");
                out.push(MirStmt { kind: K::Let { mutable: false, name: bn.clone(), value: new }, span });
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        let space = MirExpr { kind: MirExprKind::Int(32), ty: Some(Type::Int), span };
                        let c = self.call_named("__buf_byte".to_string(), vec![b.clone(), space], Some(Type::None), span).expect("FMT_CORE is linked (has_fmt)");
                        out.push(MirStmt { kind: K::Expr { expr: c }, span });
                    }
                    self.fmt_stmts(b.clone(), a.clone(), span, out);
                }
                let e = MirExpr { kind: MirExprKind::Bool(err), ty: Some(Type::Bool), span };
                let c = self.call_named("__print_buf".to_string(), vec![b, e], Some(Type::None), span).expect("FMT_CORE is linked (has_fmt)");
                out.push(MirStmt { kind: K::Expr { expr: c }, span });
                return;
            }
            // a formatter's piece printed element by element (`fmt_parts`)
            K::Expr { expr: MirExpr { kind: MirExprKind::Call { func, args, keywords }, .. } }
                if keywords.is_empty()
                    && args.len() == 2
                    && self.has_fmt()
                    && matches!(&func.kind, MirExprKind::Name(n) if n == "__fmt_value")
                    && args[1].ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::fmt_parts).is_some() =>
            {
                for a in args.iter_mut() {
                    self.expr(a);
                }
                self.fmt_stmts(args[0].clone(), args[1].clone(), span, out);
                return;
            }
            K::Expr { expr: value } => self.expr_at(value, true),
            K::Assign { target, value } => {
                self.expr(value);
                // `s = s + t + ...` of strings, s a local: appended in place
                if self.appendable(target) {
                    if let Some(c) = self.append_to(target, value, span) {
                        *value = c;
                    }
                }
                if let MirExprKind::Index { value: xs, index } = &mut target.kind {
                    self.expr(xs);
                    self.expr(index);
                    if let Some(call) = self.array_store(xs, index, value.clone(), span) {
                        out.push(MirStmt { kind: K::Expr { expr: call }, span });
                        return;
                    }
                    if let (Some(elem), Some((i, items))) = (list_elem(xs), unchecked_list(index)) {
                        if let Some(call) = self.call("__list_uset", &elem, vec![items.clone(), i.clone(), value.clone()], Some(Type::None), span) {
                            out.push(MirStmt { kind: K::Expr { expr: call }, span });
                            return;
                        }
                    }
                    if let (Some(elem), Some((i, items, n))) = (list_elem(xs), checked_list(index)) {
                        if let Some(call) = self.call("__list_cset", &elem, vec![(**xs).clone(), items.clone(), n.clone(), i.clone(), value.clone()], Some(Type::None), span) {
                            out.push(MirStmt { kind: K::Expr { expr: call }, span });
                            return;
                        }
                    }
                    let args = vec![(**xs).clone(), (**index).clone(), value.clone()];
                    let call = match (list_elem(xs), dict_kv(xs)) {
                        (Some(elem), _) => self.call("__list_set", &elem, args, Some(Type::None), span),
                        (_, Some(kv)) => self.call_named(instance_name("__dict_put", &kv), args, Some(Type::None), span),
                        _ => None,
                    };
                    if let Some(call) = call {
                        out.push(MirStmt { kind: K::Expr { expr: call }, span });
                        return;
                    }
                } else {
                    self.expr(target);
                }
            }
            K::AugAssign { target, op, value } => {
                self.expr(value);
                // `s += c` of a char: of the string of it
                if *op == crate::ast::BinOp::Add && is_str(target) && is_char(value) {
                    if let Some(c) = self.call_named("__char_str".to_string(), vec![value.clone()], Some(Type::Str), span) {
                        *value = c;
                    }
                }
                // `s += t` of strings: `s = s + t` (in place for a local)
                if *op == crate::ast::BinOp::Add && is_str(target) && is_str(value) && matches!(target.kind, MirExprKind::Name(_)) {
                    let f = if self.appendable(target) { "__str_append" } else { "__str_concat" };
                    if let Some(c) = self.call_named(f.to_string(), vec![target.clone(), value.clone()], Some(Type::Str), span) {
                        out.push(MirStmt { kind: K::Assign { target: target.clone(), value: c }, span });
                        return;
                    }
                }
                // `xs *= n` of a list: `xs = xs * n`, a new list (a pure
                // place, as a string's below)
                if *op == crate::ast::BinOp::Mul && is_list(target) && pure_place(target) {
                    let mut cur = target.clone();
                    self.expr(&mut cur);
                    if let Some(Type::List(t)) = target.ty.as_ref().map(crate::codegen::strip_qual) {
                        if let Some(c) = self.call("__list_repeat", &crate::mir::library_elem(t), vec![cur, value.clone()], target.ty.clone(), span) {
                            self.stmt(MirStmt { kind: K::Assign { target: target.clone(), value: c }, span }, out);
                            return;
                        }
                    }
                }
                // `s *= n` of a string: `s = s * n`, a new string
                // (a name, a field path or an element at a name or literal
                // index: the target read twice is the same place)
                if *op == crate::ast::BinOp::Mul && is_str(target) && !is_str(value) && pure_place(target) {
                    let mut cur = target.clone();
                    self.expr(&mut cur);
                    if let Some(c) = self.call_named("__str_repeat".to_string(), vec![cur, value.clone()], Some(Type::Str), span) {
                        // lowered as any assignment (an element's is a store)
                        self.stmt(MirStmt { kind: K::Assign { target: target.clone(), value: c }, span }, out);
                        return;
                    }
                }
                if let MirExprKind::Index { value: xs, index } = &mut target.kind {
                    self.expr(xs);
                    self.expr(index);
                    if let (Some(_), Some(i)) = (array_of(xs), unchecked_index(index)) {
                        // `a[__unchecked(i)] op= v` in a versioned loop: the
                        // element read and stored unchecked, the index
                        // evaluated once
                        let i = i.clone();
                        let i = if matches!(i.kind, MirExprKind::Name(_) | MirExprKind::Int(_)) {
                            i
                        } else {
                            self.counter += 1;
                            let name = format!("__arr_i{}", self.counter);
                            out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: i.clone() }, span });
                            MirExpr { kind: MirExprKind::Name(name), ty: i.ty.clone(), span: i.span }
                        };
                        let MirExprKind::Call { func, .. } = &index.kind else { unreachable!() };
                        let key = MirExpr { kind: MirExprKind::Call { func: func.clone(), args: vec![i], keywords: vec![] }, ty: index.ty.clone(), span: index.span };
                        let new = self.array_index(xs, &key, target.ty.clone(), span).map(|cur| MirExpr {
                            kind: MirExprKind::BinOp { op: *op, l: Box::new(cur), r: Box::new(value.clone()) },
                            ty: target.ty.clone(),
                            span,
                        });
                        if let Some(call) = new.and_then(|new| self.array_store(xs, &key, new, span)) {
                            out.push(MirStmt { kind: K::Expr { expr: call }, span });
                            return;
                        }
                    }
                    if let (Some(_), Some(items)) = (array_of(xs), subscript_items(index)) {
                        // `a[i, j] op= v`: each index evaluated once (a
                        // temporary unless a name or a literal)
                        let items: Vec<MirExpr> = items
                            .into_iter()
                            .map(|c| {
                                let held = |c: MirExpr, me: &mut Self, out: &mut Vec<MirStmt>| {
                                    if matches!(c.kind, MirExprKind::Name(_) | MirExprKind::Int(_)) {
                                        return c;
                                    }
                                    me.counter += 1;
                                    let name = format!("__arr_i{}", me.counter);
                                    out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: c.clone() }, span });
                                    MirExpr { kind: MirExprKind::Name(name), ty: c.ty.clone(), span: c.span }
                                };
                                match slice_bounds(&c) {
                                    Some((lo, hi)) => {
                                        let (lo, hi) = (held(lo, self, out), held(hi, self, out));
                                        let MirExprKind::Call { func, .. } = &c.kind else { unreachable!() };
                                        MirExpr { kind: MirExprKind::Call { func: func.clone(), args: vec![lo, hi], keywords: vec![] }, ty: c.ty.clone(), span: c.span }
                                    }
                                    None => held(c, self, out),
                                }
                            })
                            .collect();
                        let key = MirExpr { kind: MirExprKind::Tuple(items), ty: index.ty.clone(), span: index.span };
                        let cur = self.array_index(xs, &key, target.ty.clone(), span);
                        let new = cur.and_then(|cur| match array_of(&cur) {
                            Some(_) => self.array_arith(*op, &cur, value, target.ty.clone(), span),
                            None => Some(MirExpr { kind: MirExprKind::BinOp { op: *op, l: Box::new(cur), r: Box::new(value.clone()) }, ty: target.ty.clone(), span }),
                        });
                        if let Some(call) = new.and_then(|new| self.array_store(xs, &key, new, span)) {
                            out.push(MirStmt { kind: K::Expr { expr: call }, span });
                            return;
                        }
                    }
                    if let Some(kv) = dict_kv(xs) {
                        // `d[k] op= v`: the key evaluated once
                        let key = if matches!(index.kind, MirExprKind::Name(_) | MirExprKind::Int(_) | MirExprKind::Str(_)) {
                            (**index).clone()
                        } else {
                            self.counter += 1;
                            let name = format!("__dict_k{}", self.counter);
                            out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: (**index).clone() }, span });
                            MirExpr { kind: MirExprKind::Name(name), ty: index.ty.clone(), span: index.span }
                        };
                        let cur = self.call_named(instance_name("__dict_fetch", &kv), vec![(**xs).clone(), key.clone()], Some(kv[1].clone()), span);
                        if let Some(cur) = cur {
                            let new = MirExpr {
                                kind: MirExprKind::BinOp { op: *op, l: Box::new(cur), r: Box::new(value.clone()) },
                                ty: Some(kv[1].clone()),
                                span,
                            };
                            if let Some(call) = self.call_named(instance_name("__dict_put", &kv), vec![(**xs).clone(), key.clone(), new], Some(Type::None), span) {
                                out.push(MirStmt { kind: K::Expr { expr: call }, span });
                                return;
                            }
                        }
                        *target = MirExpr { kind: MirExprKind::Index { value: xs.clone(), index: Box::new(key) }, ty: target.ty.clone(), span: target.span };
                    } else if let (Some(elem), Some((i, items))) = (list_elem(xs), unchecked_list(index)) {
                        // `xs[__unchecked_list(i, items)] op= v`: read and
                        // stored unchecked, the index evaluated once
                        let (i, items) = (i.clone(), items.clone());
                        let i = if matches!(i.kind, MirExprKind::Name(_) | MirExprKind::Int(_)) {
                            i
                        } else {
                            self.counter += 1;
                            let name = format!("__list_i{}", self.counter);
                            out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: i.clone() }, span });
                            MirExpr { kind: MirExprKind::Name(name), ty: Some(Type::Int), span }
                        };
                        let cur = self.call("__list_uget", &elem, vec![items.clone(), i.clone()], Some(elem.clone()), span);
                        if let Some(cur) = cur {
                            let new = MirExpr { kind: MirExprKind::BinOp { op: *op, l: Box::new(cur), r: Box::new(value.clone()) }, ty: Some(elem.clone()), span };
                            if let Some(call) = self.call("__list_uset", &elem, vec![items, i, new], Some(Type::None), span) {
                                out.push(MirStmt { kind: K::Expr { expr: call }, span });
                                return;
                            }
                        }
                    } else if let (Some(elem), Some((i, items, n))) = (list_elem(xs), checked_list(index)) {
                        // `xs[__checked_list(i, items, n)] op= v`: read and
                        // stored against the hoisted length, the index
                        // evaluated once
                        let (i, items, n) = (i.clone(), items.clone(), n.clone());
                        let i = if matches!(i.kind, MirExprKind::Name(_) | MirExprKind::Int(_)) {
                            i
                        } else {
                            self.counter += 1;
                            let name = format!("__list_i{}", self.counter);
                            out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: i.clone() }, span });
                            MirExpr { kind: MirExprKind::Name(name), ty: Some(Type::Int), span }
                        };
                        let cur = self.call("__list_cget", &elem, vec![(**xs).clone(), items.clone(), n.clone(), i.clone()], Some(elem.clone()), span);
                        if let Some(cur) = cur {
                            let new = MirExpr { kind: MirExprKind::BinOp { op: *op, l: Box::new(cur), r: Box::new(value.clone()) }, ty: Some(elem.clone()), span };
                            if let Some(call) = self.call("__list_cset", &elem, vec![(**xs).clone(), items, n, i, new], Some(Type::None), span) {
                                out.push(MirStmt { kind: K::Expr { expr: call }, span });
                                return;
                            }
                        }
                    } else if let Some(elem) = list_elem(xs) {
                        // the index evaluated once: a temporary unless it
                        // is a name or a literal
                        let index = if matches!(index.kind, MirExprKind::Name(_) | MirExprKind::Int(_)) {
                            (**index).clone()
                        } else {
                            self.counter += 1;
                            let name = format!("__list_i{}", self.counter);
                            out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: (**index).clone() }, span });
                            MirExpr { kind: MirExprKind::Name(name), ty: Some(Type::Int), span: index.span }
                        };
                        let cur = self.call("__list_get", &elem, vec![(**xs).clone(), index.clone()], Some(elem.clone()), span);
                        if let Some(cur) = cur {
                            let new = MirExpr {
                                kind: MirExprKind::BinOp { op: *op, l: Box::new(cur), r: Box::new(value.clone()) },
                                ty: Some(elem.clone()),
                                span,
                            };
                            if let Some(call) = self.call("__list_set", &elem, vec![(**xs).clone(), index.clone(), new], Some(Type::None), span) {
                                out.push(MirStmt { kind: K::Expr { expr: call }, span });
                                return;
                            }
                        }
                        *target = MirExpr { kind: MirExprKind::Index { value: xs.clone(), index: Box::new(index) }, ty: target.ty.clone(), span: target.span };
                    }
                } else {
                    self.expr(target);
                }
            }
            K::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            K::Return { value } | K::Panic { msg: value } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            K::FuncDef(f) => {
                let names = f
                    .params
                    .iter()
                    .filter_map(|p| match &p.kind {
                        crate::ast::ParamKind::Normal { name, .. } => Some(name.clone()),
                        _ => None,
                    })
                    .collect();
                let outer = std::mem::replace(&mut self.params, names);
                self.block(&mut f.body);
                self.params = outer;
            }
            K::ClassDef(c) => self.stmts(&mut c.methods),
            K::EnumDef(e) => self.stmts(&mut e.methods),
            K::OperatorDef { body, .. } => self.block(body),
            K::If { cond, body, elifs, orelse } => {
                self.expr(cond);
                self.block(body);
                for (c, b) in elifs {
                    self.expr(c);
                    self.block(b);
                }
                if let Some(b) = orelse {
                    self.block(b);
                }
            }
            K::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            K::For { targets, mutable, iter, body } if !self.versioned.contains(&(span.file, span.start, span.end)) => {
                // bounds checks hoisted out of the loop (loop versioning)
                if let Some(v) = self.version_loop(targets, *mutable, iter, body, span) {
                    self.versioned.insert((span.file, span.start, span.end));
                    self.stmt(v, out);
                    return;
                }
                self.versioned.insert((span.file, span.start, span.end));
                self.stmt(s, out);
                return;
            }
            K::For { targets, mutable, iter, body } => {
                // a dict's pairs, keys or values: read in place (before the
                // iterable's `d.items()` would become a list of them)
                if is_dict_view(iter) {
                    self.block(body);
                    if let Some(w) = self.collection_loop(targets, *mutable, iter, body, span, out) {
                        out.push(w);
                        return;
                    }
                }
                self.expr(iter);
                self.block(body);
                if let Some(w) = self.iterator_loop(targets, *mutable, iter, body, span, out) {
                    out.push(w);
                    return;
                }
                if let Some(w) = self.str_loop(targets, *mutable, iter, body, span, out) {
                    out.push(w);
                    return;
                }
                if let Some(w) = self.indexed_loop(targets, *mutable, iter, body, span, out) {
                    out.push(w);
                    return;
                }
                if let Some(w) = self.collection_loop(targets, *mutable, iter, body, span, out) {
                    out.push(w);
                    return;
                }
            }
            // a `finally` runs however the handlers and the `else` end (a
            // handler that raises, or returns): `try: <try-except-else>
            // finally: ...`, the inner `try` in the lifted body
            K::Try { handlers, orelse, finally, .. }
                if finally.is_some()
                    && (!handlers.is_empty() || orelse.is_some())
                    && !handlers.iter().any(|h| exits_loop(&h.body.stmts))
                    && !orelse.as_ref().is_some_and(|b| exits_loop(&b.stmts)) =>
            {
                let K::Try { body, handlers, orelse, finally } = std::mem::replace(&mut s.kind, K::Pass) else { unreachable!() };
                let inner = MirStmt { kind: K::Try { body, handlers, orelse, finally: None }, span };
                let outer = MirStmt { kind: K::Try { body: MirBlock { stmts: vec![inner], drops: vec![] }, handlers: vec![], orelse: None, finally }, span };
                self.stmt(outer, out);
                return;
            }
            K::Try { body, handlers, orelse, finally } => {
                self.block(body);
                for h in handlers.iter_mut() {
                    self.block(&mut h.body);
                }
                if let Some(b) = orelse {
                    self.block(b);
                }
                if let Some(b) = finally {
                    self.block(b);
                }
                // a `return` in the body (the backends lift the body into
                // a function of its own): the value and a flag, set there,
                // returned here after the `try`
                let closes = closes_files(&body.stmts);
                if has_return(&body.stmts) {
                    self.counter += 1;
                    let (value, flag) = (format!("__tryv{}", self.counter), format!("__tryf{}", self.counter));
                    let name = |n: &str, t: Type| MirExpr { kind: MirExprKind::Name(n.to_string()), ty: Some(t), span };
                    let bool_e = |b: bool| MirExpr { kind: MirExprKind::Bool(b), ty: Some(Type::Bool), span };
                    out.push(MirStmt { kind: K::Let { mutable: true, name: value.clone(), value: MirExpr { kind: MirExprKind::None, ty: Some(Type::Any), span } }, span });
                    out.push(MirStmt { kind: K::Let { mutable: true, name: flag.clone(), value: bool_e(false) }, span });
                    let mut with_value = false;
                    lift_returns(&mut body.stmts, &value, &flag, &mut with_value);
                    let jump_check = self.lift_try_jumps(body, span, out);
                    if closes {
                        forget_exit(handlers, name(&flag, Type::Bool), bool_e(false));
                        if let Some((j, _)) = &jump_check {
                            forget_exit(handlers, name(j, Type::Int), MirExpr { kind: MirExprKind::Int(0), ty: Some(Type::Int), span });
                        }
                    }
                    out.push(s);
                    let ret = MirStmt { kind: K::Return { value: with_value.then(|| name(&value, Type::Any)) }, span };
                    let then = MirBlock { stmts: vec![ret], drops: vec![] };
                    out.push(MirStmt { kind: K::If { cond: name(&flag, Type::Bool), body: then, elifs: vec![], orelse: None }, span });
                    if let Some((_, j)) = jump_check {
                        out.push(j);
                    }
                    return;
                }
                if let Some((flag, j)) = self.lift_try_jumps(body, span, out) {
                    if closes {
                        let int = |kind| MirExpr { kind, ty: Some(Type::Int), span };
                        forget_exit(handlers, int(MirExprKind::Name(flag)), int(MirExprKind::Int(0)));
                    }
                    out.push(s);
                    out.push(j);
                    return;
                }
            }
            K::Block { block } | K::Unsafe { body: block } => self.block(block),
            _ => {}
        }
        out.push(s);
    }

    /// A `try` body's `break`s and `continue`s (the body is lifted into a
    /// function of its own): a flag set there, declared before the `try`;
    /// the jump made after it (the flag and the statement returned).
    fn lift_try_jumps(&mut self, body: &mut MirBlock, span: crate::lexer::Span, out: &mut Vec<MirStmt>) -> Option<(String, MirStmt)> {
        use MirStmtKind as K;
        if !has_loop_jump(&body.stmts) {
            return None;
        }
        self.counter += 1;
        let flag = format!("__tryj{}", self.counter);
        out.push(MirStmt { kind: K::Let { mutable: true, name: flag.clone(), value: MirExpr { kind: MirExprKind::Int(0), ty: Some(Type::Int), span } }, span });
        lift_jumps(&mut body.stmts, &flag);
        let is = |c: i128| MirExpr {
            kind: MirExprKind::Compare {
                ops: vec![crate::ast::CompOp::Eq],
                operands: vec![MirExpr { kind: MirExprKind::Name(flag.clone()), ty: Some(Type::Int), span }, MirExpr { kind: MirExprKind::Int(c), ty: Some(Type::Int), span }],
            },
            ty: Some(Type::Bool),
            span,
        };
        let brk = MirBlock { stmts: vec![MirStmt { kind: K::Break, span }], drops: vec![] };
        let cont = MirBlock { stmts: vec![MirStmt { kind: K::Continue, span }], drops: vec![] };
        let jump = MirStmt { kind: K::If { cond: is(1), body: brk, elifs: vec![(is(2), cont)], orelse: None }, span };
        Some((flag, jump))
    }

    /// `for x in xs` over a list, and `for kv in d.items()` (`keys()`,
    /// `values()`, `d` itself) over a dict the body does not name: a
    /// counted loop over the library's length and element reads; a tuple
    /// element unpacked into several targets by its fields. A list read
    /// by index each pass (as before: its length read once); a dict's
    /// pairs read in place (the body cannot change them: it does not
    /// name the dict), not copied into a list first.
    fn collection_loop(
        &mut self,
        targets: &[String],
        mutable: bool,
        iter: &MirExpr,
        body: &MirBlock,
        span: crate::lexer::Span,
        out: &mut Vec<MirStmt>,
    ) -> Option<MirStmt> {
        use MirStmtKind as K;
        let typed = |kind: MirExprKind, ty: Type| MirExpr { kind, ty: Some(ty), span };
        self.counter += 1;
        let i_name = format!("__li{}", self.counter);
        let i = typed(MirExprKind::Name(i_name.clone()), Type::Int);
        // the length, and the element at position i (or the parts of a
        // dict's pair)
        let (len, elem): (MirExpr, Vec<MirExpr>) = if let (false, Some(e)) = (is_dict_view(iter), list_elem(iter)) {
            let xs = match &iter.kind {
                MirExprKind::Name(_) => iter.clone(),
                _ => {
                    // evaluated once, held for the loop
                    let name = format!("__ls{}", self.counter);
                    out.push(MirStmt { kind: K::Let { mutable: false, name: name.clone(), value: iter.clone() }, span });
                    typed(MirExprKind::Name(name), iter.ty.clone()?)
                }
            };
            let len = self.call("__list_len", &e, vec![xs.clone()], Some(Type::Int), span)?;
            let get = self.call("__list_get", &e, vec![xs, i.clone()], Some(e.clone()), span)?;
            (len, vec![get])
        } else if let (false, Some(e)) = (is_dict_view(iter), set_elem(iter)) {
            // a set's elements in place (the body cannot change a set it
            // does not name)
            let MirExprKind::Name(sn) = &iter.kind else { return None };
            if format!("{:?}", body).contains(&format!("{:?}", sn)) {
                return None;
            }
            let len = self.call("__set_len", &e, vec![iter.clone()], Some(Type::Int), span)?;
            let get = self.call("__set_get", &e, vec![iter.clone(), i.clone()], Some(e.clone()), span)?;
            (len, vec![get])
        } else {
            let (d, method) = match &iter.kind {
                MirExprKind::Name(_) if dict_kv(iter).is_some() => (iter.clone(), "keys"),
                MirExprKind::Call { func, args, keywords } if args.is_empty() && keywords.is_empty() => match &func.kind {
                    MirExprKind::Attr { value, name } if matches!(value.kind, MirExprKind::Name(_)) && dict_kv(value).is_some() && matches!(name.as_str(), "items" | "keys" | "values") => {
                        ((**value).clone(), name.as_str())
                    }
                    _ => return None,
                },
                _ => return None,
            };
            let MirExprKind::Name(dn) = &d.kind else { return None };
            if format!("{:?}", body).contains(&format!("{:?}", dn)) {
                return None;
            }
            let kv = dict_kv(&d)?;
            let len = self.call_named(instance_name("__dict_len", &kv), vec![d.clone()], Some(Type::Int), span)?;
            let key = self.call_named(instance_name("__dict_key_at", &kv), vec![d.clone(), i.clone()], Some(kv[0].clone()), span)?;
            let value = self.call_named(instance_name("__dict_value_at", &kv), vec![d, i.clone()], Some(kv[1].clone()), span)?;
            match method {
                "keys" => (len, vec![key]),
                "values" => (len, vec![value]),
                _ => (len, vec![key, value]),
            }
        };
        // the targets' bindings: one value, a pair's parts, or a tuple's
        // fields
        let mut lets = Vec::new();
        let bind = |name: &str, value: MirExpr| MirStmt { kind: K::Let { mutable, name: name.to_string(), value }, span };
        match (targets.len(), elem.len()) {
            (1, 1) => lets.push(bind(&targets[0], elem.into_iter().next()?)),
            (1, 2) => {
                let ts: Vec<Type> = elem.iter().map(|e| e.ty.clone().unwrap_or(Type::Any)).collect();
                lets.push(bind(&targets[0], typed(MirExprKind::Tuple(elem), Type::Tuple(ts))));
            }
            (2, 2) => {
                for (t, e) in targets.iter().zip(elem) {
                    lets.push(bind(t, e));
                }
            }
            (n, 1) => {
                let e = elem.into_iter().next()?;
                let Some(Type::Tuple(ts)) = e.ty.as_ref().map(crate::codegen::strip_qual).cloned() else { return None };
                if ts.len() != n {
                    return None;
                }
                let tuple_name = format!("__lt{}", self.counter);
                let tuple = typed(MirExprKind::Name(tuple_name.clone()), Type::Tuple(ts.clone()));
                lets.push(MirStmt { kind: K::Let { mutable: false, name: tuple_name, value: e }, span });
                for (j, (t, ft)) in targets.iter().zip(ts).enumerate() {
                    let part = typed(MirExprKind::Index { value: Box::new(tuple.clone()), index: Box::new(typed(MirExprKind::Int(j as i128), Type::Int)) }, ft);
                    lets.push(bind(t, part));
                }
            }
            _ => return None,
        }
        let range = typed(
            MirExprKind::Call {
                func: Box::new(typed(MirExprKind::Name("range".to_string()), Type::Function(vec![Type::Int], Box::new(Type::Class("range".to_string(), vec![]))))),
                args: vec![len],
                keywords: vec![],
            },
            Type::Class("range".to_string(), vec![]),
        );
        lets.extend(body.stmts.iter().cloned());
        Some(MirStmt { kind: K::For { targets: vec![i_name], mutable: false, iter: range, body: MirBlock { stmts: lets, drops: body.drops.clone() } }, span })
    }

    /// `for x in it` over an iterator (a class or enum with `next(self)
    /// -> Option[T]`): its `next()` each pass until None; over an
    /// `Iterable[T]`: the runtime's next item (an iterator's `next()`,
    /// else the i-th), the position advanced before the body. An
    /// iterable that is not a name is evaluated once, held for the loop.
    fn iterator_loop(
        &mut self,
        targets: &[String],
        mutable: bool,
        iter: &MirExpr,
        body: &MirBlock,
        span: crate::lexer::Span,
        out: &mut Vec<MirStmt>,
    ) -> Option<MirStmt> {
        use MirStmtKind as K;
        let typed = |kind: MirExprKind, ty: Type| MirExpr { kind, ty: Some(ty), span };
        let ity = crate::codegen::strip_qual(iter.ty.as_ref()?).clone();
        let mut generator = None;
        let (generic, item) = match &ity {
            Type::Class(n, args) if n == "Iterable" => (true, args.first()?.clone()),
            Type::Class(n, args) if n == "Iterator" => {
                generator = Some(args.first()?.clone());
                (false, args.first()?.clone())
            }
            Type::Class(n, args) | Type::Enum(n, args) => {
                let (params, item) = self.iterators.get(n)?;
                let m = params.iter().cloned().zip(args.iter().cloned()).collect();
                (false, crate::mir_typer::subst(item, &m))
            }
            _ => return None,
        };
        self.counter += 1;
        // a generator made for the loop lives as long as the loop: let go
        // (closed, if it waits at a `yield`) when the loop ends
        let mut held = None;
        let it = match &iter.kind {
            MirExprKind::Name(_) => iter.clone(),
            _ => {
                let name = format!("__it{}", self.counter);
                let st = MirStmt { kind: K::Let { mutable: true, name: name.clone(), value: iter.clone() }, span };
                if generator.is_some() {
                    held = Some((st, name.clone()));
                } else {
                    out.push(st);
                }
                typed(MirExprKind::Name(name), ity.clone())
            }
        };
        let opt_t = Type::Option(Box::new(item.clone()));
        let mut stmts = Vec::new();
        if let Some(gen) = generator {
            // a generator: resumed each pass (`__gen_resume`: false at its
            // end, its error raised here), its item taken as is — no
            // Option is built
            let call = |f: &str, ret: Type| {
                typed(
                    MirExprKind::Call { func: Box::new(typed(MirExprKind::Name(f.to_string()), Type::Function(vec![ity.clone()], Box::new(ret.clone())))), args: vec![it.clone()], keywords: vec![] },
                    ret,
                )
            };
            let done = typed(MirExprKind::Not(Box::new(call(crate::mir_gen::GEN_RESUME, Type::Bool))), Type::Bool);
            let brk = MirBlock { stmts: vec![MirStmt { kind: K::Break, span }], drops: vec![] };
            stmts.push(MirStmt { kind: K::If { cond: done, body: brk, elifs: vec![], orelse: None }, span });
            let x = call(crate::mir_gen::GEN_VALUE, gen);
            let bind = |name: &str, value: MirExpr| MirStmt { kind: K::Let { mutable, name: name.to_string(), value }, span };
            match targets {
                [t] => stmts.push(bind(t, x)),
                _ => {
                    let Type::Tuple(ts) = crate::codegen::strip_qual(&item).clone() else { return None };
                    if ts.len() != targets.len() {
                        return None;
                    }
                    let tuple_name = format!("__lt{}", self.counter);
                    let tuple = typed(MirExprKind::Name(tuple_name.clone()), Type::Tuple(ts.clone()));
                    stmts.push(MirStmt { kind: K::Let { mutable: false, name: tuple_name, value: x }, span });
                    for (j, (t, ft)) in targets.iter().zip(ts).enumerate() {
                        let part = typed(MirExprKind::Index { value: Box::new(tuple.clone()), index: Box::new(typed(MirExprKind::Int(j as i128), Type::Int)) }, ft);
                        stmts.push(bind(t, part));
                    }
                }
            }
            stmts.extend(body.stmts.iter().cloned());
            let cond = typed(MirExprKind::Bool(true), Type::Bool);
            let w = MirStmt { kind: K::While { cond, body: MirBlock { stmts, drops: body.drops.clone() } }, span };
            return Some(match held {
                Some((st, name)) => MirStmt { kind: K::Block { block: MirBlock { stmts: vec![st, w], drops: vec![name] } }, span },
                None => w,
            });
        }
        let next = if generic {
            // the position, advanced as the item is taken
            let pos = format!("__ii{}", self.counter);
            out.push(MirStmt { kind: K::Let { mutable: true, name: pos.clone(), value: typed(MirExprKind::Int(0), Type::Int) }, span });
            let pos_e = typed(MirExprKind::Name(pos), Type::Int);
            let ft = Type::Function(vec![ity.clone(), Type::Int], Box::new(opt_t.clone()));
            let call = typed(
                MirExprKind::Call { func: Box::new(typed(MirExprKind::Name("__iter_next".to_string()), ft)), args: vec![it, pos_e.clone()], keywords: vec![] },
                opt_t.clone(),
            );
            let one = typed(MirExprKind::Int(1), Type::Int);
            let incr = typed(MirExprKind::BinOp { op: crate::ast::BinOp::Add, l: Box::new(pos_e.clone()), r: Box::new(one) }, Type::Int);
            stmts.push(MirStmt { kind: K::Assign { target: pos_e, value: incr }, span });
            call
        } else {
            let ft = Type::Function(vec![], Box::new(opt_t.clone()));
            let func = typed(MirExprKind::Attr { value: Box::new(it), name: "next".to_string() }, ft);
            typed(MirExprKind::Call { func: Box::new(func), args: vec![], keywords: vec![] }, opt_t.clone())
        };
        let nx = format!("__nx{}", self.counter);
        let nx_e = typed(MirExprKind::Name(nx.clone()), opt_t);
        stmts.insert(0, MirStmt { kind: K::Let { mutable: false, name: nx.clone(), value: next }, span });
        let none = typed(MirExprKind::EnumCheck { value: Box::new(nx_e.clone()), variant: "None".to_string() }, Type::Bool);
        let brk = MirBlock { stmts: vec![MirStmt { kind: K::Break, span }], drops: vec![] };
        stmts.push(MirStmt { kind: K::If { cond: none, body: brk, elifs: vec![], orelse: None }, span });
        let x = typed(MirExprKind::EnumPayload { value: Box::new(nx_e), index: 0, variant: "Some".to_string() }, item.clone());
        let bind = |name: &str, value: MirExpr| MirStmt { kind: K::Let { mutable, name: name.to_string(), value }, span };
        match targets {
            [t] => stmts.push(bind(t, x)),
            _ => {
                // a tuple item unpacked into the targets
                let Type::Tuple(ts) = crate::codegen::strip_qual(&item).clone() else { return None };
                if ts.len() != targets.len() {
                    return None;
                }
                let tuple_name = format!("__lt{}", self.counter);
                let tuple = typed(MirExprKind::Name(tuple_name.clone()), Type::Tuple(ts.clone()));
                stmts.push(MirStmt { kind: K::Let { mutable: false, name: tuple_name, value: x }, span });
                for (j, (t, ft)) in targets.iter().zip(ts).enumerate() {
                    let part = typed(MirExprKind::Index { value: Box::new(tuple.clone()), index: Box::new(typed(MirExprKind::Int(j as i128), Type::Int)) }, ft);
                    stmts.push(bind(t, part));
                }
            }
        }
        stmts.extend(body.stmts.iter().cloned());
        let mut drops = body.drops.clone();
        drops.push(nx);
        let cond = typed(MirExprKind::Bool(true), Type::Bool);
        Some(MirStmt { kind: K::While { cond, body: MirBlock { stmts, drops } }, span })
    }

    /// `__iter_len(it)`, `__iter_get(it, i)`, `__iter_next(it, i)` at the
    /// iterable's type, or None (the runtime's): a range's length and
    /// value at a position (runtime/core/value.pat); a tuple's length and its
    /// field at a position named by a variable; an iterator class's
    /// length -1 and its `next()`.
    fn iter_call(&self, f: &str, args: &[MirExpr], ty: Option<Type>, span: crate::lexer::Span) -> Option<MirExpr> {
        let it = &args[0];
        let typed = |kind: MirExprKind, ty: Type| MirExpr { kind, ty: Some(ty), span };
        match (f, crate::codegen::strip_qual(it.ty.as_ref()?)) {
            ("__iter_len", Type::Class(n, _)) if n == "range" => self.call_named("__range_len".to_string(), vec![it.clone()], Some(Type::Int), span),
            ("__iter_get", Type::Class(n, _)) if n == "range" => self.call_named("__range_at".to_string(), args.to_vec(), Some(Type::Int), span),
            ("__iter_len", Type::Tuple(ts)) => Some(typed(MirExprKind::Int(ts.len() as i128), Type::Int)),
            ("__iter_get", Type::Tuple(ts)) if matches!(args[1].kind, MirExprKind::Name(_)) && !ts.is_empty() && ts.iter().all(|t| t == &ts[0]) => {
                // t[k] for k == i, the last field otherwise
                let field = |k: usize| typed(MirExprKind::Index { value: Box::new(it.clone()), index: Box::new(typed(MirExprKind::Int(k as i128), Type::Int)) }, ts[k].clone());
                let mut out = field(ts.len() - 1);
                for k in (0..ts.len() - 1).rev() {
                    let test = typed(
                        MirExprKind::Compare { ops: vec![crate::ast::CompOp::Eq], operands: vec![args[1].clone(), typed(MirExprKind::Int(k as i128), Type::Int)] },
                        Type::Bool,
                    );
                    out = typed(MirExprKind::Cond { test: Box::new(test), body: Box::new(field(k)), orelse: Box::new(out) }, ts[0].clone());
                }
                Some(out)
            }
            ("__iter_len", Type::Class(n, _) | Type::Enum(n, _)) if self.iterators.contains_key(n) => Some(typed(MirExprKind::Int(-1), Type::Int)),
            ("__iter_next", Type::Class(n, _) | Type::Enum(n, _)) if self.iterators.contains_key(n) => {
                let ty = ty?;
                let func = typed(MirExprKind::Attr { value: Box::new(it.clone()), name: "next".to_string() }, Type::Function(vec![], Box::new(ty.clone())));
                Some(typed(MirExprKind::Call { func: Box::new(func), args: vec![], keywords: vec![] }, ty))
            }
            // the branch of the other kind of iterable (never taken)
            ("__iter_next", Type::Tuple(_)) | ("__iter_get", Type::Class(_, _) | Type::Enum(_, _)) | ("__iter_next", Type::Class(_, _))
                if matches!(crate::codegen::strip_qual(it.ty.as_ref()?), Type::Tuple(_)) || self.iterators.contains_key(type_head(it)) || type_head(it) == "range" =>
            {
                let ty = ty?;
                let func = typed(MirExprKind::Name("__zero".to_string()), Type::Function(vec![], Box::new(ty.clone())));
                Some(typed(MirExprKind::Call { func: Box::new(func), args: vec![], keywords: vec![] }, ty))
            }
            _ => None,
        }
    }

    /// `for x in r` over a range or a simd held in a name: a counted loop,
    /// each item read at its position (taken, and the position advanced,
    /// before the body, so `continue` moves on).
    fn indexed_loop(
        &mut self,
        targets: &[String],
        mutable: bool,
        iter: &MirExpr,
        body: &MirBlock,
        span: crate::lexer::Span,
        out: &mut Vec<MirStmt>,
    ) -> Option<MirStmt> {
        use MirStmtKind as K;
        let ([x], MirExprKind::Name(_)) = (targets, &iter.kind) else {
            return None;
        };
        let typed = |kind: MirExprKind, ty: Type| MirExpr { kind, ty: Some(ty), span };
        let int = |v: i128| typed(MirExprKind::Int(v), Type::Int);
        self.counter += 1;
        let (n, i) = (format!("__ix_n{}", self.counter), format!("__ix_i{}", self.counter));
        let i_e = typed(MirExprKind::Name(i.clone()), Type::Int);
        let (len, item) = match crate::codegen::strip_qual(iter.ty.as_ref()?) {
            Type::Class(c, _) if c == "range" && (self.has)("__range_len") => (
                self.call_named("__range_len".to_string(), vec![iter.clone()], Some(Type::Int), span)?,
                self.call_named("__range_at".to_string(), vec![iter.clone(), i_e.clone()], Some(Type::Int), span)?,
            ),
            Type::Simd(lane, k) => match (&**k, crate::codegen::value_repr_of_type(lane)) {
                (Type::Const(k), r) if r.is_raw() && r != crate::codegen::Repr::Ptr => {
                    (int(*k), typed(MirExprKind::Index { value: Box::new(iter.clone()), index: Box::new(i_e.clone()) }, (**lane).clone()))
                }
                _ => return None,
            },
            _ => return None,
        };
        out.push(MirStmt { kind: K::Let { mutable: false, name: n.clone(), value: len }, span });
        out.push(MirStmt { kind: K::Let { mutable: true, name: i.clone(), value: int(0) }, span });
        let incr = typed(MirExprKind::BinOp { op: crate::ast::BinOp::Add, l: Box::new(i_e.clone()), r: Box::new(int(1)) }, Type::Int);
        let mut stmts = vec![
            MirStmt { kind: K::Let { mutable, name: x.clone(), value: item }, span },
            MirStmt { kind: K::Assign { target: i_e.clone(), value: incr }, span },
        ];
        stmts.extend(body.stmts.iter().cloned());
        let cond = typed(MirExprKind::Compare { ops: vec![crate::ast::CompOp::Lt], operands: vec![i_e, typed(MirExprKind::Name(n), Type::Int)] }, Type::Bool);
        Some(MirStmt { kind: K::While { cond, body: MirBlock { stmts, drops: body.drops.clone() } }, span })
    }

    /// `for c in s` over a string named `s` or a literal: a loop over its
    /// UTF-8 text (the character taken and the position advanced before
    /// the body, so `continue` moves on). The text and its length are
    /// read once.
    fn str_loop(
        &mut self,
        targets: &[String],
        mutable: bool,
        iter: &MirExpr,
        body: &MirBlock,
        span: crate::lexer::Span,
        out: &mut Vec<MirStmt>,
    ) -> Option<MirStmt> {
        use MirStmtKind as K;
        let ([c], MirExprKind::Name(_) | MirExprKind::Str(_), Some(Type::Str)) = (targets, &iter.kind, iter.ty.as_ref().map(crate::codegen::strip_qual)) else {
            return None;
        };
        if !(self.has)("__str_text") {
            return None;
        }
        self.counter += 1;
        let (t, n, p) = (format!("__str_t{}", self.counter), format!("__str_n{}", self.counter), format!("__str_p{}", self.counter));
        let ptr_t = Type::Ptr(Box::new(Type::Num(crate::num::Num::U8)));
        let name = |n: &str, ty: &Type| MirExpr { kind: MirExprKind::Name(n.to_string()), ty: Some(ty.clone()), span };
        let call = |f: &str, args: Vec<MirExpr>, ty: Type| MirExpr {
            kind: MirExprKind::Call {
                func: Box::new(MirExpr { kind: MirExprKind::Name(f.to_string()), ty: None, span }),
                args,
                keywords: vec![],
            },
            ty: Some(ty),
            span,
        };
        out.push(MirStmt { kind: K::Let { mutable: false, name: t.clone(), value: call("__str_text", vec![iter.clone()], ptr_t.clone()) }, span });
        out.push(MirStmt { kind: K::Let { mutable: false, name: n.clone(), value: call("__str_bytes", vec![iter.clone()], Type::Int) }, span });
        out.push(MirStmt { kind: K::Let { mutable: true, name: p.clone(), value: MirExpr { kind: MirExprKind::Int(0), ty: Some(Type::Int), span } }, span });
        let mut stmts = vec![
            MirStmt { kind: K::Let { mutable, name: c.clone(), value: call("__str_char_at", vec![name(&t, &ptr_t), name(&p, &Type::Int)], Type::Char) }, span },
            // p advances by the character's width (no overflow: p < n)
            MirStmt {
                kind: K::Assign {
                    target: name(&p, &Type::Int),
                    value: MirExpr {
                        kind: MirExprKind::Call {
                            func: Box::new(MirExpr {
                                kind: MirExprKind::Attr { value: Box::new(name(&p, &Type::Int)), name: "wrapping_add".to_string() },
                                ty: None,
                                span,
                            }),
                            args: vec![call("__utf8_width", vec![name(c, &Type::Char)], Type::Int)],
                            keywords: vec![],
                        },
                        ty: Some(Type::Int),
                        span,
                    },
                },
                span,
            },
        ];
        stmts.extend(body.stmts.iter().cloned());
        let cond = MirExpr {
            kind: MirExprKind::Compare { ops: vec![crate::ast::CompOp::Lt], operands: vec![name(&p, &Type::Int), name(&n, &Type::Int)] },
            ty: Some(Type::Bool),
            span,
        };
        Some(MirStmt { kind: K::While { cond, body: MirBlock { stmts, drops: body.drops.clone() } }, span })
    }

    /// Rewrite an expression's list operations, innermost first.
    /// `start_process`, with files or not, and `run_process`, whose
    /// directory, variables, descriptors and time limit are left out, as
    /// the functions of std.process that know none of them; and
    /// `start_process(argv, pipes = false)`, the `false` written there, as
    /// the ones that know no pipe: the call reaches what it uses and no
    /// more, on a target that has only a part of std.process
    /// (src/codegen/freestanding.rs).
    fn start_plain(&self, e: &mut MirExpr) {
        use MirExprKind as E;
        let E::Call { func, args, keywords } = &mut e.kind else { return };
        let E::Name(n) = &mut func.kind else { return };
        if self.defined.contains(n) || !keywords.is_empty() {
            return;
        }
        let none = |cwd: usize| matches!(&args[cwd].kind, E::Str(s) if s.is_empty()) && matches!(&args[cwd + 1].kind, E::Dict(kvs) if kvs.is_empty()) && matches!(&args[cwd + 2].kind, E::List(xs) if xs.is_empty());
        // (`left`: the arguments that the function does not take)
        let (name, left) = match (n.as_str(), args.len()) {
            ("start_process", 8) => match (none(1), matches!(args[4].kind, E::Bool(false))) {
                (true, true) => ("__start_process_alone", 1..5),
                (true, false) => ("__start_process_plain", 1..4),
                (false, true) => ("__start_process_shared", 4..5),
                (false, false) => return,
            },
            ("run_process", 6) if none(2) && matches!(args[5].kind, E::Float(t) if t == 0.0) => ("__run_process_plain", 2..6),
            _ => return,
        };
        if !(self.has)(name) {
            return;
        }
        *n = name.to_string();
        args.drain(left.clone());
        if let Some(Type::Function(ps, _)) = &mut func.ty {
            ps.drain(left);
        }
    }

    fn expr(&mut self, e: &mut MirExpr) {
        self.expr_at(e, false)
    }

    /// `statement`: the expression is a statement's (its value unused).
    fn expr_at(&mut self, e: &mut MirExpr, statement: bool) {
        self.start_plain(e);
        for c in e.children_mut() {
            self.expr(c);
        }
        let span = e.span;
        let new = match &e.kind {
            // an ndarray's element, view, operators, methods and
            // constructors (runtime/std/array.pat)
            MirExprKind::Index { value, index } if array_of(value).is_some() => self.array_index(value, index, e.ty.clone(), span),
            MirExprKind::Slice { value, lower, upper } if let Some((elem, _)) = array_of(value) => {
                let lo = lower.as_deref().cloned().unwrap_or_else(|| int_lit(0, span));
                let hi = upper.as_deref().cloned().unwrap_or_else(|| int_lit(i64::MAX as i128, span));
                self.call("__array_view", &elem, vec![(**value).clone(), int_list(vec![int_lit(1, span), lo, hi], span)], e.ty.clone(), span)
            }
            MirExprKind::BinOp { op: crate::ast::BinOp::Pow, l, r } if let Some((elem, _)) = array_of(l) => {
                self.call("__array_pow", &elem, vec![(**l).clone(), (**r).clone()], e.ty.clone(), span)
            }
            MirExprKind::BinOp { op, l, r } if array_of(l).is_some() || array_of(r).is_some() => self.array_arith(*op, l, r, e.ty.clone(), span),
            MirExprKind::UnaryOp { op: crate::ast::UnOp::Neg, e: x } if let Some((elem, _)) = array_of(x) => {
                self.call("__array_neg", &elem, vec![(**x).clone()], e.ty.clone(), span)
            }
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && self.array_call(func, args, e.ty.clone(), span).is_some() => {
                self.array_call(func, args, e.ty.clone(), span)
            }
            MirExprKind::Index { value, index } if let Some(kv) = dict_kv(value) => {
                self.call_named(instance_name("__dict_fetch", &kv), vec![(**value).clone(), (**index).clone()], e.ty.clone(), span)
            }
            // `s[i]` of a string (runtime/core/str.pat)
            MirExprKind::Index { value, index } if is_str(value) && matches!(index.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Int)) => {
                self.call_named("__str_index".to_string(), vec![(**value).clone(), (**index).clone()], Some(Type::Char), span)
            }
            MirExprKind::Index { value, index } if let (Some(elem), Some((i, items))) = (list_elem(value), unchecked_list(index)) => {
                self.call("__list_uget", &elem, vec![items.clone(), i.clone()], e.ty.clone(), span)
            }
            MirExprKind::Index { value, index } if let (Some(elem), Some((i, items, n))) = (list_elem(value), checked_list(index)) => {
                self.call("__list_cget", &elem, vec![(**value).clone(), items.clone(), n.clone(), i.clone()], e.ty.clone(), span)
            }
            MirExprKind::Index { value, index } => list_elem(value)
                .and_then(|elem| self.call("__list_get", &elem, vec![(**value).clone(), (**index).clone()], e.ty.clone(), span)),
            // `x in s`, `x not in s`
            MirExprKind::Compare { ops, operands } if ops.len() == 1 && matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn) && operands.len() == 2 && let Some(t) = set_elem(&operands[1]).filter(|t| item_fits(&operands[0], t)) => {
                let has = self.call("__set_has", &t, vec![operands[1].clone(), operands[0].clone()], Some(Type::Bool), span);
                match (has, ops[0]) {
                    (Some(h), crate::ast::CompOp::NotIn) => Some(MirExpr { kind: MirExprKind::Not(Box::new(h)), ty: Some(Type::Bool), span }),
                    (h, _) => h,
                }
            }
            // `len(x)`, `x.len()` of a list, dict, set or string: its count
            // read (the library's)
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty()
                    && match (&func.kind, args.len()) {
                        (MirExprKind::Name(n), 1) => n == "len" && !self.defined.contains(n),
                        // (a Channel's: its own method, below)
                        (MirExprKind::Attr { name, value }, 0) => name == "len" && value.ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::shared_of).is_none(),
                        _ => false,
                    } =>
            {
                let x = match &func.kind {
                    MirExprKind::Attr { value, .. } => (**value).clone(),
                    _ => args[0].clone(),
                };
                self.len_call(x, span)
            }
            // `char(i)` of an int: the code point checked (runtime/core/str.pat)
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == "char" && !self.defined.contains(n)) && matches!(args[0].ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Int)) =>
            {
                self.call_named("__char_of".to_string(), args.clone(), Some(Type::Char), span)
            }
            // `a == b`, `a != b` at the operands' type (runtime/core/value.pat,
            // a string's runtime/core/str.pat)
            MirExprKind::Compare { ops, operands }
                if ops.len() == 1 && operands.len() == 2 && matches!(ops[0], crate::ast::CompOp::Eq | crate::ast::CompOp::NotEq) && same_type(&operands[0], &operands[1]) =>
            {
                self.eq_call(operands[0].clone(), operands[1].clone(), span).map(|eq| {
                    if ops[0] == crate::ast::CompOp::NotEq {
                        MirExpr { kind: MirExprKind::Not(Box::new(eq)), ty: Some(Type::Bool), span }
                    } else {
                        eq
                    }
                })
            }
            // a string's order: its bytes' (`__str_cmp` against 0)
            MirExprKind::Compare { ops, operands }
                if ops.len() == 1 && operands.len() == 2 && matches!(ops[0], crate::ast::CompOp::Lt | crate::ast::CompOp::LtEq | crate::ast::CompOp::Gt | crate::ast::CompOp::GtEq) && is_str(&operands[0]) && is_str(&operands[1]) =>
            {
                self.call_named("__str_cmp".to_string(), operands.clone(), Some(Type::Int), span).map(|c| MirExpr {
                    kind: MirExprKind::Compare { ops: ops.clone(), operands: vec![c, MirExpr { kind: MirExprKind::Int(0), ty: Some(Type::Int), span }] },
                    ty: Some(Type::Bool),
                    span,
                })
            }
            // `x in it` of an iterator: the library's, at their types
            MirExprKind::Compare { ops, operands }
                if ops.len() == 1 && operands.len() == 2 && matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn) && self.iterators.contains_key(type_head(&operands[1])) =>
            {
                let ts: Option<Vec<Type>> = [&operands[1], &operands[0]].iter().map(|x| x.ty.as_ref().map(crate::codegen::strip_qual).cloned()).collect();
                ts.and_then(|ts| self.call_named(instance_name("__iter_has", &ts), vec![operands[1].clone(), operands[0].clone()], Some(Type::Bool), span))
                    .map(|h| if ops[0] == crate::ast::CompOp::NotIn { MirExpr { kind: MirExprKind::Not(Box::new(h)), ty: Some(Type::Bool), span } } else { h })
            }
            // `x in xs` of a list, `sub in s` of a string
            MirExprKind::Compare { ops, operands }
                if ops.len() == 1 && operands.len() == 2 && matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn) && (list_elem(&operands[1]).map_or(false, |t| item_fits(&operands[0], &t)) || (is_str(&operands[1]) && (is_str(&operands[0]) || is_char(&operands[0])))) =>
            {
                let has = match list_elem(&operands[1]) {
                    Some(t) => self.call("__list_has", &crate::mir::library_elem(&t), vec![operands[1].clone(), operands[0].clone()], Some(Type::Bool), span),
                    None if is_char(&operands[0]) => self.call_named("__str_has_char".to_string(), vec![operands[1].clone(), operands[0].clone()], Some(Type::Bool), span),
                    None => self.call_named("__str_contains".to_string(), vec![operands[1].clone(), operands[0].clone()], Some(Type::Bool), span),
                };
                has.map(|h| if ops[0] == crate::ast::CompOp::NotIn { MirExpr { kind: MirExprKind::Not(Box::new(h)), ty: Some(Type::Bool), span } } else { h })
            }
            // the library's equality of two values of one type: their
            // type's (a scalar's natively)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 2 && matches!(&func.kind, MirExprKind::Name(n) if n == "__eq_value" || n == "__equal") => {
                Some(self.eq_call(args[0].clone(), args[1].clone(), span).unwrap_or_else(|| MirExpr {
                    kind: MirExprKind::Compare { ops: vec![crate::ast::CompOp::Eq], operands: args.clone() },
                    ty: Some(Type::Bool),
                    span,
                }))
            }
            // `type(x)` of a name or a literal at a static type: the type
            // value of its name (the interpreter's)
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty()
                    && args.len() == 1
                    && matches!(&func.kind, MirExprKind::Name(n) if n == "type" && !self.defined.contains(n))
                    && matches!(args[0].kind, MirExprKind::Name(_) | MirExprKind::Int(_) | MirExprKind::Float(_) | MirExprKind::Str(_) | MirExprKind::Char(_) | MirExprKind::Bool(_))
                    && args[0].ty.as_ref().map(crate::codegen::strip_qual).and_then(static_type_name).is_some() =>
            {
                let name = args[0].ty.as_ref().map(crate::codegen::strip_qual).and_then(static_type_name).unwrap_or_default();
                let name = MirExpr { kind: MirExprKind::Str(name), ty: Some(Type::Str), span };
                self.call_named("__type_named".to_string(), vec![name], Some(Type::Type), span)
            }
            // `s[lo:hi]` of a string or a list: the library's (a bound
            // left out: the start, the end)
            MirExprKind::Slice { value, lower, upper } if matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Str | Type::List(_))) => {
                let int = |v: i128| MirExpr { kind: MirExprKind::Int(v), ty: Some(Type::Int), span };
                let lo = lower.as_deref().cloned().unwrap_or_else(|| int(0));
                let hi = upper.as_deref().cloned().unwrap_or_else(|| int(i64::MAX as i128));
                match value.ty.as_ref().map(crate::codegen::strip_qual) {
                    Some(Type::List(t)) => self.call("__list_slice", &crate::mir::library_elem(t), vec![(**value).clone(), lo, hi], e.ty.clone(), span),
                    _ => self.call_named("__str_slice".to_string(), vec![(**value).clone(), lo, hi], Some(Type::Str), span),
                }
            }
            // an iterable's length, item and next item at its type: a
            // range's, a tuple's fields, an iterator class's `next`
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty() && matches!(&func.kind, MirExprKind::Name(n) if n == "__iter_len" || n == "__iter_get" || n == "__iter_next") && !args.is_empty() =>
            {
                let MirExprKind::Name(f) = &func.kind else { unreachable!() };
                self.iter_call(f, args, e.ty.clone(), span)
            }
            // a string key's hash: the library's; a scalar's: its raw
            // hash at its own storage kind (a box's hash is the same)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == "__hash") => {
                let t = args[0].ty.as_ref().map(crate::codegen::strip_qual).unwrap_or(&Type::Any);
                let kind = crate::codegen::storage_kind(t);
                if matches!(t, Type::Str) {
                    self.call_named("__str_hash".to_string(), args.clone(), Some(Type::Int), span)
                } else if kind != 'b' as i64 {
                    let k = MirExpr { kind: MirExprKind::Int(kind as i128), ty: Some(Type::Int), span };
                    self.call("__raw_hash", t, vec![args[0].clone(), k], Some(Type::Int), span)
                } else {
                    None
                }
            }
            // the library's deep copy of a container (scalars, strings and
            // the rest stay the backends')
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == "__clone") => {
                args[0].ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::clone_instance).and_then(|(f, targs)| {
                    self.call_named(clone_fn(&f, &targs), args.clone(), e.ty.clone(), span)
                })
            }
            // the formatter of a value's type (runtime/std/fmt.pat)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 2 && matches!(&func.kind, MirExprKind::Name(n) if n == "__fmt_value") && self.has_fmt() => {
                Some(self.fmt_value(args[0].clone(), args[1].clone(), span))
            }
            // an f-string's piece, `str(x)`: the value as `print` writes it
            MirExprKind::Display { expr } => self.str_of((**expr).clone(), span),
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == "str" && !self.defined.contains(n)) => {
                self.str_of(args[0].clone(), span)
            }
            // `a + b + ...` of strings: joined four at a time (an inner
            // `+` was rewritten first; its pieces are taken back)
            MirExprKind::BinOp { op: crate::ast::BinOp::Add, l, r } if is_str(l) && is_str(r) => {
                let mut parts = self.concat_parts((**l).clone());
                parts.extend(self.concat_parts((**r).clone()));
                self.concat(parts, span)
            }
            // `xs * n`, `n * xs`: the list's elements copied n times
            MirExprKind::BinOp { op: crate::ast::BinOp::Mul, l, r } if is_list(l) || is_list(r) => {
                let (xs, n) = if is_list(l) { (l, r) } else { (r, l) };
                let Some(Type::List(t)) = xs.ty.as_ref().map(crate::codegen::strip_qual) else { unreachable!() };
                self.call("__list_repeat", &crate::mir::library_elem(t), vec![(**xs).clone(), (**n).clone()], e.ty.clone(), span)
            }
            // `s * n`, `n * s`: the string repeated (empty when n <= 0)
            MirExprKind::BinOp { op: crate::ast::BinOp::Mul, l, r } if is_str(l) || is_str(r) => {
                let (s, n) = if is_str(l) { (l, r) } else { (r, l) };
                self.call_named("__str_repeat".to_string(), vec![(**s).clone(), (**n).clone()], Some(Type::Str), span)
            }
            // a char joined to a string or a char: as a string of it
            MirExprKind::BinOp { op: crate::ast::BinOp::Add, l, r }
                if matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Str)) && (is_char(l) || is_char(r)) && (is_str(l) || is_char(l)) && (is_str(r) || is_char(r)) =>
            {
                let as_str = |x: &MirExpr| if is_char(x) { self.call_named("__char_str".to_string(), vec![x.clone()], Some(Type::Str), span) } else { Some(x.clone()) };
                as_str(l).zip(as_str(r)).and_then(|(a, b)| {
                    let mut parts = self.concat_parts(a);
                    parts.extend(self.concat_parts(b));
                    self.concat(parts, span)
                })
            }
            // std.fs and std.io's functions (runtime/std/fs.pat)
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty()
                    && let MirExprKind::Name(n) = &func.kind
                    && !self.defined.contains(n)
                    && let Some(f) = library_fn(n, args.len()) =>
            {
                self.call_named(f.to_string(), args.clone(), e.ty.clone(), span)
            }
            // `set()`, `set(it)`
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && matches!(&func.kind, MirExprKind::Name(n) if n == "set") => {
                match (crate::codegen::strip_qual(e.ty.as_ref().unwrap_or(&Type::Any)), args.as_slice()) {
                    (Type::Set(elem), []) => self.call("__set_new", &crate::mir::library_elem(elem), vec![], e.ty.clone(), span),
                    (Type::Set(elem), [it]) => it.ty.as_ref().map(|t| crate::mir::library_elem(crate::codegen::strip_qual(t))).and_then(|s| {
                        let name = instance_name("__set_from", &[s, crate::mir::library_elem(elem)]);
                        self.call_named(name, vec![it.clone()], e.ty.clone(), span)
                    }),
                    _ => None,
                }
            }
            // a set's methods (`clone` below: a deep copy)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && let MirExprKind::Attr { value, name } = &func.kind && name != "clone" && let Some(t) = set_elem(value) => {
                crate::mir::method_op(crate::mir::SET_METHODS, name, args.len()).and_then(|op| {
                    let mut all = vec![(**value).clone()];
                    all.extend(args.iter().cloned());
                    self.call(op, &t, all, e.ty.clone(), span)
                })
            }
            // `p.to_str(n)` of a ptr[uint8]: a string of its first n bytes
            // (runtime/core/str.pat)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Attr { value, name } if name == "to_str" && matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Ptr(_)))) => {
                let MirExprKind::Attr { value, .. } = &func.kind else { unreachable!() };
                self.call_named("__str_make".to_string(), vec![(**value).clone(), args[0].clone()], Some(Type::Str), span)
            }
            // `p.to_bytes(n)` of a ptr[uint8]: a list of its first n bytes
            // (runtime/core/str.pat)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Attr { value, name } if name == "to_bytes" && matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Ptr(_)))) => {
                let MirExprKind::Attr { value, .. } = &func.kind else { unreachable!() };
                self.call_named("__bytes_make".to_string(), vec![(**value).clone(), args[0].clone()], e.ty.clone(), span)
            }
            // `p.parse_float(i, j)` of a ptr[uint8]: the float its bytes i
            // to j spell (runtime/core/str.pat)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && args.len() == 2 && matches!(&func.kind, MirExprKind::Attr { value, name } if name == "parse_float" && matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Ptr(_)))) => {
                let MirExprKind::Attr { value, .. } = &func.kind else { unreachable!() };
                self.call_named("__ptr_parse_float".to_string(), vec![(**value).clone(), args[0].clone(), args[1].clone()], e.ty.clone(), span)
            }
            // a string's methods (runtime/core/str.pat)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && matches!(&func.kind, MirExprKind::Attr { value, .. } if matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Str))) => {
                let MirExprKind::Attr { value, name } = &func.kind else { unreachable!() };
                crate::mir::method_op(crate::mir::STR_METHODS, name, args.len()).and_then(|f| {
                    let mut all = vec![(**value).clone()];
                    all.extend(args.iter().cloned());
                    self.call_named(f.to_string(), all, e.ty.clone(), span)
                })
            }
            // a char's methods (runtime/core/str.pat)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && matches!(&func.kind, MirExprKind::Attr { value, .. } if matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Char))) => {
                let MirExprKind::Attr { value, name } = &func.kind else { unreachable!() };
                crate::mir::method_op(crate::mir::CHAR_METHODS, name, args.len()).and_then(|f| {
                    let mut all = vec![(**value).clone()];
                    all.extend(args.iter().cloned());
                    self.call_named(f.to_string(), all, e.ty.clone(), span)
                })
            }
            // `k in d`, `k not in d`
            MirExprKind::Compare { ops, operands } if ops.len() == 1 && matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn) && operands.len() == 2 && let Some(kv) = dict_kv(&operands[1]).filter(|kv| item_fits(&operands[0], &kv[0])) => {
                let has = self.call_named(instance_name("__dict_has", &kv), vec![operands[1].clone(), operands[0].clone()], Some(Type::Bool), span);
                match (has, ops[0]) {
                    (Some(h), crate::ast::CompOp::NotIn) => Some(MirExpr { kind: MirExprKind::Not(Box::new(h)), ty: Some(Type::Bool), span }),
                    (h, _) => h,
                }
            }
            // `dict()`
            MirExprKind::Call { func, args, keywords } if args.is_empty() && keywords.is_empty() && matches!(&func.kind, MirExprKind::Name(n) if n == "dict") => match crate::codegen::strip_qual(e.ty.as_ref().unwrap_or(&Type::Any)) {
                Type::Dict(k, v) => {
                    let kv = crate::mir::dict_library_elems(k, v);
                    self.call_named(instance_name("__dict_new", &kv), vec![], e.ty.clone(), span)
                }
                _ => None,
            },
            // a dict's methods (`clone` below: a deep copy)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && let MirExprKind::Attr { value, name } = &func.kind && name != "clone" && let Some(kv) = dict_kv(value) => {
                crate::mir::method_op(crate::mir::DICT_METHODS, name, args.len()).and_then(|op| {
                    let mut all = vec![(**value).clone()];
                    all.extend(args.iter().cloned());
                    self.call_named(instance_name(op, &kv), all, e.ty.clone(), span)
                })
            }
            // `list()` and `list(it)` (the elements copied)
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() && matches!(&func.kind, MirExprKind::Name(n) if n == "list") => {
                match (crate::codegen::strip_qual(e.ty.as_ref().unwrap_or(&Type::Any)), args.as_slice()) {
                    (Type::List(elem), []) => self.call("__list_new", &crate::mir::library_elem(elem), vec![], e.ty.clone(), span),
                    // a generator's items: run to its end (its error raised here)
                    (Type::List(_), [it]) if it.ty.as_ref().and_then(crate::mir_gen::item_of).is_some() => {
                        let ft = Type::Function(vec![it.ty.clone().unwrap_or(Type::Any)], Box::new(e.ty.clone().unwrap_or(Type::Any)));
                        Some(MirExpr {
                            kind: MirExprKind::Call { func: Box::new(MirExpr { kind: MirExprKind::Name(crate::mir_gen::GEN_LIST.to_string()), ty: Some(ft), span }), args: vec![it.clone()], keywords: vec![] },
                            ty: e.ty.clone(),
                            span,
                        })
                    }
                    (Type::List(elem), [it]) => it.ty.as_ref().map(|t| crate::mir::library_elem(crate::codegen::strip_qual(t))).and_then(|s| {
                        let name = instance_name("__list_from", &[s, crate::mir::library_elem(elem)]);
                        self.call_named(name, vec![it.clone()], e.ty.clone(), span)
                    }),
                    _ => None,
                }
            }
            // `xs.map(f)`, `o.and_then(f)`, ...: the library's instance
            MirExprKind::Call { func, args, .. } if let Some((f, ts)) = crate::mir::higher_order_instance(e) => {
                let MirExprKind::Attr { value, .. } = &func.kind else { unreachable!() };
                let mut all = vec![(**value).clone()];
                all.extend(args.iter().cloned());
                self.call_named(instance_name(f, &ts), all, e.ty.clone(), span)
            }
            // `Channel(capacity)`, `Atomic(x)` (runtime/std/sync.pat)
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if matches!(n.as_str(), "Channel" | "Atomic") && !self.defined.contains(n)) =>
            {
                match e.ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::shared_of) {
                    Some((_, Some(item))) => self.call("__chan_new", &crate::mir::library_elem(item), args.clone(), e.ty.clone(), span),
                    Some((_, None)) => self.call_named("__atomic_new".to_string(), args.clone(), e.ty.clone(), span),
                    None => None,
                }
            }
            // a Channel's and an Atomic's methods
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty() && matches!(&func.kind, MirExprKind::Attr { value, .. } if value.ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::shared_of).is_some()) =>
            {
                let MirExprKind::Attr { value, name } = &func.kind else { unreachable!() };
                self.shared_call(value, name, args, e.ty.clone(), span)
            }
            // std.sync's constructors (runtime/std/sync.pat)
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty() && args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if matches!(n.as_str(), "Arc" | "Rc" | "Mutex" | "RwLock") && !self.defined.contains(n)) =>
            {
                let MirExprKind::Name(n) = &func.kind else { unreachable!() };
                e.ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::sync_of).and_then(|(_, inner)| {
                    let f = format!("__{}_new", n.to_lowercase());
                    self.call(&f, &crate::mir::library_elem(inner), args.clone(), e.ty.clone(), span)
                })
            }
            // a Mutex's `lock()`, an RwLock's `read()` / `write()`, a
            // guard's `get()` / `set(v)`
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty()
                    && let MirExprKind::Attr { value, name } = &func.kind
                    && let Some(t) = value.ty.as_ref().map(crate::codegen::strip_qual).cloned()
                    && let Some((n, inner)) = crate::mir::sync_of(&t) =>
            {
                let v = crate::mir::library_elem(inner);
                match (n, name.as_str(), args.as_slice()) {
                    ("Mutex" | "RwLock", _, []) => crate::mir::sync_guard(&t, name).and_then(|(g, kind)| {
                        self.call_named(instance_name("__lock_guard", &[t.clone(), g]), vec![(**value).clone(), int_lit(kind as i128, span)], e.ty.clone(), span)
                    }),
                    ("MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard", "get", []) => {
                        self.call_named(instance_name("__guard_get", &[t.clone(), v]), vec![(**value).clone()], e.ty.clone(), span)
                    }
                    ("MutexGuard" | "RwLockWriteGuard", "set", [x]) => {
                        self.call_named(instance_name("__guard_set", &[t.clone(), v]), vec![(**value).clone(), x.clone()], Some(Type::None), span)
                    }
                    ("Arc" | "Rc", "clone", []) => self.call_named(instance_name("__sync_share", &[t.clone()]), vec![(**value).clone()], e.ty.clone(), span),
                    _ => None,
                }
            }
            // `x.clone()` of a program's class or enum without its own
            // `clone`: the generated deep copy; of a dict, a set, an
            // Option, a Result or a tuple: the library's instanced copy,
            // which clones each element by `__clone` (a class's own
            // `clone` among them), as a list's does
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty()
                    && args.is_empty()
                    && matches!(&func.kind, MirExprKind::Attr { value, name } if name == "clone" && matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Class(..) | Type::Enum(..) | Type::Dict(..) | Type::Set(..) | Type::Option(..) | Type::Result(..) | Type::Tuple(..)))) =>
            {
                let MirExprKind::Attr { value, .. } = &func.kind else { unreachable!() };
                value.ty.as_ref().map(crate::codegen::strip_qual).and_then(crate::mir::clone_instance).and_then(|(f, targs)| {
                    self.call_named(clone_fn(&f, &targs), vec![(**value).clone()], e.ty.clone(), span)
                })
            }
            // `e.message()` of a builtin error: read from its box
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty() && args.is_empty() && matches!(&func.kind, MirExprKind::Attr { value, name } if name == "message" && matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Error(_)))) =>
            {
                let MirExprKind::Attr { value, .. } = &func.kind else { unreachable!() };
                let t = crate::codegen::strip_qual(value.ty.as_ref().unwrap()).clone();
                self.call("__error_message", &t, vec![(**value).clone()], Some(Type::Str), span)
            }
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() => match &func.kind {
                MirExprKind::Attr { value, name } => list_elem(value).and_then(|elem| {
                    let op = crate::mir::list_method_op(name, args.len())?;
                    let mut all = vec![(**value).clone()];
                    all.extend(args.iter().cloned());
                    self.call(op, &elem, all, e.ty.clone(), span)
                }),
                _ => None,
            },
            _ => None,
        };
        // the library's functions returning none give no none back: only
        // a statement calls them, but for a list's method (the call's
        // value, none, is the backends': `print(xs.extend(ys))`)
        let list_method = matches!(&e.kind, MirExprKind::Call { func, keywords, .. } if keywords.is_empty() && matches!(&func.kind, MirExprKind::Attr { value, .. } if list_elem(value).is_some()));
        if let Some(n) = new.filter(|_| statement || list_method || !matches!(e.ty, Some(Type::None))) {
            *e = n;
        }
    }
}

/// The name `type(x)` shows for a value of a static type (the
/// interpreter's), where every value of the type shows the same.
fn static_type_name(t: &Type) -> Option<String> {
    Some(match t {
        Type::Int => "int".to_string(),
        Type::Float => "float".to_string(),
        Type::Num(k) => k.name().to_string(),
        Type::Bool => "bool".to_string(),
        Type::Str => "str".to_string(),
        Type::Char => "char".to_string(),
        Type::List(_) => "list".to_string(),
        Type::Dict(..) => "dict".to_string(),
        Type::Set(_) => "set".to_string(),
        Type::Tuple(_) => "tuple".to_string(),
        Type::Option(_) => "Option".to_string(),
        Type::Result(..) => "Result".to_string(),
        Type::Class(n, args) | Type::Enum(n, args) if args.is_empty() && !n.contains('.') => n.clone(),
        _ => return None,
    })
}

/// The name of a class or enum value's type ("" for any other).
fn type_head(e: &MirExpr) -> &str {
    match e.ty.as_ref().map(crate::codegen::strip_qual) {
        Some(Type::Class(n, _) | Type::Enum(n, _)) => n,
        _ => "",
    }
}

/// Is the expression a char?
fn is_char(e: &MirExpr) -> bool {
    matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Char))
}

// ----- loop versioning: bounds checks hoisted out of a loop -----

/// The index of `a[__unchecked(i)]`: an element access a versioned loop
/// proved in bounds before it began.
fn unchecked_index(index: &MirExpr) -> Option<&MirExpr> {
    match &index.kind {
        MirExprKind::Call { func, args, .. } if args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == "__unchecked") => Some(&args[0]),
        _ => None,
    }
}

/// Is a loop-invariant integer expression free of effects (evaluating it
/// again before the loop changes nothing): names not `changed`, int
/// literals, `len(name)`, and +, -, * of those.
fn pure_int(e: &MirExpr, changed: &std::collections::HashSet<String>) -> bool {
    if !matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Int)) {
        return false;
    }
    match &e.kind {
        MirExprKind::Int(_) => true,
        MirExprKind::Name(n) => !changed.contains(n),
        MirExprKind::BinOp { op: crate::ast::BinOp::Add | crate::ast::BinOp::Sub | crate::ast::BinOp::Mul, l, r } => pure_int(l, changed) && pure_int(r, changed),
        MirExprKind::Call { func, args, keywords } => {
            keywords.is_empty()
                && args.len() == 1
                && matches!(&func.kind, MirExprKind::Name(f) if f == "len")
                && matches!(&args[0].kind, MirExprKind::Name(n) if !changed.contains(n))
        }
        _ => false,
    }
}

/// The names of the arrays a loop body stores an element of (`a[...] =
/// x`, `a[...] += x`, at any depth).
fn stored_arrays(stmts: &[MirStmt], out: &mut std::collections::HashSet<String>) {
    use MirStmtKind as K;
    for st in stmts {
        match &st.kind {
            K::Assign { target, .. } | K::AugAssign { target, .. } => {
                if let MirExprKind::Index { value, .. } = &target.kind {
                    if let MirExprKind::Name(n) = &value.kind {
                        out.insert(n.clone());
                    }
                }
            }
            K::For { body, .. } | K::While { body, .. } | K::Block { block: body } | K::Unsafe { body } => stored_arrays(&body.stmts, out),
            K::If { body, elifs, orelse, .. } => {
                stored_arrays(&body.stmts, out);
                for (_, b) in elifs {
                    stored_arrays(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    stored_arrays(&b.stmts, out);
                }
            }
            _ => {}
        }
    }
}

/// The names a loop body binds or assigns (at any depth), and whether it
/// holds something the versioning leaves alone (a nested function, a
/// lambda: its own scope).
fn changed_names(stmts: &[MirStmt], out: &mut std::collections::HashSet<String>) -> bool {
    use MirStmtKind as K;
    let mut ok = true;
    for st in stmts {
        match &st.kind {
            K::Let { name, .. } | K::LetUnwrap { name, .. } => {
                out.insert(name.clone());
            }
            K::Assign { target, .. } | K::AugAssign { target, .. } => {
                if let MirExprKind::Name(n) = &target.kind {
                    out.insert(n.clone());
                }
            }
            K::BorrowRef { to, .. } => {
                out.insert(to.clone());
            }
            K::For { targets, body, .. } => {
                out.extend(targets.iter().cloned());
                ok &= changed_names(&body.stmts, out);
            }
            K::If { body, elifs, orelse, .. } => {
                ok &= changed_names(&body.stmts, out);
                for (_, b) in elifs {
                    ok &= changed_names(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    ok &= changed_names(&b.stmts, out);
                }
            }
            K::While { body, .. } | K::Block { block: body } | K::Unsafe { body } => ok &= changed_names(&body.stmts, out),
            K::FuncDef(_) | K::ClassDef(_) | K::EnumDef(_) | K::Try { .. } => ok = false,
            _ => {}
        }
    }
    ok
}

impl Rewriter<'_> {
    /// `for i in range(lo, hi)` whose body indexes rank-1 ndarrays at
    /// `k i + c` (k a literal of at least 1, c invariant, the arrays not
    /// rebound): the loop again, its accesses unchecked, behind a test that
    /// every one stays in bounds and every array has stride 1 (`hi <= lo`,
    /// or `k lo + c >= 0`, `k (hi - 1) + c < len(a)` and `__array_unit1(a)`
    /// — `__array_wunit1(a)`, also writable, for an array it stores into —
    /// for each: the fast loop then addresses plain C arrays without a
    /// branch, which LLVM vectorizes);
    /// else the loop as written, which panics where it would have. None
    /// when the loop has no such access. A list of ints or floats the
    /// loop only indexes is versioned the same way: at `k i + c` each
    /// access unchecked behind its bounds test; at any other index its
    /// storage kind is tested once with the others and each access is
    /// one unsigned comparison against the length read before the loop
    /// (`v[offs[f] + i]`: an index from the end or out of range goes the
    /// general way, so a negative one keeps Python's meaning).
    fn version_loop(&mut self, targets: &[String], mutable: bool, iter: &MirExpr, body: &MirBlock, span: crate::lexer::Span) -> Option<MirStmt> {
        use MirStmtKind as K;
        if targets.len() != 1 || mutable {
            return None;
        }
        let i = &targets[0];
        let MirExprKind::Call { func, args, keywords } = &iter.kind else { return None };
        if !keywords.is_empty() || !matches!(&func.kind, MirExprKind::Name(n) if n == "range") || args.is_empty() || args.len() > 2 {
            return None;
        }
        let mut changed = std::collections::HashSet::new();
        if !changed_names(&body.stmts, &mut changed) || changed.contains(i) {
            return None;
        }
        let int = |k: MirExprKind| MirExpr { kind: k, ty: Some(Type::Int), span };
        let (lo, hi) = if args.len() == 1 { (int(MirExprKind::Int(0)), args[0].clone()) } else { (args[0].clone(), args[1].clone()) };
        if !pure_int(&lo, &changed) || !pure_int(&hi, &changed) {
            return None;
        }
        // the accesses `a[k * i + c]`: (a, k, c), k a literal of at least 1
        let mut found: Vec<(MirExpr, i128, Option<MirExpr>)> = Vec::new();
        // k * i, i * k, or i: k
        let scaled = |e: &MirExpr| -> Option<i128> {
            match &e.kind {
                MirExprKind::Name(n) if n == i => Some(1),
                MirExprKind::BinOp { op: crate::ast::BinOp::Mul, l, r } => match (&l.kind, &r.kind) {
                    (MirExprKind::Int(k), MirExprKind::Name(n)) | (MirExprKind::Name(n), MirExprKind::Int(k)) if n == i && *k >= 1 => Some(*k),
                    _ => None,
                },
                _ => None,
            }
        };
        let offset = |idx: &MirExpr| -> Option<(i128, Option<MirExpr>)> {
            if let Some(k) = scaled(idx) {
                return Some((k, None));
            }
            match &idx.kind {
                MirExprKind::BinOp { op: crate::ast::BinOp::Add, l, r } => {
                    if let Some(k) = scaled(l) {
                        if pure_int(r, &changed) && !mentions(r, i) {
                            return Some((k, Some((**r).clone())));
                        }
                    }
                    if let Some(k) = scaled(r) {
                        if pure_int(l, &changed) && !mentions(l, i) {
                            return Some((k, Some((**l).clone())));
                        }
                    }
                    None
                }
                _ => None,
            }
        };
        // the lists of ints or floats the loop only indexes (no other
        // mention: nothing in it resizes them), locals (a global another
        // function may resize), in a body whose calls cannot reach them
        let lists: std::collections::HashSet<String> = if calls_scalar_only(&body.stmts) { indexed_only(&body.stmts, &changed, self.defined) } else { Default::default() };
        self.counter += 1;
        let tag = self.counter;
        let mut found_lists: Vec<(MirExpr, Type, i128, Option<MirExpr>)> = Vec::new();
        let mut found_checked: Vec<(MirExpr, Type)> = Vec::new();
        let mut fast = body.clone();
        let mut walk = |e: &mut MirExpr| {
            if let MirExprKind::Index { value, index } = &mut e.kind {
                if let (MirExprKind::Name(a), Some(t @ (Type::Int | Type::Float))) = (&value.kind, list_elem(value)) {
                    if lists.contains(a) {
                        if let Some((k, c)) = offset(index) {
                            let wrap = |recv: MirExpr, m: &str, arg: MirExpr| MirExpr {
                                kind: MirExprKind::Call {
                                    func: Box::new(MirExpr { kind: MirExprKind::Attr { value: Box::new(recv), name: m.to_string() }, ty: None, span }),
                                    args: vec![arg],
                                    keywords: vec![],
                                },
                                ty: Some(Type::Int),
                                span,
                            };
                            let simple = c.as_ref().map_or(true, |c| matches!(c.kind, MirExprKind::Name(_) | MirExprKind::Int(_)));
                            let inner = if simple {
                                let mut e = MirExpr { kind: MirExprKind::Name(i.clone()), ty: Some(Type::Int), span };
                                if k != 1 {
                                    e = wrap(e, "wrapping_mul", MirExpr { kind: MirExprKind::Int(k), ty: Some(Type::Int), span });
                                }
                                match &c {
                                    Some(c) => wrap(e, "wrapping_add", c.clone()),
                                    None => e,
                                }
                            } else {
                                (**index).clone()
                            };
                            let items = MirExpr { kind: MirExprKind::Name(format!("__lp{}_{}", tag, a)), ty: Some(Type::Ptr(Box::new(t.clone()))), span };
                            found_lists.push(((**value).clone(), t, k, c));
                            **index = MirExpr {
                                kind: MirExprKind::Call {
                                    func: Box::new(MirExpr { kind: MirExprKind::Name("__unchecked_list".to_string()), ty: None, span }),
                                    args: vec![inner, items],
                                    keywords: vec![],
                                },
                                ty: Some(Type::Int),
                                span,
                            };
                            return;
                        }
                        // any other int index (not one an enclosing
                        // versioned loop marked): tested against the
                        // length read before the loop, the storage kind
                        // tested once there
                        if matches!(index.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Int)) && unchecked_list(index).is_none() && checked_list(index).is_none() {
                            let local = |n: String, ty: Type| MirExpr { kind: MirExprKind::Name(n), ty: Some(ty), span };
                            let items = local(format!("__lp{}_{}", tag, a), Type::Ptr(Box::new(t.clone())));
                            let len = local(format!("__ln{}_{}", tag, a), Type::Int);
                            found_checked.push(((**value).clone(), t));
                            **index = MirExpr {
                                kind: MirExprKind::Call {
                                    func: Box::new(MirExpr { kind: MirExprKind::Name("__checked_list".to_string()), ty: None, span }),
                                    args: vec![(**index).clone(), items, len],
                                    keywords: vec![],
                                },
                                ty: Some(Type::Int),
                                span,
                            };
                            return;
                        }
                    }
                }
                if let (MirExprKind::Name(a), Some((_, 1))) = (&value.kind, array_of(value)) {
                    if !changed.contains(a) {
                        if let Some((k, c)) = offset(index) {
                            // k i + c in wrapping arithmetic (the test bounds
                            // it): no overflow branch in the fast loop; a
                            // compound c stays as written (evaluated where
                            // the loop evaluates it)
                            let meth = |recv: MirExpr, m: &str, arg: MirExpr| MirExpr {
                                kind: MirExprKind::Call {
                                    func: Box::new(MirExpr { kind: MirExprKind::Attr { value: Box::new(recv), name: m.to_string() }, ty: None, span }),
                                    args: vec![arg],
                                    keywords: vec![],
                                },
                                ty: Some(Type::Int),
                                span,
                            };
                            let simple = c.as_ref().map_or(true, |c| matches!(c.kind, MirExprKind::Name(_) | MirExprKind::Int(_)));
                            let inner = if simple {
                                let mut e = MirExpr { kind: MirExprKind::Name(i.clone()), ty: Some(Type::Int), span };
                                if k != 1 {
                                    e = meth(e, "wrapping_mul", MirExpr { kind: MirExprKind::Int(k), ty: Some(Type::Int), span });
                                }
                                match &c {
                                    Some(c) => meth(e, "wrapping_add", c.clone()),
                                    None => e,
                                }
                            } else {
                                (**index).clone()
                            };
                            found.push(((**value).clone(), k, c));
                            **index = MirExpr {
                                kind: MirExprKind::Call {
                                    func: Box::new(MirExpr { kind: MirExprKind::Name("__unchecked".to_string()), ty: None, span }),
                                    args: vec![inner],
                                    keywords: vec![],
                                },
                                ty: Some(Type::Int),
                                span,
                            };
                        }
                    }
                }
            }
        };
        for st in fast.stmts.iter_mut() {
            each_stmt_expr_mut(st, &mut walk);
        }
        if found.is_empty() && found_lists.is_empty() && found_checked.is_empty() {
            return None;
        }
        let mut stored = std::collections::HashSet::new();
        stored_arrays(&body.stmts, &mut stored);
        // the test, accesses of one array at one offset once
        let boolean = |k: MirExprKind| MirExpr { kind: k, ty: Some(Type::Bool), span };
        let cmp = |op: crate::ast::CompOp, a: MirExpr, b: MirExpr| boolean(MirExprKind::Compare { ops: vec![op], operands: vec![a, b] });
        let add = |a: MirExpr, c: &Option<MirExpr>| match c {
            Some(c) => int(MirExprKind::BinOp { op: crate::ast::BinOp::Add, l: Box::new(a), r: Box::new(c.clone()) }),
            None => a,
        };
        let times = |a: MirExpr, k: i128| {
            if k == 1 {
                a
            } else {
                int(MirExprKind::BinOp { op: crate::ast::BinOp::Mul, l: Box::new(int(MirExprKind::Int(k))), r: Box::new(a) })
            }
        };
        let mut conds = vec![];
        let mut seen: Vec<String> = Vec::new();
        for (a, k, c) in &found {
            let key = format!("{:?}{}{:?}", a.kind, k, c.as_ref().map(|c| &c.kind));
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let (elem, _) = array_of(a)?;
            let len = self.call("__array_len", &elem, vec![a.clone()], Some(Type::Int), span)?;
            // stride 1 (the unchecked accesses address the elements directly)
            // (and writable, for an array the loop stores into)
            let unit_key = format!("unit{:?}", a.kind);
            if !seen.contains(&unit_key) {
                seen.push(unit_key);
                let stored_into = matches!(&a.kind, MirExprKind::Name(n) if stored.contains(n));
                let f = if stored_into { "__array_wunit1" } else { "__array_unit1" };
                conds.push(self.call(f, &elem, vec![a.clone()], Some(Type::Bool), span)?);
            }
            // the first index k lo + c >= 0; the last, k (hi - 1) + c, below len
            conds.push(cmp(crate::ast::CompOp::GtEq, add(times(lo.clone(), *k), c), int(MirExprKind::Int(0))));
            let last = int(MirExprKind::BinOp { op: crate::ast::BinOp::Sub, l: Box::new(hi.clone()), r: Box::new(int(MirExprKind::Int(1))) });
            conds.push(cmp(crate::ast::CompOp::Lt, add(times(last, *k), c), len));
        }
        // each list: stored as its element type, every index in bounds;
        // its items read once before the loop
        let mut hoisted: Vec<MirStmt> = Vec::new();
        for (a, t, k, c) in &found_lists {
            let key = format!("list{:?}{}{:?}", a.kind, k, c.as_ref().map(|c| &c.kind));
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let MirExprKind::Name(name) = &a.kind else { return None };
            let items_key = format!("items{}", name);
            if !seen.contains(&items_key) {
                seen.push(items_key);
                conds.push(self.call("__list_rawk", t, vec![a.clone()], Some(Type::Bool), span)?);
                let items = self.call("__list_items", t, vec![a.clone()], Some(Type::Ptr(Box::new(t.clone()))), span)?;
                hoisted.push(MirStmt { kind: K::Let { mutable: false, name: format!("__lp{}_{}", tag, name), value: items }, span });
            }
            let len = self.call("__list_len", t, vec![a.clone()], Some(Type::Int), span)?;
            conds.push(cmp(crate::ast::CompOp::GtEq, add(times(lo.clone(), *k), c), int(MirExprKind::Int(0))));
            let last = int(MirExprKind::BinOp { op: crate::ast::BinOp::Sub, l: Box::new(hi.clone()), r: Box::new(int(MirExprKind::Int(1))) });
            conds.push(cmp(crate::ast::CompOp::Lt, add(times(last, *k), c), len));
        }
        // each list read or stored at any other index: stored as its
        // element type; its items and length read once before the loop
        // (the loop does not resize it), each access then one unsigned
        // comparison (__list_cget, __list_cset: an index from the end or
        // out of range goes the general way)
        for (a, t) in &found_checked {
            let MirExprKind::Name(name) = &a.kind else { return None };
            let items_key = format!("items{}", name);
            if !seen.contains(&items_key) {
                seen.push(items_key);
                conds.push(self.call("__list_rawk", t, vec![a.clone()], Some(Type::Bool), span)?);
                let items = self.call("__list_items", t, vec![a.clone()], Some(Type::Ptr(Box::new(t.clone()))), span)?;
                hoisted.push(MirStmt { kind: K::Let { mutable: false, name: format!("__lp{}_{}", tag, name), value: items }, span });
            }
            let len_key = format!("len{}", name);
            if !seen.contains(&len_key) {
                seen.push(len_key);
                let len = self.call("__list_len", t, vec![a.clone()], Some(Type::Int), span)?;
                hoisted.push(MirStmt { kind: K::Let { mutable: false, name: format!("__ln{}_{}", tag, name), value: len }, span });
            }
        }
        let all = boolean(MirExprKind::BoolOp { op: crate::ast::BoolOp::And, values: conds });
        let test = boolean(MirExprKind::BoolOp { op: crate::ast::BoolOp::Or, values: vec![cmp(crate::ast::CompOp::LtEq, hi.clone(), lo.clone()), all] });
        let fast_loop = MirStmt { kind: K::For { targets: targets.to_vec(), mutable, iter: iter.clone(), body: fast }, span };
        let slow_loop = MirStmt { kind: K::For { targets: targets.to_vec(), mutable, iter: iter.clone(), body: body.clone() }, span };
        // (the copies share the loop's span: both are marked versioned)
        hoisted.push(fast_loop);
        Some(MirStmt {
            kind: K::If {
                cond: test,
                body: MirBlock { stmts: hoisted, drops: vec![] },
                elifs: vec![],
                orelse: Some(MirBlock { stmts: vec![slow_loop], drops: vec![] }),
            },
            span,
        })
    }
}

/// The functions a versioned loop's body may call besides the library's
/// own (`__...`): they take and return scalars, and reach no list.
/// runtime/std/fmt.pat's functions the `print` and `__fmt_value`
/// rewrites call unconditionally (`has_fmt`).
const FMT_CORE: &[&str] = &["__print_buf", "__buf_new", "__buf_byte", "__fmt_str", "__fmt_boxed"];

const SCALAR_CALLS: &[&str] = &["abs", "min", "max", "sqrt", "exp", "log", "log2", "log10", "sin", "cos", "tan", "atan", "atan2", "floor", "ceil", "fabs", "float", "int", "round", "pow", "hypot", "fma"];

/// Does a loop body call nothing that could reach a list: the library's
/// functions, SCALAR_CALLS and the methods of scalars only?
fn calls_scalar_only(stmts: &[MirStmt]) -> bool {
    let mut ok = true;
    for st in stmts {
        crate::mir_expr::each_stmt_expr(st, &mut |e| {
            if let MirExprKind::Call { func, .. } = &e.kind {
                ok &= match &func.kind {
                    MirExprKind::Name(n) => n.starts_with("__") || SCALAR_CALLS.contains(&n.as_str()),
                    MirExprKind::Attr { value, .. } => matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Int | Type::Float | Type::Bool)),
                    _ => false,
                };
            }
        });
    }
    ok
}

/// The local names a loop body mentions only as the list of an element
/// access (`xs[...]`, read or stored), not rebound in it.
fn indexed_only(stmts: &[MirStmt], changed: &std::collections::HashSet<String>, defined: &std::collections::HashSet<String>) -> std::collections::HashSet<String> {
    let mut all: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut indexed: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for st in stmts {
        crate::mir_expr::each_stmt_expr(st, &mut |e| match &e.kind {
            MirExprKind::Name(n) => *all.entry(n.clone()).or_default() += 1,
            MirExprKind::Index { value, .. } => {
                if let (MirExprKind::Name(n), Some(Type::Int | Type::Float)) = (&value.kind, list_elem(value)) {
                    *indexed.entry(n.clone()).or_default() += 1;
                }
            }
            _ => {}
        });
    }
    indexed.into_iter().filter(|(n, k)| all.get(n) == Some(k) && !changed.contains(n) && !defined.contains(n)).map(|(n, _)| n).collect()
}

/// The index, the items and the length of `xs[__checked_list(i, items,
/// n)]`: a list's element access in a versioned loop that proved the list
/// stored as its element type and does not resize it.
fn checked_list(index: &MirExpr) -> Option<(&MirExpr, &MirExpr, &MirExpr)> {
    match &index.kind {
        MirExprKind::Call { func, args, .. } if args.len() == 3 && matches!(&func.kind, MirExprKind::Name(n) if n == "__checked_list") => Some((&args[0], &args[1], &args[2])),
        _ => None,
    }
}

/// The index and the items of `xs[__unchecked_list(i, items)]`: a list's
/// element access a versioned loop proved in bounds before it began.
fn unchecked_list(index: &MirExpr) -> Option<(&MirExpr, &MirExpr)> {
    match &index.kind {
        MirExprKind::Call { func, args, .. } if args.len() == 2 && matches!(&func.kind, MirExprKind::Name(n) if n == "__unchecked_list") => Some((&args[0], &args[1])),
        _ => None,
    }
}

/// Does an expression mention a name?
fn mentions(e: &MirExpr, name: &str) -> bool {
    let mut hit = false;
    e.walk(&mut |x| {
        if matches!(&x.kind, MirExprKind::Name(n) if n == name) {
            hit = true;
        }
    });
    hit
}

/// Every expression of a statement (nested blocks included), pre-order,
/// to change them.
fn each_stmt_expr_mut(st: &mut MirStmt, f: &mut dyn FnMut(&mut MirExpr)) {
    use MirStmtKind as K;
    fn walk(e: &mut MirExpr, f: &mut dyn FnMut(&mut MirExpr)) {
        f(e);
        for c in e.children_mut() {
            walk(c, f);
        }
    }
    let mut block = |b: &mut MirBlock, f: &mut dyn FnMut(&mut MirExpr)| {
        for s in b.stmts.iter_mut() {
            each_stmt_expr_mut(s, f);
        }
    };
    match &mut st.kind {
        K::Let { value, .. } | K::LetUnwrap { value, .. } | K::Raise { value } | K::Expr { expr: value } => walk(value, f),
        K::Assign { target, value } | K::AugAssign { target, value, .. } => {
            walk(target, f);
            walk(value, f);
        }
        K::Assert { test, msg } => {
            walk(test, f);
            if let Some(m) = msg {
                walk(m, f);
            }
        }
        K::Return { value } | K::Panic { msg: value } => {
            if let Some(v) = value {
                walk(v, f);
            }
        }
        K::If { cond, body, elifs, orelse } => {
            walk(cond, f);
            block(body, f);
            for (c, b) in elifs.iter_mut() {
                walk(c, f);
                block(b, f);
            }
            if let Some(b) = orelse {
                block(b, f);
            }
        }
        K::While { cond: c, body: b } | K::For { iter: c, body: b, .. } => {
            walk(c, f);
            block(b, f);
        }
        K::Block { block: b } | K::Unsafe { body: b } => block(b, f),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    /// runtime/std/fmt.pat defines every function of `FMT_CORE`.
    #[test]
    fn fmt_core_is_defined_by_fmt_pat() {
        let src = include_str!("../runtime/std/fmt.pat");
        for n in super::FMT_CORE {
            assert!(src.contains(&format!("\ndef {}(", n)), "runtime/std/fmt.pat defines no `{}`", n);
        }
    }
}
