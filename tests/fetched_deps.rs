//! Git dependencies end to end (spec/tooling.md, "Git dependencies"):
//! packages in local repositories made here, fetched into a cache of
//! the test's own, chosen by minimal version selection, locked, built
//! and run; a moved tag, offline builds, branches and `pat update`.
//! No network.

use std::path::{Path, PathBuf};
use std::process::Command;

fn base(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pat_fetched_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    patc::paths::canonical(&d).unwrap()
}

/// `pat` in `dir` with its own cache: (ok, stdout, stderr).
fn pat(dir: &Path, cache: &Path, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pat"));
    cmd.args(args).current_dir(dir).env("XDG_CACHE_HOME", cache).env_remove("PAT_OFFLINE");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("cannot run pat");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
}

fn vcs(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("cannot run git");
    assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository on branch `main`.
fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    vcs(dir, &["init", "-q"]);
    vcs(dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
}

fn commit(dir: &Path, msg: &str) {
    vcs(dir, &["add", "-A"]);
    vcs(dir, &["commit", "-q", "-m", msg]);
}

/// A package `name` (src/<module>.pat) whose function `f` returns `body`.
fn write_pkg(dir: &Path, name: &str, deps: &str, module: &str, imports: &str, body: &str) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("pat.toml"), format!("[package]\nname = \"{}\"\nentry = \"src/{}.pat\"\n\n[dependencies]\n{}", name, module, deps)).unwrap();
    std::fs::write(
        dir.join("src").join(format!("{}.pat", module)),
        format!("\"\"\"{}.\"\"\"\n{}\ndef f() -> str:\n    \"\"\"A value.\n\n    returns: it.\n    \"\"\"\n    return {}\n", name, imports, body),
    )
    .unwrap();
}

fn write_app(app: &Path, deps: &str, imports: &str, print: &str) {
    std::fs::create_dir_all(app).unwrap();
    std::fs::write(app.join("pat.toml"), format!("[package]\nname = \"app\"\nentry = \"main.pat\"\n\n[dependencies]\n{}", deps)).unwrap();
    std::fs::write(app.join("main.pat"), format!("\"\"\"App.\"\"\"\n{}\ndef main():\n    \"\"\"Run.\"\"\"\n    print({})\n", imports, print)).unwrap();
}

