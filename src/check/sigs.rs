//! Builtin method signatures for the type checker.

use super::*;

fn sig(params: Vec<Type>, ret: Type) -> MethodSig {
    let n = params.len();
    MethodSig {
        type_params: vec![],
        bounds: HashMap::new(),
        param_quals: vec![ParamQual::Shared; n],
        receiver: ReceiverKind::Shared,
        params,
        ret,
        throws: vec![],
        returns_ref: false,
    }
}

/// A method whose awaited result can fail with an IoError.
fn io_sig(params: Vec<Type>, ret: Type) -> MethodSig {
    MethodSig { throws: vec![Type::Error("IoError".into())], ..sig(params, ret) }
}

/// A mutating method (`var self` receiver, spec/stdlib.md).
fn mut_sig(params: Vec<Type>, ret: Type) -> MethodSig {
    let n = params.len();
    MethodSig {
        type_params: vec![],
        bounds: HashMap::new(),
        param_quals: vec![ParamQual::Shared; n],
        receiver: ReceiverKind::Mut,
        params,
        ret,
        throws: vec![],
        returns_ref: false,
    }
}

fn gen_sig(type_params: Vec<&str>, params: Vec<Type>, ret: Type) -> MethodSig {
    let n = params.len();
    MethodSig {
        type_params: type_params.into_iter().map(String::from).collect(),
        bounds: HashMap::new(),
        param_quals: vec![ParamQual::Shared; n],
        receiver: ReceiverKind::Shared,
        params,
        ret,
        throws: vec![],
        returns_ref: false,
    }
}

fn tparam(name: &str) -> Type {
    Type::TypeParam(name.to_string())
}

/// std.sync deref: the inner type of an `Arc[T]` / `Rc[T]` / lock
/// guard, and whether mutation through it is allowed (a Mutex guard or
/// a write guard: yes; an Arc/Rc or a read guard: no).
pub(crate) fn sync_deref(vt: &Type) -> Option<(Type, bool)> {
    if let Type::Class(n, args) = vt {
        let inner = args.first().cloned().unwrap_or(Type::Any);
        return match n.as_str() {
            "Arc" | "Rc" | "RwLockReadGuard" => Some((inner, false)),
            "MutexGuard" | "RwLockWriteGuard" => Some((inner, true)),
            _ => None,
        };
    }
    None
}

/// The builtin methods `builtin_method` types, by the receiver type's
/// head (the language server completes them; a test holds each to its
/// signature). `clone` is every Clone value's.
/// The builtin method names of each native type, for the language
/// server's completion. The list/dict/set/str names come from the MIR
/// method tables (src/mir.rs — the one table a method is added to),
/// plus the methods handled outside them (`len`, the higher-order
/// `map`/`filter`/`fold`, `clone` where the table has none); the
/// prelude enums and the sync types keep their lists here.
pub(crate) fn method_names() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut list: Vec<&'static str> = crate::mir::LIST_METHODS.iter().map(|(n, ..)| *n).collect();
    list.dedup();
    // the library's own (`__sort_desc`, `__order`) are not completed
    list.retain(|n| !n.starts_with("__"));
    list.extend(["len", "map", "filter", "fold"]);
    let mut dict: Vec<&'static str> = crate::mir::DICT_METHODS.iter().map(|(n, ..)| *n).collect();
    dict.extend(["len", "clone"]);
    let mut set: Vec<&'static str> = crate::mir::SET_METHODS.iter().map(|(n, ..)| *n).collect();
    set.extend(["len", "clone"]);
    let mut str: Vec<&'static str> = crate::mir::STR_METHODS.iter().map(|(n, ..)| *n).collect();
    str.push("len");
    let char: Vec<&'static str> = crate::mir::CHAR_METHODS.iter().map(|(n, ..)| *n).collect();
    vec![
        ("list", list),
        ("dict", dict),
        ("set", set),
        ("str", str),
        ("char", char),
        ("Option", vec!["is_some", "is_none", "unwrap", "expect", "unwrap_or", "map", "and_then", "or_else", "take"]),
        ("Result", vec!["is_ok", "is_err", "unwrap", "expect", "unwrap_or", "map", "map_err", "and_then"]),
        ("Channel", vec!["send", "recv", "try_recv", "close", "len", "clone"]),
        ("ptr", vec!["is_null", "addr", "offset", "read_volatile", "write_volatile", "take", "resize", "free", "prefetch"]),
        ("Atomic", vec!["load", "store", "add", "compare_exchange", "clone"]),
    ]
}

