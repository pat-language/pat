//! What the tests of child processes and of errors need so that they run on
//! every system: the small programs they start, and the system's own words.

/// The programs that the tests start (`cat`, `sh -c`...) can be found by
/// their names. Windows has them not: tests/data/process/tools.rs is, under
/// each name, in a directory that comes first in this process's PATH.
pub fn tools() {
    #[cfg(windows)]
    {
        static MADE: std::sync::Once = std::sync::Once::new();
        MADE.call_once(|| {
            let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/process/tools.rs");
            let dir = tools_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let made = dir.join("tools.exe");
            let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
            let o = std::process::Command::new(rustc).args(["--edition", "2021", "-O", "-o"]).arg(&made).arg(src).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            for name in ["args", "cat", "echo", "handles", "head", "printf", "sh", "sleep", "sort", "true"] {
                std::fs::copy(&made, dir.join(name).with_extension("exe")).unwrap();
            }
            let path = std::env::var_os("PATH").unwrap_or_default();
            let all = std::iter::once(dir).chain(std::env::split_paths(&path));
            std::env::set_var("PATH", std::env::join_paths(all).unwrap());
        });
    }
}

#[cfg(windows)]
fn tools_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tools-{}", env!("CARGO_CRATE_NAME")))
}

/// The shell of the system, for a script that `tools`'s `sh` has no words
/// for.
#[allow(dead_code)] // (tests/io_errors.rs has none)
pub fn shell() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Some(sh) = std::env::split_paths(&path).filter(|d| *d != tools_dir()).map(|d| d.join("sh.exe")).find(|p| p.is_file()) {
            return sh;
        }
    }
    "sh".into()
}

/// A text with the errors of Linux and macOS, as this system says them.
pub fn here(text: &str) -> String {
    let mut text = text.to_string();
    if cfg!(windows) {
        for (posix, own) in [
            ("No such file or directory (os error 2)", "The system cannot find the file specified. (os error 2)"),
            ("Bad file descriptor (os error 9)", "The handle is invalid. (os error 6)"),
            ("Is a directory (os error 21)", "Access is denied. (os error 5)"),
            ("Invalid argument (os error 22)", "An invalid argument was supplied. (os error 10022)"),
            ("Broken pipe (os error 32)", "The pipe is being closed. (os error 232)"),
            ("Resource temporarily unavailable (os error 11)", "A non-blocking socket operation could not be completed immediately. (os error 10035)"),
        ] {
            text = text.replace(posix, own);
        }
    }
    text
}
