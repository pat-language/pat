//! The lexer returns tokens or an error, and never panics.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    let _ = patc::lexer::lex(src);
    let _ = patc::lexer::lex_with_comments(src);
});
