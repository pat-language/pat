//! The lexer then the parser (and the lowering to HIR): errors are
//! returned, never a panic.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    let Ok((tokens, comments)) = patc::lexer::lex_with_comments(src) else { return };
    let _ = patc::parser::parse_with_comments(tokens.clone(), comments);
    if let Ok(m) = patc::parser::parse(tokens) {
        let _ = patc::hir::lower(&m);
    }
});
