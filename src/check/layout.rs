//! The layout of the `@c_layout` classes (spec/stdlib.md §std.ptr): C's for
//! a struct of the same fields, computed once the signatures are known, and
//! the constants it takes and gives (`array[T, N]`, `size_of`, `offset_of`).

use super::{CResult, Checker, Type};
use crate::ast::{BinOp, TypeExpr, UnOp};
use crate::c_layout::{CLayout, ARRAY, DECORATOR};
use crate::codegen::{STATIC_ALIGN_MAX, STATIC_BYTES_MAX};
use crate::hir::{HirClass, HirExpr, HirExprKind, HirStmt, HirStmtKind};
use crate::lexer::Span;

const CONSTANT: &str = "a constant expression: an int literal, a module constant of these, arithmetic on them, `size_of`, `offset_of`";

pub(crate) fn is_c_layout(c: &HirClass) -> bool {
    c.decorators.iter().any(|d| d.name == DECORATOR)
}

impl Checker {
    /// Is `name` a `@c_layout` class?
    pub(crate) fn is_layout_class(&self, name: &str) -> bool {
        self.classes.get(name).is_some_and(is_c_layout)
    }

    /// The module constants an array's length may name: a top-level
    /// binding without `var`, bound once, of an int.
    fn note_constants(&mut self, stmts: &[HirStmt]) {
        let mut seen = std::collections::HashSet::new();
        for s in stmts {
            let HirStmtKind::Binding { mutable, name, ty, value } = &s.kind else { continue };
            let int = match ty {
                None => true,
                Some(TypeExpr::Name(n)) => n == "int" || n == "int64",
                _ => false,
            };
            let constant = matches!(value.kind, HirExprKind::Int(_) | HirExprKind::Name(_) | HirExprKind::UnaryOp { .. } | HirExprKind::BinOp { .. } | HirExprKind::Call { .. });
            self.constants.remove(name);
            if seen.insert(name.clone()) && !mutable && int && constant {
                self.constants.insert(name.clone(), value.clone());
            }
        }
    }

    /// The layouts of the `@c_layout` classes of `stmts` (a module, a REPL
    /// input: `earlier` ones keep theirs).
    pub(super) fn collect_layouts(&mut self, stmts: &[HirStmt], repl: bool) -> CResult<()> {
        let classes: Vec<&HirClass> = stmts
            .iter()
            .filter_map(|s| match &s.kind {
                HirStmtKind::ClassDef(c) => Some(c),
                _ => None,
            })
            .collect();
        for c in &classes {
            self.layouts.classes.remove(&c.name);
        }
        let any = classes.iter().any(|c| is_c_layout(c));
        if any || repl {
            self.note_constants(stmts);
        }
        self.layouts.own_array = self.classes.contains_key(ARRAY) || self.enums.contains_key(ARRAY);
        for c in classes.into_iter().filter(|c| is_c_layout(c)) {
            self.layout_of(&c.name, &mut Vec::new())?;
        }
        Ok(())
    }