/// Resolve a method-table signature text (a `fn(...) -> R` type with
/// the receiver's type arguments as T/K/V placeholders) to a Type.
fn resolve_sig_text(te: &TypeExpr, mapping: &HashMap<&str, Type>) -> Type {
    match te {
        TypeExpr::Constrained { base, .. } => resolve_sig_text(base, mapping),
        TypeExpr::Name(n) => {
            if let Some(t) = mapping.get(n.as_str()) {
                return t.clone();
            }
            match n.as_str() {
                "int" => Type::Int,
                "float" => Type::Float,
                "bool" => Type::Bool,
                "str" => Type::Str,
                "char" => Type::Char,
                "none" => Type::None,
                w if crate::num::Num::from_name(w).is_some() => Type::Num(crate::num::Num::from_name(w).unwrap()),
                _ => Type::Any,
            }
        }
        TypeExpr::Generic { name, args } => {
            let args: Vec<Type> = args.iter().map(|a| resolve_sig_text(a, mapping)).collect();
            let mut it = args.into_iter();
            match name.as_str() {
                "list" => Type::List(Box::new(it.next().unwrap_or(Type::Any))),
                "dict" => Type::Dict(Box::new(it.next().unwrap_or(Type::Any)), Box::new(it.next().unwrap_or(Type::Any))),
                "set" => Type::Set(Box::new(it.next().unwrap_or(Type::Any))),
                "Option" => Type::Option(Box::new(it.next().unwrap_or(Type::Any))),
                "Result" => Type::Result(Box::new(it.next().unwrap_or(Type::Any)), Box::new(it.next().unwrap_or(Type::Any))),
                "ptr" => Type::Ptr(Box::new(it.next().unwrap_or(Type::Any))),
                _ => Type::Any,
            }
        }
        TypeExpr::Tuple(ts) => Type::Tuple(ts.iter().map(|t| resolve_sig_text(t, mapping)).collect()),
        TypeExpr::Function { params, ret, .. } => Type::Function(
            params.iter().map(|p| resolve_sig_text(p, mapping)).collect(),
            Box::new(ret.as_ref().map(|r| resolve_sig_text(r, mapping)).unwrap_or(Type::None)),
        ),
        TypeExpr::Ref(inner) => Type::Ref(Box::new(resolve_sig_text(inner, mapping))),
        TypeExpr::MutRef(inner) => Type::MutRef(Box::new(resolve_sig_text(inner, mapping))),
        TypeExpr::Own(inner) => Type::Own(Box::new(resolve_sig_text(inner, mapping))),
        TypeExpr::Const(_) | TypeExpr::Expr(_) => Type::Any,
    }
}

/// The checker signature of a MIR method-table entry: its signature
/// text parsed and resolved with the receiver's type arguments.
fn table_sig(
    table: &[(&str, usize, &str, bool, &str)],
    name: &str,
    mapping: &HashMap<&str, Type>,
    arity: Option<usize>,
) -> Option<MethodSig> {
    // the entry of the call's argument count; else the name's first
    let (_, _, _, mutating, sig_text) = arity
        .and_then(|k| table.iter().find(|(n, a, ..)| *n == name && *a == k))
        .or_else(|| table.iter().find(|(n, ..)| *n == name))?;
    let te = crate::parser::parse_type_text(sig_text).ok()?;
    let TypeExpr::Function { params, ret, .. } = te else { return None };
    let params: Vec<Type> = params.iter().map(|p| resolve_sig_text(p, mapping)).collect();
    let ret = ret.as_ref().map(|r| resolve_sig_text(r, mapping)).unwrap_or(Type::None);
    Some(if *mutating { mut_sig(params, ret) } else { sig(params, ret) })
}

/// The method signature for `receiver.name`, if it is a builtin method.
/// The collection methods come from the MIR method tables (src/mir.rs);
/// the rest (`len`, the higher-order `map`/`filter`/`fold`) are written
/// here.
pub(crate) fn builtin_method(vt: &Type, name: &str) -> Option<MethodSig> {
    builtin_method_n(vt, name, None)
}

