//! Interactive REPL for pat: line editing (arrows, history, raw mode) and
//! multi-line block assembly.
//!
//! Line editing reads the terminal byte-by-byte (via `stty`, no external
//! crates): canonical mode, echo and signals are turned off, but output
//! post-processing stays on (opost onlcr), so every `\n` printed anywhere —
//! banner, prompt, errors, snippet output — still comes out as `\r\n`.
//! Up/down walk the history, left/right move the cursor, home/end jump,
//! backspace deletes, ctrl-C cancels the line, ctrl-D on an empty line
//! exits. When stdin is not a TTY (piped input), it falls back to plain
//! line reading — same block logic, no editing.
//!
//! Like Python's REPL: the history persists between sessions (in
//! $PAT_HISTORY, default ~/.pat_history; only interactively, piped input
//! records nothing), and the last echoed value is bound to `_`.

use crate::interp::{to_display, Interp, Signal, Value};
use crate::lexer::{Token, TokenKind};
use std::io::{Read, Write};
use std::process::ExitCode;

/// What evaluates the snippets: the interpreter (the reference), or the
/// JIT (each snippet compiled in memory; `run` is the runtime's snippet
/// runner, linked into `pat`).
pub enum Backend<'a> {
    Interp,
    Jit(&'a dyn Fn(*const u8, *const u8) -> i32),
}

/// A snippet evaluator over either backend.
enum Session<'a> {
    Interp(Interp),
    Jit(crate::codegen::JitSession, &'a dyn Fn(*const u8, *const u8) -> i32),
}

pub fn run(backend: Backend) -> ExitCode {
    let mut session = match backend {
        Backend::Interp => Session::Interp(Interp::new()),
        Backend::Jit(f) => Session::Jit(crate::codegen::JitSession::new(), f),
    };
    let interp = &mut session;
    let mut editor = LineEditor::new();
    let what = if matches!(interp, Session::Jit(..)) { "compiled in memory" } else { "interpreted" };
    println!("pat {} — interactive, {} (ctrl-D to exit)", env!("CARGO_PKG_VERSION"), what);
    let mut buffer = String::new();
    let mut in_block = false;
    let mut base_indent = 0usize;
    let mut pending: Option<String> = None;
    loop {
        let prompt = if buffer.is_empty() { ">>> " } else { "... " };
        let line = match pending.take() {
            Some(p) => Some(p),
            None => editor.read_line(prompt),
        };
        let Some(line) = line else { break }; // ctrl-D / EOF
        if editor.cancelled {
            // ctrl-C: discard the current input
            editor.cancelled = false;
            buffer.clear();
            in_block = false;
            continue;
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            // a blank line ends a block
            if !buffer.is_empty() {
                eval_buffer(interp, &buffer);
                buffer.clear();
                in_block = false;
            }
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if in_block && indent <= base_indent {
            // a dedent ends the block — unless the line continues it at
            // the same indent (`except:`/`finally:`/`elif:`/`else:`/
            // `case:` are part of the same statement)
            if is_block_continuation(trimmed) {
                buffer.push_str(&line);
                buffer.push('\n');
                continue;
            }
            // a dedent ends the block; this line is the next statement
            eval_buffer(interp, &buffer);
            buffer.clear();
            in_block = false;
            pending = Some(line);
            continue;
        }
        buffer.push_str(&line);
        buffer.push('\n');
        // (the line after the decorators opens the block)
        if !in_block && buffer.lines().rev().skip(1).all(|l| l.starts_with('@')) {
            base_indent = indent;
            in_block = ends_with_colon(trimmed);
        }
        if !in_block && !is_incomplete(&buffer) {
            eval_buffer(interp, &buffer);
            buffer.clear();
        }
    }
    if !buffer.is_empty() {
        eval_buffer(interp, &buffer);
    }
    ExitCode::SUCCESS
}

fn eval_buffer(session: &mut Session, buf: &str) {
    let interp = match session {
        Session::Interp(i) => i,
        Session::Jit(s, run) => {
            if let Err(msg) = s.eval(buf, *run) {
                if !msg.is_empty() {
                    eprintln!("error: {}", msg);
                }
            }
            std::io::stdout().flush().ok();
            return;
        }
    };
    let result = interp.eval_snippet(buf);
    print!("{}", interp.take_output());
    std::io::stdout().flush().ok();
    match result {
        Ok(Some(v)) => {
            if !matches!(v, Value::None) {
                println!("{}", to_display(&v));
            }
        }
        Ok(None) => {}
        Err(sig) => {
            // the REPL is the runtime boundary: it reports panics (and
            // continues) without the "error:" prefix
            let msg = interp.signal_message(&sig);
            if matches!(sig, Signal::Panic(_)) {
                eprintln!("{}", msg);
            } else {
                eprintln!("error: {}", msg);
            }
        }
    }
}

// ----- line editor -----

struct LineEditor {
    history: Vec<String>,
    hist_index: usize,
    cancelled: bool,
    saved_term: Option<String>,
    /// append handle to the history file (None when not interactive or the
    /// file can't be opened — the REPL never fails over history)
    hist_out: Option<std::fs::File>,
}

/// At most this many history entries are kept; the oldest are trimmed.
const MAX_HISTORY: usize = 1000;

/// The history file: $PAT_HISTORY if set and non-empty, else
/// ~/.pat_history (Python's ~/.python_history analog).
fn history_path() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("PAT_HISTORY") {
        if !p.is_empty() {
            return Some(std::path::PathBuf::from(p));
        }
    }
    Some(crate::paths::home_dir()?.join(".pat_history"))
}