    fn layout_of(&mut self, name: &str, within: &mut Vec<String>) -> CResult<CLayout> {
        if let Some(l) = self.layouts.classes.get(name) {
            return Ok(l.clone());
        }
        let c = self.classes[name].clone();
        let d = c.decorators.iter().find(|d| d.name == DECORATOR).cloned().expect("a @c_layout class");
        if let Some(other) = c.decorators.iter().find(|x| x.name != DECORATOR || x.span != d.span) {
            return Err(self.err(format!("a `@c_layout` class takes no other decorator: `@{}` is for a class of values", other.name), other.span));
        }
        if !c.type_params.is_empty() {
            return Err(self.err(format!("a `@c_layout` class has no type parameters: the size of `{}` is one number", name), d.span));
        }
        if let Some(m) = c.methods.first() {
            return Err(self.err(format!("a `@c_layout` class has fields only: write a function that takes a `ptr[{}]`", name), m.span));
        }
        if c.fields.is_empty() {
            return Err(self.err("a `@c_layout` class has at least one field", d.span));
        }
        within.push(name.to_string());
        let packed = d.meta.iter().any(|(k, v)| k == "packed" && v == "true");
        let (mut size, mut align) = (0i64, 1i64);
        let mut fields: Vec<(String, Type, i64)> = Vec::new();
        let too_large = |s: &Self, at: Span| s.err(format!("`{}` is larger than {} bytes (1 GB)", name, STATIC_BYTES_MAX), at);
        for f in &c.fields {
            if fields.iter().any(|(n, ..)| *n == f.name) {
                return Err(self.err(format!("`{}` declares the field `{}` twice", name, f.name), f.span));
            }
            if f.default.is_some() {
                return Err(self.err("a field of a `@c_layout` class has no default: its memory starts as the zeros of `alloc` or `static_alloc`, or as what it holds", f.span));
            }
            let t = self.layout_field(&f.ty, f.span, within)?;
            let (width, natural) = self.layout_size(&t).ok_or_else(|| too_large(self, f.span))?;
            let natural = if packed { 1 } else { natural };
            let offset = (size + natural - 1) & -natural;
            size = offset.checked_add(width).filter(|s| *s <= STATIC_BYTES_MAX).ok_or_else(|| too_large(self, f.span))?;
            align = align.max(natural);
            fields.push((f.name.clone(), t, offset));
        }
        if let Some(a) = &d.arg {
            let n = self.type_constant(a, "`@c_layout`'s alignment", d.span, within)?;
            let why = if n < 1 || n & (n - 1) != 0 {
                "a power of two".to_string()
            } else if n < align {
                format!("at least {}, its fields' own", align)
            } else if n > STATIC_ALIGN_MAX {
                format!("at most {} (2 MB)", STATIC_ALIGN_MAX)
            } else {
                String::new()
            };
            if !why.is_empty() {
                return Err(self.err(format!("`@c_layout`'s alignment is {}, not {}", why, n), d.span));
            }
            align = n;
        }
        size = (size + align - 1) & -align;
        within.pop();
        let l = CLayout { size, align, fields };
        self.layouts.classes.insert(name.to_string(), l.clone());
        Ok(l)
    }

    /// The size and the alignment of a field's type (its classes' layouts
    /// are known: `layout_field` made them).
    fn layout_size(&self, t: &Type) -> Option<(i64, i64)> {
        match t {
            // (`array` is read here before any layout is known)
            Type::Class(n, args) if n == ARRAY && !self.layouts.own_array => match args.as_slice() {
                [elem, Type::Const(n)] => {
                    let (size, align) = self.layout_size(elem)?;
                    Some((size.checked_mul(i64::try_from(*n).ok()?).filter(|s| *s <= STATIC_BYTES_MAX)?, align))
                }
                _ => None,
            },
            t => self.layouts.size_align(t),
        }
    }

