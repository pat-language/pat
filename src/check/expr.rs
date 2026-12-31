//! Expression checking: operators, calls, constructors, attributes, indexing.

use super::borrow;
use super::sigs::{builtin_method, sync_deref};
use super::*;

/// A call's error on a literal argument of the other quotes: `"\t"` where
/// a `char` is asked, `'\t'` where a `str` is, with the literal to write.
fn quote_help(call: &HirExpr, mut e: TypeError) -> TypeError {
    let HirExprKind::Call { args, keywords, .. } = &call.kind else { return e };
    let Some(arg) = args.iter().chain(keywords.iter().map(|(_, v)| v)).find(|a| a.span == e.span) else { return e };
    let help = match &arg.kind {
        HirExprKind::Str(s) if e.message == "type mismatch: expected char, found str" => {
            let mut cs = s.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) => format!("a char literal is in single quotes: `'{}'`", crate::fmt::escape_char(c)),
                _ => "a char is one character in single quotes: `','`".to_string(),
            }
        }
        HirExprKind::Char(c) if e.message == "type mismatch: expected str, found char" => {
            format!("a str literal is in double quotes: `\"{}\"`", crate::fmt::escape_str(&c.to_string(), false))
        }
        _ => return e,
    };
    e.message.push_str("\n  help: ");
    e.message.push_str(&help);
    e
}

