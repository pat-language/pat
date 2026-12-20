//! A notebook's state file (what `pat kernel`'s open_state reads): its
//! parts split, and each saved cell's values located in the blob, with
//! no panic. (The values' bytes are the C runtime's value codec, fuzzed
//! by fuzz/std's `value` harness.)
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() > patc_fuzz::MAX_INPUT {
        return;
    }
    let Some((meta, blob)) = patc::notebook::split_state(data) else { return };
    for cell in meta["cells"].as_array().map(|a| a.as_slice()).unwrap_or_default() {
        if let Some(values) = patc::notebook::saved_values(cell, blob) {
            for (name, bytes) in values {
                assert!(!name.contains('\0'));
                assert!(bytes.len() <= blob.len());
            }
        }
    }
});