    /// The type of a `@c_layout` class's field.
    fn layout_field(&mut self, t: &TypeExpr, span: Span, within: &mut Vec<String>) -> CResult<Type> {
        if let TypeExpr::Generic { name, args } = t {
            if name == ARRAY && !self.layouts.own_array {
                let [elem, n] = args.as_slice() else {
                    return Err(self.err("an array field is `array[T, N]`: its elements' type and their number", span));
                };
                let elem = self.layout_field(elem, span, within)?;
                let n = self.type_constant(n, "an `array[T, N]`'s length", span, within)?;
                if n < 1 {
                    return Err(self.err(format!("an `array[T, N]`'s length is at least 1, not {}", n), span));
                }
                return Ok(Type::Class(ARRAY.to_string(), vec![elem, Type::Const(n as i128)]));
            }
        }
        let r = self.resolve_type(t, &[]);
        let help = match &r {
            Type::Class(n, _) if self.is_layout_class(n) => {
                if within.contains(n) {
                    return Err(self.err(format!("`{}` holds itself: a `ptr[{}]` is the address of another one", n, n), span));
                }
                self.layout_of(n, within)?;
                return Ok(r);
            }
            Type::Ptr(_) => {
                self.validate_type(&r, span)?;
                return Ok(r);
            }
            r if self.layouts.size_align(r).is_some() => return Ok(r.clone()),
            Type::Bool => "\n  help: C's `_Bool` is one byte and a `ptr[bool]`'s element 8: write the integer of the field's width (`uint8`)".to_string(),
            Type::Char => "\n  help: C's `char` is one byte and pat's `char` a code point: write the integer of the field's width (`uint8`)".to_string(),
            Type::Error(n) if !crate::ast::is_builtin_error_type(n) => return Err(self.err(format!("unknown type `{}`", n), span)),
            Type::Class(n, _) => format!("\n  help: a class nested in place is a `@c_layout` class itself; the address of a `{0}` is a `ptr[{0}]`", n),
            _ => String::new(),
        };
        Err(self.err(
            format!(
                "a field of a `@c_layout` class is an int, a float, a number of a fixed width (but float16 and bfloat16), a `ptr[T]`, a `@c_layout` class or an `array[T, N]` of these, not {}{}",
                self.fmt(&r),
                help
            ),
            span,
        ))
    }

    /// The value of a constant written in a type or a decorator.
    fn type_constant(&mut self, t: &TypeExpr, what: &str, span: Span, within: &mut Vec<String>) -> CResult<i64> {
        let node = |kind| HirExpr { kind, span };
        let e = match t {
            TypeExpr::Const(v) => node(HirExprKind::Int(*v)),
            TypeExpr::Name(n) => node(HirExprKind::Name(n.clone())),
            TypeExpr::Expr(e) => crate::hir::lower_standalone_expr(e).map_err(|e| self.err(e.message, span))?,
            _ => return Err(self.err(format!("{} is {}", what, CONSTANT), span)),
        };
        self.constant(&e, within, 0)?.ok_or_else(|| self.err(format!("{} is {}", what, CONSTANT), e.span))
    }

    /// The value of a constant expression of ints; None for any other.
    fn constant(&mut self, e: &HirExpr, within: &mut Vec<String>, depth: usize) -> CResult<Option<i64>> {
        // (a constant that names itself)
        if depth > 64 {
            return Ok(None);
        }
        Ok(match &e.kind {
            HirExprKind::Int(i) => i64::try_from(*i).ok(),
            HirExprKind::Name(n) => match self.constants.get(n).cloned() {
                Some(v) => self.constant(&v, within, depth + 1)?,
                None => None,
            },
            HirExprKind::UnaryOp { op, e } => match (op, self.constant(e, within, depth + 1)?) {
                (UnOp::Neg, Some(v)) => v.checked_neg(),
                (UnOp::Pos, v) => v,
                (UnOp::BitNot, Some(v)) => Some(!v),
                _ => None,
            },
            HirExprKind::BinOp { op, l, r } if *op != BinOp::Div => match (self.constant(l, within, depth + 1)?, self.constant(r, within, depth + 1)?) {
                (Some(a), Some(b)) => crate::num::i64_op(*op, a, b).ok(),
                _ => None,
            },
            HirExprKind::Call { func, args, keywords } if keywords.is_empty() => match &func.kind {
                HirExprKind::Name(f) if self.is_layout_constant(f) => Some(self.layout_constant(f, args, e.span, within)?),
                _ => None,
            },
            _ => None,
        })
    }

    /// Is `f` std.ptr's `size_of` or `offset_of` here?
    pub(super) fn is_layout_constant(&self, f: &str) -> bool {
        matches!(f, "size_of" | "offset_of") && self.is_std_ptr(f)
    }

