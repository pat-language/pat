//! The programs that the tests of child processes start (`cat`, `echo`,
//! `sh -c` with a script of a few words), for a system that has them not:
//! Windows. One program, which its own file's name tells what to be.

use std::io::{Read, Write};

/// What a command reads: this process's descriptor, or what the one before
/// it in a pipeline wrote.
enum Input<'a> {
    Number(i32),
    Bytes(&'a [u8]),
}

extern "C" {
    fn _read(fd: i32, to: *mut u8, n: u32) -> i32;
    fn _setmode(fd: i32, mode: i32) -> i32;
}

impl Read for Input<'_> {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Input::Bytes(b) => b.read(to),
            Input::Number(0) => {
                use std::os::windows::io::{AsRawHandle, FromRawHandle};
                // (without Rust's buffer: what is not read stays there)
                let h = std::io::stdin().as_raw_handle();
                std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(h) }).read(to)
            }
            Input::Number(fd) => unsafe {
                _setmode(*fd, 0x8000);
                let n = _read(*fd, to.as_mut_ptr(), to.len() as u32);
                usize::try_from(n).map_err(|_| std::io::Error::last_os_error())
            },
        }
    }
}

/// `printf`'s escapes, and its format said again until no argument is left.
fn printf(args: &[String]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::new(), args[1..].iter());
    loop {
        let before = rest.len();
        let mut f = args[0].bytes().peekable();
        while let Some(b) = f.next() {
            match (b, f.peek().copied()) {
                (b'%', Some(b's')) => {
                    f.next();
                    out.extend(rest.next().map_or(&b""[..], |a| a.as_bytes()));
                }
                (b'\\', Some(b'0'..=b'7')) => {
                    let mut n = 0u32;
                    for _ in 0..3 {
                        let Some(d) = f.next_if(|d| (b'0'..=b'7').contains(d)) else { break };
                        n = n * 8 + (d - b'0') as u32;
                    }
                    out.push(n as u8);
                }
                (b'\\', Some(b'n')) => {
                    f.next();
                    out.push(b'\n');
                }
                _ => out.push(b),
            }
        }
        if rest.len() == 0 || rest.len() == before {
            return out;
        }
    }
}

/// One command; `out` and `err` take what it says as it comes.
fn tool(words: &[String], mut input: Input, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let args = &words[1..];
    let n = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok());
    let mut all = Vec::new();
    match words[0].as_str() {
        "true" => {}
        "echo" => all = (args.join(" ") + "\n").into_bytes(),
        "printf" => all = printf(args),
        "pwd" => {
            let d = std::env::current_dir().unwrap();
            // (`/` is the root of the drive)
            all = if d.parent().is_none() { b"/\n".to_vec() } else { format!("{}\n", d.display()).into_bytes() };
        }
        "sleep" => std::thread::sleep(std::time::Duration::from_secs_f64(args[0].parse().unwrap())),
        "cat" if args.is_empty() => {
            let mut some = vec![0; 1 << 16];
            loop {
                match input.read(&mut some) {
                    Ok(0) => break,
                    Ok(n) if out.write_all(&some[..n]).is_err() => return 1,
                    Ok(_) => {}
                    Err(e) => {
                        let _ = writeln!(err, "cat: {}", e);
                        return 1;
                    }
                }
            }
        }
        "cat" => {
            for a in args {
                match std::fs::read(a) {
                    Ok(b) => all.extend(b),
                    Err(e) => {
                        let _ = writeln!(err, "cat: {}: {}", a, e);
                        return 1;
                    }
                }
            }
        }
        "head" if args[0] == "-c" => all = vec![0; n(1).unwrap() as usize], // (of /dev/zero)
        "head" => {
            let lines = args[0][1..].parse().unwrap();
            let (mut b, mut seen) = ([0], 0);
            while seen < lines && input.read(&mut b).is_ok_and(|n| n > 0) {
                all.push(b[0]);
                seen += (b[0] == b'\n') as usize;
            }
        }
        "sort" | "wc" | "tr" => {
            input.read_to_end(&mut all).unwrap();
            all = match (words[0].as_str(), args[0..].first().map(String::as_str)) {
                ("sort", _) => {
                    let mut lines: Vec<&[u8]> = all.split_inclusive(|b| *b == b'\n').collect();
                    lines.sort();
                    lines.concat()
                }
                (_, Some("-l")) => format!("{}\n", all.iter().filter(|b| **b == b'\n').count()).into_bytes(),
                (_, Some("-c")) => format!("{}\n", all.len()).into_bytes(),
                (_, Some("-d")) => all.into_iter().filter(|b| *b != args[1].as_bytes()[0]).collect(),
                _ => all.into_iter().map(|b| if b == 0 { args[1].as_bytes()[0] } else { b }).collect(), // (`tr '\0' c`)
            };
        }
        // each argument on a line, as this program has it
        "args" => all = args.iter().map(|a| format!("{:?}\n", a)).collect::<String>().into_bytes(),
        // the handles this process has that are files, pipes or consoles
        "handles" => all = format!("{}\n", handles()).into_bytes(),
        other => {
            let _ = writeln!(err, "{}: not one of these tools", other);
            return 127;
        }
    }
    (out.write_all(&all).is_err() || out.flush().is_err()) as i32
}

/// How many handles below 4096 are files or pipes, beside the three of the
/// standard streams.
fn handles() -> usize {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileType(h: usize) -> u32;
        fn GetStdHandle(which: u32) -> usize;
    }
    let own: Vec<usize> = (0..3).map(|i| unsafe { GetStdHandle((-10i32 - i) as u32) }).collect();
    (1..1024).map(|i| i * 4).filter(|h| !own.contains(h) && matches!(unsafe { GetFileType(*h) }, 1 | 3)).count()
}

