//! `@c_layout` classes (spec/stdlib.md §std.ptr): memory laid out as C lays
//! out a struct, read and written in place through a `ptr[C]`. The checker
//! gives each its size, its alignment and its fields' offsets
//! (src/check/layout.rs); here the typed MIR's field accesses become
//! accesses of a pointer's element, which every mode has:
//! `p[i].f` is `__ptr_field(p, i, offset)[0]`, a `ptr` of the field's type
//! at byte `offset` of `p[i]`.

use crate::check::{fmt_type, Type};
use crate::lexer::Span;
use crate::mir::{MirBlock, MirModule, MirStmt, MirStmtKind};
use crate::mir_expr::{MirExpr, MirExprKind as K};
use std::collections::HashMap;

/// The decorator.
pub(crate) const DECORATOR: &str = "c_layout";

/// The type of an array field, `array[T, N]`: `Type::Class(ARRAY, [T, N])`.
pub(crate) const ARRAY: &str = "array";

/// `__ptr_field(p, i, offset)`: the pointer to the field at byte `offset`
/// of `p[i]`; the second for a field that may be at an address which is
/// not a multiple of its alignment (in a packed class).
pub(crate) const PTR_FIELD: &str = "__ptr_field";
pub(crate) const PTR_FIELD_PACKED: &str = "__ptr_field_packed";

/// `__ptr_copy(q, p, n)`: n bytes from `p` to `q`, which may overlap.
pub(crate) const PTR_COPY: &str = "__ptr_copy";

/// Is `p` a field's pointer, as `lower` makes one?
pub(crate) fn is_field(p: &MirExpr) -> bool {
    matches!(&p.kind, K::Call { func, .. } if matches!(&func.kind, K::Name(f) if f == PTR_FIELD || f == PTR_FIELD_PACKED))
}

/// A class's layout.
#[derive(Debug, Clone, PartialEq)]
pub struct CLayout {
    pub size: i64,
    pub align: i64,
    /// each field's name, type and offset in bytes
    pub fields: Vec<(String, Type, i64)>,
}

/// The `@c_layout` classes of a program.
#[derive(Debug, Clone, Default)]
pub struct CLayouts {
    pub(crate) classes: HashMap<String, CLayout>,
    /// the program has a class or an enum of its own named `array`: no
    /// field is an array
    pub(crate) own_array: bool,
}

