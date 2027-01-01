//! Tests for the pat interpreter prototype.

use super::*;

fn run(src: &str) -> Result<String, String> {
    let mut interp = Interp::new();
    match interp.run_source(src) {
        Ok(()) => Ok(interp.output()),
        Err(sig) => Err(interp.signal_message(&sig)),
    }
}

#[test]
fn arithmetic_and_print() {
    let out = run("def main():\n    print(1 + 2 * 3)\n").unwrap();
    assert_eq!(out, "7\n");
}

#[test]
fn while_loop() {
    let src = "def main():\n    var i = 1\n    var sum = 0\n    while i <= 5:\n        sum += i\n        i += 1\n    print(sum)\n";
    assert_eq!(run(src).unwrap(), "15\n");
}

#[test]
fn recursion() {
    let src = "def fib(n: int) -> int:\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n\ndef main():\n    print(fib(10))\n";
    assert_eq!(run(src).unwrap(), "55\n");
}

#[test]
fn class_and_operator_overloading() {
    let src = "class Vec2:\n    x: float\n    y: float\n\n    @trait(Add)\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        return Vec2(self.x + other.x, self.y + other.y)\n\ndef main():\n    var a = Vec2(1.0, 2.0)\n    var b = Vec2(3.0, 4.0)\n    var c = a + b\n    print(c.x, c.y)\n";
    assert_eq!(run(src).unwrap(), "4.0 6.0\n");
}

#[test]
fn move_semantics() {
    let src = "def main():\n    var xs = [1, 2, 3]\n    var ys = move xs\n    print(ys)\n    print(xs)\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("moved"), "{}", err);
}

#[test]
fn match_on_option() {
    let src = "def main():\n    var opt = Some(42)\n    match opt:\n        case Some(v):\n            print(v)\n        case None:\n            print(0)\n";
    assert_eq!(run(src).unwrap(), "42\n");
}

#[test]
fn exceptions_and_result() {
    let src = "class ParseError:\n    msg: str\n\n    @trait(Error)\n    def message(self) -> str:\n        return self.msg\n\ndef parse(s: str) -> Result[int, ParseError]:\n    if s == \"\":\n        return Err(ParseError(\"empty\"))\n    return Ok(7)\n\ndef main():\n    var n = parse(\"x\")?\n    print(n)\n    try:\n        parse(\"\")?\n    except ParseError as e:\n        print(e.message())\n";
    assert_eq!(run(src).unwrap(), "7\nempty\n");
}

#[test]
fn fstring_and_comprehension() {
    let src = "def main():\n    var xs = [1, 2, 3]\n    var ys = [x * x for x in xs]\n    print(f\"ys = {ys}\")\n";
    assert_eq!(run(src).unwrap(), "ys = [1, 4, 9]\n");
}

#[test]
fn spawn_join_error_propagation() {
    let src = "def boom() -> int:\n    raise ValueError(\"boom\")\n\ndef main():\n    var t = spawn boom()\n    try:\n        t.join()\n    except ValueError as e:\n        print(e.message())\n";
    assert_eq!(run(src).unwrap(), "boom\n");
}

#[test]
fn repl_snippet_echo_and_persistence() {
    let mut interp = Interp::new();
    let eval = |interp: &mut Interp, src: &str| interp.eval_snippet(src).ok().expect("snippet failed");
    let v = eval(&mut interp, "1 + 2");
    assert!(matches!(v, Some(Value::Int(3))));
    let v = eval(&mut interp, "var x = 5");
    assert!(v.is_none());
    let v = eval(&mut interp, "x * 2");
    assert!(matches!(v, Some(Value::Int(10))));
    // definitions persist across snippets
    eval(&mut interp, "def double(n: int) -> int:\n    return n * 2\n");
    let v = eval(&mut interp, "double(21)");
    assert!(matches!(v, Some(Value::Int(42))));
}

#[test]
fn type_function() {
    let src = "class Vec2:\n    x: float\n    y: float\n\ndef main():\n    print(type(42) == int)\n    print(type(2.5) == float)\n    print(type(\"x\") == str)\n    print(type([1, 2]) == list)\n    print(type(true) == bool)\n    print(type(Some(1)) == Option)\n    print(type(Vec2(1.0, 2.0)) == Vec2)\n    print(type(42) == str)\n    print(int(2.5), float(1), str(42), bool(0))\n";
    assert_eq!(
        run(src).unwrap(),
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\n2 1.0 42 false\n"
    );
}

/// A file of the temporary directory, its path as a program's text can
/// quote it: `/` between its names on Windows too.
fn scratch_file(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(name);
    match cfg!(windows) {
        true => path.to_str().unwrap().replace('\\', "/").into(),
        false => path,
    }
}

#[test]
fn with_statement_writes_file() {
    let path = scratch_file("pat_interp_test.txt");
    let src = format!(
        "from std.fs import open\n\ndef main():\n    with var f = open(\"{}\", \"w\"):\n        f.write(\"hello\")\n    print(\"written\")\n",
        path.display()
    );
    assert_eq!(run(&src).unwrap(), "written\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    std::fs::remove_file(&path).ok();
}

#[test]
fn with_on_result_binds_ok_and_raises_err() {
    // `with` on a Result binds the Ok value; an Err raises at the `with`
    // and is catchable as the error type.
    let path = scratch_file("pat_interp_test_with.txt");
    let src = format!(
        "from std.fs import open, read_file\n\ndef main():\n    with var f = open(\"{}\", \"w\"):\n        f.write(\"hello\")\n    var r = read_file(\"{}\")\n    match r:\n        case Ok(s):\n            print(s)\n        case Err(e):\n            print(\"err\")\n    try:\n        with var g = open(\"pat_definitely_missing_xyz.txt\", \"r\"):\n            print(\"inside\")\n    except IoError as e:\n        print(\"caught\")\n",
        path.display(),
        path.display()
    );
    assert_eq!(run(&src).unwrap(), "hello\ncaught\n");
    std::fs::remove_file(&path).ok();
}

#[test]
fn question_mark_on_result() {
    // `?` unwraps Ok and re-raises Err.
    let path = scratch_file("pat_interp_test_qm.txt");
    let src = format!(
        "from std.fs import read_file, write_file\n\ndef main() -> Result[none, IoError]:\n    write_file(\"{}\", \"data\")?\n    var s = read_file(\"{}\")?\n    print(s)\n    return Ok(none)\n",
        path.display(),
        path.display()
    );
    assert_eq!(run(&src).unwrap(), "data\n");
    std::fs::remove_file(&path).ok();
    // an Err from `?` propagates out of main
    let src = "from std.fs import read_file\n\ndef main() -> Result[none, IoError]:\n    var s = read_file(\"pat_definitely_missing_xyz.txt\")?\n    return Ok(none)\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("IoError"), "{}", err);
}

#[test]
fn class_body_methods_run() {
    // inherent method + `@trait` operator declared in the class body
    let src = "class Vec2:\n    x: float\n    y: float\n\n    def det(self) -> float:\n        return self.x + self.y\n\n    @trait(Add)\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        return Vec2(self.x + other.x, self.y + other.y)\n\ndef main():\n    var a = Vec2(1.0, 2.0)\n    var b = Vec2(3.0, 4.0)\n    print(a.det())\n    print((a + b).x)\n";
    assert_eq!(run(src).unwrap(), "3.0\n4.0\n");
}

#[test]
fn enum_with_methods_run() {
    // enums declare methods in their body
    let src = "enum Shape:\n    Circle(float)\n    Empty\n\n    def area(self) -> float:\n        match self:\n            case Circle(r):\n                return 3.14 * r * r\n            case Empty:\n                return 0.0\n\ndef main():\n    print(Circle(2.0).area())\n    print(Empty.area())\n";
    assert_eq!(run(src).unwrap(), "12.56\n0.0\n");
}

#[test]
fn generic_class_with_method_run() {
    let src = "class Pair[A, B]:\n    first: A\n    second: B\n\n    def swap(self) -> Pair[B, A]:\n        return Pair(self.second, self.first)\n\ndef main():\n    var p = Pair(1, \"one\")\n    var q = p.swap()\n    print(q.first, q.second)\n";
    assert_eq!(run(src).unwrap(), "one 1\n");
}

#[test]
fn mutating_method_requires_var_receiver() {
    // `l = ...` is immutable: `l.append(...)` is rejected (spec/ownership.md)
    let src = "def main():\n    l = [0, 2, 3]\n    l.append(1)\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot call mutating method `append` on immutable binding `l`"), "{}", err);
    // `var l = ...` is mutable: append works
    let src = "def main():\n    var l = [0, 2, 3]\n    l.append(4)\n    print(l[3])\n";
    assert_eq!(run(src).unwrap(), "4\n");
    // field assignment on an immutable binding is rejected
    let src = "class P:\n    x: int\n\ndef main():\n    p = P(1)\n    p.x = 2\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot assign to field of immutable binding `p`"), "{}", err);
    // index assignment on an immutable binding is rejected
    let src = "def main():\n    l = [0, 2, 3]\n    l[0] = 5\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot index-assign to immutable binding `l`"), "{}", err);
    // `self` is mutable inside a `var self` method, immutable in `self`
    let src = "class P:\n    x: int\n\n    def set(var self, v: int):\n        self.x = v\n\ndef main():\n    var p = P(1)\n    p.set(2)\n    print(p.x)\n";
    assert_eq!(run(src).unwrap(), "2\n");
    let src = "class P:\n    x: int\n\n    def set(self, v: int):\n        self.x = v\n\ndef main():\n    var p = P(1)\n    p.set(2)\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot assign to field of immutable binding `self`"), "{}", err);
}