/// The methods of the library's own types that call the function they are
/// given, which raises nothing, and what carries an error instead.
pub(crate) fn raise_help(t: &Type, name: &str) -> Option<&'static str> {
    Some(match (t, name) {
        (Type::List(_), "map") => "a comprehension carries the error, as a `for` loop does: `[f(x) for x in xs]`",
        (Type::List(_), "filter") => "a comprehension carries the error, as a `for` loop does: `[x for x in xs if f(x)]`",
        (Type::List(_), "fold") => "a `for` loop carries the error",
        (Type::Option(_), "map" | "and_then" | "or_else") | (Type::Result(..), "map" | "map_err" | "and_then") => "a `match` whose case calls the function carries the error",
        _ => return None,
    })
}

/// `builtin_method` for a call with `arity` arguments: a method a table
/// lists at several argument counts (`pop()`, `pop(i)`) takes that entry.
pub(crate) fn builtin_method_n(vt: &Type, name: &str, arity: Option<usize>) -> Option<MethodSig> {
    match vt {
        Type::List(t) => {
            let mut mapping = HashMap::new();
            mapping.insert("T", (**t).clone());
            if let Some(s) = table_sig(crate::mir::LIST_METHODS, name, &mapping, arity) {
                return Some(s);
            }
            match name {
                "len" => Some(sig(vec![], Type::Int)),
                "map" => Some(gen_sig(
                    vec!["U"],
                    vec![Type::Function(vec![(**t).clone()], Box::new(tparam("U")))],
                    Type::List(Box::new(tparam("U"))),
                )),
                "filter" => Some(sig(
                    vec![Type::Function(vec![(**t).clone()], Box::new(Type::Bool))],
                    vt.clone(),
                )),
                "fold" => Some(gen_sig(
                    vec!["U"],
                    vec![
                        tparam("U"),
                        Type::Function(vec![tparam("U"), (**t).clone()], Box::new(tparam("U"))),
                    ],
                    tparam("U"),
                )),
                _ => None,
            }
        }
        Type::Dict(k, v) => {
            let mut mapping = HashMap::new();
            mapping.insert("K", (**k).clone());
            mapping.insert("V", (**v).clone());
            if let Some(s) = table_sig(crate::mir::DICT_METHODS, name, &mapping, arity) {
                return Some(s);
            }
            match name {
                "len" => Some(sig(vec![], Type::Int)),
                _ => None,
            }
        }
        Type::Set(t) => {
            let mut mapping = HashMap::new();
            mapping.insert("T", (**t).clone());
            if let Some(s) = table_sig(crate::mir::SET_METHODS, name, &mapping, arity) {
                return Some(s);
            }
            match name {
                "len" => Some(sig(vec![], Type::Int)),
                _ => None,
            }
        }
        // explicit wrapping arithmetic (hashes, rolling k-mers): the
        // operators panic on overflow
        Type::Int | Type::Num(_) if !matches!(vt, Type::Num(k) if k.is_float()) => match name {
            "wrapping_add" | "wrapping_sub" | "wrapping_mul" => Some(sig(vec![vt.clone()], vt.clone())),
            "wrapping_neg" => Some(sig(vec![], vt.clone())),
            // the truncated remainder (`%` floors)
            "rem" => Some(sig(vec![vt.clone()], vt.clone())),
            // the value channel: None where the operator would panic
            "checked_add" | "checked_sub" | "checked_mul" | "checked_div" | "checked_mod" => {
                Some(sig(vec![vt.clone()], Type::Option(Box::new(vt.clone()))))
            }
            "count_ones" | "trailing_zeros" | "leading_zeros" => Some(sig(vec![], Type::Int)),
            // the bits rotated, the count modulo the width
            "rotate_left" | "rotate_right" => Some(sig(vec![Type::Int], vt.clone())),
            // the bytes in the other order
            "swap_bytes" => Some(sig(vec![], vt.clone())),
            // the high half of the double-width product (`wrapping_mul`
            // is the low half)
            "mul_high" => Some(sig(vec![vt.clone()], vt.clone())),
            _ => None,
        },
        // a float's IEEE 754 encoding, as the unsigned type of its width
        Type::Float => match name {
            "to_bits" => Some(sig(vec![], Type::Num(crate::num::Num::U64))),
            _ => None,
        },
        Type::Num(k) if k.is_float() => match name {
            "to_bits" => Some(sig(vec![], Type::Num(if *k == crate::num::Num::F32 { crate::num::Num::U32 } else { crate::num::Num::U16 }))),
            _ => None,
        },
        // ndarray: its shape, reductions, a copy
        Type::Array(t, _) => match name {
            "shape" => Some(sig(vec![], Type::List(Box::new(Type::Int)))),
            "size" => Some(sig(vec![], Type::Int)),
            "sum" | "min" | "max" => Some(sig(vec![], (**t).clone())),
            "mean" => Some(sig(vec![], Type::Float)),
            "argmin" | "argmax" => Some(sig(vec![], Type::Int)),
            "to_list" => Some(sig(vec![], Type::List(t.clone()))),
            "clone" => Some(sig(vec![], vt.clone())),
            // views of the same elements (borrows of the receiver); the
            // rank, M, is the shape's length (check_call)
            // the dimensions reversed: a view (a borrow of the receiver)
            "transpose" => Some(MethodSig { returns_ref: true, ..sig(vec![], vt.clone()) }),
            // the elements taken (the array consumed) under another
            // shape of the same size: an array, not a view
            "into_shape" => Some(MethodSig {
                type_params: vec!["M".into()],
                receiver: crate::check::ReceiverKind::Own,
                ..sig(vec![Type::Any], Type::Array(t.clone(), Box::new(Type::TypeParam("M".into()))))
            }),
            "reshape" | "broadcast_to" => Some(MethodSig {
                type_params: vec!["M".into()],
                returns_ref: true,
                ..sig(vec![Type::Any], Type::Array(t.clone(), Box::new(Type::TypeParam("M".into()))))
            }),
            _ => None,
        },
        // simd reductions, and the lane-by-lane operations
        Type::Simd(t, _) => match name {
            "sum" | "min" | "max" => Some(sig(vec![], (**t).clone())),
            "maximum" | "minimum" => Some(sig(vec![vt.clone()], vt.clone())),
            "saturating_add" | "saturating_sub" if matches!(&**t, Type::Int) || matches!(&**t, Type::Num(k) if !k.is_float()) => {
                Some(sig(vec![vt.clone()], vt.clone()))
            }
            "shift_lanes" => Some(sig(vec![Type::Int], vt.clone())),
            "swap_bytes" if matches!(&**t, Type::Int) || matches!(&**t, Type::Num(k) if !k.is_float()) => Some(sig(vec![], vt.clone())),
            "rotate_left" | "rotate_right" if matches!(&**t, Type::Int) || matches!(&**t, Type::Num(k) if !k.is_float()) => {
                Some(sig(vec![Type::Int], vt.clone()))
            }
            _ => None,
        },
        Type::Char => table_sig(crate::mir::CHAR_METHODS, name, &HashMap::new(), arity),
        Type::Str => {
            if let Some(s) = table_sig(crate::mir::STR_METHODS, name, &HashMap::new(), arity) {
                return Some(s);
            }
            match name {
                "len" => Some(sig(vec![], Type::Int)),
                _ => None,
            }
        }
        Type::Option(t) => match name {
            "is_some" | "is_none" => Some(sig(vec![], Type::Bool)),
            "unwrap" => Some(sig(vec![], (**t).clone())),
            "expect" => Some(sig(vec![Type::Str], (**t).clone())),
            "unwrap_or" => Some(sig(vec![(**t).clone()], (**t).clone())),
            "take" => Some(mut_sig(vec![], vt.clone())),
            "map" => Some(gen_sig(
                vec!["U"],
                vec![Type::Function(vec![(**t).clone()], Box::new(tparam("U")))],
                Type::Option(Box::new(tparam("U"))),
            )),
            "and_then" => Some(gen_sig(
                vec!["U"],
                vec![Type::Function(
                    vec![(**t).clone()],
                    Box::new(Type::Option(Box::new(tparam("U")))),
                )],
                Type::Option(Box::new(tparam("U"))),
            )),
            "or_else" => Some(sig(
                vec![Type::Function(vec![], Box::new((**t).clone()))],
                (**t).clone(),
            )),
            _ => None,
        },
        Type::Result(a, b) => match name {
            "is_ok" | "is_err" => Some(sig(vec![], Type::Bool)),
            "unwrap" => Some(sig(vec![], (**a).clone())),
            "expect" => Some(sig(vec![Type::Str], (**a).clone())),
            "unwrap_or" => Some(sig(vec![(**a).clone()], (**a).clone())),
            "map" => Some(gen_sig(
                vec!["U"],
                vec![Type::Function(vec![(**a).clone()], Box::new(tparam("U")))],
                Type::Result(Box::new(tparam("U")), b.clone()),
            )),
            "map_err" => Some(gen_sig(
                vec!["F"],
                vec![Type::Function(vec![(**b).clone()], Box::new(tparam("F")))],
                Type::Result(a.clone(), Box::new(tparam("F"))),
            )),
            "and_then" => Some(gen_sig(
                vec!["U"],
                vec![Type::Function(
                    vec![(**a).clone()],
                    Box::new(Type::Result(Box::new(tparam("U")), b.clone())),
                )],
                Type::Result(Box::new(tparam("U")), b.clone()),
            )),
            _ => None,
        },
        Type::Task(t) => match name {
            "join" => Some(sig(vec![], (**t).clone())),
            // the handle ends without waiting: the task runs on
            "detach" => Some(MethodSig { receiver: crate::check::ReceiverKind::Own, ..sig(vec![], Type::None) }),
            _ => None,
        },
        // a spawn_local handle ends without waiting: its future runs on
        // (a future not started is let go as it is)
        Type::Future(_) => match name {
            "detach" => Some(MethodSig { receiver: crate::check::ReceiverKind::Own, ..sig(vec![], Type::None) }),
            _ => None,
        },
        Type::Ptr(_) => match name {
            "is_null" => Some(sig(vec![], Type::Bool)),
            "resize" | "offset" => Some(sig(vec![Type::Int], vt.clone())),
            "free" => Some(sig(vec![], Type::None)),
            "prefetch" => Some(sig(vec![Type::Int], Type::None)),
            "addr" => Some(sig(vec![], Type::Int)),
            "to_str" if matches!(vt, Type::Ptr(t) if **t == Type::Num(crate::num::Num::U8)) => Some(sig(vec![Type::Int], Type::Str)),
            "to_bytes" if matches!(vt, Type::Ptr(t) if **t == Type::Num(crate::num::Num::U8)) => {
                Some(sig(vec![Type::Int], Type::List(Box::new(Type::Num(crate::num::Num::U8)))))
            }
            "parse_float" if matches!(vt, Type::Ptr(t) if **t == Type::Num(crate::num::Num::U8)) => {
                Some(sig(vec![Type::Int, Type::Int], Type::Option(Box::new(Type::Float))))
            }
            "take" | "meta" | "data" | "read_volatile" => Some(sig(vec![Type::Int], match vt {
                Type::Ptr(t) => (**t).clone(),
                _ => unreachable!(),
            })),
            "set_data" | "write_volatile" => Some(sig(vec![Type::Int, match vt {
                Type::Ptr(t) => (**t).clone(),
                _ => unreachable!(),
            }], Type::None)),
            _ => None,
        },
        Type::Error(_) => match name {
            "message" => Some(sig(vec![], Type::Str)),
            _ => None,
        },
        // std.sync (spec/stdlib.md §std.sync)
        Type::Class(n, _) if n == "Arc" || n == "Rc" => match name {
            "clone" => Some(sig(vec![], vt.clone())),
            _ => None,
        },
        // interior mutability: lock/read/write take a shared receiver
        // (a Mutex shared through an Arc is the whole point)
        Type::Class(n, args) if n == "Mutex" => match name {
            "lock" => Some(sig(vec![], Type::Class("MutexGuard".into(), args.clone()))),
            _ => None,
        },
        Type::Class(n, args) if n == "RwLock" => match name {
            "read" => Some(sig(vec![], Type::Class("RwLockReadGuard".into(), args.clone()))),
            "write" => Some(sig(vec![], Type::Class("RwLockWriteGuard".into(), args.clone()))),
            _ => None,
        },
        Type::Class(n, args) if n == "MutexGuard" || n == "RwLockWriteGuard" => {
            let inner = args.first().cloned().unwrap_or(Type::Any);
            match name {
                "get" => Some(sig(vec![], inner)),
                "set" => Some(mut_sig(vec![inner], Type::None)),
                _ => None,
            }
        }
        Type::Class(n, args) if n == "RwLockReadGuard" => match name {
            "get" => Some(sig(vec![], args.first().cloned().unwrap_or(Type::Any))),
            _ => None,
        },
        // a channel and an atomic synchronize themselves: every method
        // takes a shared receiver; `send` takes its item
        // a generator (spec/types.md, Generators): `next()` runs it to
        // its next `yield`, `throw(e)` raises `e` at the `yield` it waits
        // at, `close()` ends it (its `finally` blocks run)
        Type::Class(n, args) if n == "Iterator" => {
            let item = args.first().cloned().unwrap_or(Type::Any);
            match name {
                "next" => Some(mut_sig(vec![], Type::Option(Box::new(item)))),
                "throw" => Some(mut_sig(vec![Type::Any], Type::Option(Box::new(item)))),
                "close" => Some(mut_sig(vec![], Type::None)),
                _ => None,
            }
        }
        Type::Class(n, args) if n == "Channel" => {
            let item = args.first().cloned().unwrap_or(Type::Any);
            match name {
                "send" => Some(MethodSig { param_quals: vec![ParamQual::Own], ..sig(vec![item], Type::None) }),
                "recv" | "try_recv" => Some(sig(vec![], Type::Option(Box::new(item)))),
                "close" => Some(sig(vec![], Type::None)),
                "len" => Some(sig(vec![], Type::Int)),
                "clone" => Some(sig(vec![], vt.clone())),
                _ => None,
            }
        }
        Type::Class(n, _) if n == "Atomic" => match name {
            "load" => Some(sig(vec![], Type::Int)),
            "store" => Some(sig(vec![Type::Int], Type::None)),
            "add" => Some(sig(vec![Type::Int], Type::Int)),
            "compare_exchange" => Some(sig(vec![Type::Int, Type::Int], Type::Bool)),
            "clone" => Some(sig(vec![], vt.clone())),
            _ => None,
        },
        // std.net: the async socket operations return futures; a failure
        // is an IoError raised where the future is awaited
        Type::Class(n, _) if n == "Conn" => match name {
            "read" => Some(io_sig(vec![Type::Int], Type::Future(Box::new(Type::Str)))),
            "write" => Some(io_sig(vec![Type::Str], Type::Future(Box::new(Type::None)))),
            "read_bytes" => Some(io_sig(vec![Type::Int], Type::Future(Box::new(Type::List(Box::new(Type::Num(crate::num::Num::U8))))))),
            "write_bytes" => Some(io_sig(vec![Type::List(Box::new(Type::Num(crate::num::Num::U8)))], Type::Future(Box::new(Type::None)))),
            // the seconds a later read or write may wait
            "set_timeout" => Some(mut_sig(vec![Type::Float], Type::None)),
            // the user id of a Unix domain socket's peer
            "peer_uid" => Some(sig(vec![], Type::Result(Box::new(Type::Int), Box::new(Type::Error("IoError".into()))))),
            // (host, port) of the other end, of this end
            "peer_addr" | "local_addr" => Some(sig(vec![], Type::Result(Box::new(Type::Tuple(vec![Type::Str, Type::Int])), Box::new(Type::Error("IoError".into()))))),
            "close" => Some(sig(vec![], Type::None)),
            _ => None,
        },
        Type::Class(n, _) if n == "Listener" => match name {
            "accept" => Some(io_sig(vec![], Type::Future(Box::new(Type::Class("Conn".into(), vec![]))))),
            "port" => Some(sig(vec![], Type::Int)),
            "close" => Some(sig(vec![], Type::None)),
            _ => None,
        },
        Type::Class(n, _) if crate::stdlib::NATIVE_TYPES.contains(&n.as_str()) => {
            let m = crate::stdlib::RT_METHODS.iter().find(|m| m.ty == n && m.name == name)?;
            match plain_type(&crate::stdlib::sig_type(m.sig)) {
                Type::Function(params, ret) => Some(sig(params, *ret)),
                _ => None,
            }
        }
        Type::Class(n, _) if n == "File" => match name {
            // the next line, None at the end (`for line in f`)
            "next" => Some(sig(vec![], Type::Option(Box::new(Type::Str)))),
            // the next line, its line end kept (std.csv's reader)
            "__next_raw" => Some(sig(vec![], Type::Option(Box::new(Type::Str)))),
            // the descriptor under the file (`poll`, a child's `pass_fds`)
            "fileno" => Some(sig(vec![], Type::Int)),
            // the open file moved out, this one left without a stream
            "take" => Some(mut_sig(vec![], Type::Class("File".into(), vec![]))),
            // `close`, and whether a flush of every stream wrote its text
            // (std.process)
            "close" | "__flushed" => Some(sig(vec![], Type::Result(Box::new(Type::None), Box::new(Type::Error("IoError".into()))))),
            "read_line" => Some(sig(
                vec![],
                Type::Result(Box::new(Type::Str), Box::new(Type::Error("IoError".into()))),
            )),
            "write" => Some(sig(
                vec![Type::Str],
                Type::Result(Box::new(Type::None), Box::new(Type::Error("IoError".into()))),
            )),
            "read" => Some(sig(
                vec![],
                Type::Result(Box::new(Type::Str), Box::new(Type::Error("IoError".into()))),
            )),
            // the next bytes, and bytes to write, as they are
            "read_bytes" => Some(sig(
                vec![Type::Int],
                Type::Result(Box::new(Type::List(Box::new(Type::Num(crate::num::Num::U8)))), Box::new(Type::Error("IoError".into()))),
            )),
            "write_bytes" => Some(sig(
                vec![Type::List(Box::new(Type::Num(crate::num::Num::U8)))],
                Type::Result(Box::new(Type::None), Box::new(Type::Error("IoError".into()))),
            )),
            "lines" => Some(sig(
                vec![],
                Type::Result(Box::new(Type::List(Box::new(Type::Str))), Box::new(Type::Error("IoError".into()))),
            )),
            _ => None,
        },
        _ => None,
    }
}

