//! The file system paths and `file:` URIs the tools show and compare, and
//! the user's directories: the one place that knows Windows's forms
//! (drive letters, backslashes, the `\\?\` prefix). The functions on text
//! take a path or a URI of Windows on every system, so every system tests
//! them.

use std::path::{Path, PathBuf};

/// A path made absolute, its links and `.`/`..` resolved, as
/// `Path::canonicalize`; on Windows without the `\\?\` prefix, under which
/// `/` and `..` are plain characters, and with the drive letter in upper
/// case: a path that can be joined, shown and compared.
pub fn canonical(p: &Path) -> std::io::Result<PathBuf> {
    let real = p.canonicalize()?;
    if cfg!(windows) {
        if let Some(s) = real.to_str() {
            return Ok(PathBuf::from(plain_windows_path(s)));
        }
    }
    Ok(real)
}

/// `canonical`, or the path as it is when it cannot be resolved (a file
/// not written yet).
pub fn canonical_or_same(p: &Path) -> PathBuf {
    canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

/// A Windows path without its `\\?\` prefix (`\\?\C:\x` is `C:\x`,
/// `\\?\UNC\host\share` is `\\host\share`), its drive letter in upper case.
/// A path that only the prefix can name keeps it: another device's, one
/// longer than MAX_PATH, one with a component Windows would read otherwise
/// (`nul`, `a.`).
pub fn plain_windows_path(p: &str) -> String {
    let plain = match p.strip_prefix(r"\\?\") {
        Some(rest) => {
            let unc = rest.strip_prefix(r"UNC\");
            let names = unc.or_else(|| drive_of(rest).and(rest.get(3..)));
            match names {
                Some(names) if p.len() < 260 && names.split('\\').all(plain_windows_name) => unc.map_or_else(|| rest.to_string(), |u| format!(r"\\{}", u)),
                _ => return p.to_string(),
            }
        }
        None => p.to_string(),
    };
    match drive_of(&plain) {
        Some(d) => format!("{}{}", d.to_ascii_uppercase(), &plain[1..]),
        None => plain,
    }
}

/// The drive letter a Windows path starts with (`C:`, `C:\x`, `c:/x`).
fn drive_of(p: &str) -> Option<char> {
    let b = p.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || matches!(b[2], b'\\' | b'/'));
    drive.then(|| b[0] as char)
}

/// Whether a component names the same file with and without `\\?\`: no
/// device's name, no dot or space at its end.
fn plain_windows_name(n: &str) -> bool {
    let stem = n.split('.').next().unwrap_or(n).trim_end().to_ascii_uppercase();
    let numbered = |d: &str| stem.strip_prefix(d).is_some_and(|k| k.chars().count() == 1 && "123456789\u{b9}\u{b2}\u{b3}".contains(k));
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT");
    !device && !n.ends_with(['.', ' ']) && !n.contains('/')
}

/// The Windows path a `file:` URI names: `file:///C:/a%20b`,
/// `file:///c%3A/a%20b` (VS Code's form) and `file://localhost/C:/a%20b`
/// are `C:\a b`, `file://host/share/a` is `\\host\share\a`. None for
/// another scheme, a path without a drive, an escape that is not UTF-8
/// text, and a name holding a separator or a NUL.
pub fn windows_path_of_uri(uri: &str) -> Option<String> {
    let (scheme, rest) = uri.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = rest.split_once('/')?;
    let names = path.split('/').map(unescape).collect::<Option<Vec<String>>>()?;
    if names.iter().any(|n| n.contains(['\\', '/', '\0'])) {
        return None;
    }
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return Some(format!(r"\\{}\{}", unescape(host)?, names.join("\\")));
    }
    let drive = names.first().filter(|d| d.len() == 2).and_then(|d| drive_of(d))?;
    Some(format!("{}:\\{}", drive.to_ascii_uppercase(), names[1..].join("\\")))
}

/// The `file:` URI of an absolute Windows path: `C:\a b` is
/// `file:///C:/a%20b`, `\\host\share\a` is `file://host/share/a`. None for
/// a relative path.
pub fn uri_of_windows_path(p: &str) -> Option<String> {
    let p = plain_windows_path(p).replace('\\', "/");
    let escaped = |names: &str| names.split('/').map(escape).collect::<Vec<_>>().join("/");
    if let Some(d) = drive_of(&p) {
        return Some(format!("file:///{}:/{}", d, escaped(p.get(3..).unwrap_or(""))));
    }
    let share = p.strip_prefix("//").filter(|s| !s.starts_with(['?', '.', '/']) && s.contains('/'))?;
    Some(format!("file://{}", escaped(share)))
}

/// The text of a URI's component, its `%XX` escapes decoded; None when an
/// escape is not one, or the bytes are not UTF-8 text.
fn unescape(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        if c != b'%' {
            out.push(c);
            continue;
        }
        let mut digit = || b.next().and_then(|d| (d as char).to_digit(16));
        let (hi, lo) = (digit()?, digit()?);
        out.push((hi * 16 + lo) as u8);
    }
    String::from_utf8(out).ok()
}

