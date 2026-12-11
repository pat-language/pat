//! One module, parsed, linted, linked with std and checked: errors are
//! fine, a panic is not.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    let Some(hir) = patc_fuzz::linked(src) else { return };
    let _ = patc::check::check_with_types(&hir);
});
