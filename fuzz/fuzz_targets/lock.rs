//! A project's lock (pat.lock) read as `pat` reads it: an error, or a
//! lock that is written back to the same text, and never a panic.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(src) = patc_fuzz::text(data) else { return };
    if let Ok(lock) = patc::deps::Lock::parse(src) {
        let text = lock.render();
        let again = patc::deps::Lock::parse(&text).expect("a rendered lock reads again");
        assert_eq!(again.render(), text, "a lock's text is stable");
    }
    let dir = patc_fuzz::scratch_dir("lock");
    if std::fs::write(dir.join("pat.lock"), src).is_ok() {
        let _ = patc::deps::read_lock(&dir);
    }
});
