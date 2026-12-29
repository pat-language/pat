//! The platform module of a system that pat knows by its sections
//! (runtime/c/freestanding/sections.txt): an ordinary module that defines
//! those functions by their plain names. patc compiles it to an object the
//! system's programs are linked with; each function has there its linker
//! name, `pat_sys_NAME`, which nobody writes.

use crate::ast::{ParamKind, Stmt, StmtKind, TypeExpr};
use crate::lexer::Span;
use crate::modules::{LoadedModule, Program};

/// The option of patc that says the file is one: spelled here alone.
pub const PLATFORM_FLAG: &str = "--platform";

/// The functions and their signatures, by section.
const SECTIONS: &str = include_str!("../../runtime/c/freestanding/sections.txt");

/// The section of the functions no program uses yet.
pub(super) const LATER: &str = "later";

/// A function of a platform module.
pub(super) struct Given {
    pub section: &'static str,
    pub name: &'static str,
    /// `(file: int) -> int`, as sections.txt has it
    pub signature: &'static str,
}

impl Given {
    /// The parameters: the name and the type of each. The result is an
    /// `int`.
    fn params(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let inside = self.signature.trim_start_matches('(').split(')').next().unwrap_or("");
        inside.split(", ").filter_map(|p| p.split_once(": "))
    }

    pub fn symbol(&self) -> String {
        format!("pat_sys_{}", self.name)
    }
}

/// Every function of sections.txt.
pub(super) fn functions() -> impl Iterator<Item = Given> {
    let mut section = "";
    SECTIONS.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(move |l| match l.strip_prefix('[') {
        Some(name) => {
            section = name.trim_end_matches(']');
            None
        }
        None => l.find('(').map(|at| Given { section, name: &l[..at], signature: &l[at..] }),
    })
}

/// Whether the definition is the function's: its parameters' types and its
/// result, whatever the parameters' names; a default serves the module's
/// own calls.
fn fits(f: &crate::ast::FuncDef, given: &Given) -> bool {
    let is = |t: &Option<TypeExpr>, want: &str| {
        t.as_ref().is_some_and(|t| match (t, want.strip_prefix("ptr[")) {
            (TypeExpr::Name(n), None) => n == want,
            (TypeExpr::Generic { name, args }, Some(of)) => name == "ptr" && matches!(args.as_slice(), [TypeExpr::Name(n)] if n == of.trim_end_matches(']')),
            _ => false,
        })
    };
    let params: Vec<&str> = given.params().map(|(_, t)| t).collect();
    f.type_params.is_empty()
        && f.throws.is_empty()
        && !f.is_async
        && f.params.len() == params.len()
        && f.params.iter().zip(params).all(|(p, want)| matches!(&p.kind, ParamKind::Normal { ty, .. } if is(ty, want)))
        && is(&f.ret, "int")
}

/// The program is a platform module: every function is there, a `def` of the
/// file itself with its signature, or the errors; each gets its linker name,
/// by an exported function that calls it.
pub(super) fn name_functions(program: &mut Program) -> Result<(), String> {
    let Some(at) = program.modules.len().checked_sub(1) else { return Ok(()) };
    let LoadedModule { path, ast, .. } = &mut program.modules[at];
    let file = path.display().to_string();
    let place = |s: Span| format!("{}:{}:{}: error: ", file, s.line, s.col);
    let (mut errors, mut missing, mut made) = (Vec::new(), Vec::new(), String::from("\"\"\"The linker names.\"\"\"\n"));
    for g in functions() {
        let found = ast.stmts.iter().find_map(|s| match &s.kind {
            StmtKind::FuncDef(f) if f.name == g.name => Some((f, s.span)),
            _ => None,
        });
        let Some((f, span)) = found else {
            missing.push(format!("\n    def {}{}", g.name, g.signature));
            continue;
        };
        if f.is_export {
            errors.push(format!("{}`{}` is a function of the platform module: write `def`, patc gives it its linker name", place(span), g.name));
        } else if !fits(f, &g) {
            errors.push(format!("{}the platform module's `{}` is `def {}{}`", place(span), g.name, g.name, g.signature));
        }
        let names: Vec<&str> = g.params().map(|(n, _)| n).collect();
        made += &format!("\nexport def {}{}:\n    \"\"\"The function.\"\"\"\n    return {}({})\n", g.symbol(), g.signature, g.name, names.join(", "));
    }
    if !missing.is_empty() {
        errors.push(format!("{}: error: the platform module lacks:{}", file, missing.concat()));
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let mut tokens = crate::lexer::lex_file(&made, at).map_err(|e| e.message)?;
    for t in &mut tokens {
        // (no line of the file's is its)
        t.span.line = 0;
    }
    let made = crate::parser::parse(tokens).map_err(|e| e.message)?;
    ast.stmts.extend(made.stmts.into_iter().map(|s| Stmt { span: Span { file: at, ..s.span }, ..s }));
    Ok(())
}
