//! Abstract syntax tree for pat.

use crate::lexer::Span;

#[derive(Debug, Clone, Default)]
pub struct Module {
    pub doc: Option<String>,
    pub stmts: Vec<Stmt>,
    /// the source comments (only when parsed with `parse_with_comments`)
    pub comments: Vec<crate::lexer::Comment>,
    /// int/float literal spellings by span start (`0xFF`, `1e-9`), so
    /// `patfmt` reproduces them
    pub literals: std::collections::HashMap<usize, String>,
    /// each docstring's source extent (the literal, quotes included) by
    /// its text, so `patfmt` keeps its escapes as written
    pub docs: std::collections::HashMap<String, (usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    /// `type Name = T`: a name for a type (constraints included), the
    /// type itself wherever the name is written in the module
    TypeAlias { name: String, ty: TypeExpr },
    Binding { mutable: bool, private: bool, ty: Option<TypeExpr>, target: Expr, value: Expr },
    AugAssign { target: Expr, op: BinOp, value: Expr },
    Del { name: String },
    Assert { test: Expr, msg: Option<Expr> },
    Return { value: Option<Expr> },
    Raise { value: Expr },
    /// `yield value` — in a generator (a function declared `->
    /// Iterator[T]` whose body yields): hand `value` to the consumer and
    /// suspend until the next `next()`.
    Yield { value: Expr },
    /// `panic("msg")` — the panic channel: undeclared, uncatchable.
    Panic { msg: Option<Expr> },
    Break,
    Continue,
    Pass,
    Import { path: Vec<String>, alias: Option<String> },
    ImportFrom { path: Vec<String>, names: Vec<ImportName> },
    Expr { expr: Expr },
    FuncDef(FuncDef),
    ClassDef(ClassDef),
    EnumDef(EnumDef),
    TraitDef(TraitDef),
    OperatorDef { op: OpSig, type_params: Vec<TypeParam>, params: Vec<Param>, ret: Option<TypeExpr>, throws: Vec<TypeExpr>, doc: Option<String>, body: Vec<Stmt>, decorators: Vec<Decorator> },
    If { cond: Expr, body: Vec<Stmt>, elifs: Vec<(Expr, Vec<Stmt>)>, orelse: Option<Vec<Stmt>> },
    While { cond: Expr, body: Vec<Stmt> },
    For { targets: Vec<String>, mutable: bool, iter: Expr, body: Vec<Stmt> },
    With { items: Vec<WithItem>, body: Vec<Stmt> },
    Try { body: Vec<Stmt>, handlers: Vec<ExceptHandler>, orelse: Option<Vec<Stmt>>, finally: Option<Vec<Stmt>> },
    Match { expr: Expr, cases: Vec<Case> },
    Extern { abi: String, fns: Vec<ExternFn> },
    Unsafe { body: Vec<Stmt> },
}

#[derive(Debug, Clone)]
pub struct ImportName {
    pub name: String,
    pub alias: Option<String>,
    /// the source line of the name (an import list in parentheses
    /// spans several)
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct TypeParam {
    pub name: String,
    pub bounds: Vec<TypeExpr>,
    /// `[V = CellVal]`: the type a use that does not give V takes
    pub default: Option<TypeExpr>,
}

/// A decorator: `@copy` (bare) or `@trait(Add)` (with a type argument).
#[derive(Debug, Clone)]
pub struct Decorator {
    pub name: String,
    pub arg: Option<TypeExpr>,
    /// `@schema(key=literal, ...)`: the keys and their values as JSON
    pub meta: Vec<(String, String)>,
    /// where it is written (its `@`)
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FuncDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    /// The declared error channel: the types that can escape via
    /// `raise`/`?`. Absent/empty means no declared raises.
    pub throws: Vec<TypeExpr>,
    pub doc: Option<String>,
    pub body: Vec<Stmt>,
    pub is_async: bool,
    pub is_export: bool,
    pub decorators: Vec<Decorator>,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub kind: ParamKind,
}

#[derive(Debug, Clone)]
pub enum ParamKind {
    Normal { name: String, ty: Option<TypeExpr>, default: Option<Expr> },
    SelfRef,
    SelfMut,
    SelfOwn,
}

#[derive(Debug, Clone)]
pub struct ClassDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub doc: Option<String>,
    pub fields: Vec<Field>,
    pub decorators: Vec<Decorator>,
    /// Methods (`def`) and trait operators (`operator` with `@trait`),
    /// declared in the class body.
    pub methods: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: TypeExpr,
    /// `private`: visible only in the defining module (and not a public
    /// constructor argument outside it)
    pub private: bool,
    /// `= expr`: the default when the constructor omits the field (a
    /// private field must have one)
    pub default: Option<Expr>,
    /// where it is declared
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub doc: Option<String>,
    pub variants: Vec<Variant>,
    /// Methods (`def`) and trait operators (`operator` with `@trait`),
    /// declared in the enum body.
    pub methods: Vec<Stmt>,
    /// `@schema(...)` (a union's settings for frameworks)
    pub decorators: Vec<Decorator>,
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub name: String,
    pub payload: Vec<TypeExpr>,
    /// where it is declared
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TraitDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub doc: Option<String>,
    pub items: Vec<TraitItem>,
}

#[derive(Debug, Clone)]
pub enum TraitItem {
    FuncSig { name: String, params: Vec<Param>, ret: Option<TypeExpr>, throws: Vec<TypeExpr>, span: Span },
    OperatorSig { op: OpSig, params: Vec<Param>, ret: Option<TypeExpr>, throws: Vec<TypeExpr>, span: Span },
}

impl TraitItem {
    /// Where it is declared: its `def` or `operator`.
    pub fn span(&self) -> Span {
        match self {
            TraitItem::FuncSig { span, .. } | TraitItem::OperatorSig { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpSig {
    Add, Sub, Mul, Div, FloorDiv, Mod, Pow, BitXor, BitAnd, BitOr, Shl, Shr,
    Lt, Gt, LtEq, GtEq, Eq, NotEq, Index,
    /// `~` (unary; `-` with `self` alone is `Neg`)
    BitNot,
    /// `()`: calling an instance (`@trait(Call) operator ()(self, ...)`)
    Call,
}

/// The span of the call a `Compare` comparison becomes: zero-width at the
/// comparison's end (its own span is its first operand's: the receiver's,
/// a call too, would share the call's types).
pub fn compare_call_span(s: crate::lexer::Span) -> crate::lexer::Span {
    crate::lexer::Span { start: s.end, end: s.end, line: s.line, col: s.col + (s.end - s.start), file: s.file }
}

/// A comparison's method under `@trait(Compare)` (Python's names): the
/// operator builds a value of any type (`col > 18` an SQL expression).
pub fn compare_method(op: CompOp) -> Option<&'static str> {
    match op {
        CompOp::Eq => Some("__eq__"),
        CompOp::NotEq => Some("__ne__"),
        CompOp::Lt => Some("__lt__"),
        CompOp::LtEq => Some("__le__"),
        CompOp::Gt => Some("__gt__"),
        CompOp::GtEq => Some("__ge__"),
        _ => None,
    }
}

impl OpSig {
    /// The comparison it is, if one.
    pub fn comparison(self) -> Option<CompOp> {
        match self {
            OpSig::Eq => Some(CompOp::Eq),
            OpSig::NotEq => Some(CompOp::NotEq),
            OpSig::Lt => Some(CompOp::Lt),
            OpSig::LtEq => Some(CompOp::LtEq),
            OpSig::Gt => Some(CompOp::Gt),
            OpSig::GtEq => Some(CompOp::GtEq),
            _ => None,
        }
    }

    /// The operator's symbol (`+` for `Add`, `<<` for `Shl`, ...).
    pub fn symbol(self) -> &'static str {
        match self {
            OpSig::Add => "+",
            OpSig::Sub => "-",
            OpSig::Mul => "*",
            OpSig::Div => "/",
            OpSig::FloorDiv => "//",
            OpSig::Mod => "%",
            OpSig::Pow => "**",
            OpSig::BitXor => "^",
            OpSig::BitAnd => "&",
            OpSig::BitOr => "|",
            OpSig::Shl => "<<",
            OpSig::Shr => ">>",
            OpSig::Lt => "<",
            OpSig::Gt => ">",
            OpSig::LtEq => "<=",
            OpSig::GtEq => ">=",
            OpSig::Eq => "==",
            OpSig::NotEq => "!=",
            OpSig::Index => "[]",
            OpSig::BitNot => "~",
            OpSig::Call => "()",
        }
    }
}

/// The name of a type expression (`Add` for `Name("Add")`, the base name
/// for generics, the inner name for `var`/`own`/`ref`).
pub fn type_expr_name(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Name(n) => n.clone(),
        TypeExpr::Generic { name, .. } => name.clone(),
        TypeExpr::Ref(inner) | TypeExpr::MutRef(inner) | TypeExpr::Own(inner) => type_expr_name(inner),
        TypeExpr::Tuple(_) => "tuple".to_string(),
        TypeExpr::Function { .. } => "fn".to_string(),
        TypeExpr::Const(v) => v.to_string(),
        TypeExpr::Expr(e) => const_text(e),
        TypeExpr::Constrained { base, .. } => type_expr_name(base),
    }
}

/// How a method takes its receiver (spec/ownership.md §5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReceiverKind {
    /// `self` — shared borrow of the receiver.
    Shared,
    /// `var self` — mutable borrow; the receiver must be a `var` binding.
    Mut,
    /// `own self` — consumes the receiver (move).
    Own,
}

/// The receiver kind of a method, from its first parameter: `var self`
/// and its annotated spelling `self: var A` mutate the receiver, `own
/// self` and `self: own A` consume it, any other borrows it.
pub fn receiver_kind(params: &[Param]) -> ReceiverKind {
    match params.first().map(|p| &p.kind) {
        Some(ParamKind::SelfMut) => ReceiverKind::Mut,
        Some(ParamKind::SelfOwn) => ReceiverKind::Own,
        Some(ParamKind::Normal { name, ty: Some(ty), .. }) if name == "self" => match ty {
            TypeExpr::MutRef(_) => ReceiverKind::Mut,
            TypeExpr::Own(_) => ReceiverKind::Own,
            _ => ReceiverKind::Shared,
        },
        _ => ReceiverKind::Shared,
    }
}

/// Is the method `name(params)` a destructor: `drop(own self)`, the
/// `Drop` trait's signature (spec/ownership.md §5)? A `drop` taking
/// `self` otherwise, or more parameters, is an ordinary method.
pub fn is_destructor(name: &str, params: &[Param]) -> bool {
    name == "drop" && matches!(params, [Param { kind: ParamKind::SelfOwn }])
}

/// The trait named by a `@trait(Name)` decorator, if present.
pub fn decorator_trait(decorators: &[Decorator]) -> Option<String> {
    decorators
        .iter()
        .find(|d| d.name == "trait")
        .and_then(|d| d.arg.as_ref().map(type_expr_name))
}

/// How a value crosses the C boundary (spec/ownership.md §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfiKind {
    /// `int` — int64_t
    Int,
    /// `float` — double
    Float,
    /// `float32` — float
    Float32,
    /// `bool` — bool (one byte)
    Bool,
    /// `str` / `ref str` — const char* (NUL-terminated)
    Str,
    /// `ptr[T]` — void*; `own ptr[T]` transfers ownership
    Ptr { owned: bool },
    /// no value (a `None` result, or no `->`)
    None,
    /// `int8` .. `uint32`: a C integer of that width (sign- or
    /// zero-extended in the register, as the C ABI wants)
    IntN { bits: u8, signed: bool },
}