/// Load the history file: the entries (blank lines skipped, consecutive
/// duplicates collapsed), capped to the last MAX_HISTORY — the file is
/// rewritten trimmed when it grew past that. Returns the entries and an
/// append handle for the session.
fn load_history(path: &std::path::Path) -> (Vec<String>, Option<std::fs::File>) {
    let out = std::fs::OpenOptions::new().create(true).append(true).open(path).ok();
    let Ok(text) = std::fs::read_to_string(path) else {
        return (Vec::new(), out);
    };
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        if l.is_empty() || lines.last().map(|p| p.as_str()) == Some(l) {
            continue;
        }
        lines.push(l.to_string());
    }
    if lines.len() > MAX_HISTORY {
        lines.drain(..lines.len() - MAX_HISTORY);
        if let Ok(mut f) = std::fs::File::create(path) {
            for l in &lines {
                let _ = writeln!(f, "{}", l);
            }
        }
    }
    (lines, out)
}

impl LineEditor {
    fn new() -> LineEditor {
        let saved_term = enable_raw_mode();
        // history persists between sessions, but only interactively (a TTY):
        // piped input is script-like and records nothing, as in Python
        let (history, hist_out) = match &saved_term {
            Some(_) => match history_path() {
                Some(p) => load_history(&p),
                None => (Vec::new(), None),
            },
            None => (Vec::new(), None),
        };
        let hist_index = history.len();
        LineEditor {
            history,
            hist_index,
            cancelled: false,
            saved_term,
            hist_out,
        }
    }

    fn read_line(&mut self, prompt: &str) -> Option<String> {
        self.cancelled = false;
        match &self.saved_term {
            Some(_) => self.read_line_raw(prompt),
            None => self.read_line_plain(prompt),
        }
    }