    /// `size_of(C)`, `offset_of(C, "field")`, `offset_of(C, "inner.field")`.
    fn layout_constant(&mut self, f: &str, args: &[HirExpr], span: Span, within: &mut Vec<String>) -> CResult<i64> {
        let class = match args.first().map(|a| (&a.kind, a.span)) {
            Some((HirExprKind::Name(c), at)) if self.is_layout_class(c) && !self.scopes.iter().skip(1).any(|s| s.contains_key(c)) => {
                if within.contains(c) {
                    return Err(self.err(format!("the layout of `{}` depends on itself", c), at));
                }
                c.clone()
            }
            _ => return Err(self.err(format!("`{}` takes a `@c_layout` class{}", f, if f == "size_of" { ": `size_of(C)`" } else { " and a field's name: `offset_of(C, \"field\")`" }), span)),
        };
        let layout = self.layout_of(&class, within)?;
        match (f, args) {
            ("size_of", [_]) => Ok(layout.size),
            ("offset_of", [_, path]) => {
                let HirExprKind::Str(names) = &path.kind else {
                    return Err(self.err("`offset_of` takes the field's name as a literal: `offset_of(C, \"field\")`", path.span));
                };
                let (mut at, mut t) = (0, Type::Class(class, vec![]));
                for name in names.split('.') {
                    let field = self.layouts.class(&t).and_then(|l| l.fields.iter().find(|(n, ..)| n == name)).cloned();
                    let Some((_, ty, offset)) = field else {
                        return Err(self.err(format!("`{}` has no field `{}`", self.fmt(&t), name), path.span));
                    };
                    at += offset;
                    t = ty;
                }
                Ok(at)
            }
            _ => Err(self.err(if f == "size_of" { "`size_of` takes one class: `size_of(C)`" } else { "`offset_of` takes a class and a field's name: `offset_of(C, \"field\")`" }, span)),
        }
    }

    /// The call of `size_of` or `offset_of`: its number is noted for the
    /// MIR, which has it in the call's place.
    pub(super) fn check_layout_constant(&mut self, f: &str, expr: &HirExpr, func: &HirExpr, args: &[HirExpr], keywords: &[(String, HirExpr)]) -> CResult<Type> {
        if let Some((k, v)) = keywords.first() {
            return Err(self.err(format!("`{}` has no parameter to name `{}`", f, k), v.span));
        }
        let v = self.layout_constant(f, args, expr.span, &mut Vec::new())?;
        self.expr_types.layout_consts.insert(expr.span, v);
        self.expr_types.record(func, &Type::Function(args.iter().map(|_| Type::Type).collect(), Box::new(Type::Int)));
        for a in args {
            self.expr_types.record(a, &if matches!(a.kind, HirExprKind::Str(_)) { Type::Str } else { Type::Type });
        }
        Ok(Type::Int)
    }

    /// Is a type memory with C's layout, which only a pointer reaches?
    pub(super) fn is_layout(&self, t: &Type) -> bool {
        !self.layouts.classes.is_empty() && self.layouts.is(&self.resolve_unq(t))
    }

    /// An access's value is one field's: a whole class or array is refused
    /// where its field, its element or a copy of it is not what is asked.
    pub(super) fn refuse_whole(&self, e: &HirExpr, t: &Type) -> CResult<()> {
        if !self.is_layout(t) {
            return Ok(());
        }
        let at = super::borrow::place_text(e).unwrap_or_else(|| "p[0]".to_string());
        Err(self.err(self.layouts.whole_value(&self.resolve_unq(t), &at), e.span))
    }

    /// A literal index outside an array field.
    pub(super) fn check_array_bound(&self, t: &Type, index: &HirExpr) -> CResult<()> {
        let t = self.resolve_unq(t);
        let Some((_, n)) = self.layouts.array(&t) else { return Ok(()) };
        let i = match &index.kind {
            HirExprKind::Int(i) => *i,
            HirExprKind::UnaryOp { op: UnOp::Neg, e } if matches!(e.kind, HirExprKind::Int(i) if i > 0) => -1,
            _ => return Ok(()),
        };
        if i < 0 || i >= n as i128 {
            return Err(self.err(format!("the index is outside `{}`: 0 to {}", self.fmt(&t), n - 1), index.span));
        }
        Ok(())
    }
}
