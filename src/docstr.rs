//! The docstring template (spec/style.md §Docstrings), shared by `patfmt`
//! (which completes a docstring against the signature) and the lint
//! (which reports what is missing or stale).
//!
//! A docstring is a summary (its first paragraph, on one line or several),
//! a blank line, optional free prose, then structured lines tied to the
//! signature:
//!
//! ```text
//! """The longer of two strings.
//!
//! a, b: the candidates; on a tie, b wins.
//! returns: a borrow of the chosen candidate.
//! throws ValueError: when ...
//! """
//! ```
//!
//! Names are never followed by types (the signature has them). Rule (b):
//! a function with no parameters (other than `self`), no result and no
//! declared errors needs only the summary; likewise a class with no
//! fields and an enum with no variants.

use crate::ast::*;

/// What the signature asks the docstring to describe.
#[derive(Debug, Clone, Default)]
pub struct DocShape {
    /// parameter names in signature order (`self` excluded); for a class
    /// its fields, for an enum its variants
    pub names: Vec<String>,
    /// the function returns a value (a return type other than `None`)
    pub returns: bool,
    /// the declared error types, in `throws` order
    pub throws: Vec<String>,
}

impl DocShape {
    pub fn of_params(params: &[Param], ret: &Option<TypeExpr>, throws: &[TypeExpr]) -> DocShape {
        let names = params
            .iter()
            .filter_map(|p| match &p.kind {
                // `self` is never described (the explicit `self: T`
                // form included)
                ParamKind::Normal { name, .. } if name != "self" => Some(name.clone()),
                _ => None,
            })
            .collect();
        let returns = match ret {
            None => false,
            Some(t) => !matches!(type_expr_name(t).as_str(), "none" | "Never"),
        };
        DocShape { names, returns, throws: throws.iter().map(type_expr_name).collect() }
    }

    pub fn of_names(names: Vec<String>) -> DocShape {
        DocShape { names, returns: false, throws: vec![] }
    }

    /// Rule (b): nothing to describe beyond the summary.
    pub fn summary_only(&self) -> bool {
        self.names.is_empty() && !self.returns && self.throws.is_empty()
    }
}

/// A parsed docstring.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Doc {
    pub summary: String,
    /// free prose lines between the summary and the structured lines
    pub prose: Vec<String>,
    /// `name(s): meaning` lines, in source order
    pub params: Vec<(Vec<String>, String)>,
    pub returns: Option<String>,
    /// `throws Type: meaning` lines
    pub throws: Vec<(String, String)>,
}

fn is_ident(s: &str) -> bool {
    let mut cs = s.chars();
    match cs.next() {
        Some(c) if c.is_alphabetic() || c == '_' => cs.all(|c| c.is_alphanumeric() || c == '_'),
        _ => false,
    }
}

/// A structured line of a docstring.
enum Line {
    Param(Vec<String>, String),
    Returns(String),
    Throws(String, String),
}