/// A stdlib table type (src/stdlib.rs): the builtin types, the native
/// types, and an error type by name.
fn plain_type(t: &TypeExpr) -> Type {
    match t {
        TypeExpr::Name(n) => match n.as_str() {
            "int" => Type::Int,
            "float" => Type::Float,
            "bool" => Type::Bool,
            "str" => Type::Str,
            "char" => Type::Char,
            "none" => Type::None,
            n if crate::stdlib::NATIVE_TYPES.contains(&n) => Type::Class(n.to_string(), vec![]),
            n if crate::num::Num::from_name(n).is_some() => Type::Num(crate::num::Num::from_name(n).unwrap()),
            n => Type::Error(n.to_string()),
        },
        TypeExpr::Generic { name, args } => {
            let mut a = args.iter().map(plain_type);
            let mut next = || Box::new(a.next().unwrap_or(Type::Any));
            match name.as_str() {
                "list" => Type::List(next()),
                "Option" => Type::Option(next()),
                "Result" => {
                    let ok = next();
                    Type::Result(ok, next())
                }
                other => panic!("stdlib table type `{}`", other),
            }
        }
        TypeExpr::Function { params, ret, .. } => Type::Function(
            params.iter().map(plain_type).collect(),
            Box::new(ret.as_ref().map_or(Type::None, |r| plain_type(r))),
        ),
        other => panic!("stdlib table type {:?}", other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every native type's method in src/stdlib.rs's table has a
    /// signature `plain_type` reads (it panics on a shape the tables do
    /// not use, naming it): a table entry is checked here, not at the
    /// first program that calls it.
    #[test]
    fn native_method_tables_read() {
        for m in crate::stdlib::RT_METHODS {
            let t = std::panic::catch_unwind(|| plain_type(&crate::stdlib::sig_type(m.sig)));
            assert!(matches!(t, Ok(Type::Function(..))), "{}.{}: {}", m.ty, m.name, m.sig);
            assert!(builtin_method(&Type::Class(m.ty.to_string(), vec![]), m.name).is_some(), "{}.{}", m.ty, m.name);
        }
    }

    #[test]
    fn method_names_have_signatures() {
        let int = || Box::new(Type::Int);
        for (head, names) in method_names() {
            let t = match head {
                "list" => Type::List(int()),
                "dict" => Type::Dict(int(), int()),
                "set" => Type::Set(int()),
                "str" => Type::Str,
                "char" => Type::Char,
                "ptr" => Type::Ptr(int()),
                "Option" => Type::Option(int()),
                "Channel" => Type::Class("Channel".into(), vec![Type::Int]),
                "Atomic" => Type::Class("Atomic".into(), vec![]),
                _ => Type::Result(int(), Box::new(Type::Str)),
            };
            for n in names {
                assert!(n == "clone" || builtin_method(&t, n).is_some(), "{}.{} has no signature", head, n);
            }
        }
    }
}
