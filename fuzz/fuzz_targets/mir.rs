//! Down to MIR and LIR, with no code generated: a program checked, then
//! lowered; errors are fine, a panic is not.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    let Some(hir) = patc_fuzz::linked(src) else { return };
    let Ok(lowered) = patc::codegen::hir_to_mir_prepared(&hir) else { return };
    let _ = patc::lir::lower::lower_module(&lowered.mir, None);
});