/// The FFI kind of a parameter or return type annotation; None when the
/// type does not cross the boundary (the checker rejects it).
pub fn ffi_kind_of(ty: &Option<TypeExpr>) -> Option<FfiKind> {
    fn of(t: &TypeExpr, owned: bool) -> Option<FfiKind> {
        match t {
            TypeExpr::Name(n) => match n.as_str() {
                // a 64-bit integer either way: the same register bits
                "int" | "int64" | "uint64" => Some(FfiKind::Int),
                "int8" => Some(FfiKind::IntN { bits: 8, signed: true }),
                "int16" => Some(FfiKind::IntN { bits: 16, signed: true }),
                "int32" => Some(FfiKind::IntN { bits: 32, signed: true }),
                "uint8" => Some(FfiKind::IntN { bits: 8, signed: false }),
                "uint16" => Some(FfiKind::IntN { bits: 16, signed: false }),
                "uint32" => Some(FfiKind::IntN { bits: 32, signed: false }),
                "float" | "float64" => Some(FfiKind::Float),
                "float32" => Some(FfiKind::Float32),
                "bool" => Some(FfiKind::Bool),
                "str" => Some(FfiKind::Str),
                "none" | "Never" => Some(FfiKind::None),
                "ptr" => Some(FfiKind::Ptr { owned }),
                _ => None,
            },
            TypeExpr::Generic { name, .. } if name == "ptr" => Some(FfiKind::Ptr { owned }),
            TypeExpr::Ref(inner) | TypeExpr::MutRef(inner) => of(inner, false),
            TypeExpr::Own(inner) => of(inner, true),
            _ => None,
        }
    }
    match ty {
        None => Some(FfiKind::None),
        Some(t) => of(t, false),
    }
}