/// What a docstring line is, if structured (a line `a, b: text` is a
/// parameter line only when every name is a known parameter — prose
/// containing a colon is left alone). Unknown `name: text` lines whose
/// name looks like an identifier are parameter lines too when the
/// signature has names (stale lines are reported, not dropped); a
/// module's `usage: ...` stays prose.
fn structured(line: &str, shape: &DocShape) -> Option<Line> {
    // a field or a parameter named `returns` (a class's), where nothing
    // returns: its own line
    if let Some(rest) = line.strip_prefix("returns:") {
        if !shape.returns && shape.names.iter().any(|n| n == "returns") {
            return Some(Line::Param(vec!["returns".to_string()], rest.trim().to_string()));
        }
    }
    if let Some(rest) = line.strip_prefix("returns:") {
        return Some(Line::Returns(rest.trim().to_string()));
    }
    if let Some(rest) = line.strip_prefix("throws ") {
        if let Some((ty, meaning)) = rest.split_once(':') {
            let ty = ty.trim();
            // a type a module qualifies (`throws errors.ParseError:`) too
            if ty.split('.').all(is_ident) {
                return Some(Line::Throws(ty.to_string(), meaning.trim().to_string()));
            }
        }
    }
    let (names, meaning) = line.split_once(':')?;
    let names: Vec<String> = names.split(',').map(|n| n.trim().to_string()).collect();
    let all_idents = !names.is_empty() && names.iter().all(|n| is_ident(n));
    let known = names.iter().all(|n| shape.names.contains(n));
    if all_idents && (known || names.len() > 1) {
        return Some(Line::Param(names, meaning.trim().to_string()));
    }
    // `word: text` — a (possibly stale) parameter line only if `word` is
    // lowercase-identifier-like and short, and there are names to describe
    let w = &names[0];
    if all_idents
        && names.len() == 1
        && !shape.names.is_empty()
        && !meaning.trim().is_empty()
        && meaning.starts_with(' ')
        && w.chars().all(|c| c.is_lowercase() || c == '_' || c.is_ascii_digit())
        && w.len() <= 24
    {
        return Some(Line::Param(names, meaning.trim().to_string()));
    }
    None
}

/// Parse a docstring's text against the names the signature declares.
/// The summary is the first paragraph (its lines kept); a line right
/// under a parameter, `returns` or `throws` line continues it, unless it
/// is one itself at the same indentation; prose keeps its indentation
/// beyond the docstring's.
pub fn parse_doc(text: &str, shape: &DocShape) -> Doc {
    let mut doc = Doc::default();
    // each line's indentation beyond the docstring's own (the least of
    // its lines after the first), and its text
    let raw: Vec<&str> = text.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let base = raw.iter().skip(1).filter(|l| !l.trim().is_empty()).map(|l| indent(l)).min().unwrap_or(0);
    let mut lines: Vec<(usize, &str)> = raw
        .iter()
        .enumerate()
        .map(|(i, l)| (if i == 0 { 0 } else { indent(l).saturating_sub(base) }, l.trim()))
        .collect();
    // drop leading/trailing blank lines
    while lines.first().map_or(false, |(_, l)| l.is_empty()) {
        lines.remove(0);
    }
    while lines.last().map_or(false, |(_, l)| l.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return doc;
    }
    // the summary: the first paragraph, every line up to a blank one (a
    // wrapped line starting `name:` is the summary's, not an entry)
    let mut summary = vec![lines[0].1];
    let mut i = 1;
    while i < lines.len() && !lines[i].1.is_empty() {
        summary.push(lines[i].1);
        i += 1;
    }
    doc.summary = summary.join("\n");
    // the structured line a deeper-indented line continues
    #[derive(Clone, Copy)]
    enum Last {
        Param(usize),
        Returns,
        Throws(usize),
    }
    let mut last: Option<Last> = None;
    for &(ind, line) in &lines[i..] {
        if line.is_empty() {
            if !doc.prose.is_empty() && !doc.prose.last().map_or(false, |l| l.is_empty()) {
                doc.prose.push(String::new());
            }
            last = None;
            continue;
        }
        let more = format!("\n{}{}", " ".repeat(ind), line);
        // a line right under a structured one continues it when indented
        // deeper or when it is not structured itself
        let continues = ind > 0 || structured(line, shape).is_none();
        match last {
            Some(Last::Param(k)) if continues => doc.params[k].1.push_str(&more),
            Some(Last::Throws(k)) if continues => doc.throws[k].1.push_str(&more),
            Some(Last::Returns) if continues => doc.returns.as_mut().unwrap().push_str(&more),
            _ => match structured(line, shape) {
                Some(Line::Returns(r)) => {
                    doc.returns = Some(r);
                    last = Some(Last::Returns);
                }
                Some(Line::Throws(t, m)) => {
                    doc.throws.push((t, m));
                    last = Some(Last::Throws(doc.throws.len() - 1));
                }
                Some(Line::Param(ns, m)) => {
                    doc.params.push((ns, m));
                    last = Some(Last::Param(doc.params.len() - 1));
                }
                // prose (trailing blank separators are trimmed at render)
                None => {
                    doc.prose.push(format!("{}{}", " ".repeat(ind), line));
                    last = None;
                }
            },
        }
    }
    while doc.prose.last().map_or(false, |l| l.is_empty()) {
        doc.prose.pop();
    }
    doc
}