#[test]
fn case_bindings_and_file_handles_are_mutable_as_compiled() {
    // a `case` binding is a local copy: a `var self` method may be called
    // on it, as the checker and the compiled modes allow
    let src = "class C:\n    n: int\n\n    def bump(var self) -> int:\n        self.n += 1\n        return self.n\n\ndef get() -> Result[C, ValueError]:\n    return Ok(C(1))\n\ndef main():\n    match get():\n        case Ok(c):\n            print(c.bump())\n        case Err(e):\n            print(e)\n";
    assert_eq!(run(src).unwrap(), "2\n");
    // a File's write and close take a shared receiver (runtime/std/fs.pat)
    let path = scratch_file(&format!("pat_interp_file_{}.txt", std::process::id()));
    let src = format!("def main() throws IoError:\n    f = open(\"{}\", \"w\")?\n    f.write(\"x\")?\n    f.close()\n    print(read_file(\"{}\")?)\n", path.display(), path.display());
    assert_eq!(run(&src).unwrap(), "x\n");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn mut_ref_param_is_mutable_through() {
    // a `var T` param is a mutable borrow: mutation-through (method
    // call, index assign) is allowed (spec/ownership.md §3)
    let src = "def bump(xs: var list[int]):\n    xs.append(1)\n\ndef main():\n    var l = [41]\n    bump(l)\n    print(l)\n";
    assert_eq!(run(src).unwrap(), "[41, 1]\n");
    let src = "def bump(xs: var list[int]):\n    xs[0] = 9\n\ndef main():\n    var l = [41]\n    bump(l)\n    print(l)\n";
    assert_eq!(run(src).unwrap(), "[9]\n");
    // an assignment of the param (the checker rejects one in the source;
    // `o.take()` lowers to one) gives the caller's place its value
    let src = "def bump(xs: var list[int]):\n    xs = [1]\n\ndef main():\n    var l = [41]\n    bump(l)\n    print(l)\n";
    assert_eq!(run(src).unwrap(), "[1]\n");
}

#[test]
fn drop_runs_at_scope_end_in_reverse_order() {
    // user `drop` methods run at scope end, reverse declaration order,
    // on every exit path (spec/ownership.md §1)
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    var b = Res(\"b\")\n    print(\"body\")\n";
    assert_eq!(run(src).unwrap(), "body\ndropping b\ndropping a\n");
    // ...on the return path
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    return\n";
    assert_eq!(run(src).unwrap(), "dropping a\n");
    // ...and during exception unwinding
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    raise ValueError(\"boom\")\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("boom"), "{}", err);
    // `del` drops the value early
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    del a\n    print(\"after del\")\n";
    assert_eq!(run(src).unwrap(), "dropping a\nafter del\n");
    // a borrowed binding is not dropped (no double-drop)
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    var v = a\n    print(v.name)\n";
    assert_eq!(run(src).unwrap(), "a\ndropping a\n");
}

#[test]
fn char_literals_run() {
    // `'a'` is a char, `"abc"` is a str
    let src = "def main():\n    var c = 'a'\n    var s = \"abc\"\n    print(type(c) == char)\n    print(type(s) == str)\n    print(c + 'b')\n    print('a' == 'a', 'a' < 'b')\n    print(s[0], type(s[0]) == char)\n    print(str('a'), type(str('a')) == str)\n    print(char(97))\n";
    assert_eq!(
        run(src).unwrap(),
        "true\ntrue\nab\ntrue true\na true\na true\na\n"
    );
    // char("ab") is a runtime error (not a single character)
    let src = "def main():\n    var c = char(\"ab\")\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("not a single character"), "{}", err);
}

#[test]
fn collections_are_homogeneous() {
    // appending a different type is rejected (the checker rejects it
    // statically; the prototype enforces it at runtime)
    let src = "def main():\n    var l = [0, 2, 3]\n    l.append(1.1)\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot add float to list[int]"), "{}", err);
    // a literal mixing ints and floats is of floats (spec/types.md)
    let src = "def main():\n    var l = [0, 1.5]\n    print(l)\n";
    assert_eq!(run(src).unwrap(), "[0.0, 1.5]\n");
    // index assignment must match the element type
    let src = "def main():\n    var l = [0, 2, 3]\n    l[0] = 1.5\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot add float to list[int]"), "{}", err);
    // dicts and sets are homogeneous too
    let src = "def main():\n    var d = {\"a\": 1}\n    d.set(\"b\", 2.5)\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot add float to dict[int]"), "{}", err);
    let src = "def main():\n    var s = {1, 2}\n    s.add(\"x\")\n";
    let err = run(src).unwrap_err();
    assert!(err.contains("cannot add str to set[int]"), "{}", err);
    // homogeneous use still works
    let src = "def main():\n    var l = [0, 2, 3]\n    l.append(4)\n    l[0] = 9\n    var d = {\"a\": 1}\n    d.set(\"b\", 2)\n    var s = {1, 2}\n    s.add(3)\n    print(l, d, s)\n";
    assert_eq!(run(src).unwrap(), "[9, 2, 3, 4] {a: 1, b: 2} {1, 2, 3}\n");
}

