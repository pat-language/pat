//! What the fuzz targets share: the input as source text, and a program
//! loaded from that text alone.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The largest input a target reads (64 KB): nesting a parse error
/// refuses past 64 levels stays reachable, while texts long enough to
/// make each run slow are skipped.
pub const MAX_INPUT: usize = 64 * 1024;

/// The input as source text: None when it is too long or not UTF-8 (a
/// source file is read as UTF-8 before the lexer sees it).
pub fn text(data: &[u8]) -> Option<&str> {
    if data.len() > MAX_INPUT {
        return None;
    }
    std::str::from_utf8(data).ok()
}

/// The entry's path: an empty file in a directory of its own (the loader
/// resolves the entry's real path, so it must exist); its text is the
/// input, given by the loader's reader. An `import` of a user module
/// finds no file there and fails to load.
fn entry() -> &'static Path {
    static ENTRY: OnceLock<PathBuf> = OnceLock::new();
    ENTRY.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("pat-fuzz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("fuzz entry directory");
        let path = dir.join("main.pat");
        std::fs::write(&path, "").expect("fuzz entry file");
        path.canonicalize().expect("fuzz entry path")
    })
}

/// A directory of this process's own for a target's files (`name` tells
/// the targets apart), made once.
pub fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pat-fuzz-{}-{}", name, std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Load the program whose entry is `src`, lint its modules, link it and
/// add the runtime library (std), as `pat check` does. None when a step
/// refuses it.
pub fn linked(src: &str) -> Option<patc::hir::HirModule> {
    let entry = entry();
    let owned = src.to_string();
    let read = move |p: &Path| if p == entry || p.canonicalize().ok().as_deref() == Some(entry) { Some(owned.clone()) } else { None };
    let program = patc::modules::load_program_with(entry, &read).ok()?;
    for m in &program.modules {
        let _ = patc::lint::check_module(&m.ast);
    }
    let hir = patc::modules::link(&program).ok()?;
    patc::codegen::with_runtime_library(&hir).ok()
}