/// The placeholder `patfmt` inserts; the lint reports it.
pub const TODO: &str = "TODO";

/// Complete a docstring against the signature: missing parameter,
/// `returns` and `throws` lines get a `TODO`; parameter lines are put in
/// signature order; a line for a name that is not in the signature is
/// kept and marked `[not a parameter]`. Rule (b) applies.
pub fn complete(doc: &Doc, shape: &DocShape, kind: NameKind) -> Doc {
    let mut out = Doc { summary: doc.summary.clone(), prose: doc.prose.clone(), ..Default::default() };
    if out.summary.is_empty() {
        out.summary = TODO.to_string();
    }
    if shape.summary_only() && doc.params.is_empty() && doc.returns.is_none() && doc.throws.is_empty() {
        return out;
    }
    // parameter lines in signature order; a source line covering several
    // names stays together at the position of its first name
    let mut placed: Vec<bool> = vec![false; doc.params.len()];
    // a name the signature repeats (a field declared twice, an error the
    // checker reports) is described once
    let mut seen: Vec<&String> = Vec::new();
    for name in &shape.names {
        if seen.contains(&name) {
            continue;
        }
        seen.push(name);
        if let Some(i) = doc.params.iter().position(|(ns, _)| ns.contains(name)) {
            if !placed[i] {
                placed[i] = true;
                out.params.push(doc.params[i].clone());
            }
        } else {
            out.params.push((vec![name.clone()], TODO.to_string()));
        }
    }
    for (i, (ns, meaning)) in doc.params.iter().enumerate() {
        if !placed[i] {
            let stale: Vec<String> = ns.iter().filter(|n| !shape.names.contains(n)).cloned().collect();
            out.params.push((if stale.is_empty() { ns.clone() } else { stale }, marked(meaning, kind.stale_marker())));
        }
    }
    if shape.returns {
        out.returns = Some(doc.returns.clone().unwrap_or_else(|| TODO.to_string()));
    } else if let Some(r) = &doc.returns {
        out.returns = Some(marked(r, "[no result]"));
    }
    for (k, t) in shape.throws.iter().enumerate() {
        if shape.throws[..k].contains(t) {
            continue;
        }
        let m = doc.throws.iter().find(|(ty, _)| ty == t).map(|(_, m)| m.clone());
        out.throws.push((t.clone(), m.unwrap_or_else(|| TODO.to_string())));
    }
    for (ty, m) in &doc.throws {
        if !shape.throws.contains(ty) {
            out.throws.push((ty.clone(), marked(m, "[not declared]")));
        }
    }
    out
}

/// A line's meaning with a marker after it, once: a line formatted again
/// keeps the one it has.
fn marked(meaning: &str, marker: &str) -> String {
    if meaning.ends_with(marker) {
        meaning.to_string()
    } else {
        format!("{} {}", meaning, marker).trim().to_string()
    }
}

/// What the documented names are (for the stale marker's wording).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    Param,
    Field,
    Variant,
}

impl NameKind {
    fn stale_marker(self) -> &'static str {
        match self {
            NameKind::Param => "[not a parameter]",
            NameKind::Field => "[not a field]",
            NameKind::Variant => "[not a variant]",
        }
    }
}

