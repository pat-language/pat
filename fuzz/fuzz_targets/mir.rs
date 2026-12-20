//! Down to MIR and LIR, then Cranelift's IR and machine code with
//! Cranelift's verifier on (a release build of the compiler runs without
//! it): a program checked, then lowered and compiled; errors are fine, a
//! panic is not, and neither is IR the verifier rejects.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    let Some(hir) = patc_fuzz::linked(src) else { return };
    let Ok(lowered) = patc::codegen::hir_to_mir_prepared(&hir) else { return };
    if let Err(e) = patc::codegen::clif_object_verified(&lowered.mir) {
        assert!(!e.contains("Verifier"), "Cranelift's verifier rejects the lowered program: {}", e);
    }
});
