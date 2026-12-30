//! patc — the pat language compiler front-end.
//!
//! Phase 1: lexer + parser. Reads a `.pat` file, tokenizes it, parses it into
//! an AST, and reports success or a spanned error.
//!
//! usage: patc <file.pat> [--tokens] [--ast]

use patc::{check, hir, lexer, parser};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut path: Option<String> = None;
    let mut show_tokens = false;
    let mut show_ast = false;
    let mut show_hir = false;
    let mut check_only = false;
    let mut release = false;
    let mut output: Option<String> = None;
    let mut opts = patc::codegen::BuildOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--tokens" => show_tokens = true,
            "--ast" => show_ast = true,
            "--hir" => show_hir = true,
            "--check" => check_only = true,
            "--release" => release = true,
            "--offline" => patc::deps::set_offline(),
            "--lib" => opts.lib = true,
            "--web" => opts.web = true,
            "--no-overflow-checks" => opts.no_overflow_checks = true,
            "--pymodule" => opts.pymodule = true,
            patc::codegen::PLATFORM_FLAG => opts.platform = true,
            "--target" => {
                i += 1;
                let Some(t) = args.get(i) else {
                    eprintln!("error: --target requires a target ({})", patc::codegen::target_names());
                    return ExitCode::FAILURE;
                };
                if let Err(e) = opts.set_target(t) {
                    eprintln!("error: {}", e);
                    return ExitCode::FAILURE;
                }
            }
            "--link" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: --link requires a library name");
                    return ExitCode::FAILURE;
                }
                opts.link.push(args[i].clone());
            }
            "-o" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: -o requires an output path");
                    return ExitCode::FAILURE;
                }
                output = Some(args[i].clone());
            }
            "-h" | "--help" => {
                eprintln!("usage: patc <file.pat> [--tokens] [--ast] [--hir] [--check] [-o <out>] [--release] [--no-overflow-checks] [--lib] [--pymodule] [--link <name>] [--target {}] [--platform] [--web] [--offline]", patc::codegen::target_names().replace(", ", "|"));
                eprintln!("  --target aarch64-none, x86_64-none: no operating system; -o <out>.a writes a static library, -o <out>.o the program's object (spec/tooling.md)");
                eprintln!("  --target aarch64-edios: a program of edios, a small operating system; the same outputs");
                eprintln!("  --platform: the file is the platform module of the target's system; -o <out>.o writes its object (spec/tooling.md)");
                return ExitCode::SUCCESS;
            }
            _ if path.is_none() => path = Some(arg.to_string()),
            _ => {
                eprintln!("error: unexpected argument '{}'", arg);
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }
    let Some(path) = path else {
        eprintln!("usage: patc <file.pat> [--tokens] [--ast]");
        return ExitCode::FAILURE;
    };
    #[cfg(windows)]
    if output.is_some() {
        eprintln!("error: {}: run the program with `pat run --interp`", patc::interp::win::unsupported_text("a native build (`-o`)"));
        return ExitCode::FAILURE;
    }
    // a file inside a project: the manifest's [build] section provides the
    // defaults (CLI flags override)
    let project = match patc::project::find_project(Path::new(&path)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", e);
            return ExitCode::FAILURE;
        }
    };
    if let Some(p) = project {
        // the git dependencies resolved, locked and fetched
        if let Err(e) = patc::deps::prepare(&p) {
            eprintln!("{}", e);
            return ExitCode::FAILURE;
        }
        let b = &p.build;
        release = release || b.release;
        opts.no_overflow_checks = opts.no_overflow_checks || b.no_overflow_checks;
        opts.wasm = opts.wasm || (opts.freestanding.is_none() && b.target.as_deref() == Some("wasm"));
        opts.lib = opts.lib || b.lib;
        opts.pymodule = opts.pymodule || b.pymodule;
        let mut link = b.link.clone();
        link.extend(opts.link.drain(..));
        opts.link = link;
        if opts.cflags.is_empty() {
            opts.cflags = b.cflags.clone();
        }
        // the packages' native libraries, built and linked
        let natives = match patc::project::natives(&p) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("{}", e);
                return ExitCode::FAILURE;
            }
        };
        for n in natives {
            let built = match &opts.target {
                Some(t) => n.build_for(t).map(|a| n.link_args_for(&a, t)),
                None => n.build().map(|(a, _)| n.link_args(&a)),
            };
            match built {
                Ok(args) => opts.link_args.extend(args),
                Err(e) => {
                    eprintln!("error: {}", e);
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    let src = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read {}: {}", path, e);
            return ExitCode::FAILURE;
        }
    };
    // the module loader: the entry file and, transitively, its imports
    // (spec/modules.md); each file is linted (docstrings)
    let program = match patc::modules::load_program_auto(Path::new(&path), &|_| None) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", e);
            return ExitCode::FAILURE;
        }
    };
    if show_tokens {
        for m in &program.modules {
            // every module loaded has lexed; an error is still shown
            match lexer::lex(&m.src) {
                Ok(tokens) => {
                    for t in &tokens {
                        println!("{}:{}:{}: {:?}", m.path.display(), t.span.line, t.span.col, t.kind);
                    }
                }
                Err(e) => {
                    eprintln!("{}:{}", m.path.display(), e);
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    if show_ast {
        for m in &program.modules {
            println!("{:#?}", m.ast);
        }
    }
    // the docstring lint (spec/style.md): missing docstrings are errors,
    // incomplete ones warnings
    let mut lint_failed = false;
    for m in &program.modules {
        let p = m.path.to_string_lossy().to_string();
        if patc::lint::report_all(&p, &patc::lint::check_module(&m.ast)) {
            lint_failed = true;
        }
    }
    if lint_failed {
        return ExitCode::FAILURE;
    }
    let module_count = program.modules.len();
    let top_level = program.modules.last().map(|m| m.ast.stmts.len()).unwrap_or(0);
    let hir_module = match patc::modules::link(&program) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{}", e);
            return ExitCode::FAILURE;
        }
    };
    if show_hir {
        println!("{:#?}", hir_module);
    }
    if check_only {
        // the runtime library's pat definitions (sorted, the std modules
        // written in pat) belong to the program, as `pat check` and the
        // builds see them
        let hir_module = match patc::codegen::with_runtime_library(&hir_module) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("{}: error: {}", path, e);
                return ExitCode::FAILURE;
            }
        };
        return match patc::codegen::check_program(&hir_module) {
            Ok(()) => {
                println!("{}: checked OK", path);
                ExitCode::SUCCESS
            }
            Err(e) => {
                let file = patc::codegen::library_file_name(e.span.file).or_else(|| program.modules.get(e.span.file).map(|m| m.path.to_string_lossy().to_string())).unwrap_or_else(|| path.clone());
                eprintln!("{}:{}:{}: error: {}", file, e.span.line, e.span.col, e.message);
                ExitCode::FAILURE
            }
        };
    }
    if let Some(out) = output {
        // compile to a native binary: Cranelift (dev) or LLVM (release);
        // the wasm target and those without a system go through LLVM
        let result = if release || opts.llvm_only() {
            patc::codegen::compile_release_path_with(Path::new(&path), Path::new(&out), &opts)
        } else {
            patc::codegen::compile_path_with(Path::new(&path), Path::new(&out), &opts)
        };
        return match result {
            Ok(()) => {
                println!("{}: compiled to {}{}", path, out, opts.target_note(release));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{}", patc::codegen::build_error_report(&path, &e));
                ExitCode::FAILURE
            }
        };
    }
    println!("{}: parsed OK ({} top-level statements, {} module(s))", path, top_level, module_count);
    ExitCode::SUCCESS
}