    fn read_line_plain(&mut self, prompt: &str) -> Option<String> {
        print!("{}", prompt);
        std::io::stdout().flush().ok();
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) => None,
            // (ctrl-D is a character to Windows's console, which edits the
            // line: ctrl-Z ends its input)
            Ok(_) if line.trim_end_matches(['\r', '\n']) == "\u{4}" => None,
            Ok(_) => {
                let line = line.trim_end_matches('\n').to_string();
                if !line.is_empty() && self.history.last() != Some(&line) {
                    self.history.push(line.clone());
                }
                self.hist_index = self.history.len();
                Some(line)
            }
            Err(_) => None,
        }
    }

    fn read_line_raw(&mut self, prompt: &str) -> Option<String> {
        let mut line: Vec<u8> = Vec::new();
        let mut cursor = 0usize;
        let stdin = std::io::stdin();
        let mut bytes = stdin.lock().bytes();
        print!("{}", prompt);
        std::io::stdout().flush().ok();
        loop {
            let b = match bytes.next() {
                Some(Ok(b)) => b,
                _ => {
                    // EOF: accept the line if non-empty, else exit
                    if line.is_empty() {
                        return None;
                    }
                    println!();
                    std::io::stdout().flush().ok();
                    return Some(self.finish_line(line));
                }
            };
            match b {
                b'\r' | b'\n' => {
                    // onlcr is on: the newline comes out as \r\n, so the
                    // next prompt starts at column 0
                    println!();
                    std::io::stdout().flush().ok();
                    return Some(self.finish_line(line));
                }
                0x7f | 0x08 => {
                    // backspace: delete the char before the cursor
                    if cursor > 0 {
                        let mut start = cursor - 1;
                        while start > 0 && (line[start] & 0xC0) == 0x80 {
                            start -= 1;
                        }
                        line.drain(start..cursor);
                        cursor = start;
                        redraw(prompt, &line, cursor);
                    }
                }
                0x03 => {
                    // ctrl-C: cancel the line
                    println!("^C");
                    std::io::stdout().flush().ok();
                    self.cancelled = true;
                    return Some(String::new());
                }
                0x04 => {
                    // ctrl-D: exit on an empty line
                    if line.is_empty() {
                        println!();
                        return None;
                    }
                }
                0x1b => match bytes.next() {
                    // CSI (ESC [ x) and SS3 (ESC O x, application cursor
                    // mode) both carry the arrows
                    Some(Ok(b'[')) | Some(Ok(b'O')) => match bytes.next() {
                        Some(Ok(b'A')) => {
                            // up: older history entry
                            if self.hist_index > 0 {
                                self.hist_index -= 1;
                                line = self.history[self.hist_index].clone().into_bytes();
                                cursor = line.len();
                                redraw(prompt, &line, cursor);
                            }
                        }
                        Some(Ok(b'B')) => {
                            // down: newer history entry (past the end = empty)
                            if self.hist_index < self.history.len() {
                                self.hist_index += 1;
                                line = if self.hist_index == self.history.len() {
                                    Vec::new()
                                } else {
                                    self.history[self.hist_index].clone().into_bytes()
                                };
                                cursor = line.len();
                                redraw(prompt, &line, cursor);
                            }
                        }
                        Some(Ok(b'C')) => {
                            if cursor < line.len() {
                                cursor = next_boundary(&line, cursor);
                                redraw(prompt, &line, cursor);
                            }
                        }
                        Some(Ok(b'D')) => {
                            if cursor > 0 {
                                cursor = prev_boundary(&line, cursor);
                                redraw(prompt, &line, cursor);
                            }
                        }
                        Some(Ok(b'H')) | Some(Ok(b'1')) | Some(Ok(b'7')) => {
                            cursor = 0;
                            redraw(prompt, &line, cursor);
                            swallow_tilde(&mut bytes);
                        }
                        Some(Ok(b'F')) | Some(Ok(b'4')) | Some(Ok(b'8')) => {
                            cursor = line.len();
                            redraw(prompt, &line, cursor);
                            swallow_tilde(&mut bytes);
                        }
                        _ => {}
                    },
                    _ => {}
                },
                b if b >= 0x20 => {
                    // a character whole: a UTF-8 lead byte brings its
                    // continuation bytes
                    let mut ch = vec![b];
                    let more = match b {
                        0xC0..=0xDF => 1,
                        0xE0..=0xEF => 2,
                        0xF0..=0xF7 => 3,
                        _ => 0,
                    };
                    for _ in 0..more {
                        match bytes.next() {
                            Some(Ok(c)) if c & 0xC0 == 0x80 => ch.push(c),
                            _ => break,
                        }
                    }
                    if std::str::from_utf8(&ch).is_ok() {
                        line.splice(cursor..cursor, ch.iter().copied());
                        cursor += ch.len();
                        redraw(prompt, &line, cursor);
                    }
                }
                _ => {}
            }
        }
    }

    fn finish_line(&mut self, line: Vec<u8>) -> String {
        let line = String::from_utf8_lossy(&line).into_owned();
        if !line.is_empty() && self.history.last() != Some(&line) {
            self.history.push(line.clone());
            if let Some(f) = &mut self.hist_out {
                let _ = writeln!(f, "{}", line);
                let _ = f.flush();
            }
        }
        self.hist_index = self.history.len();
        line
    }
}

impl Drop for LineEditor {
    fn drop(&mut self) {
        if let Some(saved) = &self.saved_term {
            let _ = std::process::Command::new("stty")
                .arg(saved)
                .stdin(std::process::Stdio::inherit())
                .status();
        }
    }
}

/// The byte offset of the character after the one at `at` (a UTF-8
/// boundary).
fn next_boundary(line: &[u8], at: usize) -> usize {
    let mut i = (at + 1).min(line.len());
    while i < line.len() && line[i] & 0xC0 == 0x80 {
        i += 1;
    }
    i
}

/// The byte offset of the character before `at` (a UTF-8 boundary).
fn prev_boundary(line: &[u8], at: usize) -> usize {
    let mut i = at.saturating_sub(1);
    while i > 0 && line[i] & 0xC0 == 0x80 {
        i -= 1;
    }
    i
}