impl Checker {
    /// Check an expression, recording its type for the backends (see
    /// `ExprTypes`): every sub-expression passes through here.
    /// The `Compare` method a comparison calls: its left operand's class
    /// or enum implements it for that operator (`__gt__` for `>`).
    pub(crate) fn compare_method_of(&mut self, left: &HirExpr, op: CompOp) -> Option<&'static str> {
        let name = crate::ast::compare_method(op)?;
        // a look at the left operand's type only: what it records is
        // dropped (the operand is checked again, its fresh inference
        // variables would disagree with these and erase its type)
        let saved = std::mem::take(&mut self.expr_types);
        let t = self.check_expr(left);
        self.expr_types = saved;
        let t = t.ok()?;
        let mut t = self.resolve(&t);
        while let Type::Ref(i) | Type::MutRef(i) | Type::Own(i) = t {
            t = self.resolve(&i);
        }
        match t {
            Type::Class(n, _) | Type::Enum(n, _) if self.inherent.get(&n).map_or(false, |ms| ms.contains_key(name)) => Some(name),
            _ => None,
        }
    }

    /// Does the container of `x in c` have its own `contains` method (a
    /// class or an enum's, `Contains`)?
    pub(crate) fn contains_method_of(&mut self, container: &HirExpr) -> bool {
        // a look at the operand's type only, as `compare_method_of`'s
        let saved = std::mem::take(&mut self.expr_types);
        let t = self.check_expr(container);
        self.expr_types = saved;
        let Ok(t) = t else { return false };
        let mut t = self.resolve(&t);
        while let Type::Ref(i) | Type::MutRef(i) | Type::Own(i) = t {
            t = self.resolve(&i);
        }
        matches!(t, Type::Class(n, _) | Type::Enum(n, _) if self.inherent.get(&n).map_or(false, |ms| ms.contains_key("contains")))
    }

    /// `x in c`, `x not in c`: `c` a container the backends search, `x` of
    /// its element type (a string: a `str` or a `char`).
    fn check_in(&mut self, item: &HirExpr, it: Type, container: &HirExpr, ct: Type) -> CResult<()> {
        let ct = self.resolve_unq(&ct);
        let lt = self.resolve_unq(&it);
        let open = |t: &Type| matches!(t, Type::Any | Type::Var(_) | Type::TypeParam(_) | Type::Error(_) | Type::Never);
        if open(&ct) || sync_deref(&ct).is_some() {
            return Ok(());
        }
        let not_container = |this: &Self| {
            this.err(
                format!(
                    "`in` searches a str, a list, a set, a dict's keys, a range or an iterator, not {}\n  help: give the type a method `def contains(self, item: T) -> bool` (`Contains`), or search a list (`x in [a, b]`)",
                    this.fmt(&ct)
                ),
                container.span,
            )
        };
        let elem = match &ct {
            Type::Str => {
                if open(&lt) || matches!(lt, Type::Str | Type::Char) {
                    return Ok(());
                }
                return Err(self.err(format!("`in` of a str looks for a str or a char, not {}", self.fmt(&lt)), item.span));
            }
            // a tuple literal is a list's (src/hir.rs); a tuple value's
            // fields are not searched
            Type::Tuple(_) | Type::Array(..) | Type::Simd(..) => return Err(not_container(self)),
            _ => match self.iter_elem(&ct, container.span) {
                Ok(e) => {
                    self.iter_quiet(&ct, container.span)?;
                    self.check_quiet_compare(&e, "Eq", item.span)?;
                    e
                }
                Err(_) => return Err(not_container(self)),
            },
        };
        // an int looked for among floats: as a float (`==`'s widening)
        if self.needs_widen(&elem, &it) {
            self.coerce(&elem, item, &it, item.span)?;
            return Ok(());
        }
        if self.unify(&elem, &it, item.span).is_err() {
            let what = match &ct {
                Type::Dict(..) => "its keys are",
                _ => "it holds",
            };
            let mut msg = format!("`in` of {}: {} {}, not {}", self.fmt(&ct), what, self.fmt(&elem), self.fmt(&lt));
            if matches!((self.resolve_unq(&elem), &lt), (Type::Str, Type::Char)) {
                msg.push_str("\n  help: a single-quoted literal of one character is a `char`: write the string in double quotes, or convert with `str(c)`");
            }
            return Err(self.err(msg, item.span));
        }
        Ok(())
    }

    pub(crate) fn check_expr(&mut self, expr: &HirExpr) -> CResult<Type> {
        let place = std::mem::take(&mut self.layout_place);
        let never_ok = std::mem::take(&mut self.never_ok);
        let callee = std::mem::take(&mut self.callee);
        let t = match self.check_expr_inner(expr) {
            Ok(t) => t,
            Err(e) => return Err(quote_help(expr, e)),
        };
        let t = match t {
            Type::Never if never_ok => {
                self.expr_types.note_never(expr);
                Type::Never
            }
            Type::Never => {
                let what = match &expr.kind {
                    HirExprKind::Call { func, .. } => match &func.kind {
                        HirExprKind::Name(n) | HirExprKind::Attr { name: n, .. } => format!("`{}(...)`", n),
                        _ => "this call".to_string(),
                    },
                    _ => "this expression".to_string(),
                };
                return Err(self.err(
                    format!("{} does not return (`-> Never`): there is no value to use here\n  help: such a call is a statement, or a branch of an `x if c else y`, of a `match` or of a `try ... except`", what),
                    expr.span,
                ));
            }
            // a function that does not return, as a value: one without a
            // result
            Type::Function(..) if !callee => super::never_as_none(&t),
            t => t,
        };
        if !place {
            self.refuse_whole(expr, &t)?;
        }
        self.expr_types.record(expr, &t);
        Ok(t)
    }

    /// A class whose comparisons are methods that build a value of their
    /// own (std.dataframe's DfExpr: `.gt(e)` is an expression, not a
    /// bool): the operator would compare the two trees, and `not`, `and`
    /// and `or` test one, so each is an error naming what builds the
    /// expression.
    fn builds_comparisons(&self, t: &Type) -> bool {
        let Type::Class(n, _) = self.resolve_unq(t) else { return false };
        ["eq", "ne", "lt", "le", "gt", "ge"].iter().all(|m| {
            self.inherent
                .get(&n)
                .and_then(|ms| ms.get(*m))
                .is_some_and(|sig| matches!(self.resolve(&sig.ret), Type::Class(r, _) if r == n))
        })
    }

    fn check_expr_inner(&mut self, expr: &HirExpr) -> CResult<Type> {
        match &expr.kind {
            // a numeric literal takes the type its context expects
            // (`int` / `float` when nothing does)
            HirExprKind::Int(v) => {
                let t = self.literal_var(false);
                if let Type::Var(id) = t {
                    self.int_literals.push((id, *v, expr.span));
                }
                Ok(t)
            }
            HirExprKind::Float(_) => Ok(self.literal_var(true)),
            HirExprKind::NumLit(k, _) => Ok(Type::Num(*k)),
            HirExprKind::Str(_) => Ok(Type::Str),
            HirExprKind::Char(_) => Ok(Type::Char),
            HirExprKind::Bool(_) => Ok(Type::Bool),
            HirExprKind::None => Ok(Type::None),
            HirExprKind::Name(name) => {
                // a value bound under the name shadows a type of the same
                // name (`var Result = 0`)
                let shadowed = self
                    .scopes
                    .iter()
                    .rev()
                    .find_map(|s| s.get(name))
                    .is_some_and(|sch| !matches!(self.resolve(&sch.ty), Type::Type));
                if !shadowed && self.is_layout_class(name) {
                    return Err(self.err(format!("`{0}` is a `@c_layout` class, which is no value: `ptr[{0}]`, `size_of({0})` and `offset_of({0}, \"field\")` name it", name), expr.span));
                }
                let __t: CResult<Type> = (|| {
                if let Some(kind) = self.constructors.get(name).cloned().filter(|_| !shadowed) {
                    // a unit variant used as a value has the enum's type
                    if kind == ConstructorKind::Variant {
                        if let Some(t) = self.unit_variant_type(name) {
                            return Ok(t);
                        }
                    }
                    // `None` is the unit variant of the prelude's Option
                    // (the interpreter evaluates it as Option::None)
                    if kind == ConstructorKind::None {
                        return Ok(Type::Option(Box::new(Type::Any)));
                    }
                    return Ok(Type::Type);
                }
                // a function with a `var` parameter given to a builtin
                // (`xs.map(bump)`, `par_map(xs, bump)`): the builtin calls it
                // with copies of the elements, so its writes would be lost
                let local = self.scopes.iter().skip(1).any(|s| s.contains_key(name));
                // a kernel function is WGSL: a @kernel body calls it
                if self.in_kernel == 0 && !local && self.kernel_fns.contains(name) {
                    return Err(self.err(
                        format!("`{}` is a kernel function: it runs on the GPU only, called from a @kernel body", name),
                        expr.span,
                    ));
                }
                // (a `def`, or a local bound to a lambda: through its type)
                if self.args_to_builtin {
                    let ps = match self.lookup_type(name).map(|t| self.resolve(&t)) {
                        Some(Type::Function(ps, _)) => ps,
                        _ => vec![],
                    };
                    if ps.iter().any(|p| matches!(self.resolve_raw(p), Type::MutRef(_))) {
                        return Err(self.err(
                            format!(
                                "`{}` takes a `var` parameter, and this builtin calls it with copies (its writes would be lost): write the loop, calling `{}(xs[i])` on each place",
                                name, name
                            ),
                            expr.span,
                        ));
                    }
                }
                match self.lookup(name) {
                    Some(t) => Ok(t),
                    None => Err(self.err(format!("undefined name `{}`", name), expr.span)),
                }
                            })();
                if let Ok(t) = &__t {
                    self.type_spans.push((expr.span, t.clone()));
                }
                __t
            }
            HirExprKind::List(elems) => {
                // the element accumulator starts at a fresh type variable:
                // an empty literal is `list[?]` (NOT `list[Any]`) — later
                // uses pin the element type at compile time (an explicit
                // `list[Any]` is the opt-in for a dynamically-typed list)
                // ints and floats mix as floats (`[0, 1.5]`)
                let mut items = Vec::new();
                for e in elems {
                    items.push((e, self.check_expr(e)?));
                }
                let acc = self.join(&items, expr.span, true)?;
                Ok(Type::List(Box::new(acc)))
            }
            HirExprKind::Tuple(elems) => {
                let mut out = Vec::new();
                for e in elems {
                    out.push(self.check_expr(e)?);
                }
                Ok(Type::Tuple(out))
            }
            HirExprKind::Dict(entries) => {
                let mut kt = self.fresh_var();
                let mut values = Vec::new();
                for (k, v) in entries {
                    let kt2 = self.check_expr(k)?;
                    kt = self.unify(&kt, &kt2, k.span)?;
                    values.push((v, self.check_expr(v)?));
                }
                let vt = self.join(&values, expr.span, true)?;
                let dt = Type::Dict(Box::new(kt), Box::new(vt));
                self.validate_type(&dt, expr.span)?;
                Ok(dt)
            }
            HirExprKind::Set(elems) => {
                let mut items = Vec::new();
                for e in elems {
                    items.push((e, self.check_expr(e)?));
                }
                let acc = self.join(&items, expr.span, true)?;
                let st = Type::Set(Box::new(acc));
                self.validate_type(&st, expr.span)?;
                Ok(st)
            }
            HirExprKind::BinOp { op, l, r } => {
                let lt = self.check_expr(l)?;
                let rt = self.check_expr(r)?;
                let t = self.check_binop(*op, &lt, &rt, expr.span)?;
                // an int operand of a float one is widened (`n * 1.5`), a
                // literal one is a float (`1 / 4 * x` is 0.375 * x); a
                // power's int exponent stays (`x ** n`)
                if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow) {
                    if self.needs_widen(&rt, &lt) {
                        self.widen_expr(&Type::Float, l, &lt)?;
                    } else if self.needs_widen(&lt, &rt) && *op != BinOp::Pow {
                        self.widen_expr(&Type::Float, r, &rt)?;
                    }
                }
                Ok(t)
            }
            HirExprKind::UnaryOp { op, e } => {
                let t = self.check_expr(e)?;
                match (op, self.resolve_unq(&t)) {
                    (UnOp::Neg, Type::Int) | (UnOp::Neg, Type::Float) => Ok(t),
                    (UnOp::Neg, Type::Num(k)) if k.is_signed() => Ok(t),
                    (UnOp::Neg, Type::Num(k)) => {
                        Err(self.err(format!("unary `-` on the unsigned type {} (use `wrapping_neg()`)", k.name()), expr.span))
                    }
                    (UnOp::Pos, Type::Num(_)) => Ok(t),
                    (UnOp::Neg, Type::Array(e, _)) if matches!(self.resolve(&e), Type::Num(k) if !k.is_float() && !k.is_signed()) => {
                        Err(self.err(format!("unary `-` on {} (unsigned elements)", self.fmt(&t)), expr.span))
                    }
                    (UnOp::Neg | UnOp::Pos, Type::Simd(..) | Type::Array(..)) => Ok(t),
                    (UnOp::BitNot, Type::Num(k)) if k.is_int() => Ok(t),
                    (UnOp::Pos, Type::Int) | (UnOp::Pos, Type::Float) => Ok(t),
                    (UnOp::BitNot, Type::Int) => Ok(t),
                    (_, Type::Any) => Ok(Type::Any),
                    // `-v` / `~v` on a user type: its `Neg` / `BitNot` impl
                    (UnOp::Neg | UnOp::BitNot, Type::Class(cname, args) | Type::Enum(cname, args)) => {
                        let (trait_name, symbol) = if *op == UnOp::Neg { ("Neg", "-") } else { ("BitNot", "~") };
                        let sig = self
                            .trait_impls
                            .get(&(trait_name.to_string(), cname.clone()))
                            .and_then(|ms| ms.get(symbol).cloned());
                        match sig {
                            Some(sig) => Ok(self.substitute_class_params(&sig, &cname, &args).ret),
                            None => Err(self.err(
                                format!("no operator `{}` for {} (implement `{}`: `@trait({})`)", symbol, self.fmt(&t), trait_name, trait_name),
                                e.span,
                            )),
                        }
                    }
                    // a type parameter bounded by the trait
                    (UnOp::Neg | UnOp::BitNot, Type::TypeParam(tp)) => {
                        let trait_name = if *op == UnOp::Neg { "Neg" } else { "BitNot" };
                        let bounded = self.current_bounds.get(&tp).map_or(false, |bs| bs.iter().any(|(n, _)| n == trait_name));
                        if bounded {
                            Ok(t)
                        } else {
                            Err(self.err(format!("unary operator on `{}` needs the bound `{}: {}`", tp, tp, trait_name), e.span))
                        }
                    }
                    _ => Err(self.err(format!("bad operand for unary operator: {}", self.fmt(&t)), e.span)),
                }
            }
            HirExprKind::BoolOp { op, values } => {
                let mut acc = Type::Any;
                for v in values {
                    let t = self.check_expr(v)?;
                    if self.builds_comparisons(&t) {
                        let (word, symbol) = if matches!(op, BoolOp::And) { ("and", "&") } else { ("or", "|") };
                        return Err(self.err(
                            format!("`{}` tests its operands as bools, and a {} is an expression\n  help: combine two expressions with `{}`: `a {} b`", word, self.fmt(&t), symbol, symbol),
                            v.span,
                        ));
                    }
                    acc = self.unify(&acc, &t, v.span)?;
                }
                Ok(acc)
            }
            HirExprKind::Not(e) => {
                let t = self.check_expr(e)?;
                if self.builds_comparisons(&t) {
                    return Err(self.err(
                        format!("`not` tests its operand as a bool, and a {} is an expression\n  help: negate the expression with `~`: `~e`", self.fmt(&t)),
                        expr.span,
                    ));
                }
                Ok(Type::Bool)
            }
            // `a > b` where a's class implements `Compare` for `>`: its
            // `__gt__` method, whatever it returns
            HirExprKind::Compare { ops, operands }
                if ops.len() == 1 && operands.len() == 2 && self.compare_method_of(&operands[0], ops[0]).is_some() =>
            {
                let name = self.compare_method_of(&operands[0], ops[0]).unwrap();
                self.expr_types.compares.insert(expr.span, name.to_string());
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr { kind: HirExprKind::Attr { value: Box::new(operands[0].clone()), name: name.into() }, span: operands[0].span }),
                        args: vec![operands[1].clone()],
                        keywords: vec![],
                    },
                    span: crate::ast::compare_call_span(expr.span),
                };
                self.check_expr(&call)
            }
            // `x in c` where c's class or enum has `contains` (`Contains`):
            // `c.contains(x)`
            HirExprKind::Compare { ops, operands }
                if ops.len() == 1 && operands.len() == 2 && matches!(ops[0], CompOp::In | CompOp::NotIn) && self.in_kernel == 0 && self.contains_method_of(&operands[1]) =>
            {
                self.expr_types.compares.insert(expr.span, "contains".to_string());
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr { kind: HirExprKind::Attr { value: Box::new(operands[1].clone()), name: "contains".into() }, span: operands[1].span }),
                        args: vec![operands[0].clone()],
                        keywords: vec![],
                    },
                    span: crate::ast::compare_call_span(expr.span),
                };
                let t = self.check_expr(&call)?;
                if !matches!(self.resolve_unq(&t), Type::Bool) {
                    return Err(self.err(format!("`in` calls `contains`, which returns {} here: it must return bool", self.fmt(&t)), expr.span));
                }
                Ok(Type::Bool)
            }
            HirExprKind::Compare { ops, operands } => {
                // a kernel holds no collection to search
                if self.in_kernel > 0 && ops.iter().any(|op| matches!(op, CompOp::In | CompOp::NotIn)) {
                    return Err(self.err("a @kernel has no `in` or `not in`: compare the elements in a loop".to_string(), expr.span));
                }
                let mut types = Vec::new();
                for o in operands {
                    types.push(self.check_expr(o)?);
                }
                for (i, op) in ops.iter().enumerate() {
                    if matches!(op, CompOp::In | CompOp::NotIn) {
                        if i + 1 < types.len() {
                            self.check_in(&operands[i], types[i].clone(), &operands[i + 1], types[i + 1].clone())?;
                        }
                        continue;
                    }
                    if i + 1 < types.len() {
                        let (a, b) = (types[i].clone(), types[i + 1].clone());
                        if let Some(t) = [&a, &b].into_iter().find(|t| self.builds_comparisons(t)) {
                            let method = match op {
                                CompOp::Eq => "eq",
                                CompOp::NotEq => "ne",
                                CompOp::Lt => "lt",
                                CompOp::LtEq => "le",
                                CompOp::Gt => "gt",
                                _ => "ge",
                            };
                            return Err(self.err(
                                format!(
                                    "`{}` compares two values and gives a bool, and a {} is an expression\n  help: build the comparison with its method: `a.{}(b)` for `a {} b`, both sides a {}",
                                    op.symbol(),
                                    self.fmt(t),
                                    method,
                                    op.symbol(),
                                    self.fmt(t)
                                ),
                                expr.span,
                            ));
                        }
                        // a class's own comparison is a call that raises
                        // what it declares
                        let (bname, sym) = if matches!(op, CompOp::Eq | CompOp::NotEq) { ("Eq", op.symbol()) } else { ("Ord", op.symbol()) };
                        match self.resolve_unq(&a) {
                            Type::Class(n, _) | Type::Enum(n, _) => {
                                let imp = self.trait_impls.get(&(bname.to_string(), n));
                                let throws = imp.and_then(|ms| ms.get(sym).or_else(|| ms.get("==").filter(|_| sym == "!="))).map(|s| s.throws.clone()).unwrap_or_default();
                                for t in &throws {
                                    self.check_error_context(t, &format!("operator `{}`", sym), operands[i].span)?;
                                }
                            }
                            t => self.check_quiet_compare(&t, bname, operands[i].span)?,
                        }
                        if !matches!(self.resolve(&a), Type::Any) && !matches!(self.resolve(&b), Type::Any) {
                            // an int compares with a float as a float
                            self.join(&[(&operands[i], a), (&operands[i + 1], b)], operands[i].span, false)?;
                        }
                    }
                }
                Ok(Type::Bool)
            }
            HirExprKind::TryExpr { body, error, fallback } => {
                // the body's errors (all, or `T`) are caught here
                let catch = match error {
                    Some(t) => {
                        let t = self.resolve_type(t, &[]);
                        self.reject_fault(&t, super::FaultUse::Except, expr.span)?;
                        CatchSet::Types(vec![t])
                    }
                    None => CatchSet::All,
                };
                self.catch_stack.push(catch);
                self.never_ok = true;
                let bt = self.check_expr(body);
                self.catch_stack.pop();
                let bt = bt?;
                self.never_ok = true;
                let ft = self.check_expr(fallback)?;
                self.join_branches(&[(&**body, bt), (&**fallback, ft)], expr.span, false)
            }
            HirExprKind::Cond { test, body, orelse } => {
                self.check_expr(test)?;
                self.never_ok = true;
                let bt = self.check_expr(body)?;
                self.never_ok = true;
                let ot = self.check_expr(orelse)?;
                self.join_branches(&[(&**body, bt), (&**orelse, ot)], expr.span, false)
            }
            HirExprKind::Lambda { params, var_params, body, .. } => self.check_lambda(params, var_params, body, None, expr.span),
            // `f[8](x)`: a function with value parameters, given them
            HirExprKind::Call { func, args, keywords }
                if matches!(&func.kind, HirExprKind::Index { value, .. }
                    if matches!(&value.kind, HirExprKind::Name(n) if self.functions.get(n).is_some_and(|s| !s.value_params.is_empty()))) =>
            {
                let HirExprKind::Index { value, index } = &func.kind else { unreachable!() };
                let HirExprKind::Name(name) = &value.kind else { unreachable!() };
                let sig = self.functions.get(name).cloned().unwrap();
                let given: Vec<&HirExpr> = match &index.kind {
                    HirExprKind::Tuple(xs) => xs.iter().collect(),
                    _ => vec![index],
                };
                if given.len() != sig.value_params.len() {
                    return Err(self.err(
                        format!("`{}` takes {} value parameter(s), given {}", name, sig.value_params.len(), given.len()),
                        index.span,
                    ));
                }
                // each value as a type, for the signature (`-> Matrix[R,
                // C]`): a literal is a constant, an enclosing value
                // parameter itself, anything else unknown here
                let mut as_types: HashMap<String, Type> = HashMap::new();
                for (arg, (pname, pt)) in given.iter().zip(&sig.value_params) {
                    if !self.is_const_expr(arg) {
                        return Err(self.err(
                            format!("the value parameter `{}` of `{}` is fixed at compile time: give it a literal or a constant expression", pname, name),
                            arg.span,
                        ));
                    }
                    let at = self.check_expr(arg)?;
                    self.unify(pt, &at, arg.span)?;
                    let t = match &arg.kind {
                        HirExprKind::Int(v) => Type::Const(*v),
                        HirExprKind::Name(n) => Type::TypeParam(n.clone()),
                        _ => self.fresh_var(),
                    };
                    as_types.insert(pname.clone(), t);
                }
                let ft = self.lookup(name).unwrap_or(Type::Any);
                let ft = self.substitute(&ft, &as_types);
                self.check_call(&ft, value, args, keywords, expr.span)
            }
            HirExprKind::Call { func, args, keywords } => {
                // std.math in a @kernel body: of any float type (WGSL's
                // functions are generic over f32 and f16), the result of
                // the arguments' type
                if let (true, HirExprKind::Name(n)) = (self.in_kernel > 0, &func.kind) {
                    // std.gpu's f32_bits in a kernel: WGSL's bitcast<u32>
                    // of a float32 (a kernel's float is one)
                    if n == "f32_bits" && args.len() == 1 && keywords.is_empty() && !self.scopes.iter().skip(1).any(|s| s.contains_key(n.as_str())) {
                        let t = self.check_expr(&args[0])?;
                        let t = self.resolve(&t);
                        if !matches!(t, Type::Float | Type::Num(crate::num::Num::F32)) {
                            return Err(self.err(format!("`f32_bits` in a @kernel takes a float32 or a float (float32 in a kernel), not {}", fmt_type(&t)), expr.span));
                        }
                        let u = Type::Num(crate::num::Num::U32);
                        self.expr_types.record(func, &Type::Function(vec![t], Box::new(u.clone())));
                        return Ok(u);
                    }
                    if crate::num::is_math_fn(n) && keywords.is_empty() && !args.is_empty() && !self.functions.contains_key(n) {
                        let t0 = self.check_expr(&args[0])?;
                        for a in &args[1..] {
                            let t = self.check_expr(a)?;
                            self.unify(&t0, &t, a.span)?;
                        }
                        let t0 = self.resolve(&t0);
                        let float = matches!(t0, Type::Float | Type::Var(_)) || matches!(t0, Type::Num(k) if k.is_float());
                        if !float {
                            return Err(self.err(format!("`{}` in a @kernel takes floats, not {}", n, fmt_type(&t0)), expr.span));
                        }
                        let ret = if crate::num::MATH_PRED.contains(&n.as_str()) { Type::Bool } else { t0.clone() };
                        let ft = Type::Function(vec![t0; args.len()], Box::new(ret.clone()));
                        self.expr_types.record(func, &ft);
                        return Ok(ret);
                    }
                }
                // `uint8.wrapping(x)`: the low bits of an integer
                if let HirExprKind::Attr { value, name } = &func.kind {
                    if let Some(k) = self.wrapping_type(value, name) {
                        return self.check_wrapping(k, func, args, keywords, expr.span);
                    }
                }
                // a one-argument std.math function of a float or float32
                // ndarray: element by element (NumPy's ufuncs), an array of
                // its type
                if let HirExprKind::Name(n) = &func.kind {
                    if crate::num::MATH1.contains(&n.as_str()) && args.len() == 1 && keywords.is_empty() && !self.functions.contains_key(n) && self.in_kernel == 0 {
                        let t = self.check_expr(&args[0])?;
                        let r = self.resolve(&t);
                        if let Type::Array(e, _) = &r {
                            let ok = matches!(self.resolve(e), Type::Float) || matches!(self.resolve(e), Type::Num(crate::num::Num::F32));
                            if !ok {
                                return Err(self.err(format!("`{}` of an ndarray takes float or float32 elements, not {}", n, fmt_type(&r)), expr.span));
                            }
                            self.expr_types.record(func, &Type::Function(vec![r.clone()], Box::new(r.clone())));
                            return Ok(r);
                        }
                        self.coerce(&Type::Float, &args[0], &t, args[0].span)?;
                        self.expr_types.record(func, &Type::Function(vec![Type::Float], Box::new(Type::Float)));
                        return Ok(Type::Float);
                    }
                }
                // a call without brackets infers the value parameters from
                // the arguments' types (`mul(a, b)` of matrices)
                if let HirExprKind::Name(n) = &func.kind {
                    if let Some(sig) = self.functions.get(n).cloned().filter(|s| !s.value_params.is_empty()) {
                        // a value parameter no parameter's type mentions
                        // cannot be inferred: the call gives it
                        let mentioned = |p: &str| sig.params.iter().any(|t| type_mentions(t, p));
                        if !sig.value_params.iter().all(|(p, _)| mentioned(p)) {
                            let names: Vec<&str> = sig.value_params.iter().map(|(p, _)| p.as_str()).collect();
                            return Err(self.err(
                                format!("`{}` takes value parameters ({}): call it `{}[...](...)`", n, names.join(", "), n),
                                expr.span,
                            ));
                        }
                        let mut vars: HashMap<String, Type> = HashMap::new();
                        let mut order = Vec::new();
                        for (p, _) in &sig.value_params {
                            let v = self.fresh_var();
                            vars.insert(p.clone(), v.clone());
                            order.push(v);
                        }
                        let ft = self.lookup(n).unwrap_or(Type::Any);
                        let ft = self.substitute(&ft, &vars);
                        let r = self.check_call(&ft, func, args, keywords, expr.span)?;
                        self.expr_types.record_values(expr, order);
                        return Ok(r);
                    }
                }
                // `Graph[CellVal](...)`: a generic class's constructor, a
                // generic function, at the type arguments given
                if let HirExprKind::Index { value, index } = &func.kind {
                    if let HirExprKind::Name(name) = &value.kind {
                        let local = self.scopes.iter().skip(1).any(|s| s.contains_key(name.as_str()));
                        if !local {
                            if let Some(t) = self.check_explicit_type_args(name, index, value, args, keywords, expr.span)? {
                                return Ok(t);
                            }
                        }
                    }
                }
                // `list[int](...)` is not a constructor form (ROADMAP
                // decision: the annotation pins an empty collection — `var
                // xs: list[int] = []`; a non-empty one infers its arguments)
                if let HirExprKind::Index { value, .. } = &func.kind {
                    if let HirExprKind::Name(name) = &value.kind {
                        if self.constructors.contains_key(name) || self.classes.contains_key(name) {
                            return Err(self.err(
                                format!(
                                    "explicit constructor type arguments are not supported: write `var x: {}[...] = {}` (an annotation pins the type) or let a later use pin it",
                                    name,
                                    match name.as_str() {
                                        "list" => "[]".to_string(),
                                        "dict" => "{}".to_string(),
                                        _ => format!("{}()", name),
                                    }
                                ),
                                expr.span,
                            ));
                        }
                    }
                }
                let ctor_name = match &func.kind {
                    HirExprKind::Name(name) => Some(name.clone()),
                    _ => None,
                };
                if let Some(name) = ctor_name {
                    if self.constructors.contains_key(&name) {
                        return self.check_constructor(&name, args, keywords, expr.span);
                    }
                    // an extern "C" function: only inside `unsafe`
                    // std.ptr's memory operations: only inside `unsafe`
                    let raw_memory = matches!(name.as_str(), "alloc" | "ptr_at")
                        && self.functions.get(&name).is_some_and(|s| matches!(s.ret, Type::Ptr(_)) && s.type_params.len() == 1);
                    if raw_memory && self.in_unsafe == 0 {
                        return Err(self.err(format!("`{}` works on raw memory: call it inside an `unsafe` block", name), expr.span));
                    }
                    if self.is_layout_constant(&name) {
                        return self.check_layout_constant(&name, expr, func, args, keywords);
                    }
                    if name == "static_alloc" && self.is_std_ptr(&name) {
                        return self.check_static_alloc(expr, func, args, keywords);
                    }
                    if name == "ptr_of" && self.is_std_ptr(&name) {
                        return self.check_ptr_of(expr, func, args, keywords);
                    }
                    if self.externs.contains(&name) && self.in_unsafe == 0 {
                        return Err(self.err(
                            format!("call to extern function `{}` requires an `unsafe` block", name),
                            expr.span,
                        ));
                    }
                    // function call: instantiate type params with fresh vars
                    // (a local of the name — a function-typed parameter —
                    // shadows the module's function)
                    let local = self.scopes.iter().skip(1).any(|s| s.contains_key(&name));
                    // a kernel function is WGSL: a @kernel body calls it
                    if self.in_kernel == 0 && !local && self.kernel_fns.contains(&name) {
                        return Err(self.err(
                            format!("`{}` is a kernel function: it runs on the GPU only, called from a @kernel body", name),
                            expr.span,
                        ));
                    }
                    // `yield v` (lowered to `__yield(v)`): v is one of the
                    // generator's items
                    if name == crate::hir::YIELD_FN && !local && args.len() == 1 {
                        let Some(item) = self.current_yield.clone() else {
                            return Err(self.err("`yield` outside a generator (a module-level function declared `-> Iterator[T]`)".to_string(), expr.span));
                        };
                        let vt = self.check_expr(&args[0])?;
                        self.unify(&item, &vt, args[0].span)?;
                        self.expr_types.record(func, &Type::Function(vec![item], Box::new(Type::None)));
                        return Ok(Type::None);
                    }
                    if let Some(sig) = self.functions.get(&name).filter(|_| !local).cloned() {
                        let mapping: HashMap<String, Type> = sig
                            .type_params
                            .iter()
                            .map(|n| (n.clone(), self.fresh_var()))
                            .collect();
                        if let Some(ds) = self.fn_type_defaults.get(&name).cloned() {
                            self.note_type_defaults(&ds, &sig.type_params, &mapping);
                        }
                        // `f[int](x)`: the type arguments given
                        if let Some(given) = self.explicit_type_args.take() {
                            for (n, t) in sig.type_params.iter().zip(given) {
                                self.unify(&mapping[n], &t, expr.span)?;
                            }
                        }
                        let params = sig
                            .params
                            .iter()
                            .map(|t| self.substitute(t, &mapping))
                            .collect::<Vec<_>>();
                        let ret = self.substitute(&sig.ret, &mapping);
                        let ret = if sig.is_async {
                            Type::Future(Box::new(ret))
                        } else {
                            ret
                        };
                        // `ptr_at` takes a uint64 as well (an address
                        // above 2^63)
                        let mut params = params;
                        if raw_memory && name == "ptr_at" && args.len() == 1 && self.is_uint64(&args[0])? {
                            params = vec![Type::Num(crate::num::Num::U64)];
                        }
                        let ft = Type::Function(params, Box::new(ret));
                        // the callee, at this call's instantiation
                        self.expr_types.record(func, &ft);
                        // spawn_blocking(<expr>): the work runs on the
                        // pool like `spawn` — its errors are captured in
                        // the Task (re-raised at join/await), not raised
                        // at the call site
                        let saved_spawn = self.in_spawn;
                        if name == "spawn_blocking" {
                            self.in_spawn = true;
                        }
                        let saved_builtin = self.args_to_builtin;
                        self.args_to_builtin = !self.param_names.contains_key(&name);
                        let result = self.check_call(&ft, func, args, keywords, expr.span);
                        self.args_to_builtin = saved_builtin;
                        self.in_spawn = saved_spawn;
                        // a type argument without a default the call left
                        // to inference: the module must fix it
                        if result.is_ok() && !sig.type_params.is_empty() && (raw_memory || self.param_names.contains_key(&name)) {
                            let ds = self.fn_type_defaults.get(&name).cloned().unwrap_or_default();
                            let open: Vec<(String, bool)> = sig.type_params.iter().map(|n| (n.clone(), ds.iter().any(|(d, _)| d == n))).collect();
                            let ret = self.substitute(&sig.ret, &mapping);
                            self.note_open_type_args(&name, &open, &mapping, Some(ret), expr.span);
                        }
                        // work that runs on the pool may only use Send values
                        if name == "spawn_blocking" {
                            if let Some(a) = args.first() {
                                self.check_send_captures(a, "spawned work", false, expr.span)?;
                            }
                        }
                        if name == "par_map" {
                            if let Some(xs) = args.first() {
                                // a look at the list's type only: the
                                // argument is checked again, and what it
                                // records is dropped (its fresh inference
                                // variables would erase the types the call's
                                // check recorded: a comprehension's `list()`)
                                let saved = std::mem::take(&mut self.expr_types);
                                let xt = self.check_expr(xs);
                                self.expr_types = saved;
                                let xt = xt?;
                                let mut seen = std::collections::HashSet::new();
                                if !self.is_send(&xt, &mut seen) {
                                    return Err(self.err(
                                        format!("par_map over {}: the elements are not Send", self.fmt(&self.resolve(&xt))),
                                        expr.span,
                                    ));
                                }
                                // the workers read the elements in place
                                if !self.is_sync(&xt, &mut HashSet::new()) {
                                    return Err(self.err(
                                        format!(
                                            "par_map over {}: the elements are not Sync (the workers read them where they are, and a shared borrow changes them)",
                                            self.fmt(&self.resolve(&xt))
                                        ),
                                        expr.span,
                                    ));
                                }
                            }
                            if let Some(f) = args.get(1) {
                                self.check_send_captures(f, "a par_map worker", false, expr.span)?;
                            }
                        }
                        // trait bounds on the type params, checked against
                        // the inferred type arguments
                        self.check_bounds(&sig.bounds, &mapping, expr.span)?;
                        // the type arguments, for the MIR's instance of a
                        // generic function (in type-parameter order)
                        if !sig.type_params.is_empty() {
                            let order = sig.type_params.iter().map(|n| mapping[n].clone()).collect();
                            self.expr_types.record_values(expr, order);
                        }
                        // the callee's declared error channel: each type it
                        // can raise must be declared here or caught by an
                        // enclosing `try`
                        // (a generator's call makes the generator: its errors
                        // come out where it runs — `next()`, a `for`)
                        if !self.generators.contains(&name) {
                            for t in &sig.throws {
                                let t = self.substitute(t, &mapping);
                                self.check_error_context(&t, &format!("call to `{}`", name), expr.span)?;
                            }
                        }
                        return result;
                    }
                }
                let mark = self.pending_bounds.len();
                self.last_method_type_args = None;
                if matches!(func.kind, HirExprKind::Attr { .. }) {
                    self.call_arity = Some(args.len());
                    self.call_keywords = !keywords.is_empty();
                }
                // the callee is called here, not given to a builtin
                let saved_builtin = std::mem::replace(&mut self.args_to_builtin, false);
                self.callee = true;
                let ft = self.check_expr(func);
                self.args_to_builtin = saved_builtin;
                let ft = ft?;
                // a generic method's type arguments, for its instance
                let method_args = if matches!(func.kind, HirExprKind::Attr { .. }) { self.last_method_type_args.take() } else { None };
                // a method of a builtin type calls a function argument with
                // copies (a class's or an enum's is the program's own)
                let builtin_method = match &func.kind {
                    HirExprKind::Attr { value, .. } => self.expr_types.get(value).map(|t| self.resolve(t)).is_some_and(|t| {
                        matches!(
                            t,
                            Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::Tuple(_) | Type::Option(_) | Type::Result(..) | Type::Str | Type::Array(..)
                        )
                    }),
                    _ => false,
                };
                let saved_builtin = self.args_to_builtin;
                self.args_to_builtin = builtin_method;
                let result = self.check_call(&ft, func, args, keywords, expr.span);
                self.args_to_builtin = saved_builtin;
                if let Some(order) = method_args {
                    if result.is_ok() {
                        self.expr_types.record_values(expr, order);
                    }
                }
                self.check_pending_bounds(mark, expr.span)?;
                if result.is_ok() {
                    self.check_channel_item(func)?;
                }
                result
            }
            HirExprKind::Attr { value, name } => {
                // `V.default()`: a static function of a type parameter's
                // bound, the type argument's in each instance
                if let HirExprKind::Name(tp) = &value.kind {
                    if self.current_type_params.contains(tp) && self.lookup(tp).is_none() {
                        let t = self.resolve_bound_static(tp, name, expr.span)?;
                        self.expr_types.note_bound_static(expr, tp);
                        return Ok(t);
                    }
                }
                // the argument count of the call this attribute is the
                // callee of (a builtin method's overload by arity)
                let arity = self.call_arity.take();
                let call_keywords = std::mem::take(&mut self.call_keywords);
                self.layout_place = true;
                let vt = self.check_expr(value)?;
                self.method_arity = arity;
                self.call_keywords = call_keywords;
                let r = self.check_attr(&vt, name, expr.span);
                self.method_arity = None;
                self.call_keywords = false;
                r
            }
            HirExprKind::Index { value, index } => {
                self.layout_place = true;
                let vt = self.check_expr(value)?;
                let it = self.check_expr(index)?;
                self.check_array_bound(&vt, index)?;
                // a tuple at a constant index: that element's type
                if let (Type::Tuple(ts), HirExprKind::Int(k)) = (self.resolve_unq(&vt), &index.kind) {
                    if *k >= 0 && (*k as usize) < ts.len() {
                        return Ok(ts[*k as usize].clone());
                    }
                }
                self.check_index(&vt, &it, expr.span)
            }
            HirExprKind::Slice { value, lower, upper } => {
                let vt = self.check_expr(value)?;
                if let Some(l) = lower {
                    let lt = self.check_expr(l)?;
                    self.unify(&Type::Int, &lt, l.span)?;
                }
                if let Some(u) = upper {
                    let ut = self.check_expr(u)?;
                    self.unify(&Type::Int, &ut, u.span)?;
                }
                match self.resolve(&vt) {
                    Type::List(t) => Ok(Type::List(t)),
                    // an ndarray: a view of the rows lo..hi (a borrow)
                    t @ Type::Array(..) => Ok(t),
                    Type::Str => Ok(Type::Str),
                    Type::Any => Ok(Type::Any),
                    other => Err(self.err(format!("{} is not sliceable", self.fmt(&other)), value.span)),
                }
            }
            HirExprKind::Move { name } => match self.lookup(name) {
                Some(t) => Ok(t),
                None => Err(self.err(format!("undefined name `{}`", name), expr.span)),
            },
            HirExprKind::Await { expr: e } => {
                let t = self.check_expr(e)?;
                match self.resolve(&t) {
                    Type::Future(inner) | Type::Task(inner) => Ok(*inner),
                    Type::Any => Ok(Type::Any),
                    other => Err(self.err(format!("cannot await {}", self.fmt(&other)), e.span)),
                }
            }
            HirExprKind::Spawn { expr: e } => {
                // the spawned work's errors are captured in the Task
                // (re-raised at `join`/`await`), not raised at the spawn
                // site: suppress the error-context check inside
                let saved = std::mem::replace(&mut self.in_spawn, true);
                let t = self.check_expr(e);
                self.in_spawn = saved;
                // the work runs on another thread: only Send captures
                self.check_send_captures(e, "spawned work", true, expr.span)?;
                Ok(Type::Task(Box::new(t?)))
            }
            HirExprKind::Propagate { expr: e } => {
                let t = self.check_expr(e)?;
                match self.resolve(&t) {
                    Type::Result(ok, err) => {
                        // `?` yields the Ok type and raises the Err into
                        // the declared error channel: the error type must
                        // be declared by the enclosing function or caught
                        // by an enclosing `try`
                        self.check_error_context(&err, "`?`", e.span)?;
                        Ok(*ok)
                    }
                    Type::Any => Ok(Type::Any),
                    Type::Option(_) => Err(self.err(
                        format!(
                            "`?` on non-Result value of type {}: `?` takes a Result and raises its Err; take an Option's value with `.unwrap()`, `.expect(\"...\")` or `match`",
                            self.fmt(&t)
                        ),
                        e.span,
                    )),
                    other => Err(self.err(
                        format!(
                            "`?` on non-Result value of type {}: a call to a `throws` function raises its errors itself, without `?`",
                            self.fmt(&other)
                        ),
                        e.span,
                    )),
                }
            }
            HirExprKind::Display { expr: e } => {
                let t = self.check_expr(e)?;
                self.refuse_method_value(e, &t)?;
                // f-string interpolation requires Display
                if let Type::TypeParam(tp) = self.resolve(&t) {
                    let ok = self
                        .current_bounds
                        .get(&tp)
                        .map(|bs| bs.iter().any(|(n, _)| n == "Display"))
                        .unwrap_or(false);
                    if !ok {
                        return Err(self.err(
                            format!(
                                "cannot interpolate {}: no `Display` bound (add `{}: Display`)",
                                tp, tp
                            ),
                            e.span,
                        ));
                    }
                }
                Ok(Type::Str)
            }
            HirExprKind::Block { stmts, value } => {
                self.push_scope();
                self.check_stmts(stmts)?;
                let t = self.check_expr(value)?;
                self.pop_scope();
                // a match expression whose arms do not end
                let ends = |c: &HirCase| matches!(&c.body[..], [HirStmt { kind: HirStmtKind::Assign { value, .. }, .. }] if self.expr_types.is_never(value));
                let never = matches!((&value.kind, stmts.last().map(|s| &s.kind)), (HirExprKind::Name(n), Some(HirStmtKind::Match { cases, .. })) if n.starts_with("__matchv") && cases.iter().all(ends));
                Ok(if never { Type::Never } else { t })
            }
            // produced by match desugaring (post-checker — unreachable
            // here, but the match must be exhaustive)
            HirExprKind::EnumCheck { value, .. } => {
                self.check_expr(value)?;
                Ok(Type::Bool)
            }
            HirExprKind::EnumPayload { value, .. } => {
                self.check_expr(value)?;
                Ok(Type::Any)
            }
            HirExprKind::ErrorIs { value, .. } => {
                self.check_expr(value)?;
                Ok(Type::Bool)
            }
            // produced by MIR lambda lifting (post-checker — unreachable)
            HirExprKind::ClosureNew { .. } => Ok(Type::Any),
        }
    }

    /// A constant expression: literals, the value parameters in scope, and
    /// arithmetic, comparisons and boolean operators on them (a value
    /// argument, a compile-time condition).
    pub(crate) fn is_const_expr(&self, e: &HirExpr) -> bool {
        match &e.kind {
            HirExprKind::Int(_) | HirExprKind::Float(_) | HirExprKind::Bool(_) | HirExprKind::Char(_) | HirExprKind::NumLit(..) => true,
            HirExprKind::Name(n) => self.current_value_params.iter().any(|p| p == n),
            HirExprKind::BinOp { l, r, .. } => self.is_const_expr(l) && self.is_const_expr(r),
            HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => self.is_const_expr(e),
            HirExprKind::BoolOp { values, .. } => values.iter().all(|v| self.is_const_expr(v)),
            HirExprKind::Compare { operands, .. } => operands.iter().all(|v| self.is_const_expr(v)),
            _ => false,
        }
    }

    pub(crate) fn check_binop(&mut self, op: BinOp, l: &Type, r: &Type, span: Span) -> CResult<Type> {
        use BinOp::*;
        let (lr_raw, rr_raw) = (l, r);
        // a literal operand takes the other's fixed-width type (`x + 1`
        // with `x: uint8`); a shift's count keeps its own
        self.adapt_literal(r, l);
        if !matches!(op, Shl | Shr) {
            self.adapt_literal(l, r);
        }
        // literal arithmetic stays a literal: `(1 << n) - 1` takes the
        // type its context expects
        match (self.unpinned_literal(l), self.unpinned_literal(r)) {
            (Some(false), _) if matches!(op, Shl | Shr) => {
                let rt = self.resolve(r);
                if matches!(rt, Type::Int) || matches!(rt, Type::Num(k) if k.is_int()) {
                    return Ok(l.clone());
                }
            }
            (Some(a), Some(b)) if a == b && !matches!(op, Shl | Shr) => return self.unify(l, r, span),
            _ => {}
        }
        let l = self.resolve_unq(l);
        let r = self.resolve_unq(r);
        if matches!(l, Type::Any) || matches!(r, Type::Any) {
            return Ok(Type::Any);
        }
        let bitwise = matches!(op, BitXor | BitAnd | BitOr | Shl | Shr);
        // simd: lane by lane; ndarray: element by element (the shapes
        // agree, checked at run time); a scalar of the element type goes
        // in every lane or element
        let elems = |t: &Type| match t {
            Type::Simd(a, _) | Type::Array(a, _) => Some((**a).clone()),
            _ => None,
        };
        if let Some(a) = elems(&l).or_else(|| elems(&r)) {
            // `a ** n` on a matrix: the matrix power (n < 0 inverts); the
            // exponent is an int scalar, the array square rank-2 (checked
            // at run time) — not the element-wise power
            if matches!(op, Pow) && elems(&l).is_some() && elems(&r).is_none() {
                let rt = self.resolve(&r);
                if matches!(rt, Type::Int) || matches!(rt, Type::Num(k) if k.is_int()) {
                    return Ok(l.clone());
                }
                return Err(self.err(format!("a matrix power needs an int exponent, not {}", self.fmt(&rt)), span));
            }
            let st = match (elems(&l).is_some(), elems(&r).is_some()) {
                (true, true) => {
                    self.unify(&l, &r, span)?;
                    l.clone()
                }
                (true, false) => {
                    self.adapt_literal(rr_raw, &a);
                    self.unify(&a, rr_raw, span)?;
                    l.clone()
                }
                _ => {
                    self.adapt_literal(lr_raw, &a);
                    self.unify(&a, lr_raw, span)?;
                    r.clone()
                }
            };
            let lane = self.resolve(&a);
            let int_lanes = matches!(lane, Type::Int) || matches!(lane, Type::Num(k) if k.is_int());
            let array = matches!(st, Type::Array(..));
            if matches!(op, Pow | FloorDiv) || (matches!(op, Mod) && !array) || bitwise && (array || !int_lanes) {
                return Err(self.err(format!("no operator `{}` for {}", binop_trait(op).1, self.fmt(&st)), span));
            }
            return Ok(st);
        }
        match (&l, &r) {
            (Type::Num(a), Type::Num(b)) if a == b && !(bitwise && a.is_float()) => return Ok(l.clone()),
            // a shift count is any integer
            (Type::Num(a), Type::Int) if matches!(op, Shl | Shr) && a.is_int() => return Ok(l.clone()),
            (Type::Num(a), Type::Num(b)) if matches!(op, Shl | Shr) && a.is_int() && b.is_int() => return Ok(l.clone()),
            (Type::Int, Type::Num(b)) if matches!(op, Shl | Shr) && b.is_int() => return Ok(Type::Int),
            (Type::Num(a), Type::Num(_) | Type::Int | Type::Float) | (Type::Int | Type::Float, Type::Num(a)) => {
                let (x, y) = (self.fmt(&l), self.fmt(&r));
                if bitwise && a.is_float() {
                    return Err(self.err(format!("no operator `{}` for {} and {}", binop_trait(op).1, x, y), span));
                }
                return Err(self.err(
                    format!("mixed numeric types {} and {}: convert one (`{}(x)` or `{}(x)`)", x, y, x, y),
                    span,
                ));
            }
            _ => {}
        }
        match (&l, &r) {
            (Type::Int, Type::Int) => {
                return Ok(Type::Int);
            }
            (Type::Float, Type::Float) | (Type::Float, Type::Int) | (Type::Int, Type::Float) => {
                return Ok(Type::Float);
            }
            (Type::Str, Type::Str) if op == Add => return Ok(Type::Str),
            // a string repeated, as Python: `"ab" * 3`, `3 * "ab"`
            (Type::Str, Type::Int) | (Type::Int, Type::Str) if op == Mul => return Ok(Type::Str),
            // char + char concatenates into a string; str + char too
            (Type::Char, Type::Char) if op == Add => return Ok(Type::Str),
            (Type::Str, Type::Char) | (Type::Char, Type::Str) if op == Add => {
                return Ok(Type::Str);
            }
            // a list repeated, as Python: `[0] * n`, `n * xs` — a new
            // list of copies of the elements (a `Clone` element cloned,
            // as a slice's: spec/stdlib.md, list[T])
            (Type::List(e), Type::Int) | (Type::Int, Type::List(e)) if op == Mul => {
                if !self.type_satisfies_bound(e, "Clone") {
                    let lt = if matches!(l, Type::List(_)) { &l } else { &r };
                    return Err(self.err(
                        format!(
                            "no operator `*` for {} and int: the repetition copies each element, and {} is not `Clone`\n  help: `@clone` on the class copies it; or build the list in a loop, each element made anew",
                            self.fmt(lt),
                            self.fmt(e)
                        ),
                        span,
                    ));
                }
                return Ok(Type::List(e.clone()));
            }
            // lists do not concatenate: `+` would copy every element of
            // both (spec/stdlib.md, list[T])
            (Type::List(_), Type::List(_)) if op == Add => {
                return Err(self.err(
                    format!(
                        "no operator `+` for {} and {}\n  help: `xs.extend(move ys)` appends ys's elements to xs; `xs.extend(ys.clone())` appends copies",
                        self.fmt(&l),
                        self.fmt(&r)
                    ),
                    span,
                ));
            }
            _ => {}
        }
        // operator on a type parameter: resolve through the trait bounds
        // (`T: Add` makes `a + b` work for `a, b: T`)
        if let Type::TypeParam(tp) = &l {
            return self.resolve_bound_op(tp, op, &l, &r, span);
        }
        // operator trait impl
        let (trait_name, symbol) = binop_trait(op);
        let (type_name, l_args) = match &l {
            Type::Class(n, args) => (n.clone(), args.clone()),
            Type::Enum(n, args) => (n.clone(), args.clone()),
            _ => {
                return Err(self.err(
                    format!("no operator `{}` for {} and {}", symbol, self.fmt(&l), self.fmt(&r)),
                    span,
                ))
            }
        };
        let sig = self
            .trait_impls
            .get(&(trait_name.to_string(), type_name.clone()))
            .and_then(|ms| ms.get(symbol))
            .cloned();
        match sig {
            Some(sig) => {
                // generic classes: substitute the type params with the
                // receiver's type arguments
                let sig = self.substitute_class_params(&sig, &type_name, &l_args);
                let sig_params = sig
                    .params
                    .iter()
                    .map(|t| {
                        let t = self.instantiate(t, &sig.type_params);
                        // borrowed and owned params accept the owned value (reborrow)
                        unwrap_qualifier(&t)
                    })
                    .collect::<Vec<_>>();
                if sig_params.len() == 2 {
                    self.unify(&sig_params[0], &l, span)?;
                    self.unify(&sig_params[1], &r, span)?;
                }
                // the operator's declared error channel
                for t in &sig.throws {
                    let t = self.instantiate(t, &sig.type_params);
                    self.check_error_context(&t, &format!("operator `{}`", symbol), span)?;
                }
                Ok(self.instantiate(&sig.ret, &sig.type_params))
            }
            None => Err(self.err(
                format!("no operator `{}` for {} and {}", symbol, self.fmt(&l), self.fmt(&r)),
                span,
            )),
        }
    }

    /// Resolve `l op r` where `l: T` and `T` has a trait bound declaring
    /// the operator (e.g. `T: Add` for `+`). The operator's signature is
    /// taken from the trait declaration (`Self` := `T`; the trait's type
    /// params := the bound's type arguments, defaulting to `Self`).
    fn resolve_bound_op(&mut self, tp: &str, op: BinOp, l: &Type, r: &Type, span: Span) -> CResult<Type> {
        let (trait_name, symbol) = binop_trait(op);
        let bounds = match self.current_bounds.get(tp) {
            Some(b) => b.clone(),
            None => {
                return Err(self.err(
                    format!(
                        "no operator `{}` for {} (add a bound `{}: {}`)",
                        symbol, tp, tp, trait_name
                    ),
                    span,
                ))
            }
        };
        for (bname, trait_args) in &bounds {
            if bname != trait_name {
                continue;
            }
            let tdef = match self.trait_defs.get(bname) {
                Some(t) => t.clone(),
                None => continue,
            };
            let item = tdef.items.iter().find_map(|i| match i {
                TraitItem::OperatorSig { op: o, params, ret, throws, .. } if op_symbol(*o) == symbol => {
                    Some((params.clone(), ret.clone(), throws.clone()))
                }
                _ => None,
            });
            if let Some((params, ret, throws)) = item {
                let tp_names: Vec<String> = tdef.type_params.iter().map(|p| p.name.clone()).collect();
                self.validate_trait_item_params(&params, &tp_names, span)?;
                let param_types = self.trait_item_params(&tdef, trait_args, tp, &params);
                // self unifies with the left operand, rhs with the right
                if !param_types.is_empty() {
                    self.unify(&param_types[0], l, span)?;
                }
                if param_types.len() > 1 {
                    self.unify(&param_types[1], r, span)?;
                }
                self.check_trait_item_throws(&tdef, trait_args, tp, &throws, &format!("operator `{}`", symbol), span)?;
                let ret_t = self.trait_item_ret(&tdef, trait_args, tp, &ret);
                self.validate_type(&ret_t, span)?;
                return Ok(unwrap_qualifier(&ret_t));
            }
        }
        Err(self.err(
            format!(
                "no operator `{}` for {} (its bounds do not declare it)",
                symbol, tp
            ),
            span,
        ))
    }

    /// Resolve `x.name` where `x: T` and a trait bound of `T` declares the
    /// method. Returns the callable type (receiver excluded).
    /// The type of `V.name`, a static function of one of the type
    /// parameter V's bounds: `Default`'s `default() -> V`, or a trait's
    /// function without `self` (with `Self` := V).
    fn resolve_bound_static(&mut self, tp: &str, name: &str, span: Span) -> CResult<Type> {
        let bounds = self.current_bounds.get(tp).cloned().unwrap_or_default();
        if name == "default" && bounds.iter().any(|(n, _)| n == "Default") {
            return Ok(Type::Function(vec![], Box::new(Type::TypeParam(tp.to_string()))));
        }
        for (trait_name, trait_args) in &bounds {
            let Some(tdef) = self.trait_defs.get(trait_name).cloned() else { continue };
            let item = tdef.items.iter().find_map(|i| match i {
                TraitItem::FuncSig { name: n, params, ret, throws, .. } if n == name => Some((params.clone(), ret.clone(), throws.clone())),
                _ => None,
            });
            let Some((params, ret, throws)) = item else { continue };
            if matches!(params.first().map(|p| &p.kind), Some(ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn)) {
                return Err(self.err(format!("`{}.{}` takes `self`: call it on a value of type `{}`", trait_name, name, tp), span));
            }
            let tp_names: Vec<String> = tdef.type_params.iter().map(|p| p.name.clone()).collect();
            self.validate_trait_item_params(&params, &tp_names, span)?;
            let param_types = self.trait_item_params(&tdef, trait_args, tp, &params);
            self.check_trait_item_throws(&tdef, trait_args, tp, &throws, &format!("call to `{}.{}`", tp, name), span)?;
            let ret_t = self.trait_item_ret(&tdef, trait_args, tp, &ret);
            self.validate_ret(&ret_t, span)?;
            return Ok(Type::Function(param_types.iter().map(unwrap_qualifier).collect(), Box::new(unwrap_qualifier(&ret_t))));
        }
        let names: Vec<String> = bounds.iter().map(|(n, _)| n.clone()).collect();
        let shown = if names.is_empty() { "none".to_string() } else { names.join(", ") };
        Err(self.err(
            format!(
                "type parameter `{0}` has no static function `{1}` (bounds: {2})\n  help: a bound gives it: `{0}: Default` for `{0}.default()`",
                tp, name, shown
            ),
            span,
        ))
    }

    fn resolve_bound_method(&mut self, tp: &str, name: &str, span: Span) -> CResult<Option<Type>> {
        let bounds = match self.current_bounds.get(tp) {
            Some(b) => b.clone(),
            None => return Ok(None),
        };
        if bounds.is_empty() {
            return Ok(None);
        }
        // the built-in `Clone` (implied by `Copy`) declares `clone(self) -> Self`
        if name == "clone" && bounds.iter().any(|(n, _)| n == "Clone" || n == "Copy") {
            return Ok(Some(Type::Function(vec![], Box::new(Type::TypeParam(tp.to_string())))));
        }
        for (trait_name, trait_args) in &bounds {
            let tdef = match self.trait_defs.get(trait_name) {
                Some(t) => t.clone(),
                None => continue,
            };
            let item = tdef.items.iter().find_map(|i| match i {
                TraitItem::FuncSig { name: n, params, ret, throws, .. } if n == name => {
                    Some((params.clone(), ret.clone(), throws.clone()))
                }
                _ => None,
            });
            if let Some((params, ret, throws)) = item {
                let tp_names: Vec<String> = tdef.type_params.iter().map(|p| p.name.clone()).collect();
                self.validate_trait_item_params(&params, &tp_names, span)?;
                // drop the receiver (self) — the caller-facing signature
                let param_types = self
                    .trait_item_params(&tdef, trait_args, tp, &params)
                    .into_iter()
                    .skip(1)
                    .collect::<Vec<_>>();
                self.check_trait_item_throws(&tdef, trait_args, tp, &throws, &format!("call to method `{}`", name), span)?;
                let ret_t = self.trait_item_ret(&tdef, trait_args, tp, &ret);
                self.validate_ret(&ret_t, span)?;
                return Ok(Some(Type::Function(param_types, Box::new(unwrap_qualifier(&ret_t)))));
            }
        }
        let names: Vec<String> = bounds.iter().map(|(n, _)| n.clone()).collect();
        Err(self.err(
            format!(
                "`{}` has no method `{}` (bounds: {})",
                tp,
                name,
                names.join(", ")
            ),
            span,
        ))
    }

    /// The errors a trait item declares, at a call through a bound: each is
    /// declared or caught where the call is, as a class method's.
    fn check_trait_item_throws(&mut self, tdef: &HirTrait, trait_args: &[Type], tp: &str, throws: &[TypeExpr], what: &str, span: Span) -> CResult<()> {
        for t in throws {
            let t = self.trait_item_ret(tdef, trait_args, tp, &Some(t.clone()));
            self.check_error_context(&t, what, span)?;
        }
        Ok(())
    }

    /// The parameter types of a trait item, with `Self` := the bounded type
    /// param and the trait's type params := the bound's type arguments
    /// (defaulting to `Self`). The receiver (`self`) is included.
    fn trait_item_params(
        &self,
        tdef: &HirTrait,
        trait_args: &[Type],
        tp: &str,
        params: &[Param],
    ) -> Vec<Type> {
        let mut tp_names: Vec<String> = tdef.type_params.iter().map(|p| p.name.clone()).collect();
        tp_names.push("Self".to_string());
        let mut mapping: HashMap<String, Type> = HashMap::new();
        mapping.insert("Self".to_string(), Type::TypeParam(tp.to_string()));
        for (i, p) in tdef.type_params.iter().enumerate() {
            let arg = trait_args
                .get(i)
                .cloned()
                .unwrap_or_else(|| Type::TypeParam(tp.to_string()));
            mapping.insert(p.name.clone(), arg);
        }
        params
            .iter()
            .map(|p| {
                let t = match &p.kind {
                    ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn => {
                        Type::TypeParam(tp.to_string())
                    }
                    ParamKind::Normal { ty, .. } => ty
                        .as_ref()
                        .map(|t| self.resolve_type(t, &tp_names))
                        .unwrap_or(Type::Any),
                };
                unwrap_qualifier(&self.substitute(&t, &mapping))
            })
            .collect()
    }

    /// Validate a trait item's parameter types (dict/set keys must be
    /// `Hash + Eq`).
    fn validate_trait_item_params(&self, params: &[Param], tp_names: &[String], span: Span) -> CResult<()> {
        for p in params {
            if let ParamKind::Normal { ty: Some(t), .. } = &p.kind {
                let resolved = self.resolve_type(t, tp_names);
                self.validate_type(&resolved, span)?;
            }
        }
        Ok(())
    }

    /// The return type of a trait item, resolved like the parameters.
    fn trait_item_ret(
        &self,
        tdef: &HirTrait,
        trait_args: &[Type],
        tp: &str,
        ret: &Option<TypeExpr>,
    ) -> Type {
        let mut tp_names: Vec<String> = tdef.type_params.iter().map(|p| p.name.clone()).collect();
        tp_names.push("Self".to_string());
        let mut mapping: HashMap<String, Type> = HashMap::new();
        mapping.insert("Self".to_string(), Type::TypeParam(tp.to_string()));
        for (i, p) in tdef.type_params.iter().enumerate() {
            let arg = trait_args
                .get(i)
                .cloned()
                .unwrap_or_else(|| Type::TypeParam(tp.to_string()));
            mapping.insert(p.name.clone(), arg);
        }
        match ret {
            Some(t) => self.substitute(&self.resolve_type(t, &tp_names), &mapping),
            None => Type::Any,
        }
    }

    /// Instantiate a method signature for a call, recording its trait
    /// bounds as pending (checked after the call's arguments are unified).
    fn instantiate_method_sig(&mut self, sig: &MethodSig) -> Type {
        self.instantiate_method_sig_with(sig).0
    }

    /// `instantiate_method_sig`, with the fresh type arguments in
    /// type-parameter order.
    fn instantiate_method_sig_with(&mut self, sig: &MethodSig) -> (Type, Vec<Type>) {
        let mapping: HashMap<String, Type> = sig
            .type_params
            .iter()
            .map(|n| (n.clone(), self.fresh_var()))
            .collect();
        for (tp, bs) in &sig.bounds {
            if let Some(t) = mapping.get(tp) {
                for (bname, _) in bs {
                    self.pending_bounds.push((t.clone(), bname.clone()));
                }
            }
        }
        let params = sig
            .params
            .iter()
            .map(|t| self.substitute(t, &mapping))
            .collect::<Vec<_>>();
        let ret = self.substitute(&sig.ret, &mapping);
        let order = sig.type_params.iter().map(|n| mapping[n].clone()).collect();
        (Type::Function(params, Box::new(ret)), order)
    }

    /// `C[T](...)` of a generic class, `f[T](x)` of a generic function:
    /// the call at the type arguments given (the missing ones take their
    /// defaults). None when `name` is neither (the caller goes on).
    fn check_explicit_type_args(
        &mut self,
        name: &str,
        index: &HirExpr,
        callee: &HirExpr,
        args: &[HirExpr],
        keywords: &[(String, HirExpr)],
        span: Span,
    ) -> CResult<Option<Type>> {
        let tps: Vec<TypeParam> = if let Some(c) = self.classes.get(name) {
            c.type_params.clone()
        } else if let Some(f) = self.functions.get(name).filter(|f| f.value_params.is_empty() && !f.type_params.is_empty()) {
            let names = f.type_params.clone();
            let ds = self.fn_type_defaults.get(name).cloned().unwrap_or_default();
            names.into_iter().map(|n| TypeParam { default: ds.iter().find(|(d, _)| *d == n).map(|(_, t)| t.clone()), name: n, bounds: vec![] }).collect()
        } else {
            return Ok(None);
        };
        let is_class = self.classes.contains_key(name);
        // a native type without a constructor (`Iterable[T]`, a parameter
        // type) is not called
        if is_class && !self.constructors.contains_key(name) {
            return Err(self.err(format!("undefined name `{}` (`{}[...]` is a type, not a constructor)", name, name), callee.span));
        }
        if tps.is_empty() {
            return Err(self.err(format!("`{0}` has no type parameters: call it `{0}(...)`", name), index.span));
        }
        // a class with value parameters is pinned by its annotation
        if is_class && !self.split_value_params(&tps).1.is_empty() {
            return Ok(None);
        }
        let written: Vec<&HirExpr> = match &index.kind {
            HirExprKind::Tuple(xs) => xs.iter().collect(),
            _ => vec![index],
        };
        let mut given = Vec::new();
        for w in written {
            let Some(te) = expr_type_expr(w) else {
                return Err(self.err(format!("`{}[...]` takes types in its brackets", name), w.span));
            };
            let t = self.resolve_type(&te, &self.annotation_params());
            if matches!(t, Type::Const(_)) {
                return Err(self.err(format!("`{}[...]` takes types in its brackets", name), w.span));
            }
            self.validate_type(&t, w.span)?;
            given.push(t);
        }
        // the defaults of the arguments not given
        let names: Vec<String> = tps.iter().map(|p| p.name.clone()).collect();
        let written_count = given.len();
        for p in tps.iter().skip(written_count) {
            let Some(d) = &p.default else { break };
            let mapping: HashMap<String, Type> = names.iter().cloned().zip(given.iter().cloned()).collect();
            let t = self.substitute(&self.resolve_type(d, &names), &mapping);
            given.push(t);
        }
        if given.len() != tps.len() || written_count > tps.len() {
            return Err(self.err(format!("`{}` takes {} type argument(s), given {}", name, tps.len(), written_count), index.span));
        }
        if !is_class {
            self.explicit_type_args = Some(given);
            let call = HirExpr { kind: HirExprKind::Call { func: Box::new(callee.clone()), args: args.to_vec(), keywords: keywords.to_vec() }, span };
            let r = self.check_expr(&call);
            self.explicit_type_args = None;
            return r.map(Some);
        }
        for (p, t) in tps.iter().zip(&given) {
            for b in &p.bounds {
                let bname = crate::check::type_expr_name(b);
                if !matches!(t, Type::TypeParam(_)) && !self.type_satisfies_bound(t, &bname) {
                    return Err(self.err(format!("type {} does not satisfy the bound `{}: {}`", self.fmt(t), p.name, bname), index.span));
                }
                self.check_impl_throws(t, &bname, index.span)?;
            }
        }
        let t = self.check_constructor(name, args, keywords, span)?;
        let want = Type::Class(name.to_string(), given);
        self.unify(&want, &t, span)?;
        Ok(Some(want))
    }

    /// Check the trait bounds recorded by method resolution (receiver
    /// resolution happens before the call's arguments are unified).
    fn check_pending_bounds(&mut self, mark: usize, span: Span) -> CResult<()> {
        let pending: Vec<(Type, String)> = self.pending_bounds.split_off(mark);
        for (t, bound) in pending {
            let t = self.resolve(&t);
            // a type argument the call left open (`var d: D = zero()` of
            // `def zero[V: Default]() -> V`): checked at the block's end
            if matches!(t, Type::Var(_)) {
                self.late_bounds.push((t, bound, span));
                continue;
            }
            if !self.type_satisfies_bound(&t, &bound) {
                return Err(self.err(
                    format!("type {} does not satisfy the bound `{}`", self.fmt(&t), bound),
                    span,
                ));
            }
            self.check_impl_throws(&t, &bound, span)?;
        }
        Ok(())
    }

    /// Check a lambda. `expected` is the calling context's expected type
    /// (spec/types.md: "Lambda parameter types are inferred from the
    /// calling context"): when it is a function type, the lambda's param
    /// variables are unified with the expected param types BEFORE the
    /// body is checked, so a body that constrains a param (`lambda x:
    /// x * 2` passed to `list[int].map`) resolves.
    /// The type of a two-branch expression: a branch that does not end
    /// takes the other's.
    fn join_branches(&mut self, items: &[(&HirExpr, Type)], span: Span, item_spans: bool) -> CResult<Type> {
        let ends: Vec<_> = items.iter().filter(|(_, t)| !matches!(t, Type::Never)).cloned().collect();
        if ends.is_empty() { Ok(Type::Never) } else { self.join(&ends, span, item_spans) }
    }

    pub(crate) fn check_lambda(
        &mut self,
        params: &[String],
        var_params: &[String],
        body: &HirExpr,
        expected: Option<&Type>,
        span: Span,
    ) -> CResult<Type> {
        // a lambda with a `var` parameter given to a builtin: the builtin
        // calls it with copies of the elements, so its writes would be lost
        if self.args_to_builtin {
            if let Some(p) = var_params.first() {
                return Err(self.err(
                    format!(
                        "this lambda takes `var {}`, and this builtin calls it with copies (its writes would be lost): write the loop, applying the body to each place (`xs[i]`)",
                        p
                    ),
                    span,
                ));
            }
        }
        // its body is its own: not a builtin's argument
        let saved = std::mem::replace(&mut self.args_to_builtin, false);
        let r = self.check_lambda_body(params, var_params, body, expected, span);
        self.args_to_builtin = saved;
        r
    }

    fn check_lambda_body(
        &mut self,
        params: &[String],
        var_params: &[String],
        body: &HirExpr,
        expected: Option<&Type>,
        span: Span,
    ) -> CResult<Type> {
        self.push_scope();
        let mut param_types = Vec::new();
        for p in params {
            let v = self.fresh_var();
            self.define_mono(p, v.clone());
            param_types.push(v);
        }
        // pre-unify the param vars with the expected function type's
        // params (before the body is checked)
        if let Some(expected) = expected {
            if let Type::Function(expected_params, _) = self.resolve(expected) {
                if expected_params.len() == param_types.len() {
                    for (v, ep) in param_types.iter().zip(expected_params.iter()) {
                        let ep = unwrap_qualifier(ep);
                        self.unify(v, &ep, span)?;
                    }
                }
            }
        }
        // a lambda is not an error boundary: its raises roll up to
        // the enclosing function — collect its inferred throws set
        for p in params {
            self.note_fn_value(p, Raises::default(), false);
        }
        let spawned = self.enter_lambda();
        self.never_ok = true;
        let body_type = super::never_as_none(&self.check_expr(body)?);
        borrow::check_lambda_body(self, body, params, var_params)?;
        self.pop_scope();
        let throws = self.leave_lambda(spawned);
        self.lambda_raises.insert(span, throws.clone());
        self.last_lambda_throws = Some(throws);
        Ok(lambda_type(params, var_params, param_types, body_type))
    }

    /// Check a `var`-bound lambda WITHOUT checking its body: the body
    /// is deferred to the end of the enclosing block, when later uses
    /// may have resolved the param types (`var dbl = lambda x: x * 2`
    /// then `xs.map(dbl)` — map's expected `fn(int) -> U` unifies the
    /// param). Returns the function type with fresh param/return vars
    /// (shared with the deferred record, so uses resolve them).
    pub(crate) fn check_lambda_deferred(
        &mut self,
        params: &[String],
        var_params: &[String],
        body: &HirExpr,
        span: Span,
    ) -> CResult<Type> {
        let mut param_types = Vec::new();
        for _ in params {
            param_types.push(self.fresh_var());
        }
        let ret = self.fresh_var();
        self.deferred_count += 1;
        self.deferred_lambdas.push(DeferredLambda {
            id: self.deferred_count,
            params: params.to_vec(),
            var_params: var_params.to_vec(),
            body: body.clone(),
            param_types: param_types.clone(),
            ret: ret.clone(),
            span,
        });
        Ok(lambda_type(params, var_params, param_types, ret))
    }

    /// Check a deferred lambda body (at the end of the enclosing block,
    /// when the param types may have been resolved by later uses).
    pub(crate) fn check_deferred_lambda(&mut self, d: DeferredLambda) -> CResult<()> {
        self.push_scope();
        for (p, v) in d.params.iter().zip(d.param_types.iter()) {
            self.define_mono(p, v.clone());
        }
        // a lambda is not an error boundary: its raises roll up to the
        // enclosing function — collect its inferred throws set
        for p in &d.params {
            self.note_fn_value(p, Raises::default(), false);
        }
        let spawned = self.enter_lambda();
        self.never_ok = true;
        let body_type = super::never_as_none(&self.check_expr(&d.body)?);
        borrow::check_lambda_body(self, &d.body, &d.params, &d.var_params)?;
        self.pop_scope();
        let throws = self.leave_lambda(spawned);
        // the parameters it was given to before
        let (mine, others) = std::mem::take(&mut self.given_later).into_iter().partition(|(id, _)| *id == d.id);
        self.given_later = others;
        let mine: Vec<(usize, GivenFn)> = mine;
        for (_, given) in &mine {
            self.check_given_raises(given, &throws)?;
        }
        self.deferred_throws.insert(d.id, throws.clone());
        self.last_lambda_throws = Some(throws);
        self.unify(&d.ret, &body_type, d.span)?;
        Ok(())
    }

    /// A lambda's body starts: what leaves it is recorded, and a raise in
    /// it is not of the work it may be an argument of (`spawn f(lambda ...)`:
    /// whether it is, for `leave_lambda`).
    fn enter_lambda(&mut self) -> bool {
        let spawned = std::mem::take(&mut self.in_spawn);
        self.lambda_throws_stack.push(LambdaThrows { throws: Vec::new(), catches: self.catch_stack.len(), spawned });
        spawned
    }

    /// The lambda's body ends: the errors that leave it.
    fn leave_lambda(&mut self, spawned: bool) -> Vec<Type> {
        self.in_spawn = spawned;
        self.lambda_throws_stack.pop().map(|l| l.throws).unwrap_or_default()
    }

    /// What calling the function an expression (just checked) names, or
    /// is, raises. A function out of a field, an element or a call has a
    /// type that does not say.
    fn raises_of(&self, e: &HirExpr) -> Raises {
        let known = |known: &[Type]| Raises { known: known.to_vec(), later: Vec::new() };
        match &e.kind {
            HirExprKind::Lambda { .. } => known(self.lambda_raises.get(&e.span).map(Vec::as_slice).unwrap_or_default()),
            HirExprKind::Cond { body, orelse, .. } => {
                let (mut a, b) = (self.raises_of(body), self.raises_of(orelse));
                a.known.extend(b.known);
                a.later.extend(b.later);
                a
            }
            HirExprKind::Name(g) | HirExprKind::Move { name: g } => {
                let depth = self.scopes.iter().rposition(|s| s.contains_key(g)).unwrap_or(0);
                if let Some(r) = self.fn_value_throws.get(&(depth, g.clone())) {
                    return r.clone();
                }
                if depth > 0 {
                    return known(self.current_fn_params.get(g).map(Vec::as_slice).unwrap_or_default());
                }
                // (an async function's call, a generator's, raises nothing:
                // its errors come out where its value is awaited, or read)
                match self.functions.get(g) {
                    Some(s) if !s.is_async && !self.generators.contains(g) => known(&s.throws),
                    _ => Raises::default(),
                }
            }
            _ => Raises::default(),
        }
    }

    /// `raises_of` the value of a binding, just checked: a deferred
    /// lambda's body is checked at the end of the block.
    pub(crate) fn bound_raises(&self, value: &HirExpr) -> Raises {
        match (&value.kind, self.deferred_lambdas.last()) {
            (HirExprKind::Lambda { .. }, Some(d)) if d.span == value.span => Raises { known: Vec::new(), later: vec![d.id] },
            _ => self.raises_of(value),
        }
    }

    /// Note what calling `name`, just bound, raises. `again`: it was bound
    /// before, and may hold either function.
    pub(crate) fn note_fn_value(&mut self, name: &str, mut raises: Raises, again: bool) {
        let depth = self.scopes.iter().rposition(|s| s.contains_key(name)).unwrap_or(0);
        let key = (depth, name.to_string());
        if again {
            if let Some(before) = self.fn_value_throws.remove(&key) {
                raises.known.extend(before.known);
                raises.later.extend(before.later);
            }
        }
        self.fn_value_throws.insert(key, raises);
    }

    /// A function given to a parameter (the `at`th, or by keyword) raises
    /// only what that parameter's type declares: nothing, for a method of
    /// the library's own types.
    fn check_given_fn(&mut self, func: &HirExpr, at: Option<usize>, key: Option<&str>, a: &HirExpr) -> CResult<()> {
        let raises = self.raises_of(a);
        if raises.known.is_empty() && raises.later.is_empty() {
            return Ok(());
        }
        let callee = match &func.kind {
            HirExprKind::Name(n) => Some(n.clone()),
            _ => self.callee_param_key(func),
        };
        let builtin = match (&func.kind, &callee) {
            (HirExprKind::Attr { value, name }, None) => self
                .expr_types
                .get(value)
                .and_then(|t| super::sigs::raise_help(&self.resolve_unq(t), name))
                .map(|help| (name.clone(), help)),
            _ => None,
        };
        let (callee, declared, help) = match (callee, builtin) {
            (_, Some((name, help))) => (name, Vec::new(), Some(help)),
            (Some(n), None) => {
                let at = at.or_else(|| self.param_names.get(&n)?.iter().position(|p| Some(p.as_str()) == key));
                let Some(Some(d)) = at.and_then(|i| self.fn_sig_param_throws.get(&n)?.get(i)) else { return Ok(()) };
                // (the library's own: `sorted(xs, key=f)` calls `__sorted_key`)
                let library = match n.as_str() {
                    "__sorted_key" => Some("sorted".to_string()),
                    "__max_key" => Some("max".to_string()),
                    "__min_key" => Some("min".to_string()),
                    _ => None,
                };
                let help = library.is_some().then_some("compute the keys first, in a `for` loop or a comprehension, which carry the error");
                (library.unwrap_or(n), d.clone(), help)
            }
            _ => return Ok(()),
        };
        let shown = match &a.kind {
            HirExprKind::Name(g) | HirExprKind::Move { name: g } => format!("`{}`", g),
            HirExprKind::Lambda { .. } => "this lambda".to_string(),
            _ => "this function".to_string(),
        };
        let given = GivenFn { shown, callee, declared, help, span: a.span };
        self.check_given_raises(&given, &raises.known)?;
        for id in raises.later {
            match self.deferred_throws.get(&id).cloned() {
                Some(ts) => self.check_given_raises(&given, &ts)?,
                None => self.given_later.push((id, given.clone())),
            }
        }
        Ok(())
    }

    fn check_given_raises(&self, given: &GivenFn, raises: &[Type]) -> CResult<()> {
        for t in raises {
            if given.declared.iter().any(|x| self.resolve(x) == self.resolve(t)) {
                continue;
            }
            let e = self.fmt(&self.resolve(t));
            let how = match given.help {
                Some(help) => format!("\n  help: {}", help),
                None => format!(" (declare it: `fn(...) throws {} -> ...`)", e),
            };
            return Err(self.err(format!("{} can raise `{}`, but `{}` takes a function that does not{}", given.shown, e, given.callee, how), given.span));
        }
        Ok(())
    }

    fn check_call(
        &mut self,
        ft: &Type,
        func: &HirExpr,
        args: &[HirExpr],
        keywords: &[(String, HirExpr)],
        span: Span,
    ) -> CResult<Type> {
        let ft = self.resolve(ft);
        match ft {
            Type::Any => {
                for a in args {
                    self.check_expr(a)?;
                }
                Ok(Type::Any)
            }
            Type::Variadic(elem, ret) => {
                for a in args {
                    let t = self.check_expr(a)?;
                    if matches!(self.resolve(&elem), Type::Any) {
                        self.refuse_method_value(a, &t)?;
                    }
                    self.unify(&elem, &t, a.span)?;
                }
                // `print`, `eprint`, `range`: arguments by position only
                if let Some((k, v)) = keywords.first() {
                    let shown = match &func.kind {
                        HirExprKind::Name(n) => format!("`{}`", n),
                        _ => "this function".to_string(),
                    };
                    return Err(self.err(
                        format!(
                            "{} takes no keyword argument (`{}=`): it writes its arguments space-separated, then a newline\n  help: build the text first (an f-string, `\"\".join(...)`) and print it, or write it through a `File`",
                            shown, k
                        ),
                        v.span,
                    ));
                }
                Ok(*ret)
            }
            Type::Function(params, ret) => {
                // (a) calling a function-typed parameter raises what its
                // type declares
                if let HirExprKind::Name(n) = &func.kind {
                    if let Some(errs) = self.current_fn_params.get(n).cloned() {
                        for t in &errs {
                            self.check_error_context(t, &format!("call to `{}`", n), span)?;
                        }
                    }
                }
                if args.len() > params.len() {
                    return Err(self.err(
                        format!("too many arguments: expected {}, got {}", params.len(), args.len()),
                        span,
                    ));
                }
                // a prelude builtin takes its arguments by position, each
                // one but an optional last
                if let HirExprKind::Name(n) = &func.kind {
                    if let Some(ps) = self.prelude_builtin_params(n) {
                        let shown = format!(
                            "{}({})",
                            n,
                            ps.iter().map(|p| p.strip_suffix('=').map_or(p.to_string(), |q| format!("{}=…", q))).collect::<Vec<_>>().join(", ")
                        );
                        if let Some((k, v)) = keywords.first() {
                            return Err(self.err(
                                format!("`{}` takes its arguments by position, not as `{}=`: {}", n, k, shown),
                                v.span,
                            ));
                        }
                        let missing: Vec<String> =
                            ps.iter().skip(args.len()).filter(|p| !p.ends_with('=')).map(|p| format!("`{}`", p)).collect();
                        if !missing.is_empty() {
                            let s = if missing.len() == 1 { "" } else { "s" };
                            return Err(self.err(format!("missing argument{} {} to `{}`: {}", s, missing.join(", "), n, shown), span));
                        }
                    }
                }
                // a builtin collection's or str's method has no default:
                // each parameter takes an argument
                if let HirExprKind::Attr { value, name } = &func.kind {
                    let recv = self.expr_types.get(value).map(|t| self.resolve(t));
                    if args.len() + keywords.len() < params.len()
                        && matches!(recv, Some(Type::Str | Type::List(_) | Type::Dict(..) | Type::Set(_)))
                        && builtin_method(recv.as_ref().unwrap(), name).is_some()
                    {
                        let help = if name == "split" && recv == Some(Type::Str) {
                            "\n  help: `split` takes its separator: `s.split(\" \")`; for runs of spaces, `[w for w in s.split(\" \") if w != \"\"]`"
                        } else {
                            ""
                        };
                        return Err(self.err(
                            format!("missing argument: `{}` expects {}, got {}{}", name, params.len(), args.len() + keywords.len(), help),
                            span,
                        ));
                    }
                }
                // `max(a, b)`, `min(a, b)`: an int and a float give a float
                if matches!(&func.kind, HirExprKind::Name(n) if n == "__max2" || n == "__min2") && args.len() == 2 && params.len() == 2 {
                    let ta = self.check_expr(&args[0])?;
                    let tb = self.check_expr(&args[1])?;
                    let j = self.join(&[(&args[0], ta), (&args[1], tb)], span, true)?;
                    self.unify(&unwrap_qualifier(&params[0]), &j, args[0].span)?;
                    self.unify(&unwrap_qualifier(&params[1]), &j, args[1].span)?;
                    return Ok(*ret);
                }
                let mut arg_types = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    let pt = unwrap_qualifier(&params[i]);
                    // a lambda arg: infer its param types from the
                    // expected param type before checking its body
                    let t = match &a.kind {
                        HirExprKind::Lambda { params, var_params, body, .. } => {
                            let t = self.check_lambda(params, var_params, body, Some(&pt), a.span)?;
                            self.expr_types.record(a, &t);
                            t
                        }
                        _ => self.check_expr(a)?,
                    };
                    self.check_given_fn(func, Some(i), None, a)?;
                    // an int argument widens to a float parameter (not
                    // to a `var float` one: the callee writes the caller's)
                    if matches!(self.resolve(&pt), Type::Any) {
                        self.refuse_method_value(a, &t)?;
                    }
                    if matches!(params[i], Type::MutRef(_)) {
                        self.unify(&pt, &t, a.span)?;
                    } else {
                        self.coerce(&pt, a, &t, a.span)?;
                    }
                    arg_types.push(t);
                }
                // `a.reshape(shape)` / `a.broadcast_to(shape)`: the rank is
                // the shape's length (an int: 1)
                if let (HirExprKind::Attr { name, .. }, [shape]) = (&func.kind, arg_types.as_slice()) {
                    if let (true, Type::Array(_, n)) = (matches!(name.as_str(), "reshape" | "broadcast_to" | "into_shape"), self.resolve(&ret)) {
                        let rank = match self.resolve(shape) {
                            Type::Tuple(ts) => {
                                for t in &ts {
                                    self.unify(&Type::Int, t, args[0].span)?;
                                }
                                ts.len() as i128
                            }
                            other => {
                                self.unify(&Type::Int, &other, args[0].span)?;
                                1
                            }
                        };
                        self.unify(&n, &Type::Const(rank), span)?;
                    }
                }
                // a keyword argument: its parameter's type, when the callee's
                // parameter names are known (a function, a method)
                let names = self.callee_param_names(func).filter(|ns| ns.len() == params.len());
                // a function value's parameters have no names: its call
                // takes its arguments by position
                if names.is_none() && !keywords.is_empty() && self.is_function_value(func) {
                    let (k, v) = &keywords[0];
                    return Err(self.err(format!("`{}=`: a function value is called with its arguments by position (its parameters' names are not part of its type)", k), v.span));
                }
                for (k, v) in keywords {
                    let t = match (&v.kind, &names) {
                        (HirExprKind::Lambda { params: lps, var_params: lvs, body, .. }, Some(ns)) if ns.contains(k) => {
                            let pt = unwrap_qualifier(&params[ns.iter().position(|n| n == k).unwrap()]);
                            let t = self.check_lambda(lps, lvs, body, Some(&pt), v.span)?;
                            self.expr_types.record(v, &t);
                            t
                        }
                        _ => self.check_expr(v)?,
                    };
                    self.check_given_fn(func, None, Some(k), v)?;
                    if let Some(ns) = &names {
                        match ns.iter().position(|n| n == k) {
                            Some(i) if i < args.len() => {
                                return Err(self.err(format!("`{}` is given twice: by position and as `{}=`", k, k), v.span));
                            }
                            Some(i) => {
                                let pt = unwrap_qualifier(&params[i]);
                                if matches!(params[i], Type::MutRef(_)) {
                                    self.unify(&pt, &t, v.span)?;
                                } else {
                                    self.coerce(&pt, v, &t, v.span)?;
                                }
                            }
                            None => {
                                return Err(self.err(format!("no parameter `{}` (the parameters: {})", k, ns.join(", ")), v.span));
                            }
                        }
                    }
                }
                // every parameter without a default takes an argument, by
                // position or by keyword
                let missing: Vec<String> = match (&names, self.callee_param_key(func).and_then(|k| self.param_defaults.get(&k))) {
                    (Some(ns), Some(ds)) if ds.len() == params.len() => (args.len()..params.len())
                        .filter(|&i| !ds[i] && !keywords.iter().any(|(k, _)| k == &ns[i]))
                        .map(|i| format!("`{}`", ns[i]))
                        .collect(),
                    // a function value, or a prelude builtin (std.io,
                    // std.csv, ...): no default, no keyword
                    _ if keywords.is_empty()
                        && args.len() < params.len()
                        && (self.is_function_value(func) || self.is_prelude_builtin(func, args.len())) =>
                    {
                        let shown = match &func.kind {
                            HirExprKind::Name(n) => format!("`{}`", n),
                            _ => "the function".to_string(),
                        };
                        return Err(self.err(format!("missing argument: {} takes {} arguments, got {}", shown, params.len(), args.len()), span));
                    }
                    _ => Vec::new(),
                };
                if !missing.is_empty() {
                    let callee = match &func.kind {
                        HirExprKind::Name(n) => n.clone(),
                        HirExprKind::Attr { name, .. } => self.callee_param_key(func).unwrap_or_else(|| name.clone()),
                        _ => "the function".to_string(),
                    };
                    let s = if missing.len() == 1 { "" } else { "s" };
                    return Err(self.err(format!("missing argument{} {} to `{}`", s, missing.join(", "), callee), span));
                }
                Ok(*ret)
            }
            Type::Type => {
                if let HirExprKind::Name(name) = &func.kind {
                    if self.constructors.contains_key(name) {
                        return self.check_constructor(name, args, keywords, span);
                    }
                }
                Err(self.err("type is not callable", span))
            }
            // an instance with a `Call` impl: `obj(args)` is `obj.__call(args)`
            Type::Class(n, _) | Type::Enum(n, _)
                if self.inherent.get(&n).map_or(false, |ms| ms.contains_key("__call")) =>
            {
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr {
                            kind: HirExprKind::Attr { value: Box::new(func.clone()), name: "__call".into() },
                            span: func.span,
                        }),
                        args: args.to_vec(),
                        keywords: keywords.to_vec(),
                    },
                    span,
                };
                self.check_expr(&call)
            }
            other => Err(self.err(
                format!("{} is not callable (a class is, with `@trait(Call) operator ()(self, ...)`)", self.fmt(&other)),
                span,
            )),
        }
    }

    /// The key of a call's callee in `param_names` and `param_defaults`:
    /// a module-level function's name (not a local binding's), a
    /// method's `Type.method`.
    fn callee_param_key(&self, func: &HirExpr) -> Option<String> {
        match &func.kind {
            HirExprKind::Name(n) => {
                let local = self.scopes.iter().skip(1).any(|s| s.contains_key(n));
                (!local && self.param_names.contains_key(n)).then(|| n.clone())
            }
            HirExprKind::Attr { value, name } => self.method_param_key(value, name),
            _ => None,
        }
    }

    /// The key of method `name` called on `value` ("Type.method"): the
    /// receiver's class or enum, seen through references and through an
    /// Arc/Rc or a lock guard (the std.sync deref `check_attr` applies,
    /// after the wrapper's own methods); a receiver of a bounded type
    /// parameter's type takes the bound trait's declaration
    /// ("Trait.method").
    fn method_param_key(&self, value: &HirExpr, name: &str) -> Option<String> {
        let mut t = self.expr_types.get(value).map(|t| self.resolve(t))?;
        loop {
            while let Type::Ref(x) | Type::MutRef(x) | Type::Own(x) = t {
                t = self.resolve(&x);
            }
            match &t {
                Type::Class(n, _) | Type::Enum(n, _) => {
                    let key = format!("{}.{}", n, name);
                    if self.param_names.contains_key(&key) {
                        return Some(key);
                    }
                }
                Type::TypeParam(tp) => {
                    return self.current_bounds.get(tp)?.iter().find_map(|(tn, _)| {
                        let key = format!("{}.{}", tn, name);
                        self.param_names.contains_key(&key).then_some(key)
                    });
                }
                _ => {}
            }
            if crate::check::sigs::builtin_method(&t, name).is_some() {
                return None;
            }
            t = self.resolve(&sync_deref(&t)?.0);
        }
    }

    /// Is a callee a function value (a local, a parameter, a module-level
    /// binding, a call's or an element's result), whose parameters have
    /// no default?
    /// A call by name of a builtin of the prelude (`read_csv`,
    /// `write_file`) with an argument count none of its runtime forms
    /// takes: a name only the outermost scope holds, with no module-level
    /// function or default table of the program's own. A builtin with an
    /// optional argument (`open(path)`, `open(path, mode)`) has a form
    /// for each count.
    fn is_prelude_builtin(&self, func: &HirExpr, nargs: usize) -> bool {
        match &func.kind {
            HirExprKind::Name(n) => {
                self.scopes.first().is_some_and(|s| s.contains_key(n))
                    && !self.is_function_value(func)
                    && !self.param_defaults.contains_key(n)
                    && crate::mir_lib::library_fn_lacks_arity(n, nargs)
            }
            _ => false,
        }
    }

    /// Is `name` std.ptr's here (no local's nor function's of the program)?
    pub(super) fn is_std_ptr(&self, name: &str) -> bool {
        self.prelude_builtin_params(name).is_some() && self.functions.contains_key(name)
    }

    /// The integer type `value` names in `value.wrapping`.
    fn wrapping_type(&self, value: &HirExpr, name: &str) -> Option<Type> {
        let HirExprKind::Name(n) = &value.kind else { return None };
        if name != "wrapping" || !matches!(self.lookup_type(n), Some(Type::Type)) {
            return None;
        }
        match crate::num::Num::from_name(n) {
            Some(k) if k.is_int() => Some(Type::Num(k)),
            None if n == "int" => Some(Type::Int),
            _ => None,
        }
    }

    /// `K.wrapping(x)`: an integer of any type (a literal too large for an
    /// int is a uint64).
    fn check_wrapping(&mut self, k: Type, func: &HirExpr, args: &[HirExpr], keywords: &[(String, HirExpr)], span: Span) -> CResult<Type> {
        let shown = self.fmt(&k);
        let [x] = args else {
            return Err(self.err(format!("`{0}.wrapping` takes one argument, the integer whose low bits it gives: `{0}.wrapping(x)`", shown), span));
        };
        if let Some((_, v)) = keywords.first() {
            return Err(self.err(format!("`{0}.wrapping` takes its argument by place: `{0}.wrapping(x)`", shown), v.span));
        }
        let t = self.check_expr(x)?;
        if matches!(x.kind, HirExprKind::Int(v) if v > i64::MAX as i128) {
            self.adapt_literal(&t, &Type::Num(crate::num::Num::U64));
        }
        let t = self.resolve(&t);
        if !matches!(t, Type::Int) && !matches!(t, Type::Num(n) if n.is_int()) {
            return Err(self.err(format!("`{}.wrapping` takes an integer, not {}", shown, self.fmt(&t)), x.span));
        }
        self.expr_types.record(func, &Type::Function(vec![t], Box::new(k.clone())));
        Ok(k)
    }

    /// Is an argument a uint64 (a literal no int holds is one)? A look at
    /// its type: the call checks the argument.
    fn is_uint64(&mut self, e: &HirExpr) -> CResult<bool> {
        if let HirExprKind::Int(v) = &e.kind {
            return Ok(*v > i64::MAX as i128);
        }
        let saved = std::mem::take(&mut self.expr_types);
        let t = self.check_expr(e);
        self.expr_types = saved;
        let t = t?;
        Ok(matches!(self.resolve(&t), Type::Num(crate::num::Num::U64)))
    }

    /// `ptr_of(TABLE)` (std.ptr): the address of a binding of the module's
    /// top level, of a type whose values are laid out as data. That its
    /// value is a constant one is the MIR's to see (codegen::table_addresses).
    fn check_ptr_of(&mut self, expr: &HirExpr, func: &HirExpr, args: &[HirExpr], keywords: &[(String, HirExpr)]) -> CResult<Type> {
        let given = self.explicit_type_args.take();
        if self.in_unsafe == 0 {
            return Err(self.err("`ptr_of` works on raw memory: call it inside an `unsafe` block".to_string(), expr.span));
        }
        let ([table], []) = (args, keywords) else {
            return Err(self.err("`ptr_of` takes one argument, a constant table's name: `ptr_of(TABLE)`".to_string(), expr.span));
        };
        let HirExprKind::Name(n) = &table.kind else {
            return Err(self.err("`ptr_of` takes the name of a constant table of a module, not another expression: `ptr_of(TABLE)`".to_string(), table.span));
        };
        let shown = crate::interp::shown_name(n).to_string();
        let t = self.check_expr(table)?;
        let local = self.scopes.iter().skip(1).any(|s| s.contains_key(n));
        if local || !self.imm_globals.contains_key(n) {
            let what = if !local && self.var_globals.contains(n) { "a `var`, whose value changes while the program runs" } else { "no binding of a module's top level" };
            return Err(self.err(format!("`ptr_of({0})`: `{0}` is {1}\n  help: `ptr_of` gives the address of a module's constant table (`{0} = [1, 2, 3]`, `{0} = \"text\"`)", shown, what), table.span));
        }
        let elem = match self.resolve(&t) {
            Type::Str => Type::Num(crate::num::Num::U8),
            Type::List(e) => match self.resolve(&e) {
                e @ (Type::Int | Type::Float | Type::Bool | Type::Char) => e,
                Type::Num(k) if !matches!(k, crate::num::Num::F16 | crate::num::Num::BF16) => Type::Num(k),
                Type::Var(_) => return Err(self.err(format!("the element type of `{0}` is not known: annotate it (`{0}: list[int] = []`)", shown), table.span)),
                e => return Err(self.err(format!("`ptr_of({0})`: a list of {1} is no table in memory: its elements are int, float, bool, char, float32 or an integer of a fixed width", shown, self.fmt(&e)), table.span)),
            },
            t => return Err(self.err(format!("`ptr_of({0})`: `{0}` is of type {1}, not a list or a str", shown, self.fmt(&t)), table.span)),
        };
        if let Some(g) = given.and_then(|g| g.into_iter().next()) {
            self.unify(&elem, &g, expr.span)?;
        }
        let ret = Type::Ptr(Box::new(elem));
        self.expr_types.table_ptrs.insert(expr.span);
        self.expr_types.record(func, &Type::Function(vec![t], Box::new(ret.clone())));
        Ok(ret)
    }

    /// `static_alloc(n, align = N)` (std.ptr): the whole value of a
    /// binding of the module's top level. The values of n and align, and
    /// T, are checked as the program is lowered (codegen::static_regions).
    fn check_static_alloc(&mut self, expr: &HirExpr, func: &HirExpr, args: &[HirExpr], keywords: &[(String, HirExpr)]) -> CResult<Type> {
        let given = self.explicit_type_args.take();
        if !self.static_sites.contains(&expr.span) {
            return Err(self.err(
                "`static_alloc` makes memory that is part of the program: it is the whole value of a binding at the module's top level (`NAME: ptr[T] = static_alloc(n)`)\n  help: `alloc(n)`, inside `unsafe`, makes memory while the program runs".to_string(),
                expr.span,
            ));
        }
        if let Some((k, v)) = keywords.iter().find(|(k, _)| k != "align") {
            return Err(self.err(format!("`static_alloc` has no parameter to name `{}`: static_alloc(n, align = N)", k), v.span));
        }
        if args.is_empty() || args.len() + keywords.len() > 2 {
            return Err(self.err("`static_alloc` takes a number of values, and the alignment it may ask for: static_alloc(n, align = N)".to_string(), expr.span));
        }
        for a in args.iter().chain(keywords.iter().map(|(_, a)| a)) {
            let t = self.check_expr(a)?;
            self.unify(&Type::Int, &t, a.span)?;
        }
        // `static_alloc[T](n)`: the type argument given
        let elem = given.and_then(|g| g.into_iter().next()).unwrap_or_else(|| self.fresh_var());
        let ret = Type::Ptr(Box::new(elem.clone()));
        self.expr_types.record(func, &Type::Function(vec![Type::Int; args.len() + keywords.len()], Box::new(ret.clone())));
        self.expr_types.record_values(expr, vec![elem]);
        Ok(ret)
    }

    /// The parameters of a call by name of a prelude builtin
    /// (`format`, `listen_unix`): a name no local, no function of the
    /// program's own and no default table holds.
    fn prelude_builtin_params(&self, n: &str) -> Option<&'static [&'static str]> {
        let shadowed = self.scopes.iter().skip(1).any(|s| s.contains_key(n))
            || self.param_names.contains_key(n)
            || self.param_defaults.contains_key(n);
        if shadowed {
            return None;
        }
        crate::stdlib::builtin_params(n)
    }

    fn is_function_value(&self, func: &HirExpr) -> bool {
        match &func.kind {
            HirExprKind::Name(n) => {
                self.scopes.iter().skip(1).any(|s| s.contains_key(n)) || self.imm_globals.contains_key(n) || self.var_globals.contains(n)
            }
            HirExprKind::Call { .. } | HirExprKind::Index { .. } | HirExprKind::Lambda { .. } => true,
            _ => false,
        }
    }

    /// The parameter names of a call's callee: a module-level function
    /// by name (not a local binding), a method by its receiver's type.
    fn callee_param_names(&self, func: &HirExpr) -> Option<Vec<String>> {
        match &func.kind {
            HirExprKind::Name(n) => {
                let local = self.scopes.iter().skip(1).any(|s| s.contains_key(n));
                if local {
                    return None;
                }
                self.param_names.get(n).cloned()
            }
            HirExprKind::Attr { value, name } => self.param_names.get(&self.method_param_key(value, name)?).cloned(),
            _ => None,
        }
    }

    fn check_constructor(
        &mut self,
        name: &str,
        args: &[HirExpr],
        keywords: &[(String, HirExpr)],
        span: Span,
    ) -> CResult<Type> {
        let Some(kind) = self.constructors.get(name).cloned() else {
            return Err(self.err(format!("undefined name `{}` (`{}` is a type, not a constructor)", name, name), span));
        };
        // std.gpu's cooperative matrices exist only inside a @kernel body
        if matches!(
            kind,
            ConstructorKind::CoopMatZero | ConstructorKind::CoopLoad | ConstructorKind::CoopStore | ConstructorKind::CoopMulAdd
        ) && self.in_kernel == 0
        {
            return Err(self.err(format!("`{}` is only allowed inside a @kernel body", name), span));
        }
        let mut arg_types = Vec::new();
        for a in args {
            arg_types.push(self.check_expr(a)?);
        }
        match kind {
            // coop_mat(): the zero matrix; its CoopMat[M, N, T, Role] type
            // comes from the expected type (the annotation)
            ConstructorKind::CoopMatZero => {
                if !arg_types.is_empty() {
                    return Err(self.err("coop_mat() takes no arguments: its type comes from the annotation (`var m: CoopMat[16, 16, float16, C] = coop_mat()`)", span));
                }
                Ok(Type::Class(
                    "CoopMat".into(),
                    vec![self.fresh_var(), self.fresh_var(), self.fresh_var(), self.fresh_var()],
                ))
            }
            // coop_load(buf, offset, stride) / coop_load_t (the transpose):
            // a CoopMat[M, N, T, Role] read from a GpuBuffer[T]; M, N and
            // Role from the expected type, T from the buffer's element
            ConstructorKind::CoopLoad => {
                let [buf, off, stride] = arg_types.as_slice() else {
                    return Err(self.err(format!("{}(buf, offset, stride) takes a GpuBuffer and two ints", name), span));
                };
                let elem = match self.resolve_unq(buf) {
                    Type::Class(n, args) if n == "GpuBuffer" && args.len() == 1 => args[0].clone(),
                    Type::Class(n, args) if n == "Workgroup" && args.len() == 2 => args[0].clone(),
                    other => {
                        return Err(self.err(format!("{}'s first argument is a GpuBuffer or a Workgroup array, not `{}`", name, self.fmt(&other)), span))
                    }
                };
                self.unify(&Type::Int, off, args[1].span)?;
                self.unify(&Type::Int, stride, args[2].span)?;
                Ok(Type::Class(
                    "CoopMat".into(),
                    vec![self.fresh_var(), self.fresh_var(), elem, self.fresh_var()],
                ))
            }
            // coop_store(buf, offset, stride, m): write m back
            ConstructorKind::CoopStore => {
                let [buf, off, stride, m] = arg_types.as_slice() else {
                    return Err(self.err("coop_store(buf, offset, stride, m) takes a GpuBuffer, two ints and a CoopMat", span));
                };
                let elem = match self.resolve_unq(buf) {
                    Type::Class(n, args) if n == "GpuBuffer" && args.len() == 1 => args[0].clone(),
                    Type::Class(n, args) if n == "Workgroup" && args.len() == 2 => args[0].clone(),
                    other => {
                        return Err(self.err(format!("coop_store's first argument is a GpuBuffer or a Workgroup array, not `{}`", self.fmt(&other)), span))
                    }
                };
                self.unify(&Type::Int, off, args[1].span)?;
                self.unify(&Type::Int, stride, args[2].span)?;
                match self.resolve_unq(m) {
                    Type::Class(n, cargs) if n == "CoopMat" && cargs.len() == 4 => {
                        self.unify(&cargs[2], &elem, args[3].span)?;
                    }
                    other => {
                        return Err(self.err(format!("coop_store's matrix is a CoopMat, not `{}`", self.fmt(&other)), span))
                    }
                };
                Ok(Type::None)
            }
            // coop_mul_add(a, b, c): c + a * b; a: CoopMat[M, K, T, A], b:
            // CoopMat[K, N, T, B], c and the result CoopMat[M, N, T, C]
            ConstructorKind::CoopMulAdd => {
                let [a, b, c] = arg_types.as_slice() else {
                    return Err(self.err("coop_mul_add(a, b, c) takes three CoopMats", span));
                };
                let cm = |t: &Type, span: Span| -> CResult<Vec<Type>> {
                    match self.resolve_unq(t) {
                        Type::Class(n, args) if n == "CoopMat" && args.len() == 4 => Ok(args.clone()),
                        other => Err(self.err(format!("coop_mul_add's arguments are CoopMats, not `{}`", self.fmt(&other)), span)),
                    }
                };
                let ma = cm(a, args[0].span)?;
                let mb = cm(b, args[1].span)?;
                let mc = cm(c, args[2].span)?;
                // a: [M, K, T, A], b: [K, N, T, B], c: [M, N, T, C]
                self.unify(&ma[0], &mc[0], span)?; // M
                self.unify(&ma[1], &mb[0], span)?; // K
                self.unify(&ma[2], &mb[2], span)?; // T
                self.unify(&ma[2], &mc[2], span)?;
                self.unify(&mb[1], &mc[1], span)?; // N
                self.unify(&Type::Const(0), &ma[3], span)?; // role A
                self.unify(&Type::Const(1), &mb[3], span)?; // role B
                self.unify(&Type::Const(2), &mc[3], span)?; // role C
                Ok(Type::Class("CoopMat".into(), mc))
            }
            // `list(it)` / `set(it)`: the elements of one iterable (a set
            // deduplicates); `list()` / `set()`: empty
            ConstructorKind::List | ConstructorKind::Set => {
                let elem = match arg_types.as_slice() {
                    [] => self.fresh_var(),
                    [t] => {
                        self.iter_quiet(t, args[0].span)?;
                        self.iter_elem(t, args[0].span)?
                    }
                    _ => {
                        let (open, close) = if kind == ConstructorKind::List { ("[", "]") } else { ("{", "}") };
                        return Err(self.err(
                            format!("{}(...) takes one iterable: write {}a, b, c{} for a {} of values", name, open, close, name),
                            span,
                        ));
                    }
                };
                Ok(if kind == ConstructorKind::List { Type::List(Box::new(elem)) } else { Type::Set(Box::new(elem)) })
            }
            ConstructorKind::Dict => Ok(Type::Dict(Box::new(self.fresh_var()), Box::new(self.fresh_var()))),
            // simd(x): x in every lane; simd(xs): the lanes of a list (its
            // length checked at run time); the lane count from the
            // expected type
            ConstructorKind::Simd => {
                let [t] = arg_types.as_slice() else {
                    return Err(self.err("simd() takes 1 argument: a lane value, or a list of the lanes", span));
                };
                let lane = match self.resolve(t) {
                    Type::List(x) => (*x).clone(),
                    _ => t.clone(),
                };
                let st = Type::Simd(Box::new(lane), Box::new(self.fresh_var()));
                Ok(st)
            }
            // ndarray(xs): the elements of a list nested once per dimension
            // (the depth is the rank), or of a range (int, rank 1);
            // ndarray(shape, fill): shape an int or a tuple of ints (its
            // length is the rank), every element `fill`
            ConstructorKind::Array => match arg_types.as_slice() {
                [t] => {
                    if matches!(self.resolve(t), Type::Class(ref n, _) if n == "range") {
                        return Ok(Type::Array(Box::new(Type::Int), Box::new(Type::Const(1))));
                    }
                    let mut depth = 0;
                    let mut elem = self.resolve_raw(t);
                    while let Type::List(x) = elem {
                        depth += 1;
                        elem = self.resolve_raw(&x);
                    }
                    if depth == 0 {
                        return Err(self.err(
                            "ndarray(xs) takes a list (nested once per dimension) or a range; ndarray(shape, fill) a filled array",
                            span,
                        ));
                    }
                    Ok(Type::Array(Box::new(elem), Box::new(Type::Const(depth))))
                }
                [shape, fill] => {
                    let rank = match self.resolve(shape) {
                        Type::Tuple(ts) => {
                            for t in &ts {
                                self.unify(&Type::Int, t, args[0].span)?;
                            }
                            ts.len() as i128
                        }
                        _ => {
                            self.unify(&Type::Int, shape, args[0].span)?;
                            1
                        }
                    };
                    Ok(Type::Array(Box::new(fill.clone()), Box::new(Type::Const(rank))))
                }
                _ => Err(self.err("ndarray() takes a list or a range, or a shape and a fill value", span)),
            },
            // `int(x)` .. `str(x)` take one argument; with none they are
            // Python's empty value (src/hir.rs gives it them)
            ConstructorKind::Int | ConstructorKind::Float | ConstructorKind::Str | ConstructorKind::Bool if arg_types.len() > 1 => {
                let empty = match kind {
                    ConstructorKind::Int => "0",
                    ConstructorKind::Float => "0.0",
                    ConstructorKind::Bool => "false",
                    _ => "\"\"",
                };
                Err(self.err(format!("{}(...) takes one argument, the value to convert, or none (`{}()` is {})", name, name, empty), span))
            }
            ConstructorKind::Int => Ok(Type::Int),
            ConstructorKind::Float => Ok(Type::Float),
            // `uint8(x)`, `float32(x)`: from any number (checked: a value
            // out of range panics); a literal argument is the type's own
            ConstructorKind::Num(k) => {
                let [t] = arg_types.as_slice() else {
                    return Err(self.err(format!("{}() takes 1 argument, the number to convert (its zero is `{}(0)`)", k.name(), k.name()), span));
                };
                let target = Type::Num(k);
                // a literal argument takes the target type (`uint8(255)`
                // fits it); a name's literal type stays its own: `uint8(X)`
                // converts X, it does not make X a uint8 everywhere
                let mut names = false;
                crate::hir::walk_expr(&args[0], &mut |x| {
                    if matches!(x.kind, HirExprKind::Name(_)) {
                        names = true;
                    }
                });
                if let (Some(is_float), false) = (self.unpinned_literal(t), names) {
                    if !(is_float && k.is_int()) {
                        self.adapt_literal(t, &target);
                    }
                }
                match self.resolve(t) {
                    Type::Int | Type::Float | Type::Num(_) | Type::Bool | Type::Any => Ok(target),
                    other => Err(self.err(format!("cannot convert {} to {}", self.fmt(&other), k.name()), span)),
                }
            }
            ConstructorKind::Str => Ok(Type::Str),
            ConstructorKind::Char => {
                // char(x): char → char, str → char (length checked at
                // runtime), int → char (code point)
                match arg_types.first() {
                    Some(t) => {
                        let t = self.resolve(t);
                        match t {
                            Type::Char | Type::Str | Type::Int | Type::Any => Ok(Type::Char),
                            other => Err(self.err(
                                format!("cannot convert {} to char", self.fmt(&other)),
                                span,
                            )),
                        }
                    }
                    None => Err(self.err("char() takes 1 argument, a 1-character str or a code point (`char(65)` is 'A')", span)),
                }
            }
            ConstructorKind::Bool => Ok(Type::Bool),
            ConstructorKind::Type => Ok(Type::Type),
            ConstructorKind::Some => Ok(Type::Option(Box::new(
                arg_types.into_iter().next().unwrap_or(Type::Any),
            ))),
            ConstructorKind::None => Ok(Type::Option(Box::new(Type::Any))),
            ConstructorKind::Ok => Ok(Type::Result(
                Box::new(arg_types.into_iter().next().unwrap_or(Type::Any)),
                Box::new(Type::Any),
            )),
            ConstructorKind::Err => Ok(Type::Result(
                Box::new(Type::Any),
                Box::new(arg_types.into_iter().next().unwrap_or(Type::Any)),
            )),
            ConstructorKind::Arc => Ok(Type::Class(
                "Arc".into(),
                vec![arg_types.into_iter().next().unwrap_or(Type::Any)],
            )),
            ConstructorKind::Mutex => Ok(Type::Class(
                "Mutex".into(),
                vec![arg_types.into_iter().next().unwrap_or(Type::Any)],
            )),
            ConstructorKind::Rc => Ok(Type::Class(
                "Rc".into(),
                vec![arg_types.into_iter().next().unwrap_or(Type::Any)],
            )),
            ConstructorKind::RwLock => Ok(Type::Class(
                "RwLock".into(),
                vec![arg_types.into_iter().next().unwrap_or(Type::Any)],
            )),
            // `Channel(capacity)`: the item type from the context;
            // `Atomic(x)`: an int
            ConstructorKind::Channel | ConstructorKind::Atomic => {
                let [t] = arg_types.as_slice() else {
                    return Err(self.err(format!("{}() takes 1 argument", name), span));
                };
                self.unify(t, &Type::Int, args[0].span)?;
                Ok(if kind == ConstructorKind::Channel {
                    Type::Class("Channel".into(), vec![self.fresh_var()])
                } else {
                    Type::Class("Atomic".into(), vec![])
                })
            }
            ConstructorKind::ErrorType => Ok(Type::Error(name.to_string())),
            ConstructorKind::Class if self.is_layout_class(name) => Err(self.err(
                format!("a `@c_layout` class is memory, not a value to make: `alloc(1)` or `static_alloc(1)` give a `ptr[{}]`, whose fields are written in place", name),
                span,
            )),
            ConstructorKind::Class => {
                let def = self
                    .classes
                    .get(name)
                    .cloned()
                    .ok_or_else(|| self.err(format!("unknown class `{}`", name), span))?;
                // outside the class's module, private fields are not
                // constructor arguments
                let outside = !self.is_internal_file(span.file) && self.class_files.get(name).copied().unwrap_or(span.file) != span.file;
                let public_count = def.fields.iter().filter(|f| !f.private).count();
                let ctor_help = self
                    .class_ctors
                    .get(name)
                    .filter(|c| !c.is_empty())
                    .map(|cs| cs.iter().map(|(n, s)| format!("{} ({}:{})", n, s.file, s.line)).collect::<Vec<_>>().join(", "))
                    .map(|list| format!("\n  help: construct `{}` with: {}", name, list))
                    .unwrap_or_default();
                let private_err = |field: &str, fspan: Span| {
                    crate::check::TypeError {
                        message: format!("field `{}` of `{}` is private (defined in another module){}", field, name, ctor_help),
                        span: fspan,
                    }
                };
                // the arguments in field order: positional first, then by
                // field name (`Vec2(y = 2.0, x = 1.0)`)
                if arg_types.len() > def.fields.len() {
                    return Err(self.err(
                        format!("`{}` has {} fields, given {} arguments", name, def.fields.len(), arg_types.len()),
                        span,
                    ));
                }
                if outside && arg_types.len() > public_count {
                    let f = &def.fields[public_count];
                    return Err(private_err(&f.name, f.span));
                }
                let mut slots: Vec<Option<Type>> = def.fields.iter().map(|_| None).collect();
                let mut slot_exprs: Vec<Option<&HirExpr>> = def.fields.iter().map(|_| None).collect();
                for (i, t) in arg_types.into_iter().enumerate() {
                    slots[i] = Some(t);
                    slot_exprs[i] = Some(&args[i]);
                }
                for (k, v) in keywords {
                    let Some(i) = def.fields.iter().position(|f| &f.name == k) else {
                        return Err(self.err(format!("`{}` has no field `{}`", name, k), v.span));
                    };
                    if outside && def.fields[i].private {
                        return Err(private_err(k, def.fields[i].span));
                    }
                    if slots[i].is_some() {
                        return Err(self.err(format!("field `{}` of `{}` is given twice", k, name), v.span));
                    }
                    slots[i] = Some(self.check_expr(v)?);
                    slot_exprs[i] = Some(v);
                }
                let mut arg_types = Vec::new();
                for (f, t) in def.fields.iter().zip(slots) {
                    match t {
                        Some(t) => arg_types.push(t),
                        None => {
                            if f.default.is_some() {
                                // omitted: the default (checked at the class)
                                let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                                arg_types.push(self.resolve_type(&f.ty, &tp_names));
                            } else {
                                return Err(self.err(format!("missing field `{}` in `{}(...)`", f.name, name), span));
                            }
                        }
                    }
                }
                let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                // each type parameter a fresh variable the fields pin (a
                // value parameter's is pinned by the expected type:
                // `var m: Matrix[2, 3] = Matrix(cells)`)
                let mut mapping: HashMap<String, Type> = HashMap::new();
                for p in &def.type_params {
                    let v = self.fresh_var();
                    mapping.insert(p.name.clone(), v);
                }
                let ds: Vec<(String, TypeExpr)> = def.type_params.iter().filter_map(|p| p.default.clone().map(|d| (p.name.clone(), d))).collect();
                self.note_type_defaults(&ds, &tp_names, &mapping);
                for ((f, t), e) in def.fields.iter().zip(arg_types.iter()).zip(slot_exprs.iter()) {
                    let ft = self.substitute(&self.resolve_type(&f.ty, &tp_names), &mapping);
                    // an int argument widens to a float field
                    match e {
                        Some(e) => self.coerce(&ft, e, t, span)?,
                        None => self.unify(&ft, t, span)?,
                    };
                }
                // a type argument without a default that nothing here
                // fixed: the module must (`var g: G[int] = G({})`); a
                // value parameter is not a type
                let (tps, _) = self.split_value_params(&def.type_params);
                let open: Vec<(String, bool)> = tps.iter().map(|p| (p.name.clone(), p.default.is_some())).collect();
                self.note_open_type_args(name, &open, &mapping, None, span);
                let type_args: Vec<Type> = def
                    .type_params
                    .iter()
                    .map(|p| mapping.get(&p.name).cloned().unwrap_or(Type::Any))
                    .collect();
                Ok(Type::Class(name.to_string(), type_args))
            }
            ConstructorKind::Variant => {
                // find the enum that owns this variant (clone to release the borrow)
                let found = self.enums.iter().find_map(|(enum_name, e)| {
                    e.variants
                        .iter()
                        .find(|v| v.name == name)
                        .map(|v| (enum_name.clone(), e.clone(), v.clone()))
                });
                match found {
                    Some((enum_name, e, v)) => {
                        // the enum's type parameters are fresh variables the
                        // payloads' arguments determine
                        let tp_names: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
                        let type_args: Vec<Type> = tp_names.iter().map(|_| self.fresh_var()).collect();
                        let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(type_args.iter().cloned()).collect();
                        let ds: Vec<(String, TypeExpr)> = e.type_params.iter().filter_map(|p| p.default.clone().map(|d| (p.name.clone(), d))).collect();
                        self.note_type_defaults(&ds, &tp_names, &mapping);
                        for ((payload_t, t), a) in v.payload.iter().zip(arg_types.iter()).zip(args.iter()) {
                            let pt = self.substitute(&self.resolve_type(payload_t, &tp_names), &mapping);
                            self.coerce(&pt, a, t, span)?;
                        }
                        Ok(Type::Enum(enum_name, type_args))
                    }
                    None => Err(self.err(format!("unknown variant `{}`", name), span)),
                }
            }
        }
    }

    /// Is this span in compiler-generated or runtime-library code (file ids
    /// near usize::MAX)? That code is trusted: it may touch private fields
    /// (the generated Display/clone bodies read every field).
    pub(crate) fn is_internal_file(&self, file: usize) -> bool {
        crate::lexer::is_internal_file(file)
    }

    fn check_attr(&mut self, vt: &Type, name: &str, span: Span) -> CResult<Type> {
        let vt = self.resolve_unq(vt);
        // a GPU buffer's copies through a raw pointer: only inside `unsafe`
        if matches!(&vt, Type::Class(n, _) if n == "GpuBuffer") && matches!(name, "read_into" | "write_from" | "read_range_into" | "write_range_from") && self.in_unsafe == 0 {
            return Err(self.err(format!("`{}` works on raw memory: call it inside an `unsafe` block", name), span));
        }
        if let Some((_, t, _)) = self.layouts.class(&vt).and_then(|l| l.fields.iter().find(|(n, ..)| n == name)) {
            return Ok(t.clone());
        }
        // class field
        if let Type::Class(sname, args) = &vt {
            if let Some(def) = self.classes.get(sname) {
                if let Some(f) = def.fields.iter().find(|f| &f.name == name) {
                    if f.private && !self.is_internal_file(span.file) && self.class_files.get(sname).copied().unwrap_or(span.file) != span.file {
                        return Err(self.err(
                            format!("field `{}` of `{}` is private (defined in another module)", name, sname),
                            span,
                        ));
                    }
                    let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                    let mapping: HashMap<String, Type> = def
                        .type_params
                        .iter()
                        .map(|p| p.name.clone())
                        .zip(args.iter().cloned())
                        .collect();
                    return Ok(self.substitute(&self.resolve_type(&f.ty, &tp_names), &mapping));
                }
            }
        }
        // method on a type parameter: resolve through the trait bounds
        if let Type::TypeParam(tp) = &vt {
            if let Some(t) = self.resolve_bound_method(tp, name, span)? {
                return Ok(t);
            }
        }
        // builtin methods
        if let Some(sig) = crate::check::sigs::builtin_method_n(&vt, name, self.method_arity) {
            if let (Type::List(e), Some(bname)) = (&vt, match name {
                "sort" => Some("Ord"),
                "contains" => Some("Eq"),
                _ => None,
            }) {
                self.check_quiet_compare(e, bname, span)?;
            }
            // std.ptr's memory operations: only inside `unsafe`
            if matches!(vt, Type::Ptr(_)) && matches!(name, "resize" | "free" | "offset" | "prefetch" | "addr" | "take" | "to_str" | "to_bytes" | "parse_float" | "meta" | "data" | "set_data" | "read_volatile" | "write_volatile") && self.in_unsafe == 0 {
                return Err(self.err(format!("`{}` works on raw memory: call it inside an `unsafe` block", name), span));
            }
            // a pointer's method is called where it is written, with each of
            // its arguments (none is optional); a keyword argument is the
            // call's to refuse
            if matches!(vt, Type::Ptr(_)) {
                let takes = sig.params.len();
                let form = match (name, takes) {
                    ("offset" | "resize" | "to_str" | "to_bytes", _) => "n",
                    ("parse_float", _) => "i, j",
                    (_, 0) => "",
                    (_, 1) => "i",
                    _ => "i, v",
                };
                let volatile = matches!(name, "read_volatile" | "write_volatile");
                match self.method_arity {
                    None => return Err(self.err(format!("`{0}` is a method, not a value: call it, `p.{0}({1})`", name, form), span)),
                    Some(n) if n != takes && (volatile || !self.call_keywords) => {
                        return Err(self.err(format!("`{0}` takes {1} argument{2}, got {3}: `p.{0}({4})`", name, takes, if takes == 1 { "" } else { "s" }, n, form), span))
                    }
                    _ => {}
                }
            }
            // (a type parameter's element: at each instance, src/mir.rs)
            if let (Type::Ptr(t), "read_volatile" | "write_volatile") = (&vt, name) {
                if self.is_layout(t) {
                    return Err(self.err(
                        format!(
                            "`{0}` is one access of 1, 2, 4 or 8 bytes: a field's, not a whole `{1}`'s\n  help: `var f: ptr[uint32] = ptr_at(p.addr() + offset_of({1}, \"field\"))`, then `f.{0}(...)`",
                            name,
                            self.fmt(t)
                        ),
                        span,
                    ));
                }
                let t = self.resolve_deep(t);
                if !matches!(t, Type::TypeParam(_) | Type::Var(_) | Type::Any) {
                    if let Some(why) = crate::check::volatile_refusal(name, &t) {
                        return Err(self.err(why, span));
                    }
                }
            }
            let sig = sig.clone();
            return Ok(self.instantiate_method_sig(&sig));
        }
        // std.sync deref: an Arc/Rc or a lock guard sees the inner
        // value's fields and methods; a mutating method needs a mutable
        // path (a Mutex guard or a write guard — not an Arc, not a read
        // guard)
        if let Some((inner, mutable)) = sync_deref(&vt) {
            if !mutable {
                if let Some(sig) = self.method_sig_of(&inner, name) {
                    if matches!(sig.receiver, ReceiverKind::Mut) {
                        return Err(self.err(
                            format!(
                                "cannot call mutating method `{}` through {} (lock a Mutex / write an RwLock)",
                                name,
                                self.fmt(&vt)
                            ),
                            span,
                        ));
                    }
                }
            }
            return self.check_attr(&inner, name, span);
        }
        // user methods (inherent, then trait impls) on classes and enums
        let type_args: Option<(&String, &[Type])> = match &vt {
            Type::Class(n, args) | Type::Enum(n, args) => Some((n, args)),
            _ => None,
        };
        if let Some((sname, args)) = type_args {
            let sig = self
                .inherent
                .get(sname)
                .and_then(|ms| ms.get(name))
                .cloned()
                .or_else(|| {
                    self.trait_impls
                        .iter()
                        .find(|((_, t), ms)| t == sname && ms.contains_key(name))
                        .and_then(|(_, ms)| ms.get(name).cloned())
                });
            if let Some(sig) = sig {
                // generic classes: substitute the type params with the
                // receiver's type arguments
                let sig = self.substitute_class_params(&sig, sname, args);
                // the method's declared error channel (checked at the
                // attribute site; taking a method value without calling it
                // is a known v1 false positive)
                for t in &sig.throws {
                    let t = self.instantiate(t, &sig.type_params);
                    self.check_error_context(&t, &format!("call to method `{}`", name), span)?;
                }
                if sig.type_params.is_empty() {
                    return Ok(self.instantiate_method_sig(&sig));
                }
                let (ft, order) = self.instantiate_method_sig_with(&sig);
                self.last_method_type_args = Some(order);
                return Ok(ft);
            }
        }
        // every Clone type: `clone(self) -> Self`, a deep copy
        if name == "clone" && self.type_satisfies_bound(&vt, "Clone") {
            return Ok(Type::Function(vec![], Box::new(vt)));
        }
        // a str method on a char: Python's `' '.join(xs)`, where a
        // single-quoted literal of one character is a char
        if matches!(vt, Type::Char) && crate::mir::STR_METHODS.iter().any(|(n, ..)| *n == name) && !crate::mir::CHAR_METHODS.iter().any(|(n, ..)| *n == name) {
            return Err(self.err(
                format!(
                    "`char` has no attribute or method `{}`\n  help: `{}` is a `str` method; a single-quoted literal of one character is a `char`: write the string in double quotes (`\" \".{}(...)`), or convert with `str(c)`",
                    name, name, name
                ),
                span,
            ));
        }
        // an atomic of workgroup memory: not in this step
        if let Type::Class(c, _) = &vt {
            const ATOMIC: &[&str] = &["load", "store", "add", "sub", "max", "min", "bit_and", "bit_or", "bit_xor", "exchange", "compare_exchange"];
            if c == "Workgroup" && ATOMIC.contains(&name) {
                return Err(self.err(
                    format!("a Workgroup has no `{}`: a kernel's atomics are an AtomicBuffer parameter's (storage); atomics in workgroup memory are not in pat's kernels", name),
                    span,
                ));
            }
        }
        // a static method called on an instance: it is the type's
        if let Type::Class(c, _) | Type::Enum(c, _) = &vt {
            if self.functions.contains_key(&format!("{}.{}", c, name)) {
                return Err(self.err(
                    format!("`{1}` is a static method of `{0}`: call it on the type, `{0}.{1}(...)`", c, name),
                    span,
                ));
            }
        }
        // Python's name of a str method pat names otherwise
        if matches!(vt, Type::Str) {
            let pat = match name {
                "strip" => Some("trim"),
                "lstrip" => Some("trim_start"),
                "rstrip" => Some("trim_end"),
                "startswith" => Some("starts_with"),
                "endswith" => Some("ends_with"),
                _ => None,
            };
            if let Some(p) = pat {
                return Err(self.err(
                    format!("`str` has no attribute or method `{}`\n  help: Python's `{}` is pat's `{}`", name, name, p),
                    span,
                ));
            }
        }
        Err(self.err(format!("`{}` has no attribute or method `{}`", self.fmt(&vt), name), span))
    }

    /// A channel's items cross between tasks: `send`, `recv` and
    /// `try_recv` need a Send item type (spec/stdlib.md §std.sync).
    fn check_channel_item(&mut self, func: &HirExpr) -> CResult<()> {
        let HirExprKind::Attr { value, name } = &func.kind else { return Ok(()) };
        if !matches!(name.as_str(), "send" | "recv" | "try_recv") {
            return Ok(());
        }
        let Some(vt) = self.expr_types.get(value).cloned() else { return Ok(()) };
        if let Type::Class(n, args) = self.resolve_unq(&vt) {
            if n == "Channel" {
                let item = self.resolve_deep(args.first().unwrap_or(&Type::Any));
                let mut seen = std::collections::HashSet::new();
                if !self.is_send(&item, &mut seen) {
                    return Err(self.err(
                        format!("a channel's items move between tasks: {} is not Send", self.fmt(&item)),
                        func.span,
                    ));
                }
            }
        }
        Ok(())
    }

    /// The signature of `vt.name` (builtin or user method), if any.
    fn method_sig_of(&self, vt: &Type, name: &str) -> Option<MethodSig> {
        let vt = self.resolve(vt);
        if let Some(sig) = builtin_method(&vt, name) {
            return Some(sig);
        }
        if let Type::Class(n, _) | Type::Enum(n, _) = &vt {
            if let Some(sig) = self.inherent.get(n).and_then(|ms| ms.get(name)) {
                return Some(sig.clone());
            }
            for ((_, t), ms) in &self.trait_impls {
                if t == n {
                    if let Some(sig) = ms.get(name) {
                        return Some(sig.clone());
                    }
                }
            }
        }
        None
    }

    /// The enum type of a unit variant used as a value (`Empty`, `None`).
    fn unit_variant_type(&mut self, name: &str) -> Option<Type> {
        let (enum_name, n) = self.enums.iter().find_map(|(enum_name, e)| {
            e.variants
                .iter()
                .find(|v| v.name == name && v.payload.is_empty())
                .map(|_| (enum_name.clone(), e.type_params.len()))
        })?;
        // a generic enum's arguments are left to inference
        let args = (0..n).map(|_| self.fresh_var()).collect();
        Some(Type::Enum(enum_name, args))
    }

    fn check_index(&mut self, vt: &Type, it: &Type, span: Span) -> CResult<Type> {
        let vt = self.resolve_unq(vt);
        let it = self.resolve(it);
        // a GPU buffer is indexed only inside a @kernel body
        if let Type::Class(n, _) = &vt {
            if (n == "GpuBuffer" || n == "Workgroup") && self.in_kernel == 0 {
                return Err(self.err(format!("a {} is indexed only inside a @kernel body", n), span));
            }
            // an atomic word is read and written by its methods only
            if n == "AtomicBuffer" {
                return Err(self.err(
                    "an AtomicBuffer is read and written by its methods: `buf.load(i)`, `buf.store(i, v)`, `buf.add(i, v)` (and sub, max, min, bit_and, bit_or, bit_xor, exchange, compare_exchange)".to_string(),
                    span,
                ));
            }
        }
        // std.sync deref: index the inner value
        if let Some((inner, _)) = sync_deref(&vt) {
            return self.check_index(&inner, &it, span);
        }
        // a pointer's value at an index (std.ptr): only inside `unsafe`
        if let Type::Ptr(elem) = &vt {
            if self.in_unsafe == 0 {
                return Err(self.err("indexing a pointer reads raw memory: do it inside an `unsafe` block".to_string(), span));
            }
            self.unify(&Type::Int, &it, span)?;
            return Ok((**elem).clone());
        }
        // an element of a `@c_layout` class's array field
        if let Some((elem, _)) = self.layouts.array(&vt) {
            self.unify(&Type::Int, &it, span)?;
            return Ok(elem.clone());
        }
        // `T[args]` on a type is a generic instantiation
        if matches!(vt, Type::Type) {
            return Ok(Type::Type);
        }
        // a simd lane
        if let Type::Simd(lane, _) = &vt {
            self.unify(&Type::Int, &it, span)?;
            return Ok((**lane).clone());
        }
        // an ndarray: one int per dimension is an element (`a[i, j]`);
        // fewer, or a slice (`a[1:3, 0]`, `a[:, j]`), is a view of the
        // dimensions left (a borrow of the array)
        if let Type::Array(elem, n) = &vt {
            let comps: Vec<Type> = match &it {
                Type::Tuple(ts) => ts.clone(),
                _ => vec![it.clone()],
            };
            let mut ints = 0i128;
            for t in &comps {
                match self.resolve(t) {
                    Type::Class(r, _) if r == "range" => {}
                    _ => {
                        self.unify(&Type::Int, t, span)?;
                        ints += 1;
                    }
                }
            }
            let given = comps.len() as i128;
            let rank = match self.resolve(n) {
                Type::Const(r) => r,
                // a rank not known yet: an element access fixes it
                _ if ints == given => {
                    self.unify(n, &Type::Const(given), span)?;
                    given
                }
                _ => return Err(self.err("the rank of this ndarray is not known here: annotate it", span)),
            };
            if given > rank {
                return Err(self.err(format!("an ndarray of rank {} takes at most {} indices, not {}", rank, rank, given), span));
            }
            if ints == rank {
                return Ok((**elem).clone());
            }
            return Ok(Type::Array(elem.clone(), Box::new(Type::Const(rank - ints))));
        }
        // a user `operator []` (the Index trait impl of a class)
        if let Type::Class(cname, args) = &vt {
            let imp = self
                .trait_impls
                .get(&("Index".to_string(), cname.clone()))
                .and_then(|ms| ms.get("[]").cloned());
            if let Some(sig) = imp {
                let sig = self.substitute_class_params(&sig, cname, args);
                for t in &sig.throws {
                    self.check_error_context(t, "operator `[]`", span)?;
                }
                let sig = self.instantiate_method_sig(&sig);
                if let Type::Function(params, ret) = &sig {
                    if let Some(pt) = params.first() {
                        self.unify(pt, &it, span)?;
                    }
                    return Ok((**ret).clone());
                }
            }
        }
        match (&vt, &it) {
            (Type::List(t), Type::Int) => Ok(*t.clone()),
            (Type::Class(n, _), Type::Int) if n == "range" => Ok(Type::Int),
            (Type::Tuple(ts), Type::Int) => Ok(ts.first().cloned().unwrap_or(Type::Any)),
            (Type::Str, Type::Int) => Ok(Type::Char),
            (Type::Dict(k, v), _) => {
                self.unify(k, &it, span)?;
                Ok(*v.clone())
            }
            (Type::Any, _) => Ok(Type::Any),
            _ => Err(self.err(format!("{} is not indexable", self.fmt(&vt)), span)),
        }
    }
}