/// An exported function's `ndarray[T, N]` parameter or result (a
/// CPython extension module exchanges it with NumPy): the elements'
/// storage kind (core.c's: `i`, `f`, `1`, `2`, `4`, `B`, `H`, `I`,
/// `Q`, `e`, `F`) and the rank. None for any other type, and for an
/// element type NumPy has no dtype for (bfloat16) or that an array holds
/// at a width NumPy does not (bool, char).
pub fn export_array_of(ty: &Option<TypeExpr>) -> Option<(u8, i64)> {
    fn of(t: &TypeExpr) -> Option<(u8, i64)> {
        match t {
            TypeExpr::Ref(inner) | TypeExpr::MutRef(inner) | TypeExpr::Own(inner) => of(inner),
            TypeExpr::Generic { name, args } if name == "ndarray" && args.len() == 2 => {
                let kind = match &args[0] {
                    TypeExpr::Name(n) => match n.as_str() {
                        "int" | "int64" => b'i',
                        "float" | "float64" => b'f',
                        n => match crate::num::Num::from_name(n) {
                            Some(k) if k != crate::num::Num::BF16 => k.storage() as u8,
                            _ => return None,
                        },
                    },
                    _ => return None,
                };
                match &args[1] {
                    TypeExpr::Const(r) if *r >= 1 && *r <= 32 => Some((kind, *r as i64)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
    ty.as_ref().and_then(of)
}

/// The builtin error types (constructible as `ValueError("msg")` etc.).
pub const BUILTIN_ERROR_TYPES: &[&str] = &[
    "IoError", "IndexError", "KeyError", "AssertError", "ValueError",
    "NameError", "TypeError", "AttributeError", "ImportError", "RuntimeError",
    "GpuError",
];

/// Is `name` a builtin error type constructor?
pub fn is_builtin_error_type(name: &str) -> bool {
    BUILTIN_ERROR_TYPES.contains(&name)
}

/// The fault types (spec/types.md, "What `try` catches"): the panic
/// channel's, never raised, listed in `throws` or caught. The other
/// builtin error types (`IoError`, `ValueError`) and every user error
/// are the declared channel's.
pub const FAULT_TYPES: &[&str] = &[
    "RuntimeError", "IndexError", "KeyError", "AssertError", "TypeError",
    "NameError", "AttributeError", "PoisonError", "ImportError",
];

/// Is `name` a fault type (panic only)?
pub fn is_fault_type(name: &str) -> bool {
    FAULT_TYPES.contains(&name)
}

#[derive(Debug, Clone)]
pub struct WithItem {
    pub mutable: bool,
    pub name: String,
    pub expr: Expr,
}

#[derive(Debug, Clone)]
pub struct ExceptHandler {
    pub ty: Option<TypeExpr>,
    pub name: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub struct Case {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Vec<Stmt>,
}

/// An arm of a match expression: its pattern, guard and value.
#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub value: Expr,
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Literal(Expr),
    Wildcard,
    Binding(String),
    Variant { name: String, sub: Vec<Pattern> },
    Tuple(Vec<Pattern>),
}

#[derive(Debug, Clone)]
pub struct ExternFn {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    /// where it is declared (its `fn`)
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

/// The names an assignment's target binds or assigns: `x`, or each name
/// of a tuple of targets (`a, (b, c) = ...`).
pub fn target_names(target: &Expr) -> Vec<String> {
    fn go(e: &Expr, out: &mut Vec<String>) {
        match &e.kind {
            ExprKind::Name(n) => out.push(n.clone()),
            ExprKind::Paren(inner) => go(inner, out),
            ExprKind::Tuple(items) => items.iter().for_each(|t| go(t, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    go(target, &mut out);
    out
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i128),
    Float(f64),
    Str { value: String, fstring: bool, raw: bool },
    /// A single-quoted literal of exactly one character.
    Char(char),
    Bool(bool),
    None,
    Name(String),
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    Set(Vec<Expr>),
    ListComp { elt: Box<Expr>, targets: Vec<String>, iter: Box<Expr>, cond: Option<Box<Expr>> },
    DictComp { key: Box<Expr>, value: Box<Expr>, targets: Vec<String>, iter: Box<Expr>, cond: Option<Box<Expr>> },
    BinOp { op: BinOp, left: Box<Expr>, right: Box<Expr> },
    UnaryOp { op: UnOp, operand: Box<Expr> },
    BoolOp { op: BoolOp, values: Vec<Expr> },
    Not(Box<Expr>),
    Compare { ops: Vec<CompOp>, operands: Vec<Expr> },
    /// `try body except fallback` / `try body except T then fallback`:
    /// the body's value, or the fallback when the body raises (any
    /// declared error, or only `T`)
    TryExpr { body: Box<Expr>, error: Option<TypeExpr>, fallback: Box<Expr> },
    /// `match subject:` then one `case pattern [if guard]: value` a line:
    /// the value of the first arm whose pattern matches (exhaustive, as
    /// the statement is)
    Match { subject: Box<Expr>, arms: Vec<MatchArm> },
    /// `a..b`: sugar for `range(a, b)` (lowered to the call in the HIR)
    Range { lo: Box<Expr>, hi: Box<Expr> },
    Cond { test: Box<Expr>, body: Box<Expr>, orelse: Box<Expr> },
    /// `lambda x: body` captures by shared borrow; `move lambda x: body`
    /// captures by move (spec/ownership.md §7); `var_params` names the
    /// parameters written `var` (`lambda var g: ...`), mutable borrows
    /// from the caller as a `def`'s `var` parameters are
    Lambda { params: Vec<String>, var_params: Vec<String>, body: Box<Expr>, move_: bool },
    Call { func: Box<Expr>, args: Vec<Expr>, keywords: Vec<(String, Expr)> },
    Attr { value: Box<Expr>, name: String },
    Index { value: Box<Expr>, index: Box<Expr> },
    Slice { value: Box<Expr>, lower: Option<Box<Expr>>, upper: Option<Box<Expr>> },
    /// `lo:hi` as one item of a multi-axis subscript (`a[1:3, 0]`,
    /// `a[:, 2]`); either bound may be omitted
    SliceItem { lower: Option<Box<Expr>>, upper: Option<Box<Expr>> },
    Move { name: String },
    Await { expr: Box<Expr> },
    Spawn { expr: Box<Expr> },
    Propagate(Box<Expr>), // `expr?` — early-return on Err
    /// A parenthesized expression, kept so `patfmt` preserves the
    /// parentheses the programmer wrote; every other consumer sees
    /// through it (the HIR has no such node).
    Paren(Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add, Sub, Mul, Div, FloorDiv, Mod, Pow, BitXor, BitAnd, BitOr, Shl, Shr,
}

impl BinOp {
    /// The operator's symbol (an impl's `operator +`).
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::FloorDiv => "//",
            BinOp::Mod => "%",
            BinOp::Pow => "**",
            BinOp::BitXor => "^",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg, Pos,
    /// `~x`: the bitwise complement of an int (`BitNot`)
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOp {
    And, Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompOp {
    Eq, NotEq, Lt, Gt, LtEq, GtEq, In, NotIn,
}

impl CompOp {
    /// The operator's symbol (an impl's `operator <`).
    pub fn symbol(self) -> &'static str {
        match self {
            CompOp::Eq => "==",
            CompOp::NotEq => "!=",
            CompOp::Lt => "<",
            CompOp::Gt => ">",
            CompOp::LtEq => "<=",
            CompOp::GtEq => ">=",
            CompOp::In => "in",
            CompOp::NotIn => "not in",
        }
    }
}

#[derive(Debug, Clone)]
pub enum TypeExpr {
    Name(String),
    Generic { name: String, args: Vec<TypeExpr> },
    Ref(Box<TypeExpr>),
    MutRef(Box<TypeExpr>),
    Own(Box<TypeExpr>),
    Tuple(Vec<TypeExpr>),
    /// `fn(A, B) throws E -> R`: a function value's type (no `->`: it
    /// returns none)
    Function { params: Vec<TypeExpr>, throws: Vec<TypeExpr>, ret: Option<Box<TypeExpr>> },
    /// an integer as a type argument: the value of a compile-time value
    /// parameter (`Matrix[2, 3]`)
    Const(i128),
    /// `int[ge=1, le=100]`: a type with constraints on its values (the
    /// base type for the checker; frameworks validate them): each
    /// constraint's name and its value as JSON (`1`, `"^a+$"`)
    Constrained { base: Box<TypeExpr>, constraints: Vec<(String, String)> },
    /// a constant expression as a type argument, other than a literal or
    /// a name: the length of a `@c_layout` class's `array[T, N * 2]`
    Expr(Box<Expr>),
}

/// A constant expression as it is written.
pub fn const_text(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(i) => i.to_string(),
        ExprKind::Str { value, .. } => format!("{:?}", value),
        ExprKind::Name(n) => n.clone(),
        ExprKind::Paren(x) => format!("({})", const_text(x)),
        ExprKind::UnaryOp { op, operand: e } => format!("{}{}", match op { UnOp::Neg => "-", UnOp::Pos => "+", UnOp::BitNot => "~" }, const_text(e)),
        ExprKind::BinOp { op, left: l, right: r } => format!("{} {} {}", const_text(l), op.symbol(), const_text(r)),
        ExprKind::Call { func, args, .. } => format!("{}({})", const_text(func), args.iter().map(const_text).collect::<Vec<_>>().join(", ")),
        ExprKind::Attr { value, name } => format!("{}.{}", const_text(value), name),
        _ => "...".to_string(),
    }
}

/// Every name a constant expression reads (its operands and calls),
/// rewritten by `f`.
pub fn map_const_names(e: &mut Expr, f: &mut dyn FnMut(&mut String)) {
    match &mut e.kind {
        ExprKind::Name(n) => f(n),
        // a name of an imported module (`cfg.N`): what it links under
        ExprKind::Attr { .. } => {
            let mut path = const_text(e);
            f(&mut path);
            e.kind = ExprKind::Name(path);
        }
        ExprKind::Paren(x) | ExprKind::UnaryOp { operand: x, .. } => map_const_names(x, f),
        ExprKind::BinOp { left: l, right: r, .. } => {
            map_const_names(l, f);
            map_const_names(r, f);
        }
        ExprKind::Call { func, args, .. } => {
            map_const_names(func, f);
            args.iter_mut().for_each(|a| map_const_names(a, f));
        }
        _ => {}
    }
}

/// A module with its type aliases expanded: every name a `type Name = T`
/// statement defines, written as a type anywhere in the module (its
/// signatures, fields, variants, bindings and bodies), is `T` (an alias
/// may name another; a cycle stops at a depth of 32 and leaves the name).
/// The `type` statements stay (the checker skips them). None when the
/// module has no alias (it is used as it is).
pub fn expand_aliases(m: &Module) -> Option<Module> {
    expand_aliases_with(m, &std::collections::HashMap::new())
}

/// `expand_aliases` with the aliases this module imports too (`extra`:
/// the name or `m.Name` it writes them under, and their types).
pub fn expand_aliases_with(m: &Module, extra: &std::collections::HashMap<String, TypeExpr>) -> Option<Module> {
    let mut aliases = extra.clone();
    for s in &m.stmts {
        if let StmtKind::TypeAlias { name, ty } = &s.kind {
            aliases.insert(name.clone(), ty.clone());
        }
    }
    if aliases.is_empty() {
        return None;
    }
    let mut out = m.clone();
    let x = AliasExpander { aliases };
    x.stmts(&mut out.stmts);
    Some(out)
}

/// A module's type aliases, each expanded through the module's other
/// aliases: what another module importing one gets (before its names
/// are resolved to the names they link under).
pub fn module_aliases(m: &Module) -> std::collections::HashMap<String, TypeExpr> {
    let mut aliases = std::collections::HashMap::new();
    for s in &m.stmts {
        if let StmtKind::TypeAlias { name, ty } = &s.kind {
            aliases.insert(name.clone(), ty.clone());
        }
    }
    let x = AliasExpander { aliases: aliases.clone() };
    for t in aliases.values_mut() {
        x.ty(t);
    }
    aliases
}

/// Every type name written in `t` (a generic's name and its arguments'),
/// rewritten by `f`.
pub fn map_type_names(t: &mut TypeExpr, f: &mut dyn FnMut(&mut String)) {
    match t {
        TypeExpr::Name(n) => f(n),
        TypeExpr::Generic { name, args } => {
            f(name);
            args.iter_mut().for_each(|a| map_type_names(a, f));
        }
        TypeExpr::Ref(i) | TypeExpr::MutRef(i) | TypeExpr::Own(i) => map_type_names(i, f),
        TypeExpr::Tuple(ts) => ts.iter_mut().for_each(|a| map_type_names(a, f)),
        TypeExpr::Function { params, throws, ret } => {
            params.iter_mut().chain(throws.iter_mut()).for_each(|a| map_type_names(a, f));
            if let Some(r) = ret {
                map_type_names(r, f);
            }
        }
        TypeExpr::Const(_) => {}
        TypeExpr::Expr(e) => map_const_names(e, f),
        TypeExpr::Constrained { base, .. } => map_type_names(base, f),
    }
}

struct AliasExpander {
    aliases: std::collections::HashMap<String, TypeExpr>,
}

impl AliasExpander {
    fn ty(&self, t: &mut TypeExpr) {
        self.ty_at(t, 0);
    }

    fn ty_at(&self, t: &mut TypeExpr, depth: usize) {
        match t {
            TypeExpr::Name(n) => {
                if depth < 32 {
                    if let Some(a) = self.aliases.get(n) {
                        let mut e = a.clone();
                        self.ty_at(&mut e, depth + 1);
                        *t = e;
                    }
                }
            }
            TypeExpr::Generic { args, .. } => args.iter_mut().for_each(|a| self.ty_at(a, depth)),
            TypeExpr::Ref(i) | TypeExpr::MutRef(i) | TypeExpr::Own(i) => self.ty_at(i, depth),
            TypeExpr::Tuple(ts) => ts.iter_mut().for_each(|a| self.ty_at(a, depth)),
            TypeExpr::Function { params, throws, ret } => {
                params.iter_mut().chain(throws.iter_mut()).for_each(|a| self.ty_at(a, depth));
                if let Some(r) = ret {
                    self.ty_at(r, depth);
                }
            }
            TypeExpr::Const(_) | TypeExpr::Expr(_) => {}
            TypeExpr::Constrained { base, .. } => self.ty_at(base, depth),
        }
    }

    fn params(&self, ps: &mut [Param]) {
        for p in ps {
            if let ParamKind::Normal { ty: Some(t), .. } = &mut p.kind {
                self.ty(t);
            }
        }
    }

    fn sig(&self, params: &mut [Param], ret: &mut Option<TypeExpr>, throws: &mut [TypeExpr]) {
        self.params(params);
        if let Some(r) = ret {
            self.ty(r);
        }
        throws.iter_mut().for_each(|t| self.ty(t));
    }

    fn stmts(&self, ss: &mut [Stmt]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn stmt(&self, s: &mut Stmt) {
        match &mut s.kind {
            StmtKind::TypeAlias { ty, .. } => self.ty(ty),
            StmtKind::Binding { ty: Some(t), .. } => self.ty(t),
            StmtKind::FuncDef(f) => {
                self.sig(&mut f.params, &mut f.ret, &mut f.throws);
                self.stmts(&mut f.body);
            }
            StmtKind::ClassDef(c) => {
                for f in &mut c.fields {
                    self.ty(&mut f.ty);
                }
                self.stmts(&mut c.methods);
            }
            StmtKind::EnumDef(e) => {
                for v in &mut e.variants {
                    v.payload.iter_mut().for_each(|t| self.ty(t));
                }
                self.stmts(&mut e.methods);
            }
            StmtKind::TraitDef(t) => {
                for item in &mut t.items {
                    match item {
                        TraitItem::FuncSig { params, ret, throws, .. } | TraitItem::OperatorSig { params, ret, throws, .. } => self.sig(params, ret, throws),
                    }
                }
            }
            StmtKind::OperatorDef { params, ret, throws, body, .. } => {
                self.sig(params, ret, throws);
                self.stmts(body);
            }
            StmtKind::Extern { fns, .. } => {
                for f in fns {
                    self.params(&mut f.params);
                    if let Some(r) = &mut f.ret {
                        self.ty(r);
                    }
                }
            }
            StmtKind::If { body, elifs, orelse, .. } => {
                self.stmts(body);
                for (_, b) in elifs {
                    self.stmts(b);
                }
                if let Some(b) = orelse {
                    self.stmts(b);
                }
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::With { body, .. } | StmtKind::Unsafe { body } => self.stmts(body),
            StmtKind::Try { body, handlers, orelse, finally } => {
                self.stmts(body);
                for h in handlers {
                    if let Some(t) = &mut h.ty {
                        self.ty(t);
                    }
                    self.stmts(&mut h.body);
                }
                if let Some(b) = orelse {
                    self.stmts(b);
                }
                if let Some(b) = finally {
                    self.stmts(b);
                }
            }
            StmtKind::Match { cases, .. } => {
                for c in cases {
                    self.stmts(&mut c.body);
                }
            }
            _ => {}
        }
    }
}

/// A type's constraints as a JSON object (`{"ge":1,"le":100}`), looking
/// through `Option` (`Option[str[max_length=50]]`), `own`, `var` and
/// `ref`; None when it has none.
pub fn constraints_json(t: &TypeExpr) -> Option<String> {
    match t {
        TypeExpr::Constrained { constraints, .. } => {
            Some(format!("{{{}}}", constraints.iter().map(|(k, v)| format!("\"{}\":{}", k, v)).collect::<Vec<_>>().join(",")))
        }
        TypeExpr::Generic { name, args } if name == "Option" && args.len() == 1 => constraints_json(&args[0]),
        TypeExpr::Ref(i) | TypeExpr::MutRef(i) | TypeExpr::Own(i) => constraints_json(i),
        _ => None,
    }
}