/// Consume the `~` terminator of an `ESC [ 1~`-style sequence (the byte
/// arrives with the rest of the escape; anything else is left alone).
fn swallow_tilde(bytes: &mut impl Iterator<Item = std::io::Result<u8>>) {
    if let Some(Ok(b'~')) = bytes.next() {}
}

fn redraw(prompt: &str, line: &[u8], cursor: usize) {
    let mut out = String::new();
    out.push('\r');
    out.push_str(prompt);
    out.push_str(&String::from_utf8_lossy(line));
    out.push_str("\x1b[K"); // clear to end of line
    // back over the characters after the cursor (columns, not bytes)
    let after = String::from_utf8_lossy(&line[cursor.min(line.len())..]).chars().count();
    if after > 0 {
        out.push_str(&format!("\x1b[{}D", after));
    }
    print!("{}", out);
    std::io::stdout().flush().ok();
}

/// Input flags for line editing: canonical mode, echo and signals off (we
/// read bytes and handle ctrl-C/ctrl-D ourselves), output flow control
/// off — but output post-processing left ON (`opost onlcr`), so a `\n`
/// printed by any part of the program still comes out as `\r\n` and the
/// prompts never cascade down the right margin (`stty raw` would clear
/// opost and cause exactly that).
#[cfg(unix)]
const EDIT_FLAGS: [&str; 10] = [
    "-icanon", "-echo", "-isig", "-ixon", "opost", "onlcr", "min", "1", "time", "0",
];

/// The lines come from the Windows console, which edits them itself
/// (arrows, history).
#[cfg(windows)]
fn enable_raw_mode() -> Option<String> {
    None
}

#[cfg(unix)]
fn enable_raw_mode() -> Option<String> {
    // stty operates on stdin, so the child must inherit the terminal —
    // Command::output() would give it a null stdin and stty would fail,
    // leaving the REPL in cooked mode where no arrow key works
    let inherit = std::process::Stdio::inherit;
    let out = std::process::Command::new("stty")
        .arg("-g")
        .stdin(inherit())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    // a killed earlier process may have left the terminal in -icanon:
    // normalize to sane first, and save THAT as the baseline
    let all = std::process::Command::new("stty")
        .arg("-a")
        .stdin(inherit())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&all.stdout);
    if text.contains("-icanon") {
        std::process::Command::new("stty").arg("sane").stdin(inherit()).status().ok()?;
        let out = std::process::Command::new("stty")
            .arg("-g")
            .stdin(inherit())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let saved = String::from_utf8(out.stdout).ok()?.trim().to_string();
        let status = std::process::Command::new("stty")
            .args(EDIT_FLAGS)
            .stdin(inherit())
            .status()
            .ok()?;
        if !status.success() {
            return None;
        }
        return Some(saved);
    }
    let saved = String::from_utf8(out.stdout).ok()?.trim().to_string();
    let status = std::process::Command::new("stty")
        .args(EDIT_FLAGS)
        .stdin(inherit())
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    Some(saved)
}

// ----- block assembly helpers -----

fn lex_tokens(src: &str) -> Option<Vec<Token>> {
    let mut src = src.to_string();
    if !src.ends_with('\n') {
        src.push('\n');
    }
    crate::lexer::lex(&src).ok()
}

/// Does the line end with `:` (ignoring trailing comments/strings)?
/// Does the line continue a block at the same indent? `except:`/
/// `finally:`/`elif:`/`else:`/`case:` are part of the same statement
/// as the block opener (`try:`/`if:`/`match:`), so a dedented line
/// starting with one of them continues the block.
fn is_block_continuation(line: &str) -> bool {
    let t = line.trim_start();
    for kw in ["except", "finally", "elif", "else", "case"] {
        if t == kw || t.starts_with(&format!("{}:", kw)) || t.starts_with(&format!("{} ", kw)) {
            return true;
        }
    }
    false
}

fn ends_with_colon(line: &str) -> bool {
    let Some(tokens) = lex_tokens(line) else { return false };
    let mut last = None;
    for t in &tokens {
        match t.kind {
            TokenKind::Newline | TokenKind::Eof | TokenKind::Indent | TokenKind::Dedent => {}
            _ => last = Some(t.kind.clone()),
        }
    }
    matches!(last, Some(TokenKind::Colon))
}

