//! patfmt never panics; a text it formats still parses; formatting is
//! idempotent, fmt(fmt(x)) == fmt(x).
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    let Ok(once) = patc::fmt::format_source(src) else { return };
    let tokens = match patc::lexer::lex(&once) {
        Ok(t) => t,
        Err(e) => panic!("formatted text does not lex: {}:{}: {}\n--- formatted:\n{}", e.span.line, e.span.col, e.message, once),
    };
    if let Err(e) = patc::parser::parse(tokens) {
        panic!("formatted text does not parse: {}:{}: {}\n--- formatted:\n{}", e.span.line, e.span.col, e.message, once);
    }
    match patc::fmt::format_source(&once) {
        Ok(twice) => assert!(twice == once, "not idempotent\n--- once:\n{}\n--- twice:\n{}", once, twice),
        Err(e) => panic!("formatted text does not format: {}\n--- formatted:\n{}", e, once),
    }
    // a Markdown block holding the text formats without a panic
    let _ = patc::fmt::format_markdown(&format!("```pat\n{}```\n", src));
});