/// A path's component as a URI writes it: the unreserved characters of RFC
/// 3986 as they are, any other byte as `%XX`.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// An environment variable's directory: None when it is not set, or empty.
fn dir_of_env(name: &str) -> Option<PathBuf> {
    std::env::var(name).ok().filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The user's home directory: `$HOME`; on Windows `%USERPROFILE%`.
pub fn home_dir() -> Option<PathBuf> {
    dir_of_env(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

/// The directory of the user's caches, where pat keeps its own (`pat`,
/// `pat-lsp`): `$XDG_CACHE_HOME`, else `~/.cache`, on Windows
/// `%LOCALAPPDATA%`; the temporary directory when there is none.
pub fn user_cache_dir() -> PathBuf {
    let own = if cfg!(windows) { dir_of_env("LOCALAPPDATA") } else { home_dir().map(|h| h.join(".cache")) };
    dir_of_env("XDG_CACHE_HOME").or(own).unwrap_or_else(std::env::temp_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_windows_path_has_no_prefix_and_an_upper_case_drive() {
        for (given, plain) in [
            (r"\\?\C:\Users\me\a.pat", r"C:\Users\me\a.pat"),
            (r"\\?\c:\x", r"C:\x"),
            (r"\\?\C:\", r"C:\"),
            (r"c:\x y\é.pat", r"C:\x y\é.pat"),
            (r"C:", r"C:"),
            (r"\\?\UNC\host\share\a.pat", r"\\host\share\a.pat"),
            (r"\\host\share\a.pat", r"\\host\share\a.pat"),
            (r"src\main.pat", r"src\main.pat"),
            // only the prefix names these
            (r"\\?\C:\x\nul", r"\\?\C:\x\nul"),
            (r"\\?\C:\x\com1.txt", r"\\?\C:\x\com1.txt"),
            (r"\\?\C:\x\a.", r"\\?\C:\x\a."),
            (r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\a", r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\a"),
            // names that only look like a device's
            (r"\\?\C:\x\common\null.pat", r"C:\x\common\null.pat"),
        ] {
            assert_eq!(plain_windows_path(given), plain, "{}", given);
        }
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(plain_windows_path(&long), long);
    }

    #[test]
    fn a_file_uri_names_its_windows_path() {
        for (uri, path) in [
            ("file:///C:/Users/me/a.pat", r"C:\Users\me\a.pat"),
            ("file:///c%3A/Users/me/a.pat", r"C:\Users\me\a.pat"),
            ("file:///c%3a/Users/me/a.pat", r"C:\Users\me\a.pat"),
            ("file:///c:/a%20b/%C3%A9t%C3%A9.pat", r"C:\a b\été.pat"),
            ("file:///c%3A/100%25%20%23x.pat", r"C:\100% #x.pat"),
            ("FILE://localhost/C:/a.pat", r"C:\a.pat"),
            ("file:///C:/", r"C:\"),
            ("file:///C:/a.pat?q#f", r"C:\a.pat"),
            ("file://host/share/a%20b.pat", r"\\host\share\a b.pat"),
        ] {
            assert_eq!(windows_path_of_uri(uri).as_deref(), Some(path), "{}", uri);
        }
        for uri in ["untitled:Untitled-1", "http://x/C:/a.pat", "file:///home/me/a.pat", "file:///C:/a%2", "file:///C:/a%zz", "file:///C:/%ff", "file:///C:/a%5Cb", "file:///C:/a%00", "file:///C%3A%5Cx", ""] {
            assert_eq!(windows_path_of_uri(uri), None, "{}", uri);
        }
    }

    #[test]
    fn a_windows_path_has_a_file_uri_and_comes_back() {
        for (path, uri) in [
            (r"C:\Users\me\a.pat", "file:///C:/Users/me/a.pat"),
            (r"c:\a b\été.pat", "file:///C:/a%20b/%C3%A9t%C3%A9.pat"),
            (r"C:\100% #x?.pat", "file:///C:/100%25%20%23x%3F.pat"),
            (r"C:\pat/runtime/std/fs.pat", "file:///C:/pat/runtime/std/fs.pat"),
            (r"\\?\C:\a.pat", "file:///C:/a.pat"),
            (r"C:\", "file:///C:/"),
            (r"\\host\share\a b.pat", "file://host/share/a%20b.pat"),
        ] {
            assert_eq!(uri_of_windows_path(path).as_deref(), Some(uri), "{}", path);
            let back = plain_windows_path(path).replace('/', "\\");
            assert_eq!(windows_path_of_uri(uri), Some(back), "{}", uri);
        }
        for path in [r"src\a.pat", r"\a.pat", "a.pat", r"\\?\Volume{0}\a", r"\\.\pipe\x"] {
            assert_eq!(uri_of_windows_path(path), None, "{}", path);
        }
    }

    #[test]
    fn a_canonical_path_can_be_joined() {
        let d = std::env::temp_dir().join(format!("pat_paths_{} é", std::process::id()));
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::write(d.join("b.txt"), "b").unwrap();
        let a = canonical(&d.join("a")).unwrap();
        assert!(a.is_absolute() && !a.to_string_lossy().starts_with(r"\\?\"), "{}", a.display());
        assert_eq!(canonical(&a.join("../b.txt")).unwrap(), canonical(&d.join("b.txt")).unwrap());
        assert!(canonical(&d.join("none")).is_err());
        assert_eq!(canonical_or_same(&d.join("none")), d.join("none"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