impl CLayouts {
    /// An array field's element type and length.
    pub(crate) fn array<'a>(&self, t: &'a Type) -> Option<(&'a Type, i64)> {
        if self.classes.is_empty() || self.own_array {
            return None;
        }
        match t {
            Type::Class(n, args) if n == ARRAY => match args.as_slice() {
                [elem, Type::Const(n)] => Some((elem, *n as i64)),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn class(&self, t: &Type) -> Option<&CLayout> {
        match t {
            Type::Class(n, _) => self.classes.get(n),
            _ => None,
        }
    }

    /// Is `t` memory with a layout (a `@c_layout` class, an array field's
    /// type), which no variable holds?
    pub(crate) fn is(&self, t: &Type) -> bool {
        self.class(t).is_some() || self.array(t).is_some()
    }

    /// The size and the alignment, in bytes, of a field of type `t` (of a
    /// layout, for the pointers to it).
    pub(crate) fn size_align(&self, t: &Type) -> Option<(i64, i64)> {
        use crate::num::Num;
        match t {
            Type::Int | Type::Float | Type::Ptr(_) => Some((8, 8)),
            Type::Num(k) if !matches!(k, Num::F16 | Num::BF16) => Some((k.bytes() as i64, k.bytes() as i64)),
            t => match (self.class(t), self.array(t)) {
                (Some(l), _) => Some((l.size, l.align)),
                (_, Some((elem, n))) => self.size_align(elem).and_then(|(size, align)| Some((size.checked_mul(n)?, align))),
                _ => None,
            },
        }
    }

    /// Why a whole value of type `t` is refused, as the place `at` is
    /// written (`p[0]`).
    pub(crate) fn whole_value(&self, t: &Type, at: &str) -> String {
        let access = if self.array(t).is_some() { format!("its elements in place (`{}[i]`)", at) } else { format!("its fields in place (`{}.field`)", at) };
        format!(
            "a whole `{}` is memory with C's layout, which is no value of its own\n  help: read and write {}, or copy it from memory to memory (`q[0] = p[0]`, `q[0].f = p[0].f`)",
            fmt_type(t),
            access
        )
    }
}

/// The largest alignment an access at `offset` from an address aligned to
/// `align` has.
fn align_at(align: i64, offset: i64) -> i64 {
    if offset == 0 { align } else { align.min(offset & -offset) }
}

/// Every access of a `@c_layout` class's fields made one of a pointer's
/// element, `size_of` and `offset_of` their numbers, and the classes'
/// definitions removed: the backends see pointers only.
pub(crate) fn lower(m: &mut MirModule, types: &crate::check::ExprTypes) -> Result<(), (String, Span)> {
    let layouts = &types.c_layouts;
    if layouts.classes.is_empty() {
        return Ok(());
    }
    m.stmts.retain(|s| !matches!(&s.kind, MirStmtKind::ClassDef(c) if layouts.classes.contains_key(&c.def.name)));
    let mut pass = Pass { layouts, types, error: None };
    pass.stmts(&mut m.stmts);
    pass.error.map_or(Ok(()), Err)
}

/// Memory with a layout, or a field of one: `ptr[index]`, `offset` bytes
/// further.
struct Place {
    ptr: MirExpr,
    index: MirExpr,
    offset: i64,
    ty: Type,
    /// what the address is known to be a multiple of
    align: i64,
}

struct Pass<'a> {
    layouts: &'a CLayouts,
    types: &'a crate::check::ExprTypes,
    error: Option<(String, Span)>,
}

fn int(i: i64, span: Span) -> MirExpr {
    MirExpr { kind: K::Int(i as i128), ty: Some(Type::Int), span }
}

/// The call of one of the pass's operations.
fn call(name: &str, args: Vec<MirExpr>, ret: Type, span: Span) -> MirExpr {
    let params = args.iter().map(|a| a.ty.clone().unwrap_or(Type::Any)).collect();
    let func = MirExpr { kind: K::Name(name.to_string()), ty: Some(Type::Function(params, Box::new(ret.clone()))), span };
    MirExpr { kind: K::Call { func: Box::new(func), args, keywords: Vec::new() }, ty: Some(ret), span }
}

fn type_of(e: &MirExpr) -> Option<&Type> {
    e.ty.as_ref().map(crate::codegen::strip_qual)
}

/// The place as the program writes it, for a message.
fn text(e: &MirExpr) -> String {
    match &e.kind {
        K::Name(n) => n.clone(),
        K::Attr { value, name } => format!("{}.{}", text(value), name),
        K::Index { value, index } => match &index.kind {
            K::Int(i) => format!("{}[{}]", text(value), i),
            K::Name(n) => format!("{}[{}]", text(value), n),
            _ => format!("{}[i]", text(value)),
        },
        _ => "p".to_string(),
    }
}

impl Pass<'_> {
    fn is_layout(&self, e: &MirExpr) -> bool {
        type_of(e).is_some_and(|t| self.layouts.is(t))
    }

    fn fail(&mut self, message: String, span: Span) {
        self.error.get_or_insert((message, span));
    }

    /// Is `e` a field of a layout, or an element of an array field?
    fn is_access(&self, e: &MirExpr) -> bool {
        matches!(&e.kind, K::Attr { value, .. } | K::Index { value, .. } if self.is_layout(value))
    }

    /// The place `e` names, the pointer and the indices in it lowered.
    fn place(&mut self, e: &MirExpr) -> Option<Place> {
        match &e.kind {
            K::Index { value, index } => {
                if let Some(Type::Ptr(elem)) = type_of(value) {
                    let align = self.layouts.size_align(elem)?.1;
                    let (mut ptr, mut index, ty) = ((**value).clone(), (**index).clone(), (**elem).clone());
                    self.expr(&mut ptr);
                    self.expr(&mut index);
                    return Some(Place { ptr, index, offset: 0, ty, align });
                }
                let at = self.place(value)?;
                let (elem, n) = self.layouts.array(&at.ty)?;
                let elem = elem.clone();
                let (size, _) = self.layouts.size_align(&elem)?;
                if let K::Int(k) = index.kind {
                    if k < 0 || k >= n as i128 {
                        self.fail(format!("index {} is outside `{}`", k, fmt_type(&at.ty)), index.span);
                        return None;
                    }
                    let further = k as i64 * size;
                    return Some(Place { offset: at.offset + further, align: align_at(at.align, further), ty: elem, ..at });
                }
                let mut index = (**index).clone();
                self.expr(&mut index);
                let align = align_at(at.align, size);
                Some(Place { ptr: self.pointer(at, elem.clone(), e.span), index, offset: 0, ty: elem, align })
            }
            K::Attr { value, name } => {
                let at = self.place(value)?;
                let (_, ty, offset) = self.layouts.class(&at.ty)?.fields.iter().find(|(n, ..)| n == name)?.clone();
                Some(Place { offset: at.offset + offset, align: align_at(at.align, offset), ty, ..at })
            }
            _ => None,
        }
    }

    /// The pointer to the values of type `elem` that start at a place.
    fn pointer(&self, at: Place, elem: Type, span: Span) -> MirExpr {
        let natural = self.layouts.size_align(&elem).map_or(1, |(_, a)| a);
        let f = if at.align < natural { PTR_FIELD_PACKED } else { PTR_FIELD };
        let offset = int(at.offset, span);
        call(f, vec![at.ptr, at.index, offset], Type::Ptr(Box::new(elem)), span)
    }

    /// The value at a place: a pointer's element.
    fn access(&mut self, e: &mut MirExpr) {
        let Some(at) = self.place(e) else {
            self.fail(format!("`{}`: no place in memory with C's layout", text(e)), e.span);
            return;
        };
        if self.layouts.is(&at.ty) {
            let why = self.layouts.whole_value(&at.ty, &text(e));
            return self.fail(why, e.span);
        }
        let (ty, span) = (at.ty.clone(), e.span);
        let ptr = self.pointer(at, ty.clone(), span);
        *e = MirExpr { kind: K::Index { value: Box::new(ptr), index: Box::new(int(0, span)) }, ty: Some(ty), span };
    }

    /// `q[0] = p[0]`: the bytes copied.
    fn copy(&mut self, target: &MirExpr, value: &MirExpr) -> Option<MirExpr> {
        let (to, from) = (self.place(target)?, self.place(value)?);
        if to.ty != from.ty {
            return None;
        }
        let (size, _) = self.layouts.size_align(&to.ty)?;
        let bytes = Type::Num(crate::num::Num::U8);
        let (to, from) = (self.pointer(to, bytes.clone(), target.span), self.pointer(from, bytes, value.span));
        Some(call(PTR_COPY, vec![to, from, int(size, target.span)], Type::None, target.span))
    }

    fn stmts(&mut self, ss: &mut [MirStmt]) {
        ss.iter_mut().for_each(|s| self.stmt(s));
    }

    fn block(&mut self, b: &mut MirBlock) {
        self.stmts(&mut b.stmts);
    }

    fn stmt(&mut self, s: &mut MirStmt) {
        use MirStmtKind as S;
        match &mut s.kind {
            S::Assign { target, value } if self.is_layout(target) && self.is_layout(value) => match self.copy(target, value) {
                Some(expr) => s.kind = S::Expr { expr },
                None => {
                    let why = self.layouts.whole_value(type_of(value).unwrap_or(&Type::Any), &text(value));
                    self.fail(why, value.span);
                }
            },
            S::Assign { target, value } | S::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            S::Let { value, .. } | S::LetUnwrap { value, .. } | S::Raise { value } | S::Expr { expr: value } => self.expr(value),
            S::Return { value } | S::Panic { msg: value } => value.iter_mut().for_each(|v| self.expr(v)),
            S::Assert { test, msg } => {
                self.expr(test);
                msg.iter_mut().for_each(|m| self.expr(m));
            }
            S::FuncDef(f) => self.block(&mut f.body),
            S::ClassDef(c) => self.stmts(&mut c.methods),
            S::EnumDef(e) => self.stmts(&mut e.methods),
            S::OperatorDef { body, .. } => self.block(body),
            S::If { cond, body, elifs, orelse } => {
                self.expr(cond);
                self.block(body);
                for (c, b) in elifs {
                    self.expr(c);
                    self.block(b);
                }
                orelse.iter_mut().for_each(|b| self.block(b));
            }
            S::While { cond: c, body } | S::For { iter: c, body, .. } => {
                self.expr(c);
                self.block(body);
            }
            S::Try { body, handlers, orelse, finally } => {
                self.block(body);
                handlers.iter_mut().for_each(|h| self.block(&mut h.body));
                orelse.iter_mut().chain(finally).for_each(|b| self.block(b));
            }
            S::Block { block } | S::Unsafe { body: block } => self.block(block),
            S::BorrowRef { .. } | S::Move { .. } | S::Del { .. } | S::CloseAtEnd { .. } | S::Break | S::Continue | S::Pass | S::Import { .. } | S::ImportFrom { .. } | S::TraitDef(_) | S::Extern { .. } => {}
        }
    }

    fn expr(&mut self, e: &mut MirExpr) {
        if let K::Call { func, .. } = &e.kind {
            if matches!(&func.kind, K::Name(n) if n == "size_of" || n == "offset_of") {
                if let Some(v) = self.types.layout_consts.get(&e.span) {
                    *e = int(*v, e.span);
                    return;
                }
            }
        }
        if self.is_access(e) {
            return self.access(e);
        }
        if self.is_layout(e) {
            let why = self.layouts.whole_value(type_of(e).unwrap_or(&Type::Any), &text(e));
            return self.fail(why, e.span);
        }
        e.children_mut().into_iter().for_each(|c| self.expr(c));
    }
}