/// A script cut at a character that is not between quotes.
fn cut(script: &str, at: char) -> Vec<String> {
    let (mut parts, mut quote) = (vec![String::new()], None);
    for c in script.chars() {
        match quote {
            None if c == at => {
                parts.push(String::new());
                continue;
            }
            None if c == '\'' || c == '"' => quote = Some(c),
            Some(q) if c == q => quote = None,
            _ => {}
        }
        parts.last_mut().unwrap().push(c);
    }
    parts
}

struct Shell {
    /// `$0`, `$1`...
    given: Vec<String>,
    read: std::collections::HashMap<String, String>,
}

impl Shell {
    /// A command's words: quotes, `\`, `$NAME`, `$1` and `"$@"`.
    fn words(&self, text: &str) -> Vec<String> {
        let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
        let mut it = text.chars().peekable();
        while let Some(c) = it.next() {
            match (quote, c) {
                (None, ' ') => words.extend(word.take()),
                (None, '\'' | '"') => {
                    quote = Some(c);
                    word.get_or_insert_with(String::new);
                }
                (Some(q), _) if c == q => quote = None,
                (None, '\\') => word.get_or_insert_with(String::new).extend(it.next()),
                (Some('\''), _) => word.get_or_insert_with(String::new).push(c),
                (_, '$') if it.peek() == Some(&'@') => {
                    it.next();
                    let mut all = self.given[1..].iter();
                    word.get_or_insert_with(String::new).push_str(all.next().map_or("", |a| a));
                    for a in all {
                        words.extend(word.replace(a.clone()));
                    }
                }
                (_, '$') => {
                    let mut name = String::new();
                    while let Some(c) = it.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                        name.push(c);
                    }
                    let value = self.read.get(&name).cloned().or_else(|| std::env::var(&name).ok()).unwrap_or_default();
                    if !value.is_empty() {
                        word.get_or_insert_with(String::new).push_str(&value);
                    }
                }
                _ => word.get_or_insert_with(String::new).push(c),
            }
        }
        words.extend(word);
        words
    }

    /// Run a script: its status.
    fn run(&mut self, script: &str) -> i32 {
        let mut status = 0;
        for line in cut(script, ';') {
            let mut piped: Option<Vec<u8>> = None;
            let commands = cut(&line, '|');
            for (i, text) in commands.iter().enumerate() {
                let (mut words, mut from, mut to, mut quiet) = (Vec::new(), 0, 1, false);
                for w in self.words(text) {
                    match w.as_str() {
                        ">&2" => to = 2,
                        "2>/dev/null" => quiet = true,
                        w if w.starts_with("<&") => from = w[2..].parse().unwrap(),
                        _ => words.push(w),
                    }
                }
                let input = match &piped {
                    Some(b) => Input::Bytes(b),
                    None => Input::Number(from),
                };
                match words.first().map(String::as_str) {
                    None => continue,
                    Some("exit") => return words[1].parse().unwrap(),
                    Some("read") => {
                        let (mut line, mut b, mut input) = (Vec::new(), [0], input);
                        while input.read(&mut b).is_ok_and(|n| n > 0) && b[0] != b'\n' {
                            line.push(b[0]);
                        }
                        self.read.insert(words[1].clone(), String::from_utf8(line).unwrap());
                        continue;
                    }
                    _ => {}
                }
                let mut made = Vec::new();
                let mut err: Box<dyn Write> = if quiet { Box::new(std::io::sink()) } else { Box::new(std::io::stderr()) };
                status = if to == 2 {
                    tool(&words, input, &mut std::io::stderr(), &mut err)
                } else if i + 1 < commands.len() {
                    tool(&words, input, &mut made, &mut err)
                } else {
                    tool(&words, input, &mut raw_output(), &mut err)
                };
                piped = Some(made);
            }
        }
        status
    }
}

/// Standard output without Rust's buffer, and as bytes.
fn raw_output() -> impl Write {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    struct Out(std::mem::ManuallyDrop<std::fs::File>);
    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    Out(std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(std::io::stdout().as_raw_handle()) }))
}

/// A command that git starts by the shell it finds in PATH: the system's own
/// runs it, the next one there.
fn of_git(args: &[String]) -> i32 {
    let here = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let rest: Vec<_> = std::env::split_paths(&path).filter(|d| *d != here).collect();
    let Some(sh) = rest.iter().map(|d| d.join("sh.exe")).find(|p| p.is_file()) else {
        eprintln!("sh: no other shell in PATH");
        return 127;
    };
    let status = std::process::Command::new(sh).args(args).env("PATH", std::env::join_paths(&rest).unwrap()).status();
    status.ok().and_then(|s| s.code()).unwrap_or(1)
}

fn main() {
    let mut words: Vec<String> = std::env::args().collect();
    words[0] = std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().into_owned();
    let status = if words[0] == "sh" && words.get(2).is_some_and(|s| s.starts_with("git-")) {
        of_git(&words[1..])
    } else if words[0] == "sh" {
        // (`sh -c SCRIPT $0 $1...`)
        let given = if words.len() > 3 { words[3..].to_vec() } else { vec!["sh".to_string()] };
        Shell { given, read: Default::default() }.run(&words[2])
    } else {
        tool(&words, Input::Number(0), &mut raw_output(), &mut std::io::stderr())
    };
    std::process::exit(status);
}
