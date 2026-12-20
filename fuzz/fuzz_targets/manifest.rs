//! A project's manifest (pat.toml) read as `pat` reads it: an error, or
//! a project, and never a panic.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    let dir = patc_fuzz::scratch_dir("manifest");
    if std::fs::write(dir.join("pat.toml"), src).is_err() {
        return;
    }
    if let Ok(p) = patc::project::load_project(&dir) {
        let _ = patc::project::check_pat_version(&p);
        let _ = patc::project::natives(&p);
    }
});