// ---------- MIR interpreter (the production `pat run` path) ----------

/// Run a source through the production pipeline minus the static
/// checkers: lex → parse → HIR → MIR → interpret the MIR.
fn run_mir(src: &str) -> Result<String, String> {
    let tokens = crate::lexer::lex(src).unwrap();
    let module = crate::parser::parse(tokens).unwrap();
    let hir = crate::hir::lower(&module).unwrap();
    let mir = match crate::mir::lower(&hir) {
        Ok(m) => m,
        Err(e) => return Err(format!("MIR lowering unsupported: {}", e.message)),
    };
    let mut interp = Interp::new();
    match interp.run_mir(&mir) {
        Ok(()) => Ok(interp.output()),
        Err(sig) => Err(interp.signal_message(&sig)),
    }
}

#[test]
fn mir_detached_task_report() {
    // a failed task never joined/awaited is reported at program end
    // (spawn order); joined tasks and successful ones are not
    let src = "\
def boom(n: int) -> int throws ValueError:
    if n < 0:
        raise ValueError(\"negative\")
    return n * 2

def div(a: int, b: int) -> int:
    return a / b

def main():
    var ok = spawn boom(1)
    var bad = spawn boom(-1)
    var crash = spawn div(1, 0)
    var caught = spawn boom(-3)
    var blocking = spawn_blocking(boom(-2))
    print(ok.join())
    try:
        caught.join()
    except ValueError as e:
        print(e.message())
    bad.detach()
    crash.detach()
    blocking.detach()
";
    let tokens = crate::lexer::lex(src).unwrap();
    let module = crate::parser::parse(tokens).unwrap();
    let hir = crate::hir::lower(&module).unwrap();
    let mir = crate::mir::lower(&hir).unwrap();
    let mut interp = Interp::new();
    if let Err(sig) = interp.run_mir(&mir) {
        panic!("{}", interp.signal_message(&sig));
    }
    assert_eq!(interp.output(), "2\nnegative\n");
    assert_eq!(
        interp.detached_report(),
        vec![
            "detached task failed: ValueError: negative".to_string(),
            "detached task failed: panic: RuntimeError: division by zero".to_string(),
            "detached task failed: ValueError: negative".to_string(),
        ]
    );
}

#[test]
fn mir_async_tasks_futures() {
    // the MIR path lowers async def / await / spawn (sequential first
    // slice): a call to an async def yields a future, await/block_on
    // drive it, spawn captures the outcome in a task, join/await
    // re-raise on the original channel, par_map/spawn_blocking/sleep
    // are the std.task/std.future builtins
    let src = "\
def boom(n: int) -> int throws ValueError:
    if n < 0:
        raise ValueError(\"negative\")
    return n * 2

async def fetch(url: str) -> str:
    await sleep(0.0)
    return \"page \" + url

async def twice(n: int) -> int throws ValueError:
    var t = spawn boom(n)
    return await t

async def guarded() -> int:
    var t = spawn boom(-1)
    try:
        return await t
    except ValueError as e:
        return -1

def main():
    var t = spawn boom(21)
    print(t.join())
    var f = fetch(\"u\")
    print(f)
    print(block_on(f))
    print(block_on(twice(4)))
    print(block_on(guarded()))
    var b = spawn_blocking(boom(1))
    print(await b)
    print(par_map([1, 2, 3], lambda x: x * x))
    var bad = spawn boom(-1)
    print(\"spawned\")
    try:
        bad.join()
    except ValueError as e:
        print(e.message())
";
    assert_eq!(
        run_mir(src).unwrap(),
        "42\n<future>\npage u\n8\n-1\n2\n[1, 4, 9]\nspawned\nnegative\n"
    );
}

#[test]
fn mir_arithmetic_while_recursion() {
    assert_eq!(run_mir("def main():\n    print(1 + 2 * 3)\n").unwrap(), "7\n");
    let src = "def main():\n    var i = 1\n    var sum = 0\n    while i <= 5:\n        sum += i\n        i += 1\n    print(sum)\n";
    assert_eq!(run_mir(src).unwrap(), "15\n");
    let src = "def fib(n: int) -> int:\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n\ndef main():\n    print(fib(10))\n";
    assert_eq!(run_mir(src).unwrap(), "55\n");
}

#[test]
fn mir_class_and_operator_overloading() {
    let src = "class Vec2:\n    x: float\n    y: float\n\n    @trait(Add)\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        return Vec2(self.x + other.x, self.y + other.y)\n\ndef main():\n    var a = Vec2(1.0, 2.0)\n    var b = Vec2(3.0, 4.0)\n    var c = a + b\n    print(c.x, c.y)\n";
    assert_eq!(run_mir(src).unwrap(), "4.0 6.0\n");
}

#[test]
fn mir_move_semantics() {
    let src = "def main():\n    var xs = [1, 2, 3]\n    var ys = move xs\n    print(ys)\n    print(xs)\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("moved"), "{}", err);
}

#[test]
fn mir_fstring_and_comprehension() {
    let src = "def main():\n    var xs = [1, 2, 3]\n    var ys = [x * x for x in xs]\n    print(f\"ys = {ys}\")\n";
    assert_eq!(run_mir(src).unwrap(), "ys = [1, 4, 9]\n");
}

#[test]
fn mir_type_function() {
    let src = "class Vec2:\n    x: float\n    y: float\n\ndef main():\n    print(type(42) == int)\n    print(type(2.5) == float)\n    print(type(\"x\") == str)\n    print(type([1, 2]) == list)\n    print(type(true) == bool)\n    print(type(Some(1)) == Option)\n    print(type(Vec2(1.0, 2.0)) == Vec2)\n    print(type(42) == str)\n    print(int(2.5), float(1), str(42), bool(0))\n";
    assert_eq!(
        run_mir(src).unwrap(),
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\n2 1.0 42 false\n"
    );
}

#[test]
fn mir_char_literals() {
    let src = "def main():\n    var c = 'a'\n    var s = \"abc\"\n    print(type(c) == char)\n    print(type(s) == str)\n    print(c + 'b')\n    print('a' == 'a', 'a' < 'b')\n    print(s[0], type(s[0]) == char)\n    print(str('a'), type(str('a')) == str)\n    print(char(97))\n";
    assert_eq!(
        run_mir(src).unwrap(),
        "true\ntrue\nab\ntrue true\na true\na true\na\n"
    );
}

#[test]
fn mir_collections_are_homogeneous() {
    let src = "def main():\n    var l = [0, 2, 3]\n    l.append(1.1)\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("cannot add float to list[int]"), "{}", err);
    let src = "def main():\n    var l = [0, 1.5]\n    print(l)\n";
    assert_eq!(run_mir(src).unwrap(), "[0.0, 1.5]\n");
    let src = "def main():\n    var l = [0, 2, 3]\n    l[0] = 1.5\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("cannot add float to list[int]"), "{}", err);
    let src = "def main():\n    var l = [0, 2, 3]\n    l.append(4)\n    l[0] = 9\n    print(l)\n";
    assert_eq!(run_mir(src).unwrap(), "[9, 2, 3, 4]\n");
}

#[test]
fn mir_mutating_method_requires_var_receiver() {
    let src = "def main():\n    l = [0, 2, 3]\n    l.append(1)\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("cannot call mutating method `append` on immutable binding `l`"), "{}", err);
    let src = "def main():\n    var l = [0, 2, 3]\n    l.append(4)\n    print(l[3])\n";
    assert_eq!(run_mir(src).unwrap(), "4\n");
    let src = "class P:\n    x: int\n\ndef main():\n    p = P(1)\n    p.x = 2\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("cannot assign to field of immutable binding `p`"), "{}", err);
    let src = "def main():\n    l = [0, 2, 3]\n    l[0] = 5\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("cannot index-assign to immutable binding `l`"), "{}", err);
    let src = "class P:\n    x: int\n\n    def set(var self, v: int):\n        self.x = v\n\ndef main():\n    var p = P(1)\n    p.set(2)\n    print(p.x)\n";
    assert_eq!(run_mir(src).unwrap(), "2\n");
    let src = "class P:\n    x: int\n\n    def set(self, v: int):\n        self.x = v\n\ndef main():\n    var p = P(1)\n    p.set(2)\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("cannot assign to field of immutable binding `self`"), "{}", err);
}

#[test]
fn mir_drop_runs_at_scope_end_in_reverse_order() {
    // the static drop list runs at scope end, reverse declaration
    // order, on every exit path (spec/ownership.md §1)
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    var b = Res(\"b\")\n    print(\"body\")\n";
    assert_eq!(run_mir(src).unwrap(), "body\ndropping b\ndropping a\n");
    // ...on the return path
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    return\n";
    assert_eq!(run_mir(src).unwrap(), "dropping a\n");
    // ...and during exception unwinding
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    raise ValueError(\"boom\")\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("boom"), "{}", err);
    // `del` drops the value early
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    del a\n    print(\"after del\")\n";
    assert_eq!(run_mir(src).unwrap(), "dropping a\nafter del\n");
    // a borrowed binding is not dropped (no double-drop)
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\ndef main():\n    var a = Res(\"a\")\n    var v = a\n    print(v.name)\n";
    assert_eq!(run_mir(src).unwrap(), "a\ndropping a\n");
}

/// An `Arc`'s or an `Rc`'s last handle lets go of what it holds, as the
/// compiled modes' counts do: its `drop` runs then, once.
#[test]
fn mir_drop_reaches_what_an_arc_or_rc_holds() {
    let item = "from std.sync import Arc, Mutex, Rc\nfrom std.task import Channel\n\nclass Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n\n";
    let run_main = |body: &str| run_mir(&format!("{}def main():\n{}", item, body)).unwrap();
    // an Arc of a list, to its scope's end
    assert_eq!(run_main("    var arc = Arc([Res(\"a\")])\n    print(\"end\")\n"), "end\ndropping a\n");
    // an Arc of one value, deleted
    assert_eq!(run_main("    var arc = Arc(Res(\"a\"))\n    del arc\n    print(\"after\")\n"), "dropping a\nafter\n");
    // two handles: the value goes with the second
    for ctor in ["Arc", "Rc"] {
        let body = format!("    var a = {}(Res(\"a\"))\n    var b = a.clone()\n    del a\n    print(\"one\")\n    del b\n    print(\"two\")\n", ctor);
        assert_eq!(run_main(&body), "one\ndropping a\ntwo\n", "{}", ctor);
    }
    // a value moved in
    assert_eq!(run_main("    var ys = [Res(\"a\")]\n    var arc = Arc(move ys)\n    del arc\n    print(\"after\")\n"), "dropping a\nafter\n");
    // behind a lock: not while a guard is live, with the last guard
    assert_eq!(
        run_main("    var arc = Arc(Mutex(Res(\"a\")))\n    var g = arc.lock()\n    del arc\n    print(\"guard live\")\n    del g\n    print(\"after\")\n"),
        "guard live\ndropping a\nafter\n"
    );
    // held by a list, by a class's field, by a channel no one reads
    assert_eq!(run_main("    var xs = [Arc(Res(\"a\"))]\n    del xs\n    print(\"after\")\n"), "dropping a\nafter\n");
    let holder = "class H:\n    r: Rc[Res]\n\n";
    assert_eq!(
        run_mir(&format!("{}{}def main():\n    var h = H(Rc(Res(\"a\")))\n    del h\n    print(\"after\")\n", item, holder)).unwrap(),
        "dropping a\nafter\n"
    );
    assert_eq!(
        run_main("    var c: Channel[Arc[Res]] = Channel(2)\n    c.send(Arc(Res(\"a\")))\n    del c\n    print(\"after\")\n"),
        "dropping a\nafter\n"
    );
}

#[test]
fn mir_with_binds_ok_and_raises_err() {
    // `with` on a Result binds the Ok value; an Err raises at the `with`
    let path = scratch_file("pat_mir_test_with.txt");
    let src = format!(
        "from std.fs import open, read_file\n\ndef main():\n    with var f = open(\"{}\", \"w\"):\n        f.write(\"hello\")\n    with var s = read_file(\"{}\"):\n        print(s)\n",
        path.display(),
        path.display()
    );
    assert_eq!(run_mir(&src).unwrap(), "hello\n");
    std::fs::remove_file(&path).ok();
    let src = "from std.fs import open\n\ndef main():\n    with var g = open(\"pat_definitely_missing_xyz.txt\", \"r\"):\n        print(\"inside\")\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("IoError"), "{}", err);
}

#[test]
fn mir_question_mark_on_result() {
    // `?` unwraps Ok and re-raises Err.
    let path = scratch_file("pat_mir_test_qm.txt");
    let src = format!(
        "from std.fs import read_file, write_file\n\ndef main() -> Result[none, IoError]:\n    write_file(\"{}\", \"data\")?\n    var s = read_file(\"{}\")?\n    print(s)\n    return Ok(none)\n",
        path.display(),
        path.display()
    );
    assert_eq!(run_mir(&src).unwrap(), "data\n");
    std::fs::remove_file(&path).ok();
    // an Err from `?` propagates out of main
    let src = "from std.fs import read_file\n\ndef main() -> Result[none, IoError]:\n    var s = read_file(\"pat_definitely_missing_xyz.txt\")?\n    return Ok(none)\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("IoError"), "{}", err);
}

#[test]
fn mir_enum_with_methods_run() {
    let src = "enum Shape:\n    Circle(float)\n    Empty\n\n    def describe(self) -> str:\n        return \"shape\"\n\ndef main():\n    print(Circle(2.0).describe())\n    print(Empty.describe())\n";
    assert_eq!(run_mir(src).unwrap(), "shape\nshape\n");
}

#[test]
fn mir_generic_class_with_method_run() {
    let src = "class Pair[A, B]:\n    first: A\n    second: B\n\n    def swap(self) -> Pair[B, A]:\n        return Pair(self.second, self.first)\n\ndef main():\n    var p = Pair(1, \"one\")\n    var q = p.swap()\n    print(q.first, q.second)\n";
    assert_eq!(run_mir(src).unwrap(), "one 1\n");
}

#[test]
fn mir_try_except_runs() {
    // `try`/`except` is lowered to MIR and runs on the MIR path
    let src = "class ParseError:\n    msg: str\n\n    @trait(Error)\n    def message(self) -> str:\n        return self.msg\n\ndef risky() -> int throws ParseError:\n    raise ParseError(\"boom\")\n\ndef main():\n    try:\n        risky()\n    except ParseError as e:\n        print(e.message())\n    finally:\n        print(\"done\")\n";
    assert_eq!(run_mir(src).unwrap(), "boom\ndone\n");
    // an uncaught declared error propagates out of main
    let src = "def risky() -> int throws ValueError:\n    raise ValueError(\"boom\")\n\ndef main():\n    risky()\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("ValueError"), "{}", err);
    assert!(err.contains("boom"), "{}", err);
}

#[test]
fn mir_panic_is_uncatchable() {
    // `panic(...)` is the panic channel: `try`/`except` cannot catch it
    let src = "def main():\n    try:\n        panic(\"boom\")\n    except:\n        print(\"caught\")\n    print(\"after\")\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("panic"), "{}", err);
    assert!(err.contains("boom"), "{}", err);
    // a failed assert panics too
    let src = "def main():\n    try:\n        assert 1 == 2, \"nope\"\n    except:\n        print(\"caught\")\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("panic"), "{}", err);
    assert!(err.contains("nope"), "{}", err);
    // implicit runtime faults panic (uncatchable)
    let src = "def main():\n    var l = [1, 2, 3]\n    try:\n        print(l[10])\n    except:\n        print(\"caught\")\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("panic"), "{}", err);
    assert!(err.contains("IndexError"), "{}", err);
}

#[test]
fn mir_rebind_of_outer_variable_in_nested_block() {
    // `x = ...` inside a loop body assigns the OUTER binding (regression
    // test for the MIR lowering's scope-stack rebind detection)
    let src = "def main():\n    var lines = [1, 2, 3]\n    for i in [0]:\n        lines = [9, 9]\n    print(lines)\n";
    assert_eq!(run_mir(src).unwrap(), "[9, 9]\n");
    // an immutable outer binding rejects the rebind (runtime safety net)
    let src = "def main():\n    lines = [1, 2, 3]\n    for i in [0]:\n        lines = [9, 9]\n";
    let err = run_mir(src).unwrap_err();
    assert!(err.contains("immutable"), "{}", err);
}

#[test]
fn mir_lowering_handles_match() {
    // `match` is lowered to MIR (desugared to a matched-flag + If chain)
    // and the MIR interpreter runs it
    let src = "def main():\n    var opt = Some(42)\n    match opt:\n        case Some(v):\n            print(v)\n        case None:\n            print(0)\n";
    let tokens = crate::lexer::lex(src).unwrap();
    let module = crate::parser::parse(tokens).unwrap();
    let hir = crate::hir::lower(&module).unwrap();
    assert!(crate::mir::lower(&hir).is_ok(), "expected match to lower");
    assert_eq!(run(src).unwrap(), "42\n");
}

// ---------- MIR increment 3 — REPL over the checked IR ----------

#[test]
fn repl_snippets_are_checked() {
    // a type error is rejected before interpretation, and the failed
    // snippet leaves no partial state
    let mut interp = Interp::new();
    assert!(interp.eval_snippet("var x = 5\n").is_ok());
    let err = match interp.eval_snippet("x + \"s\"\n") {
        Err(sig) => sig,
        Ok(_) => panic!("expected a check error"),
    };
    let msg = interp.signal_message(&err);
    assert!(msg.contains("TypeError"), "{}", msg);
    // x still works (the failed snippet did not corrupt the session)
    let v = interp.eval_snippet("x * 2\n").ok().flatten();
    assert!(matches!(v, Some(Value::Int(10))));
}

#[test]
fn repl_borrow_checks_function_bodies() {
    // a snippet defining a function with a borrow error is rejected
    let mut interp = Interp::new();
    let src = "def f():\n    var xs = [1, 2, 3]\n    var ys = move xs\n    print(xs)\n";
    let err = match interp.eval_snippet(src) {
        Err(sig) => sig,
        Ok(_) => panic!("expected a borrow error"),
    };
    let msg = interp.signal_message(&err);
    assert!(msg.contains("moved"), "{}", msg);
}

#[test]
fn repl_definitions_persist_across_snippets() {
    let mut interp = Interp::new();
    assert!(interp.eval_snippet("class P:\n    x: int\n").is_ok());
    assert!(interp.eval_snippet("def make(v: int) -> P:\n    return P(v)\n").is_ok());
    let v = interp.eval_snippet("make(7).x\n").ok().flatten();
    assert!(matches!(v, Some(Value::Int(7))));
}

#[test]
fn repl_falls_back_for_unsupported_constructs() {
    // `match` is not lowered to MIR yet: the snippet is checked, then
    // interpreted by the AST interpreter
    let mut interp = Interp::new();
    assert!(interp.eval_snippet("var opt = Some(42)\n").is_ok());
    let out_before = interp.output().len();
    let r = interp.eval_snippet("match opt:\n    case Some(v):\n        print(v)\n    case None:\n        print(0)\n");
    assert!(r.is_ok(), "{:?}", r.err().map(|s| interp.signal_message(&s)));
    let out = interp.output();
    assert!(out[out_before..].contains("42"), "{}", out);
}

#[test]
fn repl_rebinding_shadows() {
    let mut interp = Interp::new();
    assert!(interp.eval_snippet("var x = 5\n").is_ok());
    assert!(interp.eval_snippet("var x = \"s\"\n").is_ok());
    let v = interp.eval_snippet("x\n").ok().flatten();
    assert!(matches!(v, Some(Value::Str(_))));
}

#[test]
fn repl_globals_are_not_dropped_at_snippet_end() {
    // snippet bindings persist for the whole session (no drop elaboration
    // on globals — matching the module level of `pat run`)
    let mut interp = Interp::new();
    let src = "class Res:\n    name: str\n\n    def drop(own self):\n        print(f\"dropping {self.name}\")\n";
    assert!(interp.eval_snippet(src).is_ok());
    assert!(interp.eval_snippet("var r = Res(\"a\")\n").is_ok());
    // no "dropping a" at snippet end
    assert_eq!(interp.output(), "");
    // r is still usable in the next snippet
    let v = interp.eval_snippet("r.name\n").ok().flatten();
    assert!(matches!(v, Some(Value::Str(_))));
}

#[test]
fn in_operator_checks_the_container() {
    // `x in c` desugars to Contains::contains(c, x): the container is the
    // RIGHT operand (spec/types.md). Regression test: the interpreter used
    // to match on the needle instead, so `2 in [1, 2, 3]` was false.
    let src = "def main():\n    var l = [1, 2, 3]\n    var d = {\"one\": 1}\n    var s = \"hello\"\n    print(2 in l)\n    print(9 in l)\n    print(2 not in l)\n    print(\"one\" in d)\n    print(1 in d)\n    print(\"ell\" in s)\n    print(\"x\" in s)\n";
    assert_eq!(run(src).unwrap(), "true\nfalse\nfalse\ntrue\nfalse\ntrue\nfalse\n");
}

#[test]
fn mir_extern_c_calls() {
    // the interpreter resolves extern "C" functions in the process
    // (libc/libm) and calls them through the register-shaped shim:
    // integer, float and string arguments, an owned pointer freed by C
    let src = "\
extern \"C\":
    fn strlen(s: str) -> int
    fn labs(x: int) -> int
    fn sqrt(x: float) -> float
    fn malloc(size: int) -> own ptr[char]
    fn free(p: own ptr[char])

def main():
    unsafe:
        print(strlen(\"hello\"), labs(-7), sqrt(2.25))
        var p = malloc(16)
        print(p.is_null(), null().is_null())
        free(p)
";
    assert_eq!(run_mir(src).unwrap(), "5 7 1.5\nfalse true\n");
}

#[test]
#[cfg_attr(windows, ignore = "std.python: not supported on Windows yet")]
fn mir_embed_python() {
    // std.python through the FFI shim: libpython loaded at run time;
    // skipped without python3 >= 3.12
    let ok = std::process::Command::new("python3")
        .args(["-c", "import sys; sys.exit(0 if sys.version_info >= (3, 12) else 1)"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("skipped: python3 >= 3.12 not available");
        return;
    }
    let src = "\
def main() throws ValueError:
    py_run(\"x = 6 * 7\")?
    print(py_eval(\"x + 1\")?)
    try:
        py_eval(\"1 / 0\")?
    except ValueError as e:
        print(e.message())
";
    assert_eq!(run_mir(src).unwrap(), "43\ndivision by zero\n");
}

#[test]
fn mir_display_trait() {
    // a Display impl prints through fmt — in print, containers, f-strings
    // and str(); a class without one is structural
    let src = "\
class P:
    x: int

    @trait(Display)
    def fmt(self) -> str:
        return \"<\" + str(self.x) + \">\"

class Q:
    y: int

def main():
    var p = P(1)
    print(p, [p], f\"{p}\", str(p), Q(2))
";
    assert_eq!(run_mir(src).unwrap(), "<1> [<1>] <1> <1> Q(y = 2)\n");
}

#[test]
fn string_iteration_yields_chars() {
    // iterating a str yields `char` values, like indexing (the checker
    // types the loop variable so; the compiled backends agree)
    let src = "def main():\n    for ch in \"ab\":\n        print(ch == 'a')\n    print(\"héllo\"[1] == 'é')\n";
    assert_eq!(run(src).unwrap(), "true\nfalse\ntrue\n");
}

/// The interpreter's schedule (spec/stdlib.md std.task): a spawned task
/// waits for the first wait that reaches it; a full channel's sender
/// runs the oldest runnable task; a receiver made
/// runnable runs once the current task waits.
#[test]
fn tasks_switch_only_where_they_wait() {
    let src = "def consumer(c: Channel[int]) -> int:\n    var s = 0\n    while true:\n        match c.recv():\n            case Some(x):\n                print(\"got\", x)\n                s += x\n            case None:\n                return s\n\ndef main():\n    var c: Channel[int] = Channel(2)\n    var t = spawn consumer(c)\n    print(\"spawned\")\n    for i in range(5):\n        print(\"send\", i)\n        c.send(i)\n    c.close()\n    print(t.join())\n";
    let want = "spawned\nsend 0\nsend 1\nsend 2\ngot 0\ngot 1\nsend 3\nsend 4\ngot 2\ngot 3\ngot 4\n10\n";
    assert_eq!(run(src).unwrap(), want);
}

/// Every context blocked: main panics, naming each wait — found by
/// main itself, or by the task that blocked last.
#[test]
fn a_deadlock_panics_naming_the_waits() {
    let err = run("def main():\n    var c: Channel[int] = Channel(0)\n    print(c.recv())\n").unwrap_err();
    assert_eq!(err, "panic: RuntimeError: deadlock: main receives from an empty channel");
    let src = "def worker(jobs: Channel[int], out: Channel[int]):\n    while true:\n        match jobs.recv():\n            case Some(x):\n                out.send(x)\n            case None:\n                return\n\ndef main():\n    var jobs: Channel[int] = Channel(0)\n    var out: Channel[int] = Channel(1)\n    var t = spawn worker(jobs, out)\n    jobs.send(1)\n    jobs.send(2)\n    t.join()\n";
    let err = run(src).unwrap_err();
    assert_eq!(err, "panic: RuntimeError: deadlock: main joins task 1 (worker); task 1 (worker) sends to a full channel");
}

/// A lock another task holds waits: the holder, blocked in `recv` with
/// its guard alive, runs to its guard's end before the next locker.
#[test]
fn a_held_lock_waits_for_its_holder() {
    let src = "def holder(m: Arc[Mutex[int]], ready: Channel[int], go: Channel[int]):\n    var g = m.lock()\n    g.set(1)\n    ready.send(0)\n    go.recv()\n    g.set(2)\n\ndef reader(m: Arc[Mutex[int]]) -> int:\n    var g = m.lock()\n    return g.get()\n\ndef main():\n    var m = Arc(Mutex(0))\n    var ready: Channel[int] = Channel(0)\n    var go: Channel[int] = Channel(0)\n    var h = spawn holder(m.clone(), ready, go)\n    ready.recv()\n    var r = spawn reader(m.clone())\n    go.send(0)\n    print(r.join())\n    h.join()\n";
    assert_eq!(run(src).unwrap(), "2\n");
}

#[test]
fn augmented_assignment_evaluates_its_index_once() {
    let src = "var calls = 0\n\ndef nxt() -> int:\n    calls += 1\n    return calls - 1\n\ndef main():\n    var c = [0, 0, 0, 0]\n    c[nxt()] += 10\n    print(c, calls)\n";
    assert_eq!(run(src).unwrap(), "[10, 0, 0, 0] 1\n");
}

/// std.ptr: `free` nulls every copy and ends an `own ptr`'s ownership
/// (no second free at the drop, a second `free` does nothing); a
/// `resize` moves every copy and keeps the ownership.
#[test]
fn ptr_free_and_resize_share_one_address() {
    let src = "\
extern \"C\":
    fn malloc(size: int) -> own ptr[int]

def main():
    unsafe:
        var p = malloc(16)
        var q = p
        p[1] = 5
        p.free()
        print(p.is_null(), q.is_null())
        p.free()
        var r = malloc(8)
        r[0] = 3
        var s = r.resize(4096)
        s[4095] = 4
        print(r.addr() == s.addr(), r[0] + r[4095])
";
    assert_eq!(run_mir(src).unwrap(), "true true\ntrue 7\n");
    let src = "\
def main():
    unsafe:
        var p: ptr[int] = alloc(4)
        var q = p
        p.free()
        print(q[0])
";
    assert_eq!(run_mir(src).unwrap_err(), "panic: RuntimeError: access through a null pointer");
}

/// std.ptr: address arithmetic that overflows, and a byte range read
/// through a null pointer, panic instead of reaching memory; a negative
/// index through an offset pointer reads back, as in C.
#[test]
fn ptr_address_arithmetic_is_checked() {
    let src = "\
def main():
    unsafe:
        var p: ptr[int] = alloc(4)
        p[2] = 9
        print(p.offset(3)[-1])
        print(p[4611686018427387904])
";
    assert_eq!(run_mir(src).unwrap_err(), "panic: RuntimeError: pointer arithmetic overflows");
    for call in ["to_str(3)", "to_bytes(3)", "parse_float(0, 3)"] {
        let src = format!("def main():\n    unsafe:\n        var p: ptr[uint8] = null()\n        print(p.{})\n", call);
        assert_eq!(run_mir(&src).unwrap_err(), "panic: RuntimeError: access through a null pointer", "{}", call);
    }
    let src = "def main():\n    unsafe:\n        var p: ptr[uint8] = null()\n        print(p.to_str(0), p.to_bytes(0), p.parse_float(0, 0))\n";
    assert_eq!(run_mir(src).unwrap(), " [] None\n");
}

/// `text_ptr()` of a temporary keeps the string alive with the pointer.
#[test]
fn text_ptr_keeps_its_string() {
    let src = "\
def main():
    unsafe:
        var t = str(1234567).text_ptr()
        var u = t.offset(2)
        var junk = [str(i) for i in range(100)]
        print(t.to_str(7), u.to_str(5), len(junk))
";
    assert_eq!(run_mir(src).unwrap(), "1234567 34567 100\n");
}

/// simd operands of different lane counts, and a lane count outside
/// 1, 2, 4 .. 64, are TypeErrors (the checker rejects both; a native
/// call that skips it gets an error, not a crash).
#[test]
fn simd_lane_counts_are_checked() {
    let mut interp = Interp::new();
    let lanes = |n: usize| Value::Simd(Rc::new(vec![Value::Int(1); n]));
    for (a, b) in [(2, 4), (4, 2)] {
        assert!(interp.eval_binop(crate::ast::BinOp::Add, lanes(a), lanes(b)).is_err());
    }
    assert!(interp.eval_binop(crate::ast::BinOp::Add, lanes(4), Value::Int(1)).is_ok());
    for n in [-1i64, 0, 3, 128] {
        assert!(super::builtins::bi_simd(&mut interp, vec![Value::Int(1), Value::Int(n)]).is_err(), "{}", n);
    }
    assert!(super::builtins::m_simd_maximum(&mut interp, lanes(2), vec![lanes(4)]).is_err());
    assert!(super::builtins::m_simd_saturating_add(&mut interp, lanes(4), vec![lanes(2)]).is_err());
    assert!(super::builtins::m_simd_shift_lanes(&mut interp, lanes(2), vec![Value::Int(i64::MIN)]).is_ok());
}

/// load_npy on malformed and hostile headers (tests/data/npy): an
/// IoError, never a panic or an array larger than the file.
#[test]
fn load_npy_rejects_hostile_headers() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/npy");
    let load = |name: &str, rank: i64| {
        let mut interp = Interp::new();
        let path = dir.join(name).to_string_lossy().into_owned();
        let v = super::array::bi_load_npy(&mut interp, vec![Value::Str(Rc::new(path)), Value::Int('f' as i64), Value::Int(rank)]).ok().unwrap();
        interp.display_value(&v).ok().unwrap()
    };
    assert!(load("ok.npy", 1).starts_with("Ok("));
    for (name, rank, what) in [
        ("huge.npy", 1, "the shape is too large"),
        ("big.npy", 1, "truncated data"),
        ("zero_huge.npy", 3, "the shape is too large"),
        ("digits.npy", 1, "malformed shape in the header"),
        ("negative.npy", 1, "malformed shape in the header"),
        ("dims33.npy", 1, "more than 32 dimensions"),
        ("descr_utf8.npy", 1, "holds a ? array"),
        ("descr_long.npy", 1, "holds a ? array"),
        ("short_header.npy", 1, "truncated header"),
        ("trunc.npy", 1, "truncated data"),
    ] {
        let out = load(name, rank);
        assert!(out.starts_with("Err(IoError(") && out.contains(what), "{}: {}", name, out);
    }
}

/// A native function called with too few arguments is a TypeError
/// naming it (it indexed its arguments and panicked), and `getopt`
/// splits a short option's group by characters (`-é13`).
#[test]
fn native_arity_and_getopt_chars() {
    let mut interp = Interp::new();
    let msg = |interp: &mut Interp, r: InterpResult<Value>| match r {
        Err(sig) => interp.signal_message(&sig),
        Ok(v) => format!("ok {}", to_display(&v)),
    };
    let r = builtins::bi_getopt(&mut interp, vec![]);
    assert!(msg(&mut interp, r).contains("getopt() takes 2 arguments, got 0"));
    let r = builtins::m_checked_add(&mut interp, Value::Int(1), vec![]);
    assert!(msg(&mut interp, r).contains("checked_add() takes 1 argument, got 0"));
    let r = builtins::m_wrapping_mul(&mut interp, Value::Int(1), vec![]);
    assert!(msg(&mut interp, r).contains("TypeError"));
    let r = builtins::m_rem(&mut interp, Value::Int(1), vec![]);
    assert!(msg(&mut interp, r).contains("TypeError"));
    let l = Value::List(Rc::new(RefCell::new(vec![Value::Int(1)])));
    let r = builtins::m_list_swap(&mut interp, l.clone(), vec![Value::Int(0)]);
    assert!(msg(&mut interp, r).contains("TypeError"));
    let pos = Value::List(Rc::new(RefCell::new(vec![Value::Int(5)])));
    let r = builtins::m_list_permute(&mut interp, l, vec![pos]);
    assert!(msg(&mut interp, r).contains("IndexError"));
    for f in [array::bi_matmul, array::bi_load_npy, array::bi_slice, array::bi_ndarray1] {
        let r = f(&mut interp, vec![]);
        assert!(msg(&mut interp, r).contains("TypeError"));
    }
    let r = interp.run_source(
        "import std.args\n\ndef main():\n    var r = getopt([\"-é13\", \"x\"], \"é\")\n    print(r[1][\"é\"], r[2])\n",
    );
    assert!(r.is_ok(), "{:?}", r.err().map(|s| interp.signal_message(&s)));
    assert_eq!(interp.output(), "13 [x]\n");
}

/// A spawn_local handle awaited from another executor than its own (a
/// second `block_on`) is a RuntimeError: its coroutine id names a
/// coroutine of its own executor only.
#[test]
fn spawn_local_awaited_on_another_executor() {
    let err = run(r#""""t."""

from std.future import sleep, spawn_local


async def slow() -> int:
    """t.

    returns: 7.
    """
    await sleep(0.2)
    return 7

async def start() -> Future[int]:
    """t.

    returns: a handle.
    """
    return spawn_local(slow())

async def other(h: Future[int]) -> int:
    """t.

    h: handle.
    returns: its value.
    """
    var a = spawn_local(slow())
    var b = spawn_local(slow())
    var r = await h
    return r + await a + await b

def main():
    """t."""
    var h = block_on(start())
    print(block_on(other(h)))
"#).unwrap_err();
    assert!(err.contains("a spawn_local future awaited outside its event loop"), "{}", err);
}

/// A generator's close that panics at its drop is a panic of the
/// program the interpreter returns, not an exit of the host process.
#[test]
fn generator_close_panic_returns_to_the_host() {
    let err = run(r#""""A generator let go at a yield is closed: a panic of its finally ends
the program as any panic."""


def gen() -> Iterator[int]:
    """Two values, and a finally that panics.

    returns: the values.
    """
    try:
        yield 1
        yield 2
    finally:
        panic("closing failed")

def main():
    """Take one value, let the generator go."""
    if true:
        var g = gen()
        print(g.next())
    print("after")
"#).unwrap_err();
    assert!(err.contains("closing failed"), "{}", err);
}

/// matmul of a float array by an int one (reached only past the
/// checker) multiplies the ints' values, with or without BLAS (BLAS
/// read them as 0.0).
#[test]
fn matmul_mixed_kinds_takes_the_values() {
    let mut interp = Interp::new();
    let x = array::array_val('f', vec![1, 2], vec![Value::Float(1.0), Value::Float(2.0)]);
    let y = array::array_val('i', vec![2, 1], vec![Value::Int(3), Value::Int(4)]);
    let r = array::bi_matmul(&mut interp, vec![x, y]).ok().unwrap();
    assert_eq!(to_display(&r), "[[11.0]]");
}

/// std.re's group count comes from the C library's own `regex_t`
/// (runtime/c/regex_layout.c): three groups, nested and optional.
#[test]
fn regex_group_count_from_the_c_library() {
    let src = "from std.re import regex\n\ndef main():\n    match regex(\"(a)(b(c))?d\"):\n        case Ok(r):\n            print(r.groups(\"abcd\"))\n            print(r.groups(\"ad\"))\n        case Err(e):\n            print(e.message())\n";
    assert_eq!(run(src).unwrap(), "Some([abcd, a, bc, c])\nSome([ad, a, , ])\n");
}

/// `2 ** 2**32` is an overflow, not `2 ** 0`.
#[test]
fn pow_by_a_big_exponent_overflows() {
    let err = run("def main():\n    var e = 4294967296\n    print(2 ** e)\n").unwrap_err();
    assert!(err.contains("integer overflow"), "{}", err);
}

/// A keyword argument in a call of a function value (its type names no
/// parameter) is a TypeError, as the compiled modes' dynamic call is: the
/// interpreter dropped it and ran with the default.
#[test]
fn call_keywords_checked() {
    let f = "def f(a: int, b: int = 0) -> int:\n    return a + b\n\n";
    let err = run(&format!("{}def main():\n    var g = f\n    print(g(1, b = 2))\n", f)).unwrap_err();
    assert!(err.contains("keyword argument `b` in a call of a function value"), "{}", err);
    assert_eq!(run(&format!("{}def main():\n    var g = f\n    print(f(1, b = 2), f(b = 1, a = 5), g(1, 2))\n", f)).unwrap(), "3 6 3\n");
}

/// A detached future's failure is reported through the interpreter's
/// stderr buffer, in its place among the output (it went to the host's
/// stderr directly, ahead of buffered output).
#[test]
fn detached_future_failure_in_the_err_buffer() {
    let mut interp = Interp::new();
    interp.run_source(r#""""spawn_local."""

from std.future import spawn_local, sleep, block_on


async def worker(name: str, delay: float) -> int:
    """Sleep, print, return.

    name: its name.
    delay: how long.
    returns: the name's length.
    """
    await sleep(delay)
    print("done", name)
    return len(name)


async def failing() -> int throws ValueError:
    """Fail after a while.

    returns: never.
    throws ValueError: always.
    """
    await sleep(0.01)
    raise ValueError("boom")


async def root() -> int throws ValueError:
    """Start three, await one.

    returns: a sum.
    throws ValueError: a start.
    """
    var a = spawn_local(worker("slow", 0.05))
    spawn_local(worker("fast", 0.01)).detach()
    spawn_local(failing()).detach()
    print("started")
    var n = await a
    await sleep(0.02)
    return n


def main() throws ValueError:
    """Run.

    throws ValueError: a start.
    """
    print(block_on(root()))
    var h = spawn_local(worker("inline", 0.0))
    print("outside")
    print(block_on(h))
"#).ok().unwrap();
    let err: Vec<String> = interp.err.borrow().iter().map(|(_, l)| l.clone()).collect();
    assert!(err.iter().any(|l| l == "detached future failed: ValueError: boom\n"), "{:?}", err);
}

/// Ordering compares each fixed-width int by its own kind's value, and
/// an int beside one by its value.
#[test]
fn ordering_of_fixed_width_ints() {
    use std::cmp::Ordering::*;
    let u = Value::IntN(crate::num::Num::U64, -1); // 2**64 - 1
    let i = Value::IntN(crate::num::Num::I8, -1);
    assert_eq!(expr::value_ord(&i, &u), Some(Less));
    assert_eq!(expr::value_ord(&u, &i), Some(Greater));
    assert_eq!(expr::value_ord(&Value::Int(5), &i), Some(Greater));
    assert_eq!(expr::value_ord(&u, &Value::Int(5)), Some(Greater));
}

/// A snippet's evaluation, its error's message on failure.
fn eval_msg(interp: &mut Interp, src: &str) -> Result<Option<String>, String> {
    match interp.eval_snippet(src) {
        Ok(v) => Ok(v.map(|v| to_display(&v))),
        Err(sig) => Err(interp.signal_message(&sig)),
    }
}

/// A generator suspended at a `yield` is resumed only by the interpreter
/// that started it, where it started it: one moved since is refused (the
/// generator's stack points at the place it left), and the place it left
/// is never written to.
#[test]
fn generator_resumed_after_its_interpreter_moved_is_refused() {
    let mut first = Box::new(Interp::new());
    eval_msg(&mut first, "def count() -> Iterator[int]:\n    yield 1\n    print(\"resumed\")\n    yield 2\n").unwrap();
    eval_msg(&mut first, "var g = count()\n").unwrap();
    assert!(matches!(eval_msg(&mut first, "g.next()\n"), Ok(Some(_))));
    // the interpreter moves; a fresh one takes its place
    let mut moved = Box::new(std::mem::replace(&mut *first, Interp::new()));
    let r = eval_msg(&mut moved, "g.next()\n");
    assert_eq!(first.output(), "", "the generator wrote to the interpreter at its old place");
    let err = r.expect_err("a generator resumed from another place");
    assert!(err.contains("moved"), "{}", err);
    // a generator of another interpreter is refused too
    let mut other = Interp::new();
    let gv = moved.eval_snippet("g\n").ok().flatten().expect("the generator");
    let r = gen::m_gen_next(&mut other, gv, vec![]);
    assert!(r.is_err(), "a generator resumed by another interpreter");
    assert_eq!(other.output(), "");
}

/// A task suspended across snippets (left blocked by a deadlock) is
/// resumed only where its interpreter was when it started.
#[test]
fn task_resumed_after_its_interpreter_moved_is_refused() {
    let mut first = Box::new(Interp::new());
    eval_msg(&mut first, "def worker(c: Channel[int]) -> int:\n    c.recv()\n    print(\"received\")\n    return 0\n").unwrap();
    eval_msg(&mut first, "var c: Channel[int] = Channel(1)\n").unwrap();
    let r = eval_msg(&mut first, "var t = spawn worker(c)\n");
    assert!(r.as_ref().is_err_and(|e| e.contains("deadlock")), "{:?}", r);
    let mut moved = Box::new(std::mem::replace(&mut *first, Interp::new()));
    let r = eval_msg(&mut moved, "c.send(5)\n");
    assert_eq!(first.output(), "", "the task wrote to the interpreter at its old place");
    let err = r.expect_err("a task resumed from another place");
    assert!(err.contains("moved"), "{}", err);
}

/// A generator outliving the place its interpreter left (the old box
/// freed) is refused before it touches that place.
#[test]
fn generator_resumed_after_its_interpreter_box_freed_is_refused() {
    let mut first = Box::new(Interp::new());
    eval_msg(&mut first, "def count() -> Iterator[int]:\n    yield 1\n    print(\"resumed\")\n    yield 2\n").unwrap();
    eval_msg(&mut first, "var g = count()\n").unwrap();
    assert!(matches!(eval_msg(&mut first, "g.next()\n"), Ok(Some(_))));
    // the old box is freed at the block's end
    let mut moved = {
        let old = first;
        Box::new(*old)
    };
    let err = eval_msg(&mut moved, "g.next()\n").expect_err("a generator resumed from a freed place");
    assert!(err.contains("moved"), "{}", err);
}