/// Does a type mention the type parameter `p` (a value parameter in a
/// signature's types: `Matrix[R, K]`)?
fn type_mentions(t: &Type, p: &str) -> bool {
    match t {
        Type::TypeParam(n) => n == p,
        Type::List(x) | Type::Set(x) | Type::Option(x) | Type::Task(x) | Type::Future(x) | Type::Ptr(x) | Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => {
            type_mentions(x, p)
        }
        Type::Dict(a, b) | Type::Result(a, b) | Type::Variadic(a, b) => type_mentions(a, p) || type_mentions(b, p),
        Type::Tuple(ts) | Type::Class(_, ts) | Type::Enum(_, ts) => ts.iter().any(|x| type_mentions(x, p)),
        Type::Function(ps, r) => ps.iter().any(|x| type_mentions(x, p)) || type_mentions(r, p),
        Type::Simd(t, n) | Type::Array(t, n) => type_mentions(t, p) || type_mentions(n, p),
        _ => false,
    }
}

/// A type written in an expression's place: `CellVal`, `list[int]`,
/// `dict[str, int]`, `(int, str)`, `3` (a value parameter's value) in
/// `Graph[CellVal](...)`'s brackets. None for any other expression.
fn expr_type_expr(e: &HirExpr) -> Option<TypeExpr> {
    Some(match &e.kind {
        HirExprKind::Name(n) => TypeExpr::Name(n.clone()),
        HirExprKind::None => TypeExpr::Name("none".to_string()),
        HirExprKind::Int(v) => TypeExpr::Const(*v as i128),
        HirExprKind::Tuple(xs) => TypeExpr::Tuple(xs.iter().map(expr_type_expr).collect::<Option<Vec<_>>>()?),
        HirExprKind::Index { value, index } => {
            let HirExprKind::Name(n) = &value.kind else { return None };
            let args = match &index.kind {
                HirExprKind::Tuple(xs) => xs.iter().map(expr_type_expr).collect::<Option<Vec<_>>>()?,
                _ => vec![expr_type_expr(index)?],
            };
            TypeExpr::Generic { name: n.clone(), args }
        }
        _ => return None,
    })
}

/// A lambda's type: its `var` parameters with their mode, as a `def`'s
/// (`lambda var g: ...` is a `fn(var G) -> R`).
fn lambda_type(params: &[String], var_params: &[String], param_types: Vec<Type>, ret: Type) -> Type {
    let ps = params
        .iter()
        .zip(param_types)
        .map(|(p, t)| if var_params.contains(p) { Type::MutRef(Box::new(t)) } else { t })
        .collect();
    Type::Function(ps, Box::new(ret))
}