#[test]
fn tagged_packages_selection_lock_offline_and_moved_tag() {
    let d = base("tags");
    let cache = d.join("cache");
    // json: v1.0.0, v1.1.0
    let json = d.join("json");
    repo(&json);
    write_pkg(&json, "json", "", "enc", "", "\"json 1.0\"");
    commit(&json, "1.0");
    vcs(&json, &["tag", "v1.0.0"]);
    write_pkg(&json, "json", "", "enc", "", "\"json 1.1\"");
    commit(&json, "1.1");
    vcs(&json, &["tag", "v1.1.0"]);
    // web v0.1.0 needs json v1.0.0
    let web = d.join("web");
    repo(&web);
    write_pkg(&web, "web", &format!("json = {{ git = \"{}\", tag = \"v1.0.0\" }}\n", json.display()), "page", "\nfrom json.enc import f as jf\n", "\"web+\" + jf()");
    commit(&web, "0.1");
    vcs(&web, &["tag", "v0.1.0"]);
    // the app needs web v0.1.0
    let app = d.join("app");
    let web_dep = format!("web = {{ git = \"{}\", tag = \"v0.1.0\" }}\n", web.display());
    write_app(&app, &web_dep, "\nfrom web.page import f\n", "f()");
    let (ok, out, err) = pat(&app, &cache, &["run"], &[]);
    assert!(ok, "{}{}", out, err);
    assert_eq!(out, "web+json 1.0\n");
    assert!(err.contains("fetching web v0.1.0 (") && err.contains("fetching json v1.0.0 ("), "{}", err);
    let lock = std::fs::read_to_string(app.join("pat.lock")).unwrap();
    assert!(lock.contains("version = \"v1.0.0\"") && lock.contains("version = \"v0.1.0\""), "{}", lock);
    // a second run: nothing fetched
    let (ok, out, err) = pat(&app, &cache, &["run"], &[]);
    assert!(ok, "{}", err);
    assert_eq!(out, "web+json 1.0\n");
    assert!(!err.contains("fetching"), "{}", err);
    // the app asks for json v1.1.0 too: the highest minimum wins
    write_app(&app, &format!("{}json = {{ git = \"{}/\", tag = \"v1.1.0\" }}\n", web_dep, json.display()), "\nfrom web.page import f\n", "f()");
    let (ok, out, err) = pat(&app, &cache, &["run"], &[]);
    assert!(ok, "{}", err);
    assert_eq!(out, "web+json 1.1\n");
    let lock = std::fs::read_to_string(app.join("pat.lock")).unwrap();
    assert!(lock.contains("version = \"v1.1.0\"") && !lock.contains("version = \"v1.0.0\""), "{}", lock);
    // built, the binary runs
    let (ok, out, err) = pat(&app, &cache, &["build"], &[]);
    assert!(ok, "{}{}", out, err);
    let run = Command::new(app.join("target/debug/app")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "web+json 1.1\n");
    // offline: an empty cache is an error, the filled one works
    let empty = d.join("cache_empty");
    let (ok, _, err) = pat(&app, &empty, &["run", "--offline"], &[]);
    assert!(!ok);
    assert!(err.contains("offline"), "{}", err);
    let (ok, _, err) = pat(&app, &empty, &["check"], &[("PAT_OFFLINE", "1")]);
    assert!(!ok && err.contains("offline"), "{}", err);
    let (ok, out, err) = pat(&app, &cache, &["run", "--offline"], &[]);
    assert!(ok, "{}", err);
    assert_eq!(out, "web+json 1.1\n");
    // `pat update json`: the app's tag raised to the newest v1 release
    write_pkg(&json, "json", "", "enc", "", "\"json 1.2\"");
    commit(&json, "1.2");
    vcs(&json, &["tag", "v1.2.0"]);
    vcs(&json, &["tag", "v2.0.0"]);
    let (ok, out, err) = pat(&app, &cache, &["update", "json"], &[]);
    assert!(ok, "{}{}", out, err);
    assert!(out.contains("json v1.1.0 -> v1.2.0"), "{}", out);
    assert!(std::fs::read_to_string(app.join("pat.toml")).unwrap().contains("tag = \"v1.2.0\""));
    let (ok, out, err) = pat(&app, &cache, &["run"], &[]);
    assert!(ok, "{}", err);
    assert_eq!(out, "web+json 1.2\n");
    // the tag moved upstream: a fresh cache with the lock is an error
    std::fs::write(json.join("extra.txt"), "x").unwrap();
    commit(&json, "moved");
    vcs(&json, &["tag", "-f", "v1.2.0"]);
    let (ok, _, err) = pat(&app, &d.join("cache_moved"), &["run"], &[]);
    assert!(!ok);
    assert!(err.contains("tag v1.2.0") && err.contains("the tag was moved"), "{}", err);
    // a fetched package's path dependency leaving its repository
    let bad = d.join("bad");
    repo(&bad);
    write_pkg(&bad, "bad", "up = { path = \"..\" }\n", "m", "", "\"bad\"");
    commit(&bad, "bad");
    vcs(&bad, &["tag", "v0.1.0"]);
    let app2 = d.join("app2");
    write_app(&app2, &format!("bad = {{ git = \"{}\", tag = \"v0.1.0\" }}\n", bad.display()), "\nfrom bad.m import f\n", "f()");
    let (ok, _, err) = pat(&app2, &cache, &["run"], &[]);
    assert!(!ok);
    assert!(err.contains("leaves its repository"), "{}", err);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn branches_stay_locked_until_update() {
    let d = base("branch");
    let cache = d.join("cache");
    let lib = d.join("lib");
    repo(&lib);
    write_pkg(&lib, "lib", "", "m", "", "\"one\"");
    commit(&lib, "one");
    let app = d.join("app");
    write_app(&app, &format!("lib = {{ git = \"{}\", branch = \"main\" }}\n", lib.display()), "\nfrom lib.m import f\n", "f()");
    let (ok, out, err) = pat(&app, &cache, &["fetch"], &[]);
    assert!(ok, "{}", err);
    assert!(out.contains("1 package(s) locked"), "{}", out);
    assert!(err.contains("fetching lib main@"), "{}", err);
    let (ok, out, err) = pat(&app, &cache, &["run"], &[]);
    assert!(ok, "{}", err);
    assert_eq!(out, "one\n");
    // a new commit on the branch: the lock keeps the old one
    write_pkg(&lib, "lib", "", "m", "", "\"two\"");
    commit(&lib, "two");
    let (ok, out, _) = pat(&app, &cache, &["run"], &[]);
    assert!(ok);
    assert_eq!(out, "one\n");
    // `pat update`: the tip again
    let (ok, out, err) = pat(&app, &cache, &["update"], &[]);
    assert!(ok, "{}", err);
    assert!(out.contains("lib main "), "{}", out);
    let (ok, out, err) = pat(&app, &cache, &["run"], &[]);
    assert!(ok, "{}", err);
    assert_eq!(out, "two\n");
    // a path-only project is left alone: no lock
    let plain = d.join("plain");
    write_app(&plain, "", "", "\"plain\"");
    let (ok, out, _) = pat(&plain, &cache, &["run"], &[]);
    assert!(ok);
    assert_eq!(out, "plain\n");
    assert!(!plain.join("pat.lock").exists());
    let _ = std::fs::remove_dir_all(&d);
}

/// The language server never fetches: a dependency the lock or the cache
/// lacks is a diagnostic on its import.
#[test]
fn language_server_reports_an_unfetched_dependency_on_its_import() {
    let d = base("lsp");
    let app = d.join("app");
    write_app(&app, "lib = { git = \"https://example.invalid/lib\", tag = \"v1.0.0\" }\n", "\nfrom lib.m import f\n", "f()");
    let a = patc::lsp::analyze(&app.join("main.pat"), &|_| None);
    let diag = a.diagnostics.iter().find(|d| d.message.contains("run `pat fetch`")).unwrap_or_else(|| panic!("{:?}", a.diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()));
    assert_eq!(diag.line, 3);
    assert!(diag.path.ends_with("main.pat"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn check_fetches_for_a_nested_project() {
    // app has no git dependency; its harness/ (a project of its own,
    // depending on app's source as patapi's conformance harness does)
    // depends on json by tag: `pat check` in app checks harness/'s file
    // and fetches json for it
    let d = base("nested");
    let cache = d.join("cache");
    let json = d.join("json");
    repo(&json);
    write_pkg(&json, "json", "", "json", "", "\"j\"");
    commit(&json, "json");
    vcs(&json, &["tag", "v1.0.0"]);
    let app = d.join("app");
    write_app(&app, "", "", "\"a\"");
    let h = app.join("harness");
    std::fs::create_dir_all(&h).unwrap();
    std::fs::write(
        h.join("pat.toml"),
        format!("[package]\nname = \"harness\"\nentry = \"run.pat\"\n\n[dependencies]\napp = {{ path = \"..\" }}\njson = {{ git = \"{}\", tag = \"v1.0.0\" }}\n", json.display()),
    )
    .unwrap();
    std::fs::write(h.join("run.pat"), "\"\"\"Harness.\"\"\"\nfrom json.json import f\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f())\n").unwrap();
    // the project's files are the ones git tracks
    repo(&app);
    commit(&app, "app");
    let (ok, out, err) = pat(&app, &cache, &["check"], &[]);
    assert!(ok, "{}{}", out, err);
    assert!(err.contains("fetching json v1.0.0"), "{}", err);
    assert!(h.join("pat.lock").is_file());
    assert!(!app.join("pat.lock").exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_path_dependency_of_the_project_replaces_a_fetched_one() {
    // lib depends on json by tag; app takes lib by tag and its own
    // working copy of json by path: app's json replaces lib's, which is
    // neither fetched nor locked
    let d = base("replace");
    let cache = d.join("cache");
    let json = d.join("json");
    repo(&json);
    write_pkg(&json, "json", "", "json", "", "\"fetched\"");
    commit(&json, "json");
    vcs(&json, &["tag", "v1.0.0"]);
    let lib = d.join("lib");
    repo(&lib);
    write_pkg(
        &lib,
        "lib",
        &format!("json = {{ git = \"{}\", tag = \"v1.0.0\" }}\n", json.display()),
        "lib",
        "from json.json import f as jf\n",
        "jf()",
    );
    commit(&lib, "lib");
    vcs(&lib, &["tag", "v1.0.0"]);
    let local = d.join("json-local");
    write_pkg(&local, "json", "", "json", "", "\"local\"");
    let app = d.join("app");
    write_app(
        &app,
        &format!("lib = {{ git = \"{}\", tag = \"v1.0.0\" }}\njson = {{ path = \"{}\" }}\n", lib.display(), local.join("src").display()),
        "from lib.lib import f\n",
        "f()",
    );
    let (ok, out, err) = pat(&app, &cache, &["run", "main.pat"], &[]);
    assert!(ok, "{}{}", out, err);
    assert_eq!(out.trim(), "local", "{}", err);
    assert!(err.contains("fetching lib v1.0.0"), "{}", err);
    assert!(!err.contains("fetching json"), "{}", err);
    let lock = std::fs::read_to_string(app.join("pat.lock")).unwrap();
    assert!(!lock.contains("name = \"json\""), "{}", lock);
    // offline, from the lock
    let (ok, out, err) = pat(&app, &cache, &["run", "main.pat"], &[("PAT_OFFLINE", "1")]);
    assert!(ok && out.trim() == "local", "{}{}", out, err);
    // one level down: top takes mid by path, and mid's path dependency on
    // json replaces lib's fetched one
    let mid = d.join("mid");
    write_pkg(
        &mid,
        "mid",
        &format!("lib = {{ git = \"{}\", tag = \"v1.0.0\" }}\njson = {{ path = \"{}\" }}\n", lib.display(), local.join("src").display()),
        "mid",
        "from lib.lib import f as lf\n",
        "lf()",
    );
    let top = d.join("top");
    write_app(&top, &format!("mid = {{ path = \"{}\" }}\n", mid.join("src").display()), "from mid.mid import f\n", "f()");
    let (ok, out, err) = pat(&top, &cache, &["run", "main.pat"], &[]);
    assert!(ok, "{}{}", out, err);
    assert_eq!(out.trim(), "local", "{}", err);
    let lock = std::fs::read_to_string(top.join("pat.lock")).unwrap();
    assert!(lock.contains("name = \"lib\"") && !lock.contains("name = \"json\""), "{}", lock);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_lock_that_does_not_match_its_entries_is_refused() {
    let d = base("tampered");
    let cache = d.join("cache");
    let geo = d.join("geo");
    repo(&geo);
    write_pkg(&geo, "geo", "", "vec", "", "\"geo\"");
    commit(&geo, "1");
    vcs(&geo, &["tag", "v0.1.0"]);
    let other = d.join("other");
    repo(&other);
    write_pkg(&other, "geo", "", "vec", "", "\"other\"");
    commit(&other, "1");
    let app = d.join("app");
    write_app(&app, &format!("geo = {{ git = \"{}\", tag = \"v0.1.0\" }}\n", geo.display()), "\nfrom geo.vec import f\n", "f()");
    let (ok, out, err) = pat(&app, &cache, &["run"], &[]);
    assert!(ok, "{}{}", out, err);
    assert_eq!(out, "geo\n");
    let good = std::fs::read_to_string(app.join("pat.lock")).unwrap();
    let fresh = d.join("cache_fresh");
    // a package fetched from another repository than its identity's
    let swapped = good.replace(&format!("git = {:?}", geo.display().to_string()), &format!("git = {:?}", other.display().to_string()));
    assert_ne!(swapped, good);
    std::fs::write(app.join("pat.lock"), &swapped).unwrap();
    let (ok, _, err) = pat(&app, &fresh, &["check"], &[]);
    assert!(!ok && err.contains("is not the repository of") && err.contains("delete pat.lock"), "{}", err);
    assert!(!err.contains("fetching"), "{}", err);
    // an extra package whose identity leaves the cache, and a git option for a URL
    for extra in [
        "\n[[package]]\nname = \"x\"\nurl = \"../../x\"\ngit = \"/x\"\nversion = \"v0.1.0\"\ncommit = \"0000000000000000000000000000000000000000\"\ndir = \"\"\n",
        "\n[[package]]\nname = \"x\"\nurl = \"x\"\ngit = \"--upload-pack=touch\"\nversion = \"v0.1.0\"\ncommit = \"0000000000000000000000000000000000000000\"\ndir = \"\"\n",
    ] {
        std::fs::write(app.join("pat.lock"), format!("{}{}", good, extra)).unwrap();
        let (ok, _, err) = pat(&app, &fresh, &["check"], &[]);
        assert!(!ok && err.contains("package `x`") && err.contains("delete pat.lock"), "{}", err);
        assert!(!err.contains("fetching"), "{}", err);
    }
    // removed, the lock is made again
    std::fs::remove_file(app.join("pat.lock")).unwrap();
    let (ok, out, err) = pat(&app, &fresh, &["run"], &[]);
    assert!(ok && out == "geo\n", "{}{}", out, err);
}