/// Is the buffer an incomplete statement? In pat, lines continue only
/// inside brackets (implicit joining) or after a trailing `\` (explicit
/// continuation). A trailing operator is an immediate syntax error, as in
/// Python — there is no operator-continuation. A decorator is followed by
/// what it decorates.
fn is_incomplete(buf: &str) -> bool {
    if buf.trim_end().ends_with('\\') || buf.trim_end().lines().last().is_some_and(|l| l.starts_with('@')) {
        return true;
    }
    let Some(tokens) = lex_tokens(buf) else { return false };
    let mut depth = 0i32;
    for t in &tokens {
        match &t.kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth -= 1,
            _ => {}
        }
    }
    depth > 0
}

#[cfg(test)]
mod tests {
    /// The line editor's cursor moves by characters: from the end of
    /// "aé😀b" left goes 7, 3, 1, 0 bytes in, right back.
    #[test]
    fn cursor_moves_by_characters() {
        let line = "a\u{e9}\u{1F600}b".as_bytes();
        let mut at = line.len();
        let mut lefts = Vec::new();
        while at > 0 {
            at = super::prev_boundary(line, at);
            lefts.push(at);
        }
        assert_eq!(lefts, [7, 3, 1, 0]);
        let mut rights = Vec::new();
        while at < line.len() {
            at = super::next_boundary(line, at);
            rights.push(at);
        }
        assert_eq!(rights, [1, 3, 7, 8]);
    }

    use super::*;

    #[test]
    fn history_load_skips_blanks_dedups_and_caps() {
        let dir = std::env::temp_dir().join(format!("pat_repl_hist_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hist");
        let mut text = String::new();
        text.push_str("first\n\nsecond\nsecond\n"); // blank skipped, consecutive dup collapsed
        for i in 0..(MAX_HISTORY + 5) {
            text.push_str(&format!("line{}\n", i));
        }
        std::fs::write(&path, &text).unwrap();
        let (lines, _out) = load_history(&path);
        assert_eq!(lines.len(), MAX_HISTORY);
        // 2 + 1005 entries, capped to the last 1000: "first", "second",
        // line0..=line4 are trimmed
        assert_eq!(lines[0], "line5");
        assert_eq!(lines.last().unwrap(), &format!("line{}", MAX_HISTORY + 4));
        // the file was rewritten trimmed
        let kept = std::fs::read_to_string(&path).unwrap();
        assert_eq!(kept.lines().count(), MAX_HISTORY);
        assert!(!kept.contains("first"));
        assert!(kept.ends_with(&format!("line{}\n", MAX_HISTORY + 4)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn history_load_small_file() {
        let dir = std::env::temp_dir().join(format!("pat_repl_hist_small_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hist");
        std::fs::write(&path, "a\n\nb\nb\nc\n").unwrap();
        let (lines, _out) = load_history(&path);
        assert_eq!(lines, vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        // the file is not rewritten when under the cap
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n\nb\nb\nc\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn colon_detection_ignores_comments_and_strings() {
        assert!(ends_with_colon("def f():"));
        assert!(ends_with_colon("def f():  # a comment"));
        assert!(!ends_with_colon("x = 1"));
        assert!(!ends_with_colon("x = \"a:\""));
        assert!(!ends_with_colon("d = {\"a\": 1}"));
    }

    #[test]
    fn incomplete_detection() {
        assert!(is_incomplete("x = [1,"));
        assert!(is_incomplete("x = (1 +"));
        assert!(is_incomplete("x = 1 + \\"));
        assert!(is_incomplete("@copy"));
        assert!(!is_incomplete("@copy\nclass C:"));
        assert!(!is_incomplete("x = 1 + 2"));
        assert!(!is_incomplete("x = 1 +")); // trailing operator: immediate error in pat
        assert!(!is_incomplete("def f():\n    return 1\n"));
    }
}

#[cfg(test)]
mod block_continuation_tests {
    use super::is_block_continuation;

    #[test]
    fn block_continuation_keywords() {
        // `except:`/`finally:`/`elif:`/`else:`/`case:` continue a block
        // at the same indent
        assert!(is_block_continuation("except:"));
        assert!(is_block_continuation("except ValueError as e:"));
        assert!(is_block_continuation("finally:"));
        assert!(is_block_continuation("elif x > 0:"));
        assert!(is_block_continuation("else:"));
        assert!(is_block_continuation("case Some(v):"));
        assert!(is_block_continuation("  except:"));
        // other lines do not continue a block
        assert!(!is_block_continuation("print(1)"));
        assert!(!is_block_continuation("x = 1"));
        // a variable whose name starts with a keyword does not continue
        assert!(!is_block_continuation("elsewhere = 1"));
        assert!(!is_block_continuation("casey = 1"));
        assert!(!is_block_continuation("excepting = 1"));
    }
}