/// Render a docstring's lines (without quotes): the summary, then — if
/// there is anything else — a blank line, the prose, and the structured
/// lines.
pub fn render_lines(doc: &Doc) -> Vec<String> {
    let mut lines = vec![doc.summary.clone()];
    let structured: Vec<String> = doc
        .params
        .iter()
        .map(|(ns, m)| format!("{}: {}", ns.join(", "), m))
        .chain(doc.returns.iter().map(|r| format!("returns: {}", r)))
        .chain(doc.throws.iter().map(|(t, m)| format!("throws {}: {}", t, m)))
        .collect();
    if doc.prose.is_empty() && structured.is_empty() {
        return lines;
    }
    lines.push(String::new());
    for l in &doc.prose {
        lines.push(l.clone());
    }
    if !doc.prose.is_empty() && !structured.is_empty() {
        lines.push(String::new());
    }
    lines.extend(structured);
    lines
}

/// The problems a docstring has against its signature (for the lint).
pub fn problems(text: &str, shape: &DocShape, kind: NameKind) -> Vec<String> {
    let doc = parse_doc(text, shape);
    let mut out = Vec::new();
    if doc.summary.is_empty() || doc.summary == TODO {
        out.push("the docstring has no summary line".to_string());
    }
    if text.contains(TODO) {
        out.push("the docstring has a TODO placeholder".to_string());
    }
    if shape.summary_only() {
        return out;
    }
    let what = match kind {
        NameKind::Param => "parameter",
        NameKind::Field => "field",
        NameKind::Variant => "variant",
    };
    for name in &shape.names {
        if !doc.params.iter().any(|(ns, _)| ns.contains(name)) {
            out.push(format!("{} `{}` is not described (add `{}: ...`)", what, name, name));
        }
    }
    for (ns, _) in &doc.params {
        for n in ns {
            if !shape.names.contains(n) {
                out.push(format!("`{}` is described but is not a {}", n, what));
            }
        }
    }
    if shape.returns && doc.returns.is_none() {
        out.push("the result is not described (add `returns: ...`)".to_string());
    }
    for t in &shape.throws {
        if !doc.throws.iter().any(|(ty, _)| ty == t) {
            out.push(format!("`throws {}` is not described (add `throws {}: ...`)", t, t));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_against_the_signature() {
        let shape = DocShape { names: vec!["a".into(), "b".into()], returns: true, throws: vec!["ValueError".into()] };
        let doc = parse_doc("The longer.\n\na, b: the candidates.\n", &shape);
        let done = complete(&doc, &shape, NameKind::Param);
        assert_eq!(
            render_lines(&done),
            vec!["The longer.", "", "a, b: the candidates.", "returns: TODO", "throws ValueError: TODO"]
        );
        // stale and reordered lines
        let doc = parse_doc("S.\n\nb: second.\nold: gone.\na: first.\nreturns: it.\nthrows ValueError: never.\n", &shape);
        let done = complete(&doc, &shape, NameKind::Param);
        assert_eq!(
            render_lines(&done),
            vec!["S.", "", "a: first.", "b: second.", "old: gone. [not a parameter]", "returns: it.", "throws ValueError: never."]
        );
        // rule (b): a procedure needs only the summary
        let shape = DocShape::default();
        let done = complete(&parse_doc("Run.", &shape), &shape, NameKind::Param);
        assert_eq!(render_lines(&done), vec!["Run."]);
        // prose with a colon stays prose
        let shape = DocShape { names: vec!["n".into()], returns: true, throws: vec![] };
        let doc = parse_doc("Fib.\n\nNote: slow for n > 30.\n\nn: the index.\nreturns: fib(n).", &shape);
        assert_eq!(doc.prose, vec!["Note: slow for n > 30."]);
        assert_eq!(doc.params.len(), 1);
    }

    /// A completed docstring completed again is unchanged: each marker
    /// is added once, and a `throws` line naming a qualified type is a
    /// `throws` line (found by the fuzzer, fuzz/ target `fmt`).
    #[test]
    fn completing_twice_changes_nothing() {
        let none = DocShape::default();
        let doc = parse_doc("P.\n\nthrows V:\n", &none);
        let once = render_lines(&complete(&doc, &none, NameKind::Param));
        assert_eq!(once, vec!["P.", "", "throws V: [not declared]"]);
        let again = render_lines(&complete(&parse_doc(&once.join("\n"), &none), &none, NameKind::Param));
        assert_eq!(again, once);
        let doc = parse_doc("F.\n\nreturns: x.\n", &none);
        let once = render_lines(&complete(&doc, &none, NameKind::Param));
        assert_eq!(once, vec!["F.", "", "returns: x. [no result]"]);
        assert_eq!(render_lines(&complete(&parse_doc(&once.join("\n"), &none), &none, NameKind::Param)), once);
        // a name or an error type the signature repeats is described once
        let twice = DocShape { names: vec!["ansi".into(), "ansi".into()], returns: false, throws: vec!["V".into(), "V".into()] };
        let once = render_lines(&complete(&parse_doc("T.", &twice), &twice, NameKind::Field));
        assert_eq!(once, vec!["T.", "", "ansi: TODO", "throws V: TODO"]);
        assert_eq!(render_lines(&complete(&parse_doc(&once.join("\n"), &twice), &twice, NameKind::Field)), once);
        let qualified = DocShape { names: vec![], returns: false, throws: vec!["errors.ParseError".into()] };
        let doc = parse_doc("F.\n\nthrows errors.ParseError: a bad line.\n", &qualified);
        assert_eq!(doc.throws, vec![("errors.ParseError".to_string(), "a bad line.".to_string())]);
        assert_eq!(render_lines(&complete(&doc, &qualified, NameKind::Param)), vec!["F.", "", "throws errors.ParseError: a bad line."]);
    }

    #[test]
    fn reports_problems() {
        let shape = DocShape { names: vec!["n".into()], returns: true, throws: vec![] };
        let p = problems("Fib.", &shape, NameKind::Param);
        assert_eq!(p.len(), 2, "{:?}", p);
        assert!(problems("Fib.\n\nn: the index.\nreturns: fib(n).", &shape, NameKind::Param).is_empty());
        assert_eq!(problems("Fib.\n\nn: TODO\nreturns: x.", &shape, NameKind::Param), vec!["the docstring has a TODO placeholder"]);
        // a class's field named `returns` is described as a field
        let fields = DocShape::of_names(vec!["returns".into(), "name".into()]);
        let doc = parse_doc("A route.\n\nreturns: its result type.\nname: its name.\n", &fields);
        assert_eq!(render_lines(&complete(&doc, &fields, NameKind::Field)), vec!["A route.", "", "returns: its result type.", "name: its name."]);
    }

    /// The summary is the whole first paragraph: a wrapped line of it
    /// starting with a parameter's name (`visits:`) stays the summary's,
    /// and the entries are the lines after it.
    #[test]
    fn a_wrapped_summary_line_starting_with_a_name_is_the_summary() {
        let shape = DocShape { names: vec!["visits".into()], returns: true, throws: vec![] };
        let text = "Count, as `g` counts its\nvisits: one a call.\n\nvisits: the visits so far.\nreturns: one more.\n";
        let doc = parse_doc(text, &shape);
        assert_eq!(doc.summary, "Count, as `g` counts its\nvisits: one a call.");
        assert_eq!(doc.params, vec![(vec!["visits".to_string()], "the visits so far.".to_string())]);
        assert_eq!(
            render_lines(&complete(&doc, &shape, NameKind::Param)),
            vec!["Count, as `g` counts its\nvisits: one a call.", "", "visits: the visits so far.", "returns: one more."]
        );
        assert!(problems(text, &shape, NameKind::Param).is_empty(), "{:?}", problems(text, &shape, NameKind::Param));
    }
}
