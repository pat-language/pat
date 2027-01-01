//! `patfmt` — the canonical formatter.
//!
//! usage: patfmt [-w | --check] <file.pat | file.md>...
//!
//! Without a flag the formatted text is printed to stdout (one file).
//! `-w` rewrites the files in place; `--check` prints the names of the
//! files that are not formatted and exits 1 (0 when all are), without
//! writing anything. `-` reads stdin.
//!
//! A Markdown file (`.md`, `.markdown`) has its ` ```pat ` blocks
//! formatted as snippets (docstrings kept as written, never added);
//! every other byte is kept. A block that does not parse is reported
//! with its line in the Markdown file and left as written.

use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut write = false;
    let mut check = false;
    let mut files = Vec::new();
    for a in &args {
        match a.as_str() {
            "-w" | "--write" => write = true,
            "--check" => check = true,
            "--version" => {
                println!("{}", patc::version_line("patfmt"));
                return ExitCode::SUCCESS;
            }
            "-h" | "--help" => {
                eprintln!("usage: patfmt [-w | --check] <file.pat | file.md>...");
                return ExitCode::SUCCESS;
            }
            _ => files.push(a.clone()),
        }
    }
    if files.is_empty() {
        eprintln!("usage: patfmt [-w | --check] <file.pat | file.md>...");
        return ExitCode::FAILURE;
    }
    if write && check {
        eprintln!("patfmt: -w and --check are exclusive");
        return ExitCode::FAILURE;
    }
    // stdin has no file to write back: its text goes to stdout
    if write && files.iter().any(|f| f == "-") {
        eprintln!("patfmt: -w cannot write stdin back (`patfmt -` writes it to stdout)");
        return ExitCode::FAILURE;
    }
    if !write && !check && files.len() > 1 {
        eprintln!("patfmt: several files need -w or --check");
        return ExitCode::FAILURE;
    }
    let mut status = ExitCode::SUCCESS;
    for path in &files {
        let src = if path == "-" {
            let mut s = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut s) {
                eprintln!("patfmt: cannot read stdin: {}", e);
                return ExitCode::FAILURE;
            }
            s
        } else {
            match std::fs::read_to_string(path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("patfmt: cannot read {}: {}", path, e);
                    status = ExitCode::FAILURE;
                    continue;
                }
            }
        };
        let (text, form) = patc::fmt::read_form(&src, cfg!(windows));
        let out = if path.ends_with(".md") || path.ends_with(".markdown") {
            let (out, errors) = patc::fmt::format_markdown(&text);
            for e in &errors {
                eprintln!("{}:{}", path, e);
                status = ExitCode::FAILURE;
            }
            out
        } else {
            match patc::fmt::format_source(&text) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("{}:{}", path, e);
                    status = ExitCode::FAILURE;
                    continue;
                }
            }
        };
        let out = patc::fmt::with_form(out, form);
        if check {
            if out != src {
                println!("{}", path);
                status = ExitCode::FAILURE;
            }
        } else if write {
            if out != src {
                if let Err(e) = std::fs::write(path, &out) {
                    eprintln!("patfmt: cannot write {}: {}", path, e);
                    status = ExitCode::FAILURE;
                }
            }
        } else {
            print!("{}", out);
        }
    }
    status
}
