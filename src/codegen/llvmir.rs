//! The LLVM backend: the MIR lowered to the LIR (src/lir/lower.rs, shared
//! with the Cranelift backend), translated to LLVM IR text (src/lir/
//! to_llvm.rs) for `cc -O3` (release builds, libraries, Python modules)
//! and the wasm target (wasm.rs).

use crate::mir::MirModule;

/// The LLVM IR text of a lowered MIR module.
pub fn compile_module_ll(module: &MirModule) -> Result<String, String> {
    crate::lir::to_llvm::module_text(&lower_module_ll(module)?)
}

/// A lowered MIR module as the LIR the IR text is written from.
pub fn lower_module_ll(module: &MirModule) -> Result<crate::lir::Module, String> {
    Ok(crate::lir::lower::lower_module(module, None)?.0)
}
