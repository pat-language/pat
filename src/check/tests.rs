//! Tests for the type checker.

use super::*;
use crate::{hir, lexer, parser};

fn check_src(src: &str) -> Result<(), String> {
    let tokens = lexer::lex(src).unwrap();
    let module = parser::parse(tokens).unwrap();
    let hir_module = hir::lower(&module).unwrap();
    match check(&hir_module) {
        Ok(()) => Ok(()),
        Err(e) => Err(format!("{}:{}: {}", e.span.line, e.span.col, e.message)),
    }
}

#[test]
fn clean_programs_pass() {
    let cases = [
        "def add(a: int, b: int) -> int:\n    return a + b\n",
        "def main():\n    var x = 1 + 2 * 3\n    print(x)\n",
        "def total(prices: list[float]) -> float:\n    var sum = 0.0\n    for p in prices:\n        sum += p\n    return sum\n",
        "class Vec2:\n    x: float\n    y: float\n\n    @trait(Add)\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        return Vec2(self.x + other.x, self.y + other.y)\n\ndef main():\n    var a = Vec2(1.0, 2.0)\n    var b = Vec2(3.0, 4.0)\n    var c = a + b\n    print(c.x)\n",
        "def identity[T](x: own T) -> T:\n    return x\n\ndef main():\n    print(identity(42))\n",
        "def main():\n    var opt = Some(42)\n    match opt:\n        case Some(v):\n            print(v)\n        case None:\n            print(0)\n",
        "def parse(s: str) -> Result[int, ValueError]:\n    if s == \"\":\n        return Err(ValueError(\"empty\"))\n    return Ok(7)\n\ndef main() throws ValueError:\n    var n = parse(\"x\")?\n    print(n)\n",
        "def main():\n    var xs = [1, 2, 3]\n    var ys = [x * 2 for x in xs]\n    print(ys)\n",
        "def main() throws IoError:\n    with var f = open(\"a.txt\", \"w\"):\n        f.write(\"hi\")\n",
        "def main():\n    var d = {\"one\": 1}\n    for k, v in d.items():\n        print(k, v)\n",
        "def main():\n    var t = spawn fib(10)\n    print(t.join())\n\ndef fib(n: int) -> int:\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n",
    ];
    for src in cases {
        let result = check_src(src);
        assert!(result.is_ok(), "should pass: {:?}\n{:?}", src, result);
    }
}

#[test]
fn type_errors_are_caught() {
    // wrong argument type
    let err = check_src("def add(a: int, b: int) -> int:\n    return a + b\n\ndef main():\n    print(add(1, \"x\"))\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    // undefined name
    let err = check_src("def main():\n    print(nope)\n").unwrap_err();
    assert!(err.contains("undefined name"), "{}", err);
    // bad operator
    let err = check_src("def main():\n    var x = 1 + \"s\"\n").unwrap_err();
    assert!(err.contains("no operator"), "{}", err);
    // unannotated parameter
    let err = check_src("def f(x):\n    return x\n").unwrap_err();
    assert!(err.contains("annotated"), "{}", err);
    // wrong return type
    let err = check_src("def f() -> int:\n    return \"s\"\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    // not iterable
    let err = check_src("def main():\n    for x in 42:\n        pass\n").unwrap_err();
    assert!(err.contains("not iterable"), "{}", err);
    // raise non-error
    let err = check_src("def main():\n    raise 42\n").unwrap_err();
    assert!(err.contains("error type"), "{}", err);
    // too many arguments
    let err = check_src("def f(a: int) -> int:\n    return a\n\ndef main():\n    f(1, 2)\n").unwrap_err();
    assert!(err.contains("too many arguments"), "{}", err);
    // no such method
    let err = check_src("def main():\n    var xs = [1]\n    xs.nope()\n").unwrap_err();
    assert!(err.contains("no attribute or method"), "{}", err);
}

/// A loop variable changed without `var`: the help gives the loop's
/// `for var` form, which changes the elements of a container read in
/// place (a clone would change only a copy). A field is assigned through
/// the container's index; a comprehension, which has no `var` form, keeps
/// the clone.
#[test]
fn loop_variable_mutation_help_names_for_var() {
    let class = "@clone\nclass A:\n    n: int\n\n    def bump(var self):\n        self.n += 1\n\ndef main():\n    var xs = [A(1), A(2)]\n    var d = {\"a\": A(1)}\n";
    let cases = [
        ("    for x in xs:\n        x.bump()\n", "call mutating method `bump` on a shared borrow of `x`", "help: declare the loop variable with `for var x in ...` (line 11): it changes the elements"),
        ("    for i, x in enumerate(xs):\n        x.bump()\n", "on a shared borrow of `x`", "`for var i, x in ...` (line 11): it changes the elements"),
        ("    for k, v in d.items():\n        v.bump()\n", "on a shared borrow of `v`", "`for var k, v in ...` (line 11): it changes the loop's own copy of them"),
        ("    for x in xs:\n        x.n = 4\n", "assign to field of a shared borrow of `x`", "help: change the element where it is: `xs[i]` in a loop `for i in range(len(xs))`"),
        ("    ys = [x.bump() for x in xs]\n", "on a shared borrow of `x`", "help: clone it (`x.clone()`)"),
        ("    ys = {1: x.bump() for x in xs}\n", "on a shared borrow of `x`", "help: clone it (`x.clone()`)"),
    ];
    for (body, what, help) in cases {
        let err = check_src(&format!("{}{}", class, body)).unwrap_err();
        assert!(err.contains(what) && err.contains(help), "{}: {}", body, err);
        if help.contains("for var") {
            let fixed = body.replace("for ", "for var ");
            assert!(check_src(&format!("{}{}", class, fixed)).is_ok(), "{}: {:?}", fixed, check_src(&format!("{}{}", class, fixed)));
        }
    }
}

#[test]
fn for_var_loop_variable_is_mutable() {
    // `for var i in ...`: the loop variable is mutable in the body
    let src = "def main():\n    var xs = [1, 2, 3]\n    for var i in xs:\n        i = i + 10\n        print(i)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // without `var`: the loop variable is immutable in the body
    let src = "def main():\n    var xs = [1, 2, 3]\n    for i in xs:\n        i = i + 10\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("immutable"), "{}", err);
    // `range(...)` is a prelude builtin returning list[int]
    let src = "def main():\n    for i in range(3):\n        print(i)\n    print(range(2, 6))\n    print(range(0, 10, 3))\n    print(range(10, 0, -3))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // range() arguments must be int
    let err = check_src("def main():\n    print(range(\"x\"))\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
}

#[test]
fn errors_have_spans() {
    let err = check_src("def main():\n    var x = 1 + \"s\"\n").unwrap_err();
    assert!(err.starts_with("2:"), "{}", err);
}

#[test]
fn propagate_yields_ok_type_and_checks_error_type() {
    // `?` yields the Ok payload type and raises the Err into the declared
    // error channel: the error type must be declared by the enclosing
    // function (or caught by an enclosing `try`).
    let ok = "def read() -> Result[str, IoError]:\n    return Ok(\"x\")\n\ndef main() throws IoError:\n    var s = read()?\n    print(s)\n";
    let result = check_src(ok);
    assert!(result.is_ok(), "{:?}", result);
    // ...but an undeclared error type is rejected.
    let bad = "def read() -> Result[str, ValueError]:\n    return Ok(\"x\")\n\ndef main() throws IoError:\n    var s = read()?\n";
    assert!(check_src(bad).is_err());
    // ...and a caught error type needs no declaration.
    let caught = "def read() -> Result[str, ValueError]:\n    return Ok(\"x\")\n\ndef main():\n    try:\n        var s = read()?\n        print(s)\n    except ValueError as e:\n        print(\"err\")\n";
    let result = check_src(caught);
    assert!(result.is_ok(), "{:?}", result);
}

#[test]
fn let_generalization_polymorphic_bindings() {
    // an immutable binding of a generic function is polymorphic
    let src = "def identity[T](x: own T) -> T:\n    return x\n\ndef main():\n    f = identity\n    var a = f(1)\n    var b = f(\"x\")\n    print(a, b)\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
    // an immutable binding of a lambda is polymorphic
    let src = "def main():\n    id = lambda x: x\n    var a = id(1)\n    var b = id(\"x\")\n    print(a, b)\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
    // a mutable (`var`) binding is NOT generalized (value restriction)
    let src = "def main():\n    var id = lambda x: x\n    var a = id(1)\n    var b = id(\"x\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
}

#[test]
fn generic_functions_instantiate_per_call() {
    let src = "def identity[T](x: own T) -> T:\n    return x\n\ndef main():\n    var a = identity(1)\n    var b = identity(\"x\")\n    var c = identity([1, 2])\n    print(a, b, c)\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
}

#[test]
fn trait_bounds_resolve_operators() {
    // `T: Add` makes `a + b` check inside the generic body
    let src = "def add[T: Add](a: T, b: T) -> T:\n    return a + b\n\ndef main():\n    print(add(1, 2))\n    print(add(1.5, 2.5))\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
    // a bound with a type argument: `T: Mul[float]` allows `v * k`
    let src = "def scale[T: Mul[float]](v: T, k: float) -> T:\n    return v * k\n\ndef main():\n    print(scale(2.0, 3.0))\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
    // without the bound, the operator does not resolve
    let src = "def add[T](a: T, b: T) -> T:\n    return a + b\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("no operator `+` for T"), "{}", err);
    assert!(err.contains("T: Add"), "{}", err);
}

#[test]
fn trait_bounds_are_checked_at_call_sites() {
    // int satisfies Add
    let src = "def add[T: Add](a: T, b: T) -> T:\n    return a + b\n\ndef main():\n    print(add(1, 2))\n";
    assert!(check_src(src).is_ok());
    // a class without an Add impl does not
    let src = "class NoAdd:\n    x: int\n\ndef add[T: Add](a: T, b: T) -> T:\n    return a + b\n\ndef main():\n    var v = NoAdd(1)\n    print(add(v, v))\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("does not satisfy the bound `T: Add`"), "{}", err);
    // a class WITH the impl does
    let src = "class V:\n    x: int\n\n    @trait(Add)\n    operator +(self: V, other: V) -> V:\n        return V(self.x + other.x)\n\ndef add[T: Add](a: T, b: T) -> T:\n    return a + b\n\ndef main():\n    var v = V(1)\n    print(add(v, v))\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
}

#[test]
fn trait_bounds_resolve_methods() {
    let src = "trait Area:\n    \"\"\"Types that have an area.\"\"\"\n    def area(self) -> float\n\nclass Circle:\n    r: float\n\n    @trait(Area)\n    def area(self) -> float:\n        return 3.14 * self.r * self.r\n\ndef area_of[T: Area](c: T) -> float:\n    return c.area()\n\ndef main():\n    print(area_of(Circle(2.0)))\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
    // without the bound, the method does not resolve
    let src = "trait Area:\n    \"\"\"Types that have an area.\"\"\"\n    def area(self) -> float\n\nclass Circle:\n    r: float\n\n    @trait(Area)\n    def area(self) -> float:\n        return 3.14 * self.r * self.r\n\ndef area_of[T](c: T) -> float:\n    return c.area()\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("has no attribute or method `area`"), "{}", err);
    // with an unrelated bound, the error names the bounds
    let src = "trait Area:\n    \"\"\"Types that have an area.\"\"\"\n    def area(self) -> float\n\nclass Circle:\n    r: float\n\n    @trait(Area)\n    def area(self) -> float:\n        return 3.14 * self.r * self.r\n\ndef area_of[T: Display](c: T) -> float:\n    return c.area()\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("has no method `area`"), "{}", err);
    assert!(err.contains("bounds: Display"), "{}", err);
}

#[test]
fn display_bound_for_fstrings() {
    // `T: Display` allows f-string interpolation
    let src = "def show[T: Display](x: T) -> str:\n    return f\"{x}\"\n\ndef main():\n    print(show(42))\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
    // without the bound, interpolation is an error
    let src = "def show[T](x: T) -> str:\n    return f\"{x}\"\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("no `Display` bound"), "{}", err);
}

#[test]
fn inferred_types_flow() {
    // the return type is inferred from the return statement
    let src = "def double(n: int):\n    return n * 2\n\ndef main():\n    var x = double(21)\n    print(x + 1)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // ... and a mismatch against the inferred type is caught
    let src = "def double(n: int):\n    return n * 2\n\ndef main():\n    var x = double(21)\n    print(x + \"s\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("no operator"), "{}", err);
}

#[test]
fn class_body_methods_and_trait_impls() {
    // inherent method + `@trait` operator in the class body
    let src = "class Vec2:\n    x: float\n    y: float\n\n    def det(self) -> float:\n        return self.x + self.y\n\n    @trait(Add)\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        return Vec2(self.x + other.x, self.y + other.y)\n\ndef main():\n    var a = Vec2(1.0, 2.0)\n    var b = Vec2(3.0, 4.0)\n    print(a.det())\n    print((a + b).x)\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
    // an operator without `@trait` is an error
    let src = "class Vec2:\n    x: float\n\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        return self\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("must declare a trait"), "{}", err);
}

#[test]
fn generic_class_with_method() {
    // the class's type params are in scope for its methods
    let src = "class Pair[A: Clone, B: Clone]:\n    first: A\n    second: B\n\n    def swap(self) -> Pair[B, A]:\n        return Pair(self.second.clone(), self.first.clone())\n\ndef main():\n    var p = Pair(1, \"one\")\n    var q = p.swap()\n    print(q.first, q.second)\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
}

#[test]
fn enum_with_methods() {
    // enums declare methods and trait impls in their body
    let src = "trait Area:\n    \"\"\"Types that have an area.\"\"\"\n    def area(self) -> float\n\nenum Shape:\n    Circle(float)\n    Empty\n\n    @trait(Area)\n    def area(self) -> float:\n        match self:\n            case Circle(r):\n                return 3.14 * r * r\n            case Empty:\n                return 0.0\n\ndef main():\n    print(Circle(2.0).area())\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
}

#[test]
fn borrow_checker_use_of_moved_value() {
    // `move` transfers ownership; later use is an error
    let src = "def main():\n    var xs = [1, 2, 3]\n    var ys = move xs\n    print(xs)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("use of moved value `xs`"), "{}", err);
    // `del` makes the binding unusable
    let src = "def main():\n    var xs = [1, 2, 3]\n    del xs\n    print(xs)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("use of moved value `xs`"), "{}", err);
    // an `own T` parameter moves the argument
    let src = "def consume(x: own list[int]):\n    pass\n\ndef main():\n    var l = [1, 2]\n    consume(l)\n    print(l)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("use of moved value `l`"), "{}", err);
    // an `own self` method consumes the receiver
    let src = "class P:\n    x: int\n\n    def consume(own self):\n        pass\n\ndef main():\n    var p = P(1)\n    p.consume()\n    print(p)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("use of moved value `p`"), "{}", err);
    // moving a shared borrow is an error
    let src = "def main():\n    var l = [1, 2]\n    var v = l\n    var m = move v\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot move `v`: it is a shared borrow"), "{}", err);
    // ...but moving an owned value is fine
    let src = "def main():\n    var xs = [1, 2, 3]\n    var ys = move xs\n    print(ys)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn borrow_checker_mutability() {
    // rebinding an immutable binding
    let src = "def main():\n    x = 1\n    x = 2\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot assign to immutable binding `x`"), "{}", err);
    // mutating method on an immutable binding
    let src = "def main():\n    l = [0, 2, 3]\n    l.append(1)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot call mutating method `append` on immutable binding `l`"), "{}", err);
    // field assignment on an immutable binding
    let src = "class P:\n    x: int\n\ndef main():\n    p = P(1)\n    p.x = 2\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot assign to field of immutable binding `p`"), "{}", err);
    // index assignment on an immutable binding
    let src = "def main():\n    l = [0, 2, 3]\n    l[0] = 5\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot index-assign to immutable binding `l`"), "{}", err);
    // a `var T` parameter requires a `var` binding
    let src = "def sort(xs: var list[int]):\n    pass\n\ndef main():\n    l = [3, 1, 2]\n    sort(l)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot mutably borrow immutable binding `l`"), "{}", err);
    // mutating through a shared borrow (`var v = l` borrows l)
    let src = "def main():\n    var l = [1, 2]\n    var v = l\n    v.append(3)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot call mutating method `append` on a shared borrow of `v`"), "{}", err);
    // returning a shared borrow (returns are owned, v1)
    let src = "def first(xs: list[int]) -> list[int]:\n    return xs\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot return `xs`: it is a shared borrow"), "{}", err);
    // positive: `var` bindings mutate freely
    let src = "def main():\n    var l = [0, 2, 3]\n    l.append(4)\n    l[0] = 9\n    print(l)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // positive: `var self` methods mutate through the mutable borrow
    let src = "class P:\n    x: int\n\n    def set(var self, v: int):\n        self.x = v\n\ndef main():\n    var p = P(1)\n    p.set(2)\n    print(p.x)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // positive: `var T` param on a `var` binding
    let src = "def sort(xs: var list[int]):\n    pass\n\ndef main():\n    var l = [3, 1, 2]\n    sort(l)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn borrow_checker_exclusivity() {
    // a second mutable borrow while a shared borrow is live (the
    // borrower is used after the call, so its borrow is live there)
    let src = "def sort(xs: var list[int]):\n    pass\n\ndef main():\n    var l = [1, 2]\n    var v = l\n    sort(l)\n    print(v)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot mutably borrow `l`: it is already borrowed"), "{}", err);
    // mutating a value while it is borrowed (a mutating method creates a
    // mutable borrow, so the conflict is reported as a borrow conflict)
    let src = "def main():\n    var l = [1, 2]\n    var v = l\n    l.append(3)\n    print(v)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot mutably borrow `l`: it is already borrowed"), "{}", err);
    // ...and field assignment while borrowed reports as a mutation
    let src = "class P:\n    x: int\n\ndef main():\n    var p = P(1)\n    var v = p\n    p.x = 2\n    print(v)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot mutate `p`: it is borrowed"), "{}", err);
    // moving a value while it is borrowed
    let src = "def main():\n    var l = [1, 2]\n    var v = l\n    var m = move l\n    print(v)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot move `l`: it is borrowed"), "{}", err);
    // reading a value while it is mutably borrowed (within one call)
    // (the variable passed to `var` is borrowed with the call, after the
    // shared argument)
    let src = "def f(a: var list[int], b: list[int]):\n    pass\n\ndef main():\n    var l = [1, 2]\n    f(l, l)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot mutably borrow `l`: it is already borrowed by a call"), "{}", err);
    // NLL: a stored borrow ends at the borrower's last use
    let src = "def main():\n    var l = [1, 2]\n    var v = l\n    print(v)\n    l.append(3)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // NLL: the cart.pat pattern — borrow, use, then move the owner
    let src = "def main():\n    var cart = [1.0, 2.0]\n    view = cart\n    print(view)\n    moved = move cart\n    print(moved)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // ...but mutating the owner before the borrower's last use fails
    let src = "def main():\n    var l = [1, 2]\n    var v = l\n    l.append(3)\n    print(v)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot mutably borrow `l`: it is already borrowed"), "{}", err);
    // shared borrows coexist
    let src = "def total(xs: list[int]) -> int:\n    return len(xs)\n\ndef main():\n    var l = [1, 2, 3]\n    var a = l\n    var b = l\n    print(total(a), total(b))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn char_literals() {
    // `'a'` is a char, `"abc"` is a str
    let src = "def main():\n    var c = 'a'\n    var s = \"abc\"\n    print(c, s)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // char + char concatenates into a string
    let src = "def main():\n    var c = 'a'\n    var s = c + 'b'\n    print(s)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // str(char) is a string; char(str) is a char
    let src = "def main():\n    var c = 'a'\n    var s = str(c)\n    var d = char(s)\n    print(s, d)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // indexing a string yields a char
    let src = "def main():\n    var s = \"abc\"\n    var c = s[0]\n    print(c)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // char is not a str: mixing them in a list is an error
    let src = "def main():\n    var l = ['a', \"b\"]\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    // char() rejects a non-convertible argument
    let src = "def main():\n    var c = char([1])\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot convert"), "{}", err);
}

#[test]
fn empty_collections_are_typed_not_any() {
    // an empty collection literal is NOT `list[Any]`: its element type
    // is a fresh type variable, pinned at COMPILE time by later uses
    // (efficiency: no per-append runtime homogeneity check needed)
    let src = "def main():\n    var xs = []\n    xs.append(1)\n    xs.append(\"s\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    // the first append pins the element type
    let src = "def main():\n    var xs = []\n    xs.append(1)\n    var ys: list[str] = xs\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    // an annotation pins the element type
    let src = "def main():\n    var xs: list[float] = []\n    xs.append(\"s\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    let src = "def main():\n    var xs: list[float] = []\n    xs.append(1.5)\n    print(xs)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a call context pins the element type
    let src = "def f(xs: list[int]) -> int:\n    return len(xs)\n\ndef main():\n    print(f([]))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // an unconstrained empty literal is accepted (a free type var)
    let src = "def main():\n    var xs = []\n    print(xs)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // dicts and sets too
    let src = "def main():\n    var d = {}\n    d.set(\"a\", 1)\n    d.set(\"b\", \"s\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    let src = "def main():\n    var s = set()\n    s.add(1)\n    s.add(\"s\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    let src = "def main():\n    var d = {}\n    d.set(\"a\", 1)\n    print(d)\n    var s = set()\n    s.add(1)\n    print(s)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn dict_and_set_keys_must_be_hashable() {
    // a list is not a valid dict key (not Hash)
    let src = "def main():\n    var d: dict[list[int], int] = dict()\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("dict key type list[int] is not `Hash + Eq`"), "{}", err);
    // ...nor a set element
    let src = "def main():\n    var s: set[list[int]] = set()\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("set element type list[int] is not `Hash + Eq`"), "{}", err);
    // ...nor a dict key in a parameter type
    let src = "def f(d: dict[list[int], int]):\n    pass\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("dict key type list[int] is not `Hash + Eq`"), "{}", err);
    // ...nor a dict literal with unhashable keys
    let src = "def main():\n    var d = {[1]: 2}\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("dict key type list[int] is not `Hash + Eq`"), "{}", err);
    // plain data keys are fine (int, str, bool, tuples of them)
    let src = "def main():\n    var d: dict[str, int] = dict()\n    var s: set[int] = set()\n    var t: dict[(int, str), bool] = dict()\n    print(\"ok\")\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

// ---------- typed error sets (`throws`) + the panic channel ----------

#[test]
fn throws_declaration_is_required_for_raise() {
    // `raise` of an undeclared error type is rejected
    let src = "def f() -> int:\n    raise ValueError(\"boom\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("throws"), "{}", err);
    assert!(err.contains("ValueError"), "{}", err);
    // declared: fine
    let src = "def f() -> int throws ValueError:\n    raise ValueError(\"boom\")\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // several types
    let src = "def f() -> int throws ValueError, IoError:\n    raise ValueError(\"boom\")\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a non-error type in `throws` is rejected
    let src = "def f() -> int throws int:\n    return 1\n";
    assert!(check_src(src).is_err());
}

#[test]
fn throws_is_required_for_question_mark_and_calls() {
    // `?` raises the Err type into the declared channel
    let src = "def read() -> Result[str, IoError]:\n    return Ok(\"x\")\n\ndef main():\n    var s = read()?\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("IoError"), "{}", err);
    // declared: fine
    let src = "def read() -> Result[str, IoError]:\n    return Ok(\"x\")\n\ndef main() throws IoError:\n    var s = read()?\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a call to a throwing function is checked at the call site
    let src = "def f() -> int throws ValueError:\n    raise ValueError(\"x\")\n\ndef main():\n    f()\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("call to `f`"), "{}", err);
    // declared at the call site: fine
    let src = "def f() -> int throws ValueError:\n    raise ValueError(\"x\")\n\ndef main() throws ValueError:\n    f()\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn try_except_catches_without_declaration() {
    // a typed handler catches: the CALLER needs no declaration (the callee
    // declares its own throws)
    let src = "def f() -> int throws ValueError:\n    raise ValueError(\"boom\")\n\ndef main():\n    try:\n        f()\n    except ValueError as e:\n        print(\"caught\")\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a bare `except:` catches every declared error
    let src = "def f() -> int throws ValueError:\n    raise ValueError(\"boom\")\n\ndef main():\n    try:\n        f()\n    except:\n        print(\"caught\")\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // an uncaught, undeclared error is rejected
    let src = "def f() -> int throws ValueError:\n    raise ValueError(\"boom\")\n\ndef main():\n    try:\n        f()\n    except IoError as e:\n        print(\"caught\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("ValueError"), "{}", err);
    // `with` on a Result raises into the declared channel
    let src = "def main():\n    with var f = open(\"a.txt\", \"w\"):\n        f.write(\"hi\")\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("IoError"), "{}", err);
    let src = "def main() throws IoError:\n    with var f = open(\"a.txt\", \"w\"):\n        f.write(\"hi\")\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn panic_channel_needs_no_declaration() {
    // `panic(...)` and `assert` are the panic channel: undeclared
    let src = "def f() -> int:\n    panic(\"boom\")\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let src = "def f() -> int:\n    assert 1 == 2, \"nope\"\n    return 1\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn lambdas_roll_up_to_the_enclosing_function() {
    // a lambda's raises are checked against the enclosing function's
    // `throws` set (the lambda is not an error boundary)
    let src = "def parse(s: str) -> Result[int, ValueError]:\n    return Ok(1)\n\ndef main() throws ValueError:\n    var f = lambda s: parse(s)?\n    print(f(\"x\"))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // without the declaration: rejected
    let src = "def parse(s: str) -> Result[int, ValueError]:\n    return Ok(1)\n\ndef main():\n    var f = lambda s: parse(s)?\n    print(f(\"x\"))\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("ValueError"), "{}", err);
}

#[test]
fn unify_var_with_itself_is_a_noop() {
    // unifying a type variable with itself must not build a
    // self-referential binding (which made `resolve` loop forever) —
    // e.g. a list literal of two identical lambda bindings
    let src = "def main():\n    var g = lambda x: x\n    var hs = [g, g]\n    print(hs[0](1))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // two structurally identical function values in a list
    let src = "def d(x: int) -> int:\n    return x\n\ndef t(x: int) -> int:\n    return x\n\ndef main():\n    var fs = [d, t]\n    print(fs[0](1), fs[1](2))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn unify_occurs_check_rejects_infinite_types() {
    // the occurs check rejects cyclic types with an error instead of
    // hanging: `f(f)` where f wraps its argument in a list — f's param
    // type would unify with f's own function type (an infinite type)
    let src = "def main():\n    var f = lambda x: [x]\n    print(f(f))\n";
    let res = check_src(src);
    match res {
        Ok(()) => panic!("expected an occurs-check error"),
        Err(e) => assert!(e.contains("infinite type"), "{}", e),
    }
}

#[test]
fn raising_lambda_cannot_escape() {
    // a raising lambda cannot be returned (the error would surface at a
    // call site that cannot see it) — use a named function
    let src = "def parse(s: str) -> Result[int, ValueError]:\n    return Ok(1)\n\ndef make() throws ValueError:\n    return lambda s: parse(s)?\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot escape"), "{}", err);
    // a non-raising lambda can be returned
    let src = "def make():\n    return lambda x: x\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn trait_impl_throws_are_checked_at_call_sites() {
    // an impl may declare throws the trait signature lacks (fallible
    // operators): the impl's throws set is checked at direct call sites
    let src = "trait Parser:\n    def parse(self) -> int\n\nclass P:\n    @trait(Parser)\n    def parse(self) -> int throws ValueError:\n        return 1\n\ndef main() throws ValueError:\n    print(P().parse())\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a direct call site must handle the impl's throws
    let src = "trait Parser:\n    def parse(self) -> int\n\nclass P:\n    @trait(Parser)\n    def parse(self) -> int throws ValueError:\n        return 1\n\ndef main():\n    print(P().parse())\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("throws"), "{}", err);
    // an impl may also declare fewer throws than the trait (it just
    // never raises them)
    let src = "trait Parser:\n    def parse(self) -> int throws ValueError\n\nclass P:\n    @trait(Parser)\n    def parse(self) -> int:\n        return 1\n\ndef main():\n    print(P().parse())\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

/// A trait's `throws` is seen at a call through a bound (issue 121).
#[test]
fn trait_throws_are_checked_through_a_bound() {
    let bad = "class Bad:\n    @trait(Error)\n    def message(self) -> str:\n        return \"bad\"\n\n";
    let source = "trait Source:\n    def get(self) -> int throws Bad\n    def make() -> int throws Bad\n\ntrait Add[Rhs]:\n    operator +(self, rhs: Rhs) -> Self throws Bad\n\n";
    let refused = |body: &str, what: &str| {
        let err = check_src(&format!("{}{}{}", bad, source, body)).unwrap_err();
        assert!(err.contains(&format!("{} can raise `Bad`", what)), "{}: {}", body, err);
    };
    let fine = |body: &str| {
        let r = check_src(&format!("{}{}{}", bad, source, body));
        assert!(r.is_ok(), "{}: {:?}", body, r);
    };
    for (expr, what) in [
        ("s.get()", "call to method `get`"),
        ("S.make()", "call to `S.make`"),
        ("len([s.get() for i in range(2)])", "call to method `get`"),
    ] {
        refused(&format!("def f[S: Source](s: S) -> int:\n    return {}\n", expr), what);
        refused(&format!("async def f[S: Source](s: S) -> int:\n    return {}\n", expr), what);
        refused(&format!("class C[S: Source]:\n    s: S\n\n    def f(self) -> int:\n        s = self.s\n        return {}\n", expr), what);
        fine(&format!("def f[S: Source](s: S) -> int throws Bad:\n    return {}\n", expr));
        fine(&format!("def f[S: Source](s: S) -> int:\n    try:\n        return {}\n    except Bad:\n        return 0\n", expr));
        fine(&format!("def f[S: Source](s: S) -> int:\n    return try {} except 0\n", expr));
    }
    // an operator of a trait that declares its own
    refused("def f[S: Add](a: S, b: S) -> S:\n    return a + b\n", "operator `+`");
    fine("def f[S: Add](a: S, b: S) -> S throws Bad:\n    return a + b\n");
    refused("def f[S: Source](s: S) -> int:\n    g = lambda: s.get()\n    return g()\n", "call to method `get`");
}

/// A type whose implementation raises what its trait does not declare
/// does not satisfy the bound, and works on its own.
#[test]
fn an_impl_raising_more_than_its_trait_is_no_bound() {
    let src = "class M:\n    n: int\n\n    @trait(Add)\n    operator +(self: M, o: M) -> M throws ValueError:\n        return M(1)\n\n    @trait(Default)\n    @staticmethod\n    def default() -> M throws ValueError:\n        return M(1)\n\ndef add[T: Add](a: T, b: T) -> T:\n    return a + b\n\ndef zero[T: Default](a: T) -> T:\n    return T.default()\n\n";
    let own = format!("{}def main() throws ValueError:\n    print((M(1) + M.default()).n)\n", src);
    assert!(check_src(&own).is_ok(), "{:?}", check_src(&own));
    for (call, what) in [("add(M(1), M(2))", "its operator `+`"), ("add[M](M(1), M(2))", "its operator `+`"), ("zero(M(1))", "its method `default`")] {
        let err = check_src(&format!("{}def main() throws ValueError:\n    print({}.n)\n", src, call)).unwrap_err();
        assert!(err.contains(what) && err.contains("which the trait does not declare"), "{}: {}", call, err);
    }
}

/// What is called where no call is written declares no error.
#[test]
fn hidden_calls_declare_no_error() {
    for (t, sig) in [
        ("Display", "def fmt(self) -> str"),
        ("Clone", "def clone(self) -> M"),
        ("Drop", "def drop(own self)"),
    ] {
        let err = check_src(&format!("class M:\n    n: int\n\n    @trait({})\n    {} throws ValueError:\n        raise ValueError(\"x\")\n", t, sig)).unwrap_err();
        assert!(err.contains(&format!("a `{}` impl cannot declare `throws`", t)), "{}", err);
    }
    // an iterator that raises: a `for` and a comprehension catch or
    // declare it, the library's own loops take none
    let it = "class It:\n    n: int\n\n    def next(var self) -> Option[int] throws ValueError:\n        raise ValueError(\"x\")\n\ndef total(xs: Iterable[int]) -> int:\n    return 0\n\n";
    for (body, want) in [
        ("def f():\n    for i in It(1):\n        print(i)\n", "call to method `next` can raise `ValueError`"),
        ("def f():\n    print([i for i in It(1)])\n", "call to method `next` can raise `ValueError`"),
        ("def f() throws ValueError:\n    print(list(It(1)))\n", "only a `for` or a comprehension reads it"),
        ("def f() throws ValueError:\n    print(total(It(1)))\n", "only a `for` or a comprehension reads it"),
        ("def f() throws ValueError:\n    var i = It(1)\n    print(3 in i)\n", "only a `for` or a comprehension reads it"),
    ] {
        let err = check_src(&format!("{}{}", it, body)).unwrap_err();
        assert!(err.contains(want), "{}: {}", body, err);
    }
    // a comparison that raises: an operator as any, none of the
    // library's own
    let cmp = "class M:\n    n: int\n\n    @trait(Eq)\n    operator ==(self: M, o: M) -> bool throws ValueError:\n        raise ValueError(\"x\")\n\n    @trait(Ord)\n    operator <(self: M, o: M) -> bool throws ValueError:\n        raise ValueError(\"x\")\n\n";
    for (expr, op) in [("M(1) == M(2)", "=="), ("M(1) != M(2)", "!="), ("M(1) < M(2)", "<")] {
        let err = check_src(&format!("{}def f():\n    print({})\n", cmp, expr)).unwrap_err();
        assert!(err.contains(&format!("operator `{}` can raise `ValueError`", op)), "{}: {}", expr, err);
        let ok = format!("{}def f() throws ValueError:\n    print({})\n", cmp, expr);
        assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    }
    for body in ["print(M(1) in [M(2)])", "print([M(1)] == [M(2)])", "print((1, M(1)) == (1, M(2)))", "var xs = [M(1)]\n    xs.sort()"] {
        let err = check_src(&format!("{}def f() throws ValueError:\n    {}\n", cmp, body)).unwrap_err();
        assert!(err.contains("is compared here by the library"), "{}: {}", body, err);
    }
    let ok = format!("{}def f() throws ValueError:\n    for i in It(1):\n        print(i)\n", it);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
}

#[test]
fn top_level_statements_persist_across_statements() {
    // top-level bindings persist across statements (matching the
    // interpreter's globals and the REPL)
    let src = "var x = 41\nx = x + 1\nprint(x)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // and the borrow check runs on them: rebinding an immutable
    // top-level binding is rejected
    let src = "x = 41\nx = 42\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("immutable"), "{}", err);
}

#[test]
fn closure_capture_borrows_are_checked() {
    // a lambda captures shared borrows of the enclosing bindings it
    // reads (spec/ownership.md §7): moving a captured name while the
    // closure is live is rejected
    let src = "def main():\n    var s = \"hello\"\n    var f = lambda: s\n    var t = move s\n    print(f())\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot move `s`: it is borrowed"), "{}", err);
    // mutating a captured name while the closure is live is rejected
    let src = "def main():\n    var l = [1]\n    var f = lambda: l\n    l.append(2)\n    print(f())\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("already borrowed"), "{}", err);
    // NLL: moving after the closure's last use is allowed
    let src = "def main():\n    var s = \"hello\"\n    var f = lambda: s\n    print(f())\n    var t = move s\n    print(t)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a lambda nested in a larger expression captures too
    let src = "def main():\n    var s = \"hello\"\n    var fs = [lambda: s]\n    var t = move s\n    print(fs[0]())\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot move `s`: it is borrowed"), "{}", err);
}

#[test]
fn lambda_param_types_inferred_from_calling_context() {
    // spec/types.md: "Lambda parameter types are inferred from the
    // calling context" — an inline lambda arg's param types are unified
    // with the expected param type before the body is checked, so a
    // body that constrains a param resolves
    let src = "def main():\n    var xs = [1, 2, 3]\n    print(xs.map(lambda x: x * 2))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // Option/Result methods too
    let src = "def main():\n    var some = Some(5)\n    print(some.map(lambda x: x + 1))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a local annotation pins an unknown element type (None / Err)
    let src = "def main():\n    var no_val: Option[int] = None\n    print(no_val.map(lambda x: x * 2))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // without a pinning context, a constraining lambda body is rejected
    let src = "def main():\n    var no_val = None\n    print(no_val.map(lambda x: x * 2))\n";
    assert!(check_src(src).is_err());
}

#[test]
fn var_bound_lambda_body_is_deferred() {
    // a `var`-bound lambda's body is checked at the end of the
    // enclosing block, when later uses may have resolved the param
    // types: `var dbl = lambda x: x * 2` then `xs.map(dbl)`
    let src = "def main():\n    var dbl = lambda x: x * 2\n    var xs = [1, 2, 3]\n    print(xs.map(dbl))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a direct call resolves the param too
    let src = "def main():\n    var add = lambda x, y: x + y\n    print(add(1, 2))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a raising body rolls up to the enclosing function's `throws`
    let src = "def risky(x: int) -> int throws ValueError:\n    return x\n\ndef main() throws ValueError:\n    var f = lambda x: risky(x)\n    print(f(5))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // without the declaration: rejected (at the deferred body check)
    let src = "def risky(x: int) -> int throws ValueError:\n    return x\n\ndef main():\n    var f = lambda x: risky(x)\n    print(f(5))\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("ValueError"), "{}", err);
    // no use resolves the param: the body is rejected at the end of
    // the block (the param type is unconstrained)
    let src = "def main():\n    var dbl = lambda x: x * 2\n    print(\"hi\")\n";
    assert!(check_src(src).is_err());
    // a type error inside the deferred body is reported (the param was
    // resolved by the use, then the body fails)
    let src = "def main():\n    var f = lambda x: x + \"s\"\n    var xs = [1, 2, 3]\n    print(xs.map(f))\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("no operator `+`"), "{}", err);
    // an immutable binding whose body needs a parameter's type (an
    // operator, a field, an index on it) is deferred too: its uses or its
    // annotation type the parameters
    let src = "def main():\n    dbl = lambda x: x * 2\n    var xs = [1, 2, 3]\n    print(xs.map(dbl))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let src = "def main():\n    g = lambda y: y + 6\n    print(g(1))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let src = "def main():\n    g: fn(int) -> int = lambda y: y + 6\n    h: fn(str) -> int = lambda s: len(s) + s.find(\"a\")\n    print(g(1), h(\"ba\"))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // such a binding is monomorphic: two types at its uses are an error
    let src = "def main():\n    g = lambda y: y + y\n    print(g(1), g(\"a\"))\n";
    assert!(check_src(src).is_err());
}

#[test]
fn nested_functions_are_checked_and_bound() {
    // a nested `def` binds its name in the enclosing scope and its body
    // is checked (captures are visible via the scope chain)
    let src = "def outer(n: int) -> int:\n    def inner(x: int) -> int:\n        return x + n\n    return inner(10)\n\ndef main():\n    print(outer(5))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // the inner body is checked: a type error inside is reported
    let src = "def outer(n: int) -> int:\n    def inner(x: int) -> int:\n        return x + \"s\"\n    return inner(10)\n";
    assert!(check_src(src).is_err());
    // a nested function is its own error boundary: a raise inside must
    // be declared in its own `throws` set
    let src = "def outer():\n    def inner() throws ValueError:\n        raise ValueError(\"x\")\n    inner()\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let src = "def outer():\n    def inner():\n        raise ValueError(\"x\")\n    inner()\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("ValueError"), "{}", err);
}

#[test]
fn ref_returns_elided_lifetimes() {
    // `-> ref T`: the result borrows from the parameters (one
    // parameter, `self`, or all of several); the caller's binding is a
    // shared borrow of the owners, ended at its last use (NLL)
    let src = include_str!("../../examples/lifetimes.pat");
    check_src(src).unwrap();
    let hdr = "def first(xs: list[str]) -> ref str:\n    return xs[0]\n\ndef longer(a: str, b: str) -> ref str:\n    if len(a) > len(b):\n        return a\n    return b\n\n";
    // the owner cannot be dropped while the borrow is used
    let err = check_src(&format!("{}def main():\n    var xs = [\"a\"]\n    var f = first(xs)\n    del xs\n    print(f)\n", hdr)).unwrap_err();
    assert!(err.contains("cannot move `xs`: it is borrowed by `f`"), "{}", err);
    // nor mutated
    let err = check_src(&format!("{}def main():\n    var xs = [\"a\"]\n    var f = first(xs)\n    xs.append(\"c\")\n    print(f)\n", hdr)).unwrap_err();
    assert!(err.contains("cannot mutably borrow `xs`: it is already borrowed by `f`"), "{}", err);
    // several parameters: the result borrows from all of them
    let err = check_src(&format!("{}def main():\n    var a = \"banana\"\n    var b = \"kiwi\"\n    var l = longer(a, b)\n    del b\n    print(l)\n", hdr)).unwrap_err();
    assert!(err.contains("cannot move `b`: it is borrowed by `l`"), "{}", err);
    // the borrow ends at the last use: later mutation is fine
    check_src(&format!("{}def main():\n    var xs = [\"a\"]\n    var f = first(xs)\n    print(f)\n    xs.append(\"c\")\n", hdr)).unwrap();
    // inside a `-> ref T` body: a borrow of a local does not outlive the call
    let err = check_src("def bad(xs: list[str]) -> ref str:\n    var local = [\"z\"]\n    return local[0]\n").unwrap_err();
    assert!(err.contains("cannot return a borrow into `local`"), "{}", err);
    // nor an owned temporary
    let err = check_src("def bad2() -> ref str:\n    return \"tmp\"\n").unwrap_err();
    assert!(err.contains("returns `ref`, but this value is owned"), "{}", err);
    // an owned return of a shared borrow still needs move/clone (or `-> ref`)
    let err = check_src("def f(xs: list[str]) -> list[str]:\n    var y = xs\n    return y\n").unwrap_err();
    assert!(err.contains("cannot return `y`: it is a shared borrow"), "{}", err);
}

/// A decorator pat does not have is an error at the decorator, naming the
/// ones what it decorates takes; one it has is accepted anywhere.
#[test]
fn an_unknown_decorator_is_an_error() {
    // the parser refuses some (before an `enum`, a `trait`, an `export`)
    let err_of = |src: &str| match parser::parse(lexer::lex(src).unwrap()) {
        Err(e) => format!("{}:{}: {}", e.span.line, e.span.col, e.message),
        Ok(_) => check_src(src).unwrap_err(),
    };
    let on_class = "(a class takes `@c_layout`, `@clone`, `@copy`, `@schema(...)`, `@send`)";
    let on_function = "(a function takes `@constructor(C)`, `@kernel`, `@no_alloc`, `@no_panic`, `@panics(\"...\")`)";
    let on_method = "(a method takes `@no_alloc`, `@no_panic`, `@staticmethod`, `@trait(T)`)";
    for (src, line, want) in [
        ("def g():\n    pass\n\n@naked\ndef f():\n    pass\n", 4, format!("unknown decorator `@naked` {}", on_function)),
        ("@inline\nexport def f() -> none:\n    pass\n", 1, format!("unknown decorator `@inline` {}", on_function)),
        ("def f():\n    if true:\n        @cache\n        def g():\n            pass\n        g()\n", 3, format!("unknown decorator `@cache` {}", on_function)),
        ("@copy\n@packed\nclass C:\n    a: int\n", 2, format!("unknown decorator `@packed` {}", on_class)),
        ("@packed(int)\nclass C:\n    a: int\n", 1, format!("unknown decorator `@packed` {}", on_class)),
        ("class C:\n    a: int\n\n    @property\n    def f(self) -> int:\n        return 1\n", 4, format!("unknown decorator `@property` {}", on_method)),
        ("class C:\n    a: int\n\n    @fast\n    @staticmethod\n    def f() -> int:\n        return 1\n", 4, format!("unknown decorator `@fast` {}", on_method)),
        ("class C:\n    a: int\n\n    @fast\n    @trait(Add)\n    operator +(self, o: C) -> C:\n        return C(1)\n", 4, format!("unknown decorator `@fast` {}", on_method)),
        ("enum E:\n    A\n\n    @fast\n    def f(self) -> int:\n        return 1\n", 4, format!("unknown decorator `@fast` {}", on_method)),
        ("@packed\nenum E:\n    A\n", 1, "unknown decorator `@packed` (an enum takes `@schema(...)`)".to_string()),
        ("@sealed\ntrait T:\n    def f(self) -> int\n", 1, "unknown decorator `@sealed` (a trait takes no decorator)".to_string()),
        ("@section(\".text\")\ndef f():\n    pass\n", 1, "unknown decorator `@section` (a class takes".to_string()),
    ] {
        let err = err_of(src);
        assert!(err.contains(&want) && err.starts_with(&format!("{}:", line)), "{}: {}", src, err);
    }
    check_src("@copy\ndef f():\n    pass\n\n@clone\n@send\n@schema(title=\"c\")\nclass C:\n    a: int\n").unwrap();
}

/// `@no_alloc` and `@no_panic` go on a function of a module or a method,
/// an exported function among them, without an argument.
#[test]
fn where_no_alloc_and_no_panic_go() {
    let err_of = |src: &str| match parser::parse(lexer::lex(src).unwrap()) {
        Err(e) => format!("{}:{}: {}", e.span.line, e.span.col, e.message),
        Ok(_) => check_src(src).expect_err(src),
    };
    for (src, want) in [
        ("def f():\n    @no_alloc\n    def g():\n        pass\n    g()\n", "2:5: `@no_alloc` goes on a function of a module or on a method"),
        ("if true:\n    @no_panic\n    def g():\n        pass\n", "2:5: `@no_panic` goes on a function of a module or on a method"),
        ("@no_alloc(int)\ndef f():\n    pass\n", "1:1: `@no_alloc` takes no argument"),
        ("@copy\nexport def f() -> none:\n    pass\n", "1:1: "),
        ("@kernel\nexport def f() -> none:\n    pass\n", "1:1: "),
        ("@no_panic\nclass C:\n    a: int\n", "1:1: `@no_panic` goes on a function of a module or on a method"),
    ] {
        let err = err_of(src);
        assert!(err.starts_with(want), "{}: {}", src, err);
    }
    check_src("@no_alloc\n@no_panic\nexport def f() -> none:\n    pass\n\nclass C:\n    a: int\n\n    @no_panic\n    @staticmethod\n    def g() -> int:\n        return 1\n\n    @no_alloc\n    def h(self) -> int:\n        return self.a\n").unwrap();
}

/// An exported function declares its result: without one the error asks
/// for `-> none`, and the allowed types are spelled as pat spells them.
#[test]
fn an_export_without_a_result_type_asks_for_none() {
    for src in ["export def f():\n    pass\n", "export def f(x: int):\n    return x\n"] {
        let err = check_src(src).unwrap_err();
        assert!(err.contains("exported function `f` declares no result type: write `-> none`"), "{}", err);
    }
    check_src("export def f() -> none:\n    pass\n").unwrap();
    for src in ["export def f(xs: list[int]) -> none:\n    pass\n", "extern \"C\":\n    fn f(xs: list[int])\n"] {
        let err = check_src(src).unwrap_err();
        assert!(err.contains("not FFI-safe") && err.contains("ptr[T], none") && !err.contains("None"), "{}", err);
    }
}

#[test]
fn ffi_rules() {
    // an extern "C" function needs an unsafe block
    let err = check_src("extern \"C\":\n    fn strlen(s: str) -> int\n\ndef main():\n    print(strlen(\"x\"))\n").unwrap_err();
    assert!(err.contains("requires an `unsafe` block"), "{}", err);
    check_src("extern \"C\":\n    fn strlen(s: str) -> int\n\ndef main():\n    unsafe:\n        print(strlen(\"x\"))\n").unwrap();
    // only FFI-safe types cross the boundary
    let err = check_src("extern \"C\":\n    fn f(xs: list[int]) -> int\n").unwrap_err();
    assert!(err.contains("not FFI-safe"), "{}", err);
    let err = check_src("export def f() -> list[int]:\n    return []\n").unwrap_err();
    assert!(err.contains("not FFI-safe"), "{}", err);
    // an exported function has no error channel
    let err = check_src("export def f() -> int throws ValueError:\n    return 1\n").unwrap_err();
    assert!(err.contains("cannot declare `throws`"), "{}", err);
    // ptr: null(), is_null, own ptr moves into an own parameter
    check_src("extern \"C\":\n    fn malloc(n: int) -> own ptr[char]\n    fn free(p: own ptr[char])\n\ndef main():\n    unsafe:\n        var p = malloc(8)\n        print(p.is_null(), null().is_null())\n        free(p)\n").unwrap();
}

#[test]
fn spawned_work_must_be_send() {
    let hdr = "def work(n: int) -> int:\n    return n\n\n";
    // Arc(Mutex(...)) crosses; Rc, guards and pointers do not
    check_src(&format!("{}def main():\n    var shared = Arc(Mutex([1]))\n    var t = spawn work(shared.lock().len())\n    print(t.join())\n", hdr)).unwrap();
    let err = check_src(&format!("{}def main():\n    var r = Rc([1])\n    var t = spawn work(r.len())\n    print(t.join())\n", hdr)).unwrap_err();
    assert!(err.contains("`r` is not Send (Rc[list[int]])"), "{}", err);
    let err = check_src(&format!("{}def main():\n    var p = null()\n    var t = spawn_blocking(work(1 if p.is_null() else 2))\n    print(t.join())\n", hdr)).unwrap_err();
    assert!(err.contains("`p` is not Send"), "{}", err);
    // a class is Send iff its fields are
    let err = check_src("class Holder:\n    r: Rc[list[int]]\n\ndef f(h: Holder) -> int:\n    return 1\n\ndef main():\n    var h = Holder(Rc([1]))\n    var t = spawn f(h)\n    print(t.join())\n").unwrap_err();
    assert!(err.contains("`h` is not Send (Holder)"), "{}", err);
    // @send: a class's pointers cross threads, its other fields as ever
    check_src("@send\nclass View:\n    at: ptr[int]\n\ndef f(v: View) -> int:\n    return 1\n\ndef main():\n    var v = View(null())\n    var t = spawn f(v)\n    print(t.join())\n").unwrap();
    let err = check_src("class View:\n    at: ptr[int]\n\ndef f(v: View) -> int:\n    return 1\n\ndef main():\n    var v = View(null())\n    var t = spawn f(v)\n    print(t.join())\n").unwrap_err();
    assert!(err.contains("`v` is not Send (View)"), "{}", err);
    let err = check_src("@send\nclass View:\n    at: ptr[int]\n    r: Rc[list[int]]\n\ndef f(v: View) -> int:\n    return 1\n\ndef main():\n    var v = View(null(), Rc([1]))\n    var t = spawn f(v)\n    print(t.join())\n").unwrap_err();
    assert!(err.contains("`v` is not Send (View)"), "{}", err);
    // par_map: the elements and the worker's captures
    let err = check_src("def main():\n    var xs = [Rc([1])]\n    print(par_map(xs, lambda r: r.len()))\n").unwrap_err();
    assert!(err.contains("elements are not Send"), "{}", err);
    let err = check_src("def main():\n    var r = Rc([1])\n    print(par_map([1, 2], lambda x: x + r.len()))\n").unwrap_err();
    assert!(err.contains("`r` is not Send"), "{}", err);
}

/// The bytes of a `File`: `read_bytes(n)` gives a `list[uint8]`, and
/// `write_bytes` takes one and no text.
#[test]
fn a_files_bytes_are_a_list_of_uint8() {
    let copy = |give: &str| format!("def main() throws IoError:\n    var f = open(\"x\")?\n    var b: list[uint8] = f.read_bytes(3)?\n    f.write_bytes({})?\n", give);
    check_src(&copy("b")).unwrap();
    check_src(&copy("[1, 255]")).unwrap();
    for (give, says) in [("\"x\"", "expected list[uint8], found str"), ("[300]", "the literal 300 does not fit uint8"), ("[1.5]", "uint8")] {
        let e = check_src(&copy(give)).unwrap_err();
        assert!(e.contains(says), "{}: {}", give, e);
    }
}

/// A value spawned work shares with its spawner must be Sync: a File or a
/// GzFile (a read through `self` advances it) goes to one task by `move`, or
/// behind a Mutex (spec/ownership.md §10).
#[test]
fn shared_work_must_be_sync() {
    let hdr = "def count(g: GzFile) -> int:\n    return len(g.read_line().unwrap())\n\ndef own_count(g: own GzFile) -> int:\n    return len(g.read_line().unwrap())\n\n";
    let open = "    var g = gz_open(\"x.gz\", \"r\").unwrap()\n";
    let err = check_src(&format!("{}def main():\n{}    var t = spawn count(g)\n    print(t.join())\n", hdr, open)).unwrap_err();
    assert!(err.contains("`g` is not Sync (GzFile): spawned work would share it"), "{}", err);
    assert!(err.contains("`move g`"), "{}", err);
    check_src(&format!("{}def main():\n{}    var t = spawn own_count(move g)\n    print(t.join())\n", hdr, open)).unwrap();
    // through a closure, and in par_map's captures and elements
    let err = check_src(&format!("{}def main():\n{}    var t = spawn_blocking(count(g))\n    print(t.join())\n", hdr, open)).unwrap_err();
    assert!(err.contains("`g` is not Sync"), "{}", err);
    let err = check_src(&format!("{}def main():\n{}    print(par_map([1, 2], lambda x: x + count(g)))\n", hdr, open)).unwrap_err();
    assert!(err.contains("`g` is not Sync"), "{}", err);
    let err = check_src(&format!("{}def main():\n{}    var gs = [move g]\n    print(par_map(gs, lambda h: count(h)))\n", hdr, open)).unwrap_err();
    assert!(err.contains("elements are not Sync"), "{}", err);
    // an Arc shares its value: Arc[GzFile] is not Send, Arc[Mutex[GzFile]] is
    let err = check_src(&format!("{}def main():\n{}    var a = Arc(move g)\n    var t = spawn_blocking(a.clone())\n    print(t.join())\n", hdr, open)).unwrap_err();
    assert!(err.contains("`a` is not Send (Arc[GzFile])"), "{}", err);
    check_src(&format!("{}def main():\n{}    var a = Arc(Mutex(move g))\n    var t = spawn_blocking(len(a.lock().read_line().unwrap()))\n    print(t.join())\n", hdr, open)).unwrap();
    // a class holding one, and a global the work reaches
    let err = check_src(&format!("class Src:\n    g: GzFile\n\ndef f(s: Src) -> int:\n    return 1\n\ndef main():\n{}    var s = Src(move g)\n    var t = spawn f(s)\n    print(t.join())\n", open)).unwrap_err();
    assert!(err.contains("`s` is not Sync (Src)"), "{}", err);
    let err = check_src("G = gz_open(\"x.gz\", \"r\").unwrap()\n\ndef first() -> str:\n    return G.read_line().unwrap()\n\ndef main():\n    var t = spawn first()\n    print(t.join())\n").unwrap_err();
    assert!(err.contains("can reach the global `G` (through `first`), which is not Sync (GzFile)"), "{}", err);
    // a File is as a GzFile: a value, an Arc, a global, standard input's
    let hdr = "class Sink:\n    out: File\n    names: list[str]\n\ndef count(f: File) -> int:\n    return len(f.read().unwrap())\n\ndef own_count(f: own File) -> int:\n    return len(f.read().unwrap())\n\ndef total(xs: list[str]) -> int:\n    return len(xs)\n\n";
    let open = "    var f = open(\"x\").unwrap()\n";
    let run = |body: &str| check_src(&format!("{}def main():\n{}{}", hdr, open, body));
    for (body, says) in [
        ("    var t = spawn count(f)\n    print(t.join())\n", "`f` is not Sync (File): spawned work would share it with this thread, and a shared borrow of it changes it — move it to the work (`move f`), or share it as an Arc[Mutex[File]]"),
        ("    var a = Arc(move f)\n    var t = spawn_blocking(count(a.clone()))\n    print(t.join())\n", "`a` is not Send (Arc[File]): its clones would share the File between threads, and a shared borrow of it changes it — make it an Arc[Mutex[File]]"),
        ("    var i = stdin()\n    var t = spawn count(i)\n    print(t.join())\n", "`i` is not Sync (File)"),
        ("    var fs = [move f]\n    print(par_map(fs, lambda h: count(h)))\n", "elements are not Sync"),
        // a field shares itself, a method's work the whole
        ("    var s = Sink(move f, [\"a\"])\n    var t = spawn count(s.out)\n    print(t.join())\n", "`s.out` is not Sync (File): spawned work would share it with this thread, and a shared borrow of it changes it — take it out for the work (`s.out.take()`), or share it as an Arc[Mutex[File]]"),
        ("    var s = Sink(move f, [\"a\"])\n    var t = spawn_blocking(count(s.out.take()))\n    print(t.join())\n", "`s.out` is not Sync (File)"),
        ("    var s = [Sink(move f, [\"a\"])]\n    var t = spawn total(s[0].names)\n    print(t.join())\n", "`s` is not Sync (list[Sink])"),
    ] {
        let err = run(body).unwrap_err();
        assert!(err.contains(says), "{}: {}", body, err);
    }
    for body in [
        "    var t = spawn own_count(move f)\n    print(t.join())\n",
        "    var s = Sink(move f, [\"a\"])\n    var t = spawn count(s.out.take())\n    print(total(s.names), t.join())\n",
        "    var a = Arc(Mutex(move f))\n    var t = spawn_blocking(count(a.lock().get()))\n    print(t.join())\n",
        "    var s = Sink(move f, [\"a\"])\n    var t = spawn total(s.names)\n    print(t.join(), par_map([1, 2], lambda x: x + total(s.names)))\n",
    ] {
        run(body).unwrap_or_else(|e| panic!("{}: {}", body, e));
    }
    let err = check_src("G = open(\"x\").unwrap()\n\ndef first() -> str:\n    return G.read_line().unwrap()\n\ndef main():\n    var t = spawn first()\n    print(t.join())\n").unwrap_err();
    assert!(err.contains("can reach the global `G` (through `first`), which is not Sync (File)"), "{}", err);
    // Send and Sync data is shared as before
    check_src("def total(xs: list[int]) -> int:\n    return len(xs)\n\ndef main():\n    var xs = [1, 2]\n    var t = spawn total(xs)\n    print(t.join(), par_map([[1], [2]], lambda ys: total(ys)))\n").unwrap();
}

#[test]
fn explicit_constructor_type_args_are_rejected() {
    let err = check_src("def main():\n    var ys = list[int]()\n    print(ys)\n").unwrap_err();
    assert!(err.contains("explicit constructor type arguments are not supported"), "{}", err);
    assert!(err.contains("var x: list[...] = []"), "{}", err);
    // the annotation is the pin
    check_src("def main():\n    var ys: list[int] = []\n    ys.append(1)\n    print(ys)\n").unwrap();
    // a type value is still fine
    check_src("def main():\n    var t = list[int]\n    print(t)\n").unwrap();
}

/// `Graph[CellVal](...)` constructs a `Graph[CellVal]`, `f[int](x)`
/// calls f at T = int: the arguments are checked against those types, a
/// missing defaulted one takes its default, the count and the bounds are
/// checked.
#[test]
fn explicit_type_arguments() {
    let g = "class D:\n    n: int\n\nclass G[V: Hash]:\n    vals: list[V]\n\nclass P[A, B = A]:\n    a: A\n    b: B\n\ndef f[T](x: T) -> list[T]:\n    return []\n\n";
    let ok = format!("{}def main():\n    var g = G[str]([])\n    var e = f[float](1.5)\n    var p = P[int](1, 2)\n    var s: str = g.vals[0]\n    var x: float = e[0]\n    var q: P[int, int] = p\n    print(s, x, q.a)\n", g);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    for (body, want) in [
        ("var g = G[str]([1])", "type mismatch"),
        ("var e = f[str](1)", "type mismatch"),
        ("var g = G[D]([])", "type D does not satisfy the bound `V: Hash`"),
        ("var p = P[int, int, int](1, 2)", "`P` takes 2 type argument(s), given 3"),
        ("var d = D[int](1)", "`D` has no type parameters: call it `D(...)`"),
        ("var g = G[1]([])", "`G[...]` takes types in its brackets"),
        ("var p: P[str] = P[int](1, 1)", "type mismatch"),
    ] {
        let src = format!("{}def main():\n    {}\n", g, body);
        let err = check_src(&src).unwrap_err();
        assert!(err.contains(want), "{}: {}", body, err);
    }
}

#[test]
fn display_impl_has_one_shape() {
    check_src("class P:\n    x: int\n\n    @trait(Display)\n    def fmt(self) -> str:\n        return \"p\"\n").unwrap();
    let err = check_src("class P:\n    x: int\n\n    @trait(Display)\n    def fmt(self, width: int) -> str:\n        return \"p\"\n").unwrap_err();
    assert!(err.contains("a Display impl is `def fmt(self) -> str`"), "{}", err);
    let err = check_src("class P:\n    x: int\n\n    @trait(Display)\n    def show(self) -> str:\n        return \"p\"\n").unwrap_err();
    assert!(err.contains("a Display impl is `def fmt(self) -> str`"), "{}", err);
}

/// `Iterable[T]` accepts any value whose iteration yields `T`, and
/// nothing else; it iterates, but is not indexable.
#[test]
fn iterable_parameters() {
    let f = "def f(xs: Iterable[int]) -> int:\n    var n = 0\n    for x in xs:\n        n += x\n    return n\n\n";
    for arg in ["range(3)", "0..3", "[1, 2]", "{1, 2}", "{1: \"a\"}", "(1, 2)"] {
        let src = format!("{}def main():\n    print(f({}))\n", f, arg);
        assert!(check_src(&src).is_ok(), "{}: {:?}", arg, check_src(&src));
    }
    let err = check_src(&format!("{}def main():\n    print(f(5))\n", f)).unwrap_err();
    assert!(err.contains("expected Iterable[int], found int (not iterable)"), "{}", err);
    let err = check_src(&format!("{}def main():\n    print(f([\"a\"]))\n", f)).unwrap_err();
    assert!(err.contains("expected int, found str"), "{}", err);
    let err = check_src("def g(xs: Iterable[int]) -> int:\n    return xs[0]\n").unwrap_err();
    assert!(err.contains("is not indexable"), "{}", err);
}

/// A function-typed parameter named like a module function shadows it:
/// its call has the parameter's type, not the function's `throws`.
#[test]
fn a_parameter_shadows_a_module_function() {
    let src = "def f(x: int) -> int throws ValueError:\n    if x < 0:\n        raise ValueError(\"neg\")\n    return x\n\ndef apply(f: fn(int) -> int, x: int) -> int:\n    return f(x)\n\ndef main():\n    print(apply(lambda y: y + 1, 2))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

/// A class with `next(var self) -> Option[T]` is an iterator: `for`
/// takes it (a named one must be `var`: each pass advances it), and so
/// does `Iterable[T]`; its items are T.
#[test]
fn iterator_protocol() {
    let c = "class C:\n    n: int\n\n    def next(var self) -> Option[int]:\n        if self.n == 0:\n            return None\n        self.n -= 1\n        return Some(self.n)\n\ndef f(xs: Iterable[int]) -> int:\n    var t = 0\n    for x in xs:\n        t += x\n    return t\n\n";
    let ok = format!("{}def main():\n    var c = C(3)\n    for x in c:\n        print(x + 1)\n    print(f(C(2)), list(C(2)))\n", c);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    let err = check_src(&format!("{}def main():\n    c = C(3)\n    for x in c:\n        print(x)\n", c)).unwrap_err();
    assert!(err.contains("cannot iterate (each pass advances it) immutable binding `c`"), "{}", err);
    let err = check_src(&format!("{}def main():\n    for x in C(3):\n        print(x + \"a\")\n", c)).unwrap_err();
    assert!(err.contains("int") && err.contains("str"), "{}", err);
}

/// A constructor takes its fields by position or by name; unknown,
/// repeated, missing or extra fields are errors, and each argument is
/// checked against its field's type.
#[test]
fn constructor_fields_by_position_or_name() {
    let cls = "class V:\n    x: float\n    y: float\n\n";
    let ok = |call: &str| check_src(&format!("{}def main():\n    print({})\n", cls, call));
    for call in ["V(1.0, 2.0)", "V(x = 1.0, y = 2.0)", "V(y = 2.0, x = 1.0)", "V(1.0, y = 2.0)"] {
        assert!(ok(call).is_ok(), "{}: {:?}", call, ok(call));
    }
    for (call, msg) in [
        ("V(z = 1.0, y = 2.0)", "`V` has no field `z`"),
        ("V(x = \"a\", y = 2.0)", "expected float, found str"),
        ("V(x = 1.0)", "missing field `y` in `V(...)`"),
        ("V(1.0, x = 2.0)", "field `x` of `V` is given twice"),
        ("V(1.0, 2.0, 3.0)", "`V` has 2 fields, given 3 arguments"),
    ] {
        let err = ok(call).unwrap_err();
        assert!(err.contains(msg), "{}: {}", call, err);
    }
}

/// A value stored in an owned slot is owned: a borrowed name, a field
/// or element of a value, a match binding of a borrowed subject would
/// be shared by two owners; an owned local is moved by the store; a
/// move inside a loop would repeat.
#[test]
fn stores_take_owned_values() {
    let hdr = "class Box:\n    items: list[int]\n\n";
    let run = |body: &str| check_src(&format!("{}def main():\n{}", hdr, body));
    for (body, msg) in [
        ("    var a = [1]\n    b = a\n    var p = Box(b)\n", "storing `b` in `Box(...)` would share it"),
        ("    var p = Box([1])\n    var x = p.items\n    x.append(2)\n", "on a shared borrow of `x`"),
        ("    var p = Box([1])\n    var l = [p.items]\n", "storing a part of `p` in a container would share it"),
        ("    var p = Box([1])\n    var q = Box(p.items)\n", "storing a part of `p` in `Box(...)` would share it"),
        ("    var a = [1]\n    var q = Box(a)\n    print(a)\n", "use of moved value `a`"),
        ("    var a = [1]\n    var l: list[list[int]] = []\n    for i in range(3):\n        l.append(a)\n", "`a` is moved inside a loop"),
        ("    var o = Some([1])\n    var l: list[list[int]] = []\n    match o:\n        case Some(x):\n            l.append(x)\n        case None:\n            pass\n", "storing `x` in `l.append(...)` would share it"),
        ("    var ls = [[1]]\n    var out: list[list[int]] = []\n    for x in ls:\n        out.append(x)\n", "storing `x` in `out.append(...)` would share it"),
    ] {
        let err = run(body).unwrap_err();
        assert!(err.contains(msg), "{}\n=> {}", body, err);
    }
    for body in [
        "    var a = [1]\n    var q = Box(move a)\n",
        "    var a = [1]\n    var q = Box(a)\n",
        "    var p = Box([1])\n    var q = Box(p.items.clone())\n",
        "    var a = [1]\n    var l: list[list[int]] = []\n    for i in range(3):\n        l.append(a.clone())\n",
        "    var ns = [1, 2]\n    var out: list[int] = []\n    for n in ns:\n        out.append(n)\n",
    ] {
        assert!(run(body).is_ok(), "{}\n=> {:?}", body, run(body));
    }
}

/// A default is an expression of its parameter's type, seen from the
/// module (not from the function's other parameters); parameters with a
/// default come last.
#[test]
fn parameter_defaults_are_checked() {
    let f = |sig: &str| check_src(&format!("{}:\n    return 1\n", sig));
    assert!(f("def f(x: int, y: int = 2) -> int").is_ok());
    let err = f("def f(x: int = \"a\") -> int").unwrap_err();
    assert!(err.contains("expected int, found str"), "{}", err);
    let err = f("def f(x: int = 1, y: int) -> int").unwrap_err();
    assert!(err.contains("parameter `y` has no default but follows `x`"), "{}", err);
    let err = f("def f(x: int, y: int = x) -> int").unwrap_err();
    assert!(err.contains("undefined name `x`"), "{}", err);
}

/// A fault type is the panic channel's: never raised, declared or
/// caught; the declared error types are.
#[test]
fn fault_types_are_panic_only() {
    let raise = check_src("def main():\n    raise RuntimeError(\"x\")\n").unwrap_err();
    assert!(raise.contains("cannot raise `RuntimeError`: `RuntimeError` is a fault type"), "{}", raise);
    let throws = check_src("def f() -> int throws IndexError:\n    return 1\n").unwrap_err();
    assert!(throws.contains("cannot declare `throws IndexError`"), "{}", throws);
    let param = check_src("def g(f: fn() throws KeyError -> int) -> int:\n    return 1\n").unwrap_err();
    assert!(param.contains("cannot declare `throws KeyError`"), "{}", param);
    let except = check_src("def main():\n    try:\n        print(1)\n    except KeyError:\n        pass\n").unwrap_err();
    assert!(except.contains("`except KeyError` would catch nothing") && except.contains("`get` returns an Option"), "{}", except);
    let expr = check_src("def main():\n    var x = try 1 except PoisonError then 0\n").unwrap_err();
    assert!(expr.contains("`except PoisonError` would catch nothing"), "{}", expr);
    let q = check_src("def f(r: Result[int, TypeError]) -> int:\n    return r?\n").unwrap_err();
    assert!(q.contains("`?` cannot raise `TypeError`"), "{}", q);
    for e in ["AssertError", "NameError", "AttributeError", "ImportError"] {
        assert!(check_src(&format!("def main():\n    raise {}(\"x\")\n", e)).unwrap_err().contains("is a fault type"), "{}", e);
    }
    // the declared channel's builtin error types
    assert!(check_src("def f() -> int throws ValueError, IoError:\n    raise IoError(\"x\")\n\ndef main():\n    try:\n        print(f())\n    except ValueError:\n        pass\n    except IoError:\n        pass\n").is_ok());
}

/// A try-expression's value and fallback share a type; an error it does
/// not catch must be declared or caught around it.
#[test]
fn try_expression_errors() {
    let hdr = "def check(n: int) -> int throws IoError:\n    if n == 7:\n        raise IoError(\"seven\")\n    return n\n\n";
    let run = |body: &str| check_src(&format!("{}def main():\n{}\n", hdr, body));
    assert!(run("    var x = try check(7) except 0\n    print(x)").is_ok());
    assert!(run("    var x = try check(7) except IoError then 0\n    print(x)").is_ok());
    let err = run("    var x = try check(7) except \"a\"").unwrap_err();
    assert!(err.contains("expected int, found str"), "{}", err);
    let err = run("    var x = try check(7) except ValueError then 0").unwrap_err();
    assert!(err.contains("can raise `IoError`"), "{}", err);
}

/// `-v` and `~v` on a user type need its `Neg` / `BitNot` impl (self
/// alone, no `throws`); `~` on a float and an unbounded `T` are errors.
#[test]
fn unary_operator_errors() {
    let m = "class M:\n    b: int\n\n";
    let err = check_src(&format!("{}def main():\n    print(-M(1))\n", m)).unwrap_err();
    assert!(err.contains("no operator `-` for M (implement `Neg`"), "{}", err);
    let err = check_src("def main():\n    print(~1.5)\n").unwrap_err();
    assert!(err.contains("bad operand for unary operator: float"), "{}", err);
    let err = check_src("def f[T](v: T) -> T:\n    return -v\n").unwrap_err();
    assert!(err.contains("needs the bound `T: Neg`"), "{}", err);
    let err = check_src("class M:\n    b: int\n\n    @trait(Neg)\n    operator -(self) -> M throws ValueError:\n        return M(1)\n").unwrap_err();
    assert!(err.contains("a `Neg` impl cannot declare `throws`"), "{}", err);
}

/// The async I/O builtins: their IoErrors must be declared or caught
/// where they are awaited; `gather` takes futures of one type.
#[test]
fn async_io_signatures() {
    // std.http's http_get is written in pat (runtime/std/http.pat):
    // checked with the library, as a program is
    let hir = hir::lower(&parser::parse(lexer::lex("async def f() -> str:\n    return await http_get(\"http://x/\")\n").unwrap()).unwrap()).unwrap();
    let hir = crate::codegen::with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
    let err = check(&hir).unwrap_err().message;
    assert!(err.contains("can raise `IoError`"), "{}", err);
    assert!(check_src("async def f() -> str throws IoError:\n    var c = await connect(\"h\", 1)\n    await c.write(\"x\")\n    return await c.read(10)\n").is_ok());
    let err = check_src("async def a() -> int:\n    return 1\n\nasync def b() -> str:\n    return \"s\"\n\nasync def f() -> int:\n    var r = await gather([a(), b()])\n    return 0\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    assert!(check_src("def f() throws IoError:\n    var l = listen(\"127.0.0.1\", 0)?\n    print(l.port())\n").is_ok());
}

/// Only a class with a `Call` impl is callable; a `var self` call needs
/// a `var` binding.
#[test]
fn call_operator_errors() {
    let err = check_src("class P:\n    x: int\n\ndef main():\n    var p = P(1)\n    print(p(2))\n").unwrap_err();
    assert!(err.contains("P is not callable (a class is, with `@trait(Call) operator ()(self, ...)`)"), "{}", err);
    let c = "class C:\n    n: int\n\n    @trait(Call)\n    operator ()(var self) -> int:\n        self.n += 1\n        return self.n\n\n";
    let err = check_src(&format!("{}def main():\n    c = C(0)\n    print(c())\n", c)).unwrap_err();
    assert!(err.contains("cannot call mutating method `()` on immutable binding `c`"), "{}", err);
    assert!(check_src(&format!("{}def main():\n    var c = C(0)\n    print(c())\n", c)).is_ok());
}

/// Function types: a call of a function-typed parameter raises what its
/// type declares; a named function passed to one may raise only that.
#[test]
fn function_type_errors() {
    let parse = "def parse(s: str) -> int throws ValueError:\n    if s == \"x\":\n        raise ValueError(\"x\")\n    return 1\n\n";
    // (a) the parameter's declared error must be handled where it is called
    let err = check_src("def total(f: fn(str) throws ValueError -> int) -> int:\n    return f(\"1\")\n").unwrap_err();
    assert!(err.contains("call to `f` can raise `ValueError`"), "{}", err);
    assert!(check_src("def total(f: fn(str) throws ValueError -> int) -> int throws ValueError:\n    return f(\"1\")\n").is_ok());
    // (b) a named function raising more than the parameter's type declares
    let err = check_src(&format!("{}def apply(f: fn(str) -> int) -> int:\n    return f(\"1\")\n\ndef main():\n    print(apply(parse))\n", parse)).unwrap_err();
    assert!(err.contains("`parse` can raise `ValueError`, but `apply` takes a function that does not"), "{}", err);
    assert!(check_src(&format!("{}def apply(f: fn(str) throws ValueError -> int) -> int throws ValueError:\n    return f(\"1\")\n\ndef main() throws ValueError:\n    print(apply(parse))\n", parse)).is_ok());
    // (c) a lambda, a name bound to one, a nested function, a keyword
    // argument, a method, and the library's functions that call one
    let hdr = format!("{}def apply(f: fn(str) -> int) -> int:\n    return f(\"1\")\n\nclass C:\n    n: int\n\n    def go(self, f: fn(str) -> int) -> int:\n        return f(\"1\")\n\ndef main() throws ValueError:\n    xs = [\"1\"]\n    ", parse);
    for (body, shown, callee) in [
        ("print(apply(lambda s: parse(s)))", "this lambda", "apply"),
        ("print(apply(f=lambda s: parse(s)))", "this lambda", "apply"),
        ("print(apply(f=parse))", "`parse`", "apply"),
        ("var g = lambda s: parse(s)\n    print(apply(g))", "`g`", "apply"),
        ("var g = lambda s: len(s)\n    g = lambda s: parse(s)\n    print(apply(g))", "`g`", "apply"),
        ("g = parse\n    print(apply(g))", "`g`", "apply"),
        ("print(apply(parse if len(xs) == 1 else len))", "this function", "apply"),
        ("def g(s: str) -> int throws ValueError:\n        return parse(s)\n    print(apply(g))", "`g`", "apply"),
        ("var t = spawn apply(lambda s: parse(s))\n    print(t.join())", "this lambda", "apply"),
        ("print(C(1).go(lambda s: parse(s)))", "this lambda", "C.go"),
        ("print(xs.map(parse))", "`parse`", "map"),
        ("print(xs.map(lambda s: parse(s)))", "this lambda", "map"),
        ("print(xs.filter(lambda s: parse(s) > 0))", "this lambda", "filter"),
        ("print(xs.fold(0, lambda n, s: n + parse(s)))", "this lambda", "fold"),
        ("print(Some(\"1\").map(lambda s: parse(s)))", "this lambda", "map"),
        ("print(Some(\"1\").and_then(lambda s: Some(parse(s))))", "this lambda", "and_then"),
        ("print([xs].map(lambda ys: par_map(ys, lambda s: parse(s))))", "this lambda", "map"),
    ] {
        let err = check_src(&format!("{}{}\n", hdr, body)).unwrap_err();
        assert!(err.contains(&format!("{} can raise `ValueError`, but `{}` takes a function that does not", shown, callee)), "{}: {}", body, err);
        assert!(callee.ends_with("go") || callee == "apply" || err.contains("carries the error"), "{}: {}", body, err);
    }
    for body in [
        "print(par_map(xs, lambda s: parse(s)))",
        "print(xs.map(lambda s: try parse(s) except 0))",
        "print(xs.map(lambda s: try parse(s) except ValueError then 0))",
        "print([xs].map(lambda ys: try par_map(ys, lambda s: parse(s)) except [0]))",
        "print(xs.map(lambda s: xs[0]))",
        "print([parse(s) for s in xs])",
        "var g = lambda s: parse(s)\n    print(g(\"1\"))",
    ] {
        let r = check_src(&format!("{}{}\n", hdr, body));
        assert!(r.is_ok(), "{}: {:?}", body, r);
    }
    // a method's own function-typed parameter raises as a function's
    let err = check_src("class C:\n    n: int\n\n    def go(self, f: fn(int) throws ValueError -> int) -> int:\n        return f(self.n)\n").unwrap_err();
    assert!(err.contains("call to `f` can raise `ValueError`"), "{}", err);
    // several error types; a comma then `name:` starts the next parameter
    assert!(check_src("def g(f: fn() throws ValueError, IoError -> int, n: int) -> int throws ValueError, IoError:\n    return f() + n\n").is_ok());
    // a type mismatch on the function's own type
    let err = check_src("def double(x: int) -> int:\n    return x * 2\n\ndef apply(f: fn(str) -> int) -> int:\n    return f(\"1\")\n\ndef main():\n    print(apply(double))\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
}

/// Spawned work may reach a global only if it is immutable or
/// synchronizing: a task mutating a `var` global races with its spawner
/// — directly, or through the functions it calls.
#[test]
fn spawned_work_and_var_globals() {
    let g = "from std.sync import Arc, Mutex\n\nvar log: list[int] = []\nlimit = 10\nshared = Arc(Mutex(0))\n\n";
    let run = |body: &str| check_src(&format!("{}{}", g, body));
    let err = run("def work(n: int) -> int:\n    log.append(n)\n    return n\n\ndef main():\n    var t = spawn work(1)\n    print(t.join())\n").unwrap_err();
    assert!(err.contains("spawned work can reach the `var` global `log` (through `work`)"), "{}", err);
    let err = run("def note(n: int):\n    log.append(n)\n\ndef work(n: int) -> int:\n    note(n)\n    return n\n\ndef main():\n    var ys = par_map([1, 2], work)\n").unwrap_err();
    assert!(err.contains("a par_map worker can reach the `var` global `log` (through `work`)"), "{}", err);
    assert!(run("def work(n: int) -> int:\n    return n + limit\n\ndef main():\n    var t = spawn work(1)\n    print(t.join())\n").is_ok());
    let r = run("def work(n: int) -> int:\n    var g = shared.lock()\n    var v = g.get()\n    g.set(v + n)\n    return n\n\ndef main():\n    var t = spawn work(1)\n    print(t.join())\n");
    assert!(r.is_ok(), "{:?}", r);
    assert!(run("def work(n: int) -> int:\n    var log: list[int] = []\n    log.append(n)\n    return n\n\ndef main():\n    var t = spawn work(1)\n    print(t.join())\n").is_ok());
    // a nested function and a lambda read the module's bindings when they
    // run, in the task
    let refused = |body: &str, through: &str| {
        let err = run(body).unwrap_err();
        assert!(err.contains(&format!("the `var` global `log` (through `{}`)", through)), "{}", err);
    };
    refused("def main():\n    def h() -> int:\n        return len(log)\n    t = spawn h()\n    print(t.join())\n", "h");
    refused("def main():\n    h: fn() -> int = lambda: len(log)\n    t = spawn h()\n    print(t.join())\n", "h");
    refused("def work() -> int:\n    def put():\n        log = [1]\n    put()\n    return 1\n\ndef main():\n    t = spawn work()\n    print(t.join())\n", "work");
    refused("def main():\n    var h: fn() -> int = lambda: len(log)\n    if limit > 1:\n        h = lambda: 1\n    k = h\n    t = spawn k()\n    print(t.join())\n", "k");
    refused("def count() -> int:\n    return len(log)\n\ndef main():\n    h = count\n    t = spawn h()\n    print(t.join())\n", "h");
    // what no one changes, and a local of a global's name
    let r = run("def main():\n    k = 2\n    def h() -> int:\n        return limit + k\n    t = spawn h()\n    print(t.join())\n");
    assert!(r.is_ok(), "{:?}", r);
    let r = run("def work(n: int) -> int:\n    return n\n\ndef main():\n    var log = 3\n    t = spawn work(log)\n    print(t.join())\n");
    assert!(r.is_ok(), "{:?}", r);
}

/// A block's local hides a module-level binding to the end of the block:
/// the binding is immutable again after it. An annotated name is a local.
#[test]
fn a_local_hides_a_module_binding_to_its_blocks_end() {
    let run = |body: &str| check_src(&format!("T = [1]\n\ndef main():\n{}", body));
    let err = run("    if len(T) > 0:\n        var T = [3]\n        T.append(4)\n    T.append(2)\n").unwrap_err();
    assert!(err.contains("cannot call mutating method `append` on immutable binding `T`"), "{}", err);
    let r = run("    T: int = 2\n    print(T + 1)\n");
    assert!(r.is_ok(), "{:?}", r);
    let err = check_src("def main():\n    T = [2]\n\nT = [1]\n").unwrap_err();
    assert!(err.contains("cannot assign to immutable binding `T` (bound at line 4)"), "{}", err);
}

/// Compile-time value parameters: a call gives them as constants of
/// their type; a bare call, a wrong count, a runtime value are errors.
#[test]
fn value_parameters() {
    let f = "def count[K: int](seq: str) -> int:\n    return len(seq) - K + 1\n\ndef both[K: int](seq: str) -> int:\n    return count[K](seq) + count[K + 1](seq)\n\n";
    let ok = |body: &str| {
        let r = check_src(&format!("{}def main():\n{}", f, body));
        assert!(r.is_ok(), "{}: {:?}", body, r);
    };
    let err = |body: &str, want: &str| {
        let e = check_src(&format!("{}def main():\n{}", f, body)).unwrap_err();
        assert!(e.contains(want), "{}: {}", body, e);
    };
    ok("    print(count[3](\"ACGT\"), both[2 * 2](\"ACGTA\"))\n");
    err("    print(count(\"ACGT\"))\n", "`count` takes value parameters (K): call it `count[...](...)`");
    err("    print(count[1, 2](\"ACGT\"))\n", "`count` takes 1 value parameter(s), given 2");
    err("    var n = 3\n    print(count[n](\"ACGT\"))\n", "the value parameter `K` of `count` is fixed at compile time");
    err("    print(count[true](\"ACGT\"))\n", "type mismatch");
}

/// A class's value parameters are part of its type: given as integers,
/// as many as declared; a function's are inferred from its arguments'
/// types when they mention them, so mismatched dimensions are a type
/// error.
#[test]
fn value_parameters_in_types() {
    let m = "class M[R: int, C: int]:\n    cells: list[float]\n\nclass P[T, N: int]:\n    x: T\n\ndef mul[R: int, K: int, C: int](a: M[R, K], b: M[K, C]) -> M[R, C]:\n    var cells: list[float] = []\n    return M(cells)\n\n";
    let ok = |body: &str| {
        let r = check_src(&format!("{}def main():\n{}", m, body));
        assert!(r.is_ok(), "{}: {:?}", body, r);
    };
    let err = |body: &str, want: &str| {
        let e = check_src(&format!("{}def main():\n{}", m, body)).unwrap_err();
        assert!(e.contains(want), "{}: {}", body, e);
    };
    ok("    var a: M[2, 3] = M([1.0])\n    var b: M[3, 4] = M([1.0])\n    var c: M[2, 4] = mul(a, b)\n    var p: P[str, 4] = P(\"x\")\n");
    err("    var a: M[2, 3] = M([1.0])\n    print(mul(a, a))\n", "type mismatch");
    err("    var a: M[2] = M([1.0])\n", "`M` takes 2 type argument(s), given 1");
    err("    var a: M[int, 3] = M([1.0])\n", "`R` of `M` is a value: give an integer, not int");
    err("    var p: P[3, 4] = P(1)\n", "`T` of `P` is a type: give a type, not 3");
}

/// simd[T, N]: number lanes, a power-of-two count, lane-wise operators
/// with a scalar of the lane type, integer-only bit operators.
#[test]
fn simd_vectors() {
    let ok = |body: &str| {
        let r = check_src(&format!("def main():\n{}", body));
        assert!(r.is_ok(), "{}: {:?}", body, r);
    };
    let err = |body: &str, want: &str| {
        let e = check_src(&format!("def main():\n{}", body)).unwrap_err();
        assert!(e.contains(want), "{}: {}", body, e);
    };
    ok("    var v: simd[float32, 4] = simd([1.0, 2.0, 3.0, 4.0])\n    var s: float32 = (v * 2.0 + v).sum()\n    print(s, v[0], len(v), -v)\n");
    ok("    var b: simd[uint8, 16] = simd(1)\n    print((b << 2) & 12, b.max())\n");
    err("    var v: simd[str, 4] = simd(\"a\")\n", "simd lanes are numbers");
    err("    var v: simd[float, 3] = simd(1.0)\n", "a simd has 1, 2, 4, .. 64 lanes, not 3");
    err("    var v: simd[float, 4] = simd(1.0)\n    var w: simd[float, 8] = simd(1.0)\n    print(v + w)\n", "type mismatch");
    err("    var v: simd[float, 4] = simd(1.0)\n    print(v & v)\n", "no operator `&` for simd[float, 4]");
}

/// ndarray[T, N]: the rank from the nesting, the shape or the type;
/// one index per dimension; element-wise arithmetic with a scalar of the
/// element type; the generic matmul / .npy functions.
#[test]
fn ndarray_types() {
    let ok = |body: &str| {
        let r = check_src(&format!("def main():\n{}", body));
        assert!(r.is_ok(), "{}: {:?}", body, r);
    };
    let err = |body: &str, want: &str| {
        let e = check_src(&format!("def main():\n{}", body)).unwrap_err();
        assert!(e.contains(want), "{}: {}", body, e);
    };
    ok("    var a: ndarray[float32, 2] = ndarray([[1.0, 2.0], [3.0, 4.0]])\n    var s: float32 = (a * 2.0 - a).sum()\n    a[0, 1] = 5.0\n    print(s, a[1, 0], len(a), -a, a.mean(), a.shape(), matmul(a, a))\n");
    ok("    var z: ndarray[int32, 3] = ndarray((2, 3, 4), 0)\n    var r = ndarray(range(10))\n    var i: int = r[3] % 2\n    print(z[1, 2, 3], r % 3, i)\n");
    ok("    var b: Result[ndarray[uint8, 2], IoError] = load_npy(\"x.npy\")\n    print(b.is_ok())\n");
    err("    var a = ndarray([[1.0, 2.0], [3.0, 4.0]])\n    print(a[0, 1, 0])\n", "an ndarray of rank 2 takes at most 2 indices, not 3");
    // views: fewer indices or a slice keep the dimensions left
    ok("    var a = ndarray([[1.0, 2.0], [3.0, 4.0]])\n    var r: ndarray[float, 1] = a[0]\n    var c: ndarray[float, 1] = a[:, 1]\n    var b: ndarray[float, 2] = a[0:1, 1:]\n    var t: ndarray[float, 2] = a[1:]\n    print(r, c, b, t)\n");
    ok("    var a = ndarray([1.0, 2.0, 3.0, 4.0])\n    var m: ndarray[float, 2] = a.reshape((2, 2))\n    var b: ndarray[float, 3] = a.broadcast_to((5, 2, 4))\n    print(m, b, a.reshape(4))\n");
    err("    var a = ndarray([1.0, 2.0, 3.0, 4.0])\n    var m: ndarray[float, 3] = a.reshape((2, 2))\n", "type mismatch");
    // a view borrows its array: no mutation while the view is in use
    err("    var a = ndarray([[1.0, 2.0], [3.0, 4.0]])\n    r = a[0]\n    a[1, 1] = 0.0\n    print(r)\n", "it is borrowed by `r`");
    err("    var a = ndarray([1.0, 2.0, 3.0, 4.0])\n    m = a.reshape((2, 2))\n    a[0] = 9.0\n    print(m)\n", "it is borrowed by `m`");
    err("    var a: ndarray[str, 1] = ndarray([\"x\"])\n", "ndarray elements are numbers");
    err("    var a: ndarray[uint8, 1] = ndarray([1, 2])\n    print(-a)\n", "unsigned elements");
    err("    var a = ndarray([1, 2])\n    print(a & a)\n", "no operator `&` for ndarray[int, 1]");
    err("    var a = ndarray([1.0, 2.0])\n    print(matmul(a, a))\n", "type mismatch");
    err("    var a = ndarray([1.0, 2.0])\n    var b = ndarray([[1.0]])\n    print(a + b)\n", "type mismatch");
    err("    print(ndarray(3))\n", "ndarray(xs) takes a list");
}

/// A local bound under a type's name shadows it.
#[test]
fn values_shadow_type_names() {
    let r = check_src("def f(x: int) -> int:\n    var Result = x\n    Result = Result + 1\n    return Result\n\ndef main():\n    print(f(1))\n");
    assert!(r.is_ok(), "{:?}", r);
}

/// `tuple[A, B]` and `(A, B)` are one type.
#[test]
fn tuple_types_in_both_spellings() {
    let src = "def f(x: int) -> tuple[int, str]:\n    return (x, \"a\")\n\ndef g(p: (int, str)) -> int:\n    return p[0]\n\ndef main():\n    var t: tuple[int, str] = f(1)\n    print(g(t), g(f(2)))\n";
    let r = check_src(src);
    assert!(r.is_ok(), "{:?}", r);
}

/// The fixed-width numerics: a literal takes the type its context
/// expects (and must fit it), the widths do not mix, the conversions
/// and wrapping methods type, and the C declarations use them.
#[test]
fn fixed_width_numerics() {
    let ok = |src: &str| {
        let r = check_src(src);
        assert!(r.is_ok(), "{}: {:?}", src, r);
    };
    let err = |src: &str, want: &str| {
        let e = check_src(src).unwrap_err();
        assert!(e.contains(want), "{}: {}", src, e);
    };
    ok("def main():\n    x: uint8 = 200\n    y = x + 55\n    z: int8 = -128\n    print(y, z)\n");
    ok("def main():\n    var xs: list[uint8] = [1, 2, 255]\n    xs.append(7)\n    print(xs)\n");
    ok("def main():\n    m: uint64 = 0xFFFF_FFFF_FFFF_FFFF\n    k = (m >> 2) & 3\n    print(k << 4)\n");
    ok("def main():\n    f: float32 = 0.1\n    print(f * 2, f / 3.0)\n");
    ok("def main():\n    x = uint8(3)\n    y = int(x) + 1000\n    z = float32(y)\n    print(x.wrapping_add(255), z, uint8(x))\n");
    ok("def h(b: uint8) -> uint8:\n    return b\n\ndef main():\n    n = 10\n    print(h(n))\n");
    ok("extern \"C\":\n    fn abs(x: int32) -> int32\n    fn f(a: uint8, b: int16) -> uint32\n\ndef main():\n    unsafe:\n        print(abs(-3), f(1, 2))\n");
    err("def main():\n    x: uint8 = 256\n", "the literal 256 does not fit uint8");
    err("def main():\n    x: uint8 = -1\n", "the literal -1 does not fit uint8");
    err("def main():\n    print(uint8(300))\n", "the literal 300 does not fit uint8");
    err("def main():\n    print(18446744073709551615)\n", "the literal 18446744073709551615 does not fit int");
    err("def main():\n    x: uint8 = 1\n    y = 2\n    print(x + y + 1000)\n", "the literal 1000 does not fit uint8");
    err("def main():\n    x: uint8 = 1\n    n: int = 2\n    print(x + n)\n", "mixed numeric types uint8 and int");
    // converting a name leaves its literal type its own: X stays an int
    check_src("X = 8\n\ndef main():\n    var b = uint8(X)\n    var n: int = 2\n    print(b, X + n)\n").unwrap();
    err("def main():\n    x: int16 = 1\n    y: int32 = 2\n    print(x < y)\n", "type mismatch: expected int16, found int32");
    err("def main():\n    x: uint32 = 1\n    print(-x)\n", "unary `-` on the unsigned type uint32");
    err("def main():\n    x: float32 = 1.0\n    print(x & x)\n", "no operator `&` for float32");
    ok("def main():\n    var cart: list[float32] = [19.9, 5.5, 42.0]\n    print(cart[0] * 2, float32(3))\n");
    // an integer literal takes any float type; an int value widens to
    // float only (`float32(n)` converts)
    ok("def main():\n    x: float32 = 1\n    print(x)\n");
    err("def main():\n    n = len(\"ab\")\n    x: float32 = n\n", "type mismatch: expected float32, found int");
    ok("def main():\n    n = len(\"ab\")\n    x: float = n\n    print(x, [n, 0.5], n < 2.5)\n");
    err("def main():\n    x: int = 1.5\n", "type mismatch: expected int, found float");
    err("def main():\n    print(uint8(\"3\"))\n", "cannot convert str to uint8");
}

/// A match statement covers every value of its subject too (spec/grammar.md):
/// one no case takes would panic at run time. `case _: pass` lets the
/// others through; a class pattern takes every value of its class.
#[test]
fn match_statements_are_exhaustive() {
    let wrap = |subject: &str, cases: &str| format!("\"\"\"T.\"\"\"\n\nclass P:\n    \"\"\"P.\n\n    x: x.\n    \"\"\"\n    x: int\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var s = {}\n    match s:\n{}    print(1)\n", subject, cases);
    let e = check_src(&wrap("\"a\"", "        case \"a\":\n            print(0)\n")).unwrap_err();
    assert!(e.contains("a match must cover every value of its subject: add `case _: pass`"), "{}", e);
    let e = check_src(&wrap("Some(1)", "        case Some(v):\n            print(v)\n")).unwrap_err();
    assert!(e.contains("a match must cover every value"), "{}", e);
    let e = check_src(&wrap("Some(1)", "        case Some(v) if v > 0:\n            print(v)\n        case None:\n            pass\n")).unwrap_err();
    assert!(e.contains("a match must cover every value"), "{}", e);
    check_src(&wrap("\"a\"", "        case \"a\":\n            print(0)\n        case _:\n            pass\n")).unwrap();
    check_src(&wrap("Some(1)", "        case Some(v):\n            print(v)\n        case None:\n            pass\n")).unwrap();
    check_src(&wrap("true", "        case true:\n            print(1)\n        case false:\n            print(0)\n")).unwrap();
    check_src(&wrap("P(1)", "        case P(x):\n            print(x)\n")).unwrap();
    check_src(&wrap("(1, 2)", "        case (a, b):\n            print(a + b)\n")).unwrap();
    // nested constructors: every combination covered, without a `_`
    let pair = "(Some(1), true)";
    check_src(&wrap(pair, "        case (Some(n), true):\n            print(n)\n        case (Some(n), false):\n            print(n)\n        case (None, _):\n            pass\n")).unwrap();
    let e = check_src(&wrap(pair, "        case (Some(n), true):\n            print(n)\n        case (None, _):\n            pass\n")).unwrap_err();
    assert!(e.contains("a match must cover every value"), "{}", e);
    check_src(&wrap("Some(Some(1))", "        case Some(Some(n)):\n            print(n)\n        case Some(None):\n            pass\n        case None:\n            pass\n")).unwrap();
    let e = check_src(&wrap("Some(Some(1))", "        case Some(Some(n)):\n            print(n)\n        case None:\n            pass\n")).unwrap_err();
    assert!(e.contains("a match must cover every value"), "{}", e);
    // literals never cover an int: a name or `_` must
    let e = check_src(&wrap("(1, true)", "        case (1, b):\n            print(b)\n")).unwrap_err();
    assert!(e.contains("a match must cover every value"), "{}", e);
    check_src(&wrap("(1, true)", "        case (1, b):\n            print(b)\n        case (n, _):\n            print(n)\n")).unwrap();
}

/// A match expression (spec/grammar.md): one value an arm, every arm of
/// one type, every value of the subject covered; a valid one checks.
#[test]
fn match_expressions_are_checked() {
    let wrap = |arms: &str| format!("\"\"\"T.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var c = 3\n    var x = match c:\n{}    print(x)\n", arms);
    // every value covered: `_`, a name, or each variant
    check_src(&wrap("        case 1: 10\n        case _: 0\n")).unwrap();
    check_src(&wrap("        case 1: 10\n        case n: n\n")).unwrap();
    check_src("\"\"\"T.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var o: Option[int] = None\n    var x = match o:\n        case Some(v): v\n        case None: 0\n    print(x)\n").unwrap();
    // not covered: an int's cases without a catch-all, a guarded one
    let e = check_src(&wrap("        case 1: 10\n        case 2: 20\n")).unwrap_err();
    assert!(e.contains("a match expression must cover every value of its subject"), "{}", e);
    let e = check_src(&wrap("        case 1: 10\n        case n if n > 2: n\n")).unwrap_err();
    assert!(e.contains("must cover every value"), "{}", e);
    let e = check_src("\"\"\"T.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var o: Option[int] = None\n    var x = match o:\n        case Some(v): v\n    print(x)\n").unwrap_err();
    assert!(e.contains("must cover every value"), "{}", e);
    // arms of two types
    let e = check_src(&wrap("        case 1: 10\n        case _: \"ten\"\n")).unwrap_err();
    assert!(e.contains("type mismatch: expected int, found str"), "{}", e);
    // an arm that is not one expression on its line (a parse error)
    for arms in ["        case 1:\n            10\n        case _: 0\n", "        case 1: y = 4\n        case _: 0\n"] {
        let tokens = lexer::lex(&wrap(arms)).unwrap();
        let e = parser::parse(tokens).unwrap_err();
        assert!(e.message.contains("a match expression's case is one expression, on the case's line"), "{}", e.message);
    }
}

/// Moving out of lists (spec/ownership.md §2): over `move xs` a `for`
/// variable owns each element, `extend` stores its argument's elements
/// as `append` does, and lists do not concatenate with `+`.
#[test]
fn elements_move_out_of_lists() {
    let wrap = |body: &str| format!("\"\"\"T.\"\"\"\n\nclass C:\n    \"\"\"C.\n\n    n: n.\n    \"\"\"\n\n    n: int\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xss = [[C(1)], [C(2)]]\n    var out: list[C] = []\n{}", body);
    check_src(&wrap("    for xs in move xss:\n        for x in move xs:\n            out.append(x)\n")).unwrap();
    check_src(&wrap("    for xs in move xss:\n        out.extend(move xs)\n")).unwrap();
    // a borrowed element, a list used after `extend` took it, `+`
    let e = check_src(&wrap("    for xs in xss:\n        for x in xs:\n            out.append(x)\n")).unwrap_err();
    assert!(e.contains("storing `x` in `out.append(...)` would share it"), "{}", e);
    let e = check_src(&wrap("    for xs in xss:\n        for x in move xs:\n            out.append(x)\n")).unwrap_err();
    assert!(e.contains("cannot move `xs`: it is a shared borrow"), "{}", e);
    let e = check_src(&wrap("    var ys = [C(3)]\n    out.extend(ys)\n    print(len(ys))\n")).unwrap_err();
    assert!(e.contains("use of moved value `ys`"), "{}", e);
    let e = check_src(&wrap("    var ys = [C(3)]\n    var zs = out + ys\n")).unwrap_err();
    assert!(e.contains("no operator `+` for list[C] and list[C]"), "{}", e);
}

/// `print` takes its arguments by position: Python's `end=` is an error
/// (spec/stdlib.md, std.io), not a keyword the compiled modes ignore.
#[test]
fn print_takes_no_keywords() {
    let e = check_src("\"\"\"T.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1, end=\"\")\n").unwrap_err();
    assert!(e.contains("`print` takes no keyword argument (`end=`)"), "{}", e);
}

/// A task bound to a name borrows the non-`Copy` values its call reads
/// until its last use (spec/ownership.md §10): mutating them before the
/// join is an error; after it, or of a `Copy` value, it is not.
#[test]
fn a_task_borrows_what_it_reads() {
    let wrap = |body: &str| format!("\"\"\"T.\"\"\"\n\ndef total(xs: list[int]) -> int:\n    \"\"\"T.\n\n    xs: x.\n    returns: t.\n    \"\"\"\n    return len(xs)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs = [1, 2, 3]\n    var n = 5\n{}", body);
    let e = check_src(&wrap("    var t = spawn total(xs)\n    xs.append(4)\n    print(t.join())\n")).unwrap_err();
    assert!(e.contains("`xs`") && e.contains("borrowed by `t`"), "{}", e);
    check_src(&wrap("    var t = spawn total(xs)\n    print(t.join())\n    xs.append(4)\n")).unwrap();
    check_src(&wrap("    var t = spawn total([n])\n    n += 1\n    print(t.join(), n)\n")).unwrap();
}

/// Two fields of one binding are two places for a call: `mv(s.a, s.b)`
/// with both parameters `var` passes, a field beside itself or beside
/// the whole binding is the usual borrow error.
#[test]
fn two_fields_of_a_var_parameter_borrow_apart() {
    let hdr = "class S:\n    a: list[int]\n    b: list[int]\n\ndef size(s: S) -> int:\n    return len(s.a)\n\ndef push(xs: var list[int], n: int):\n    xs.append(n)\n\ndef mv(x: var list[int], y: var list[int]):\n    y.append(x.pop().unwrap())\n\n";
    check_src(&format!("{hdr}def fill(s: var S):\n    push(s.a, len(s.b))\n    mv(s.a, s.b)\n")).unwrap();
    let err = check_src(&format!("{hdr}def fill(s: var S):\n    push(s.a, len(s.a))\n")).unwrap_err();
    assert!(err.contains("cannot use `s.a`: it is mutably borrowed"), "{}", err);
    let err = check_src(&format!("{hdr}def fill(s: var S):\n    mv(s.a, s.a)\n")).unwrap_err();
    assert!(err.contains("cannot use `s.a`: it is mutably borrowed"), "{}", err);
    let err = check_src(&format!("{hdr}def fill(s: var S):\n    push(s.a, size(s))\n")).unwrap_err();
    assert!(err.contains("cannot use `s`: it is mutably borrowed"), "{}", err);
}

/// A task stored in a container hands its borrows to the container's
/// binding: appended, in a literal, or moved in by name; mutating what
/// the task reads before the container's last use is rejected, after
/// it is fine.
#[test]
fn a_task_in_a_container_borrows_what_it_reads() {
    let hdr = "def total(xs: list[int]) -> int:\n    var s = 0\n    for x in xs:\n        s += x\n    return s\n\n";
    let tail = "    for t in move ts:\n        print(t.join())\n";
    let err = check_src(&format!("{hdr}def main():\n    var xs = [1, 2]\n    var ts: list[Task[int]] = []\n    ts.append(spawn total(xs))\n    xs.append(3)\n{tail}")).unwrap_err();
    assert!(err.contains("cannot mutably borrow `xs`: it is already borrowed by `ts`"), "{}", err);
    let err = check_src(&format!("{hdr}def main():\n    var xs = [1, 2]\n    var ts = [spawn total(xs), spawn total(xs)]\n    xs.append(3)\n{tail}")).unwrap_err();
    assert!(err.contains("borrowed by `ts`"), "{}", err);
    let err = check_src(&format!("{hdr}def main():\n    var xs = [1, 2]\n    var ts: list[Task[int]] = []\n    var t0 = spawn total(xs)\n    ts.append(move t0)\n    xs.append(3)\n{tail}")).unwrap_err();
    assert!(err.contains("borrowed by `ts`"), "{}", err);
    check_src(&format!("{hdr}def main():\n    var xs = [1, 2]\n    var ts = [spawn total(xs)]\n{tail}    xs.append(3)\n    print(xs)\n")).unwrap();
}

/// `checked_add` and the others give an Option of the receiver's type.
#[test]
fn checked_arithmetic_types_as_an_option() {
    check_src("def main():\n    var x = 5\n    var o: Option[int] = x.checked_add(1)\n    var b = uint8(3)\n    var p: Option[uint8] = b.checked_mul(uint8(2))\n    var q = b.checked_div(uint8(0)).unwrap_or(uint8(0))\n    print(o, p, q, x.checked_mod(2).is_some())\n").unwrap();
    let err = check_src("def main():\n    var b = uint8(3)\n    var q: Option[int] = b.checked_add(uint8(1))\n    print(q)\n").unwrap_err();
    assert!(err.contains("mismatch") || err.contains("expected"), "{}", err);
    let err = check_src("def main():\n    var f = 1.5\n    print(f.checked_add(1.0))\n").unwrap_err();
    assert!(err.contains("checked_add"), "{}", err);
}

/// std.sync's Channel and Atomic: the methods' types, every receiver
/// shared; `send` stores its item as `append` does; the items are Send;
/// a task spawned on a handle borrows it until its last use.
#[test]
fn channels_and_atomics_type_and_borrow() {
    check_src("def main():\n    var c: Channel[str] = Channel(2)\n    c.send(\"a\")\n    var o: Option[str] = c.recv()\n    var p: Option[str] = c.try_recv()\n    c.close()\n    var n: int = c.len()\n    var d: Channel[str] = c.clone()\n    var a = Atomic(1)\n    var x: int = a.add(2)\n    var y: int = a.load()\n    a.store(3)\n    var b: bool = a.compare_exchange(3, 4)\n    var e: Atomic = a.clone()\n    print(o, p, n, d, x, y, b, e)\n").unwrap();
    // shared receivers: a parameter sends, receives and closes
    check_src("def f(c: Channel[int], a: Atomic):\n    c.send(a.add(1))\n    print(c.recv())\n    c.close()\n").unwrap();
    let err = check_src("def main():\n    var c: Channel[str] = Channel(2)\n    c.send(1)\n").unwrap_err();
    assert!(err.contains("mismatch"), "{}", err);
    let err = check_src("def main():\n    var c: Channel[int] = Channel(\"x\")\n    print(c)\n").unwrap_err();
    assert!(err.contains("mismatch"), "{}", err);
    let err = check_src("def main():\n    var a = Atomic(1.5)\n    print(a)\n").unwrap_err();
    assert!(err.contains("mismatch"), "{}", err);
    // `send` stores its item: a borrowed one is rejected, an owned one moves
    let err = check_src("def f(c: Channel[list[int]], xs: list[int]):\n    c.send(xs)\n").unwrap_err();
    assert!(err.contains("storing `xs` in `c.send(...)` would share it"), "{}", err);
    check_src("def f(c: Channel[list[int]], xs: list[int]):\n    c.send(xs.clone())\n    var ys = [1]\n    c.send(ys)\n").unwrap();
    let err = check_src("def f(c: Channel[list[int]]):\n    var ys = [1]\n    c.send(ys)\n    print(ys)\n").unwrap_err();
    assert!(err.contains("moved"), "{}", err);
    // the items cross between tasks: they are Send
    let err = check_src("def main():\n    var c: Channel[Rc[int]] = Channel(0)\n    c.send(Rc(1))\n").unwrap_err();
    assert!(err.contains("is not Send"), "{}", err);
    let err = check_src("def f(c: Channel[Rc[int]]) -> int:\n    return 1\n\ndef main():\n    var c: Channel[Rc[int]] = Channel(0)\n    var t = spawn f(c)\n    print(t.join())\n").unwrap_err();
    assert!(err.contains("`c` is not Send"), "{}", err);
    // a task spawned on a handle borrows it until the task's last use
    let hdr = "def work(c: Channel[int]) -> int:\n    return c.len()\n\ndef main():\n    var c: Channel[int] = Channel(0)\n";
    let err = check_src(&format!("{hdr}    var t = spawn work(c)\n    var d = move c\n    print(t.join(), d)\n")).unwrap_err();
    assert!(err.contains("borrowed by `t`"), "{}", err);
    check_src(&format!("{hdr}    var t = spawn work(c)\n    c.send(1)\n    print(t.join())\n    var d = move c\n    print(d)\n")).unwrap();
}

/// `dict.remove` / `clear`, `set.remove` / `clear` and `str.reversed`:
/// their types; remove and clear take a `var` receiver; remove's
/// argument is borrowed (it stays usable).
#[test]
fn removal_and_reversal_type_and_borrow() {
    check_src("def main():\n    var d: dict[str, int] = {\"a\": 1}\n    var k = \"a\"\n    var o: Option[int] = d.remove(k)\n    print(k, o)\n    d.clear()\n    var s: set[int] = {1, 2}\n    var b: bool = s.remove(1)\n    s.clear()\n    var r: str = \"héllo\".reversed()\n    print(d, b, s, r)\n").unwrap();
    // a parameter's argument: the key borrowed, not stored
    check_src("def f(d: var dict[str, list[int]], k: str) -> Option[list[int]]:\n    var o = d.remove(k)\n    print(k)\n    return o\n").unwrap();
    let err = check_src("def main():\n    var d: dict[str, int] = {\"a\": 1}\n    print(d.remove(1))\n").unwrap_err();
    assert!(err.contains("mismatch"), "{}", err);
    let err = check_src("def main():\n    var s: set[int] = {1}\n    var o: Option[int] = s.remove(1)\n    print(o)\n").unwrap_err();
    assert!(err.contains("mismatch"), "{}", err);
    let err = check_src("def main():\n    d = {\"a\": 1}\n    d.remove(\"a\")\n").unwrap_err();
    assert!(err.contains("cannot call mutating method `remove` on immutable binding `d`"), "{}", err);
    let err = check_src("def main():\n    s = {1}\n    s.clear()\n").unwrap_err();
    assert!(err.contains("cannot call mutating method `clear` on immutable binding `s`"), "{}", err);
    let err = check_src("def f(d: dict[str, int]):\n    d.remove(\"a\")\n").unwrap_err();
    assert!(err.contains("remove"), "{}", err);
}

/// A builtin's argument holds its borrow until the call: a later
/// argument mutating it is rejected; a value read whole first is not.
#[test]
fn a_builtin_argument_is_borrowed_until_the_call() {
    let pre = "def main():\n    var u: set[int] = {7, 8}\n    var xs = [1, 2]\n";
    let err = check_src(&format!("{pre}    print(u, u.remove(7))\n")).unwrap_err();
    assert!(err.contains("cannot mutably borrow `u`"), "{}", err);
    let err = check_src(&format!("{pre}    print(xs, xs.pop())\n")).unwrap_err();
    assert!(err.contains("cannot mutably borrow `xs`"), "{}", err);
    for ok in ["print(u.remove(7), u)", "print(len(u), u.remove(7))", "print(xs[0], xs.pop())", "print(f\"{xs}\", xs.pop())", "print(xs, len(xs))"] {
        check_src(&format!("{pre}    {ok}\n")).unwrap_or_else(|e| panic!("{}: {}", ok, e));
    }
}

#[test]
fn a_class_field_and_method_have_distinct_names() {
    // the later declaration is the error, naming the other
    let src = "class H:\n    f: fn(int) -> int\n\n    def f(self, x: int) -> int:\n        return x\n";
    let err = check_src(src).unwrap_err();
    assert!(err.starts_with("4:5:") && err.contains("declares `f` twice: it is also the field `f` at line 2"), "{}", err);
    let src = "class H:\n    def f(self, x: int) -> int:\n        return x\n\n    f: int\n";
    let err = check_src(src).unwrap_err();
    assert!(err.starts_with("5:5:") && err.contains("it is also the method `def f` at line 2"), "{}", err);
    // distinct names
    let src = "class H:\n    f: int\n\n    def g(self) -> int:\n        return self.f\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

#[test]
fn a_var_parameter_function_is_not_given_to_a_builtin() {
    // a builtin calls a function argument with copies (a container's
    // `map`, `par_map`): a `var` parameter's writes would be lost
    let bump = "def bump(x: var int):\n    x += 1\n\n";
    for call in ["    print([1, 2].map(bump))\n", "    print(par_map([1, 2], bump))\n", "    print(Some(1).map(bump))\n"] {
        let src = format!("{}def main():\n{}", bump, call);
        let err = check_src(&src).unwrap_err();
        assert!(err.contains("`bump` takes a `var` parameter, and this builtin calls it with copies"), "{}: {}", call, err);
    }
    // called directly, through a function value, or given to the
    // program's own function: allowed (spec/ownership.md §4)
    let src = format!(
        "{}def twice(f: fn(var int) -> none, x: var int):\n    f(x)\n\ndef main():\n    var n = 1\n    bump(n)\n    var f = bump\n    f(n)\n    twice(bump, n)\n    print([1].map(lambda x: x + 1))\n",
        bump
    );
    assert!(check_src(&src).is_ok(), "{:?}", check_src(&src));
}

#[test]
fn a_var_parameter_can_be_assigned() {
    // the caller's place takes the value (spec/ownership.md §4)
    let src = "def reset(xs: var list[int]):\n    xs = []\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // a stored value: a part of another value is given as a clone
    let src = "def put(xs: var list[int], ys: list[int]):\n    xs = ys\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("storing `ys` in the caller's `xs` would share it"), "{}", err);
    // a parameter without `var` is immutable: neither rebound nor
    // mutated; a local of another name is the copy to change
    let src = "def reset(xs: list[int]):\n    xs = []\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot assign to immutable binding `xs` (a parameter)") && err.contains("`var xs2 = xs.clone()`") && err.contains("`xs: var list[int]`"), "{}", err);
    let src = "def bump(n: int) -> int:\n    n += 1\n    return n\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("cannot mutate immutable binding `n` (a parameter)") && err.contains("`var n2 = n`"), "{}", err);
    let src = "def reset(xs: list[int]):\n    var ys = xs.clone()\n    ys = []\n    ys.append(1)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let src = "def reset(xs: list[int]):\n    xs.append(1)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("on a shared borrow of `xs`"), "{}", err);
}

#[test]
fn a_rebind_in_a_nested_block_keeps_the_bindings_type() {
    // `p = alloc(4)` inside an `unsafe` block rebinds the outer `var p:
    // ptr[int]` (the MIR emits an Assign): the value's type unifies with
    // the binding's, so a later `p[0]` reads an int, not a box (this
    // segfaulted in every mode before the checker matched the MIR)
    let src = "def main():\n    var p: ptr[int] = null()\n    unsafe:\n        p = alloc(4)\n    unsafe:\n        p[0] = 42\n        print(p[0])\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    // the rebind's value must still match the binding's type
    let src = "def main():\n    var p: ptr[int] = null()\n    unsafe:\n        p = alloc(4)\n    var q: ptr[str] = p\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("type mismatch") && err.contains("str") && err.contains("int"), "{}", err);
    // `x = ...` in a function assigns the module's `var x`
    // (spec/modules.md), at its type; `var x = ...` is a local
    let src = |x: &str| format!("var x = 1\n\ndef f():\n    {}\n    print(x)\n\ndef main():\n    f()\n    print(x)\n", x);
    let err = check_src(&src("x = \"s\"")).unwrap_err();
    assert!(err.contains("4:9: type mismatch: expected int, found str"), "{}", err);
    for x in ["x = 2", "var x = \"s\""] {
        assert!(check_src(&src(x)).is_ok(), "{:?}", check_src(&src(x)));
    }
}

#[test]
fn function_types_carry_throws() {
    // fn(A) throws E -> R: calling the parameter raises what its type
    // declares (the caller must handle or declare it)
    let ok = "def apply(f: fn(str) throws ValueError -> int, x: str) -> int throws ValueError:\n    return f(x)\n";
    assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
    let err = check_src("def apply(f: fn(str) throws ValueError -> int, x: str) -> int:\n    return f(x)\n").unwrap_err();
    assert!(err.contains("call to `f` can raise `ValueError`"), "{}", err);
    // a function passed to the parameter raises only what the type declares
    let err = check_src(
        "def bad(s: str) -> int throws ValueError, IoError:\n    return 1\n\ndef apply(f: fn(str) throws ValueError -> int, x: str) -> int throws ValueError:\n    return f(x)\n\ndef main() throws ValueError:\n    print(apply(bad, \"x\"))\n",
    )
    .unwrap_err();
    assert!(err.contains("can raise `IoError`"), "{}", err);
    // a lambda's raises stay its definer's: a raising lambda cannot be
    // passed where the type declares nothing
    let err = check_src(
        "def parse(s: str) -> int throws ValueError:\n    return 1\n\ndef apply(f: fn(str) -> int, x: str) -> int:\n    return f(x)\n\ndef main():\n    print(apply(lambda s: parse(s), \"x\"))\n",
    )
    .unwrap_err();
    assert!(err.contains("ValueError"), "{}", err);
}

#[test]
fn coopmat_is_kernel_only_and_well_formed() {
    // a CoopMat type outside a @kernel body is rejected
    let err = check_src("def main():\n    var m: CoopMat[16, 16, float16, A] = coop_mat()\n").unwrap_err();
    assert!(err.contains("only allowed inside a @kernel body"), "{}", err);
    // coop_load outside a kernel
    let err = check_src("def main():\n    var x = coop_load(1, 0, 16)\n").unwrap_err();
    assert!(err.contains("only allowed inside a @kernel body"), "{}", err);
    // a non-square / unsupported shape
    let err = check_src("@kernel\ndef k(a: GpuBuffer[float32]):\n    \"\"\"doc\"\"\"\n    var m: CoopMat[8, 16, float32, A] = coop_mat()\n").unwrap_err();
    assert!(err.contains("square 8x8 or 16x16"), "{}", err);
    // a bad role
    let err = check_src("@kernel\ndef k(a: GpuBuffer[float32]):\n    \"\"\"doc\"\"\"\n    var m: CoopMat[16, 16, float32, D] = coop_mat()\n").unwrap_err();
    assert!(err.contains("Role") || err.contains("CoopMat[M, N, T, Role]"), "{}", err);
    // a valid coopmat kernel passes
    let ok = "@kernel\ndef k(a: GpuBuffer[float16], b: GpuBuffer[float16], c: var GpuBuffer[float16], id: simd[int, 4]):\n    \"\"\"doc\"\"\"\n    var ma: CoopMat[16, 16, float16, A] = coop_load(a, 0, 16)\n    var mb: CoopMat[16, 16, float16, B] = coop_load(b, 0, 16)\n    var acc: CoopMat[16, 16, float16, C] = coop_mat()\n    acc = coop_mul_add(ma, mb, acc)\n    coop_store(c, 0, 16, acc)\n";
    assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
    // coop_mul_add with mismatched roles is rejected
    let err = check_src("@kernel\ndef k(a: GpuBuffer[float16], b: GpuBuffer[float16], c: GpuBuffer[float16], id: simd[int, 4]):\n    \"\"\"doc\"\"\"\n    var ma: CoopMat[16, 16, float16, A] = coop_load(a, 0, 16)\n    var mb: CoopMat[16, 16, float16, A] = coop_load(b, 0, 16)\n    var acc: CoopMat[16, 16, float16, C] = coop_mat()\n    acc = coop_mul_add(ma, mb, acc)\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    // workgroup memory, the local and workgroup ids, a barrier
    let stubs = "class Workgroup[T, N: int]:\n    \"\"\"doc\n\n    u: unused.\n    \"\"\"\n    u: int = 0\n\n    @trait(Index)\n    operator [](self, i: int) -> T:\n        \"\"\"doc\n\n        i: i.\n        returns: r.\n        \"\"\"\n        panic(\"x\")\n\nclass WorkgroupSize[X: int, Y: int, Z: int]:\n    \"\"\"doc\n\n    u: unused.\n    \"\"\"\n    u: int = 0\n\ndef workgroup_barrier():\n    \"\"\"doc\"\"\"\n    panic(\"x\")\n\n";
    let ok = stubs.to_string() + "@kernel(WorkgroupSize[16, 16, 1])\ndef k(a: GpuBuffer[float32], t: Workgroup[float32, 256], id: simd[int, 4], local_id: simd[int, 4], group_id: simd[int, 4]):\n    \"\"\"doc\"\"\"\n    t[local_id[0]] = float32(id[0])\n    workgroup_barrier()\n    t[0] = t[255 - local_id[0]] + float32(group_id[0])\n";
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    // two ids of one kind
    let err = check_src("@kernel\ndef k(id: simd[int, 4], i2: simd[int, 4]):\n    \"\"\"doc\"\"\"\n    pass\n").unwrap_err();
    assert!(err.contains("at most one global id"), "{}", err);
}

/// Check two "modules" (file ids 0 and 1) linked into one HIR, so a
/// private field of a class in file 0 can be probed from file 1.
fn check_two_files(a: &str, b: &str) -> Result<(), String> {
    let ta = lexer::lex_file(a, 0).unwrap();
    let ma = parser::parse(ta).unwrap();
    let ha = hir::lower(&ma).unwrap();
    let tb = lexer::lex_file(b, 1).unwrap();
    let mb = parser::parse(tb).unwrap();
    let hb = hir::lower(&mb).unwrap();
    let mut hir_module = ha;
    hir_module.stmts.extend(hb.stmts);
    match check(&hir_module) {
        Ok(()) => Ok(()),
        Err(e) => Err(format!("{}:{}: {}", e.span.line, e.span.col, e.message)),
    }
}

#[test]
fn field_defaults_and_private_in_one_module() {
    // defaults: omitted trailing fields take their defaults
    let ok = "class Car:\n    \"\"\"A car.\n\n    owner: the owner.\n    mileage: the mileage.\n    model: the model.\n    \"\"\"\n    owner: str\n    mileage: int = 0\n    private model: str = \"unknown\"\n\ndef main():\n    var a = Car(\"ada\")\n    var b = Car(\"grace\", 120)\n    var c = Car(\"linus\", 5, \"E-Type\")\n    print(a.owner, c.model)\n";
    assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
    // a default of the wrong type is an error
    let err = check_src("class C:\n    \"\"\"C.\n\n    x: the x.\n    \"\"\"\n    x: int = \"s\"\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    // a private field without a default is a declaration error
    let err = check_src("class C:\n    \"\"\"C.\n\n    x: the x.\n    \"\"\"\n    private x: int\n").unwrap_err();
    assert!(err.contains("needs a default value"), "{}", err);
    // a public field after a private one is an ordering error
    let err = check_src("class C:\n    \"\"\"C.\n\n    x: the x.\n    y: the y.\n    \"\"\"\n    private x: int = 0\n    y: int\n").unwrap_err();
    assert!(err.contains("must come before the private fields"), "{}", err);
    // a missing required field is still an error
    let err = check_src("class C:\n    \"\"\"C.\n\n    x: the x.\n    y: the y.\n    \"\"\"\n    x: int\n    y: int = 0\n\ndef main():\n    var c = C()\n").unwrap_err();
    assert!(err.contains("missing field `x`"), "{}", err);
}

#[test]
fn private_fields_are_module_scoped() {
    let car = "class Car:\n    \"\"\"A car.\n\n    owner: the owner.\n    model: the model.\n    \"\"\"\n    owner: str\n    private model: str = \"unknown\"\n\n@constructor(Car)\ndef new_car(model: str, owner: str) -> Car:\n    \"\"\"Build.\n\n    model: the model.\n    owner: the owner.\n    returns: the car.\n    \"\"\"\n    var c = Car(owner)\n    c.model = model\n    return c\n";
    // inside the module (one file): read, write, full constructor all fine
    let inside = format!("{}def main():\n    var a = Car(\"ada\", \"Sport\")\n    a.model = \"X\"\n    print(a.model, a.owner)\n", car);
    assert!(check_src(&inside).is_ok(), "{:?}", check_src(&inside));
    // outside the module: reading a private field is an error
    let outside_read = "def main():\n    var a = Car(\"ada\")\n    print(a.model)\n";
    let err = check_two_files(car, outside_read).unwrap_err();
    assert!(err.contains("is private"), "{}", err);
    // outside: passing a private field to the constructor errors and names
    // the factory
    let outside_ctor = "def main():\n    var a = Car(\"ada\", \"Sport\")\n    print(a.owner)\n";
    let err = check_two_files(car, outside_ctor).unwrap_err();
    assert!(err.contains("is private"), "{}", err);
    assert!(err.contains("new_car"), "{}", err);
    // outside: the public constructor with public args works
    let ok = "def main():\n    var a = Car(\"ada\")\n    print(a.owner)\n";
    assert!(check_two_files(car, ok).is_ok(), "{:?}", check_two_files(car, ok));
}

#[test]
fn constructor_decorator_is_validated() {
    // must name a class in the same module
    let err = check_src("def f() -> int:\n    \"\"\"F.\"\"\"\n    return 1\n\n@constructor(Nope)\ndef g() -> int:\n    \"\"\"G.\"\"\"\n    return 1\n").unwrap_err();
    assert!(err.contains("no class `Nope`"), "{}", err);
    // must return the class (or Result of it), not something else
    let err = check_src("class C:\n    \"\"\"C.\n\n    x: the x.\n    \"\"\"\n    x: int\n\n@constructor(C)\ndef f() -> int:\n    \"\"\"F.\"\"\"\n    return 1\n").unwrap_err();
    assert!(err.contains("must return `C` or `Result[C, E]`"), "{}", err);
    // Result[C, E] is fine
    let ok = "class C:\n    \"\"\"C.\n\n    x: the x.\n    \"\"\"\n    x: int\n\n@constructor(C)\ndef try_c(s: str) -> Result[C, ValueError]:\n    \"\"\"Try.\n\n    s: the spec.\n    returns: the c.\n    \"\"\"\n    return Ok(C(1))\n";
    assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
}

#[test]
fn a_signature_names_a_type_defined_further_down() {
    // a function before its parameter's class (the program before the
    // stdlib appended after it): the fields and methods resolve
    let src = "def f(p: P) -> int:\n    return p.x + p.twice()\n\nclass P:\n    x: int\n\n    def twice(self) -> int:\n        return 2 * self.x\n\ndef g(c: Color) -> int:\n    match c:\n        case Red:\n            return 1\n        case _:\n            return 2\n\nenum Color:\n    Red\n    Blue\n\ndef main():\n    print(f(P(3)), g(Blue))\n";
    let result = check_src(src);
    assert!(result.is_ok(), "{:?}", result);
}

/// A call's arguments are checked before its receiver is borrowed: a
/// nested call on the same receiver has ended by then
/// (`g.push(g.push(5))`); arguments through an index borrow the indexed
/// field (`self.m[i].data` and `self.v[i].data` are disjoint); a `ref T`
/// result passed on keeps its borrow for the call, and two elements of
/// one list are one place.
#[test]
fn nested_receiver_calls_and_disjoint_fields() {
    let classes = "class T:\n    data: list[float]\n\nclass G:\n    n: int\n    m: list[T]\n    v: list[T]\n    flag: bool\n\n    def push(var self, x: int) -> int:\n        self.n += 1\n        return x + self.n\n\n    def first(self) -> ref list[T]:\n        return self.m\n\n    def put(var self, xs: list[T]):\n        self.m.clear()\n\n    def step(var self, i: int):\n        both(self.m[i].data, self.v[i].data)\n        one(self.m[i].data, self.flag)\n\ndef both(x: var list[float], y: var list[float]):\n    x.append(1.0)\n    y.append(2.0)\n\ndef one(x: var list[float], f: bool):\n    if f:\n        x.append(3.0)\n\n";
    let ok = format!("{}def main():\n    var g = G(0, [T([])], [T([])], true)\n    print(g.push(g.push(5)))\n    g.step(0)\n", classes);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    for (call, msg) in [
        ("g.put(g.first())", "already borrowed by a call"),
        ("both(g.m[0].data, g.m[1].data)", "mutably borrowed"),
        ("both(g.m[0].data, g.m[0].data)", "mutably borrowed"),
    ] {
        let bad = format!("{}def main():\n    var g = G(0, [T([])], [T([])], true)\n    {}\n", classes, call);
        let e = check_src(&bad).unwrap_err();
        assert!(e.contains(msg), "{}: {}", call, e);
    }
}

/// A plain variable passed to a call is borrowed once the other arguments
/// have run (`f(g, g.flatten())`); an element passed is borrowed at once,
/// so a later argument changing its list is refused.
#[test]
fn plain_variable_arguments_are_borrowed_last() {
    let g = "class G:\n    n: int\n\n    def flatten(var self) -> int:\n        self.n += 1\n        return self.n\n\ndef f(g: var G, k: int) -> int:\n    g.n += k\n    return g.n\n\n";
    let ok = format!("{}def main():\n    var g = G(0)\n    print(f(g, g.flatten()))\n", g);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    let bad = format!("{}def main():\n    var gs = [G(0)]\n    print(f(gs[0], gs.pop().unwrap().flatten()))\n", g);
    assert!(check_src(&bad).is_err(), "an element passed while its list changes");
}

/// A trait method's implementation takes the trait's parameters exactly
/// (generic code calls it with those: an extra defaulted parameter would
/// go without its value).
#[test]
fn a_trait_impl_takes_the_traits_parameters() {
    let src = "trait Est:\n    def fit(var self, x: float)\n\nclass A:\n    s: float = 0.0\n\n    @trait(Est)\n    def fit(var self, x: float, w: float = 1.0):\n        self.s = w * x\n\ndef main():\n    var a = A()\n    a.fit(2.0)\n";
    let err = check_src(src).unwrap_err();
    assert!(err.contains("implements `Est.fit` with 3 parameter(s), the trait declares 2"), "{}", err);
}

#[test]
fn propagate_on_a_non_result_says_what_to_do() {
    // an Option: `?` takes a Result; the message names unwrap / expect / match
    let e = check_src("def f() -> Option[int]:\n    return Some(1)\n\ndef main():\n    var a = f()?\n    print(a)\n").unwrap_err();
    assert!(e.contains("Option[int]") && e.contains(".unwrap()"), "{}", e);
    // a value from a `throws` call: the call raises by itself
    let e = check_src("def g() -> int throws ValueError:\n    return 1\n\ndef main() throws ValueError:\n    var a = g()?\n    print(a)\n").unwrap_err();
    assert!(e.contains("raises its errors itself"), "{}", e);
}

#[test]
fn keyword_arguments_take_their_parameters_types() {
    // a keyword argument is checked against its parameter's type
    let e = check_src("def g(x: int = 0, y: str = \"\") -> int:\n    return x\n\ndef main():\n    print(g(y = 3))\n").unwrap_err();
    assert!(e.contains("expected str, found int"), "{}", e);
    // a plain value is not an Option: write Some(...)
    let e = check_src("def g[B](b: Option[B] = None) -> bool:\n    return b.is_some()\n\ndef main():\n    print(g(b = 3))\n").unwrap_err();
    assert!(e.contains("expected Option"), "{}", e);
    let e = check_src("def g(x: int = 0) -> int:\n    return x\n\ndef main():\n    print(g(z = 3))\n").unwrap_err();
    assert!(e.contains("no parameter `z`"), "{}", e);
    let e = check_src("def g(x: int = 0) -> int:\n    return x\n\ndef main():\n    print(g(1, x = 3))\n").unwrap_err();
    assert!(e.contains("given twice"), "{}", e);
    // a method's keyword, and a right one
    let e = check_src("class C:\n    a: int\n\n    def f(self, k: float = 0.0) -> float:\n        return k\n\ndef main():\n    var c = C(1)\n    print(c.f(k = \"s\"))\n").unwrap_err();
    assert!(e.contains("expected float, found str"), "{}", e);
    assert!(check_src("def g(x: int = 0, y: str = \"\") -> int:\n    return x\n\ndef main():\n    print(g(y = \"a\", x = 2))\n").is_ok());
    // a method called on a bounded type parameter: the trait's
    // declaration names the parameters and their defaults
    let tr = "trait T:\n    def f(self, a: int, by: int = 2) -> int\n\ndef h[X: T](x: X) -> int:\n    return ";
    let e = check_src(&format!("{}x.f(1, by = \"s\")\n", tr)).unwrap_err();
    assert!(e.contains("expected int, found str"), "{}", e);
    let e = check_src(&format!("{}x.f(1, z = 2)\n", tr)).unwrap_err();
    assert!(e.contains("no parameter `z`"), "{}", e);
    let e = check_src(&format!("{}x.f(by = 3)\n", tr)).unwrap_err();
    assert!(e.contains("missing argument `a` to `T.f`"), "{}", e);
    assert!(check_src(&format!("{}x.f(1) + x.f(1, by = 3)\n", tr)).is_ok());
}

/// Generators: a function whose body yields declares `-> Iterator[T]`,
/// yields T's, returns no value, and is module-level; its call raises
/// nothing (its errors come out where it runs).
#[test]
fn generator_rules() {
    let ok = "def f(n: int) -> Iterator[int] throws ValueError:\n    if n < 0:\n        raise ValueError(\"n\")\n    for i in range(n):\n        yield i\n    return\n\ndef g() -> int:\n    var t = 0\n    var it = f(3)\n    for x in it:\n        t += x\n    return t\n";
    assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
    let err = check_src("def f() -> int:\n    yield 1\n    return 0\n").unwrap_err();
    assert!(err.contains("a generator declares `-> Iterator[T]`"), "{}", err);
    let err = check_src("def f() -> Iterator[int]:\n    yield 1\n    return 2\n").unwrap_err();
    assert!(err.contains("`return` takes no value"), "{}", err);
    let err = check_src("def f() -> Iterator[int]:\n    yield \"a\"\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    let err = check_src("def f() -> Iterator[int]:\n    def h() -> Iterator[int]:\n        yield 1\n    yield 2\n").unwrap_err();
    assert!(err.contains("`yield` is for module-level functions"), "{}", err);
    let err = check_src("class C:\n    x: int\n\n    def g(self) -> Iterator[int]:\n        yield self.x\n").unwrap_err();
    assert!(err.contains("`yield` is for module-level functions"), "{}", err);
    let err = check_src("async def f() -> Iterator[int]:\n    yield 1\n").unwrap_err();
    assert!(err.contains("an `async def` cannot yield"), "{}", err);
    let err = check_src("def f(g: Iterator[int]) -> int:\n    return g.next().unwrap()\n").unwrap_err();
    assert!(err.contains("mutating method `next`"), "{}", err);
    assert!(check_src("def f(g: var Iterator[str]) -> Option[str] throws ValueError:\n    g.close()\n    return g.throw(ValueError(\"x\"))\n").is_ok());
}

/// A binding initialized with a unit variant owns it: assigned in one
/// branch, it can be moved after (a unit variant is a constructed value,
/// not a borrow of a variable).
#[test]
fn a_unit_variant_binding_is_owned() {
    let src = "enum J:\n    N\n    S(str)\n\ndef f(x: Option[str]) -> list[J]:\n    var s = N\n    match x:\n        case Some(v):\n            s = S(v)\n        case None:\n            pass\n    var out: list[J] = []\n    out.append(move s)\n    return out\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

/// A mutator that stores its arguments evaluates them before it borrows
/// its receiver (Rust's two-phase borrows): `st.append(st[i])` and
/// `d.set(k, d.get(k).unwrap() + 1)` are accepted; storing a part of the
/// receiver, or a borrow still live, is not.
#[test]
fn storing_mutators_evaluate_their_arguments_first() {
    let ok = [
        "def main():\n    var st = [3]\n    st.append(st[len(st) - 1])\n    print(st)\n",
        "def main():\n    var d: dict[str, int] = {\"a\": 1}\n    d.set(\"a\", d.get(\"a\").unwrap() + 1)\n    d.set(\"b\", d.get(\"b\").unwrap_or(0) + 1)\n",
        "def main():\n    var xs = [[1]]\n    xs.append(xs[0].clone())\n",
    ];
    for src in ok {
        assert!(check_src(src).is_ok(), "{}: {:?}", src, check_src(src));
    }
    let err = check_src("def main():\n    var xs = [[1]]\n    xs.append(xs[0])\n").unwrap_err();
    assert!(err.contains("storing a part of `xs`"), "{}", err);
    let err = check_src("def main():\n    var xs = [1]\n    var v = xs\n    xs.append(xs[0])\n    print(v)\n").unwrap_err();
    assert!(err.contains("cannot mutably borrow `xs`: it is already borrowed by `v`"), "{}", err);
}

/// Any method call evaluates its arguments before it borrows its
/// receiver: a scalar read of the receiver is a copy; a non-scalar part
/// of a field-path receiver passed to its own `var self` method is not.
#[test]
fn method_calls_evaluate_their_arguments_first() {
    let class = "class P:\n    \"\"\"P.\n\n    pos: a.\n    vals: b.\n    \"\"\"\n    pos: int\n    vals: list[int]\n\n    def at(var self, i: int, v: list[int]):\n        \"\"\"Set.\n\n        i: i.\n        v: v.\n        \"\"\"\n        self.pos = i + len(v)\n\nclass Q:\n    \"\"\"Q.\n\n    p: a.\n    \"\"\"\n    p: P\n\n";
    let ok = check_src(&format!("{}def main():\n    var q = Q(P(1, []))\n    q.p.at(q.p.pos + 1, [])\n    q.p.at(len(q.p.vals), q.p.vals.clone())\n", class));
    assert!(ok.is_ok(), "{:?}", ok);
    let err = check_src(&format!("{}def main():\n    var q = Q(P(1, []))\n    q.p.at(0, q.p.vals)\n", class)).unwrap_err();
    assert!(err.contains("cannot mutably borrow `q.p`") && err.contains("`q.p.vals.clone()`"), "{}", err);
}

/// `Result.unwrap_or(default)`, as `Option`'s; `exit(code)`; a `str`
/// method on a `char` says how to write the string.
#[test]
fn result_unwrap_or_exit_and_the_char_join_hint() {
    let src = "def main():\n    var r: Result[str, IoError] = Ok(\"x\")\n    var s: str = r.unwrap_or(\"\")\n    print(s)\n    exit(2)\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let err = check_src("def main():\n    var r: Result[str, IoError] = Ok(\"x\")\n    var n: int = r.unwrap_or(0)\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    let err = check_src("def main():\n    print(' '.join([\"a\", \"b\"]))\n").unwrap_err();
    assert!(err.contains("`char` has no attribute or method `join`") && err.contains("`\" \".join(...)`"), "{}", err);
}

/// An `unsafe` block is a scope (the backends lower it as one): a name it
/// binds is not visible after it.
#[test]
fn an_unsafe_block_is_a_scope() {
    let err = check_src("def main():\n    unsafe:\n        var h = 3\n    print(h)\n").unwrap_err();
    assert!(err.contains("undefined name `h`"), "{}", err);
    assert!(check_src("def main():\n    var h = 0\n    unsafe:\n        h = 3\n    print(h)\n").is_ok());
}

/// A tuple is `Ord` and `Hash` when every element is: a multi-key sort, a
/// dict or set of tuples; a tuple holding a list is neither.
#[test]
fn tuples_are_ordered_and_hashed_by_their_elements() {
    let src = "def low[T: Ord](a: T, b: T) -> bool:\n    return a < b\n\ndef main():\n    print(low((3, \"x\"), (1, \"z\")))\n    print((1, (2, 3)) < (1, (2, 4)))\n    var d: dict[(int, str), int] = {}\n    d.set((1, \"a\"), 1)\n    var s: set[(int, int)] = set()\n    s.add((1, 2))\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let err = check_src("def low[T: Ord](a: T, b: T) -> bool:\n    return a < b\n\ndef main():\n    print(low((1, [2]), (0, [1])))\n").unwrap_err();
    assert!(err.contains("does not satisfy the bound `T: Ord`"), "{}", err);
}

/// An f-string's format spec is checked at compile time.
#[test]
fn an_fstring_format_spec_is_checked() {
    assert!(check_src("def main():\n    var x = 1.5\n    print(f\"{x:.2f} {x:>8.1f} {x:,}\")\n").is_ok());
    let module = parser::parse(lexer::lex("def main():\n    var x = 1.5\n    print(f\"{x:.q}\")\n").unwrap()).unwrap();
    let err = hir::lower(&module).unwrap_err().message;
    assert!(err.contains("bad format spec `.q` in an f-string"), "{}", err);
}

/// A module-level binding without `var` is immutable in a function body
/// as at the top level (spec/ownership.md §2): every change of it there
/// is the error a change of an immutable local is, at the use, naming
/// where the binding was bound; a read is free.
#[test]
fn module_level_bindings_are_immutable_in_functions() {
    let globals = "class P:\n    x: int\n    xs: list[int]\n\n    def put(var self, v: int):\n        self.xs.append(v)\n\nT = [1, 2]\nR = [[1], [2]]\nN = 5\nQ = P(1, [])\nD = {1: [2]}\n\n";
    let with = |body: &str| format!("{}{}", globals, body);
    let rejected = |body: &str, want: &str| {
        let err = check_src(&with(body)).unwrap_err();
        assert!(err.contains(want), "{}\n--- {}", err, body);
    };
    // a mutating method, with the message and help of the top level
    let err = check_src(&with("def f():\n    T.append(3)\n")).unwrap_err();
    assert_eq!(err, "15:5: cannot call mutating method `append` on immutable binding `T` (bound at line 8)\n  help: declare it with `var T = ...` (line 8)");
    // a store to an element or a field, an augmented assignment
    rejected("def f():\n    T[0] = 9\n", "cannot index-assign to immutable binding `T` (bound at line 8)");
    rejected("def f():\n    D[3] = [4]\n", "cannot index-assign to immutable binding `D` (bound at line 12)");
    rejected("def f():\n    Q.x = 2\n", "cannot assign to field of immutable binding `Q` (bound at line 11)");
    rejected("def f():\n    R[0][1] = 2\n", "cannot index-assign to immutable binding `R`");
    rejected("def f():\n    T[0] += 1\n", "cannot mutate immutable binding `T` (bound at line 8)");
    rejected("def f():\n    N += 1\n", "cannot mutate immutable binding `N` (bound at line 10)");
    // a mutating method of a part of it, or of a `ref` result of it
    rejected("def f():\n    R[0].append(3)\n", "cannot call mutating method `append` on immutable binding `R` (bound at line 9)");
    rejected("def f():\n    Q.xs.append(3)\n", "cannot call mutating method `append` on immutable binding `Q` (bound at line 11)");
    rejected("def f():\n    D[1].append(3)\n", "cannot call mutating method `append` on immutable binding `D`");
    rejected("def f():\n    Q.put(3)\n", "cannot call mutating method `put` on immutable binding `Q`");
    rejected("def first(xs: list[list[int]]) -> ref list[int]:\n    return xs[0]\n\ndef f():\n    first(R).append(3)\n", "cannot call mutating method `append` on immutable binding `R`");
    // a rebinding (the interpreter's meaning: `T = ...` assigns the
    // module's binding), of a list or of a scalar read as its literal
    rejected("def f():\n    T = [7, 8]\n", "cannot assign to immutable binding `T` (bound at line 8)\n  help: declare it with `var T = ...` (line 8)");
    rejected("def f():\n    N = 6\n", "cannot assign to immutable binding `N` (bound at line 10)");
    rejected("def f(c: bool):\n    if c:\n        N = 6\n", "cannot assign to immutable binding `N`");
    // `del`, `move`, an argument to a `var` or an `own` parameter
    rejected("def f():\n    del T\n", "cannot delete module-level binding `T` (bound at line 8)");
    rejected("def f():\n    x = move T\n    print(x)\n", "cannot move module-level binding `T` (bound at line 8)");
    rejected("def g(xs: var list[int]):\n    pass\n\ndef f():\n    g(T)\n", "cannot mutably borrow immutable binding `T` (bound at line 8)");
    rejected("def g(xs: var list[int]):\n    pass\n\ndef f():\n    g(R[0])\n", "cannot mutably borrow immutable binding `R`");
    rejected("def g(xs: own list[int]):\n    pass\n\ndef f():\n    g(T)\n", "cannot move module-level binding `T`");
    // stored in an owned slot: shared with the module
    rejected("def f():\n    var l: list[list[int]] = []\n    l.append(T)\n", "storing module-level binding `T` in `l.append(...)` would share it\n  help: write `T.clone()` for a copy");
    rejected("def f():\n    print(P(1, T).x)\n", "storing module-level binding `T` in `P(...)` would share it");
    rejected("def f():\n    print([T])\n", "storing module-level binding `T` in a container would share it");
    // returned: the caller would own it with the module
    rejected("def f() -> list[int]:\n    return T\n", "cannot return module-level binding `T`: it belongs to the module\n  help: return `T.clone()`, or declare the function `-> ref T`");
    rejected("def f(c: bool) -> list[int]:\n    return T if c else [0]\n", "cannot return module-level binding `T`");
    rejected("def f() -> list[int]:\n    return R[0]\n", "storing a part of `R` in the result would share it");
    rejected("def f() -> Iterator[list[int]]:\n    yield T\n", "cannot yield module-level binding `T`: it belongs to the module\n  help: yield `T.clone()`");
    // another name bound to it, then changed
    rejected("def f():\n    u = T\n    u.append(3)\n", "cannot call mutating method `append` on a shared borrow of `u`");
    rejected("def f():\n    var u = T\n    u.append(3)\n", "cannot call mutating method `append` on a shared borrow of `u`");
    rejected("def f():\n    u = R[0]\n    u.append(3)\n", "cannot call mutating method `append` on a shared borrow of `u`");
    // a lambda that changes it, or returns it
    rejected("def f():\n    g = lambda: T.append(3)\n    g()\n", "cannot call mutating method `append` on immutable binding `T` (bound at line 8)");
    rejected("def f():\n    g = lambda: T\n    g().append(3)\n", "a lambda cannot return module-level binding `T`");
    rejected("g = lambda: T\n", "a lambda cannot return module-level binding `T`");
    // in a method, in a nested function
    rejected("class C:\n    n: int\n\n    def go(self):\n        T.append(self.n)\n", "cannot call mutating method `append` on immutable binding `T` (bound at line 8)");
    rejected("def f():\n    def inner():\n        T.append(3)\n    inner()\n", "cannot call mutating method `append` on immutable binding `T` (bound at line 8)");
    // after a loop variable of the same name went out of scope
    rejected("def f():\n    for T in [[3]]:\n        print(T)\n    T.append(3)\n", "cannot call mutating method `append` on immutable binding `T` (bound at line 8)");
    // reads stay free
    for body in [
        "def f() -> int:\n    var s = 0\n    for x in T:\n        s += x\n    for r in R:\n        s += len(r)\n    return s + len(T) + T[0] + R[1][0] + N + Q.x + len(Q.xs)\n",
        "def f():\n    print(T, T.clone(), T == [1], f\"{T}\", [x * N for x in T], D[1], D.get(1), 1 in D, T == R[0])\n",
        "def g(xs: list[int]) -> int:\n    return len(xs)\n\ndef f() -> int:\n    return g(T) + g(R[0])\n",
        "def f():\n    u = T\n    x = R[0]\n    var c = T.clone()\n    c.append(3)\n    var r0 = R[0].clone()\n    r0.append(3)\n    print(u, x, c, r0)\n",
        "def f() -> list[int]:\n    return T.clone()\n",
        "def f() -> ref list[int]:\n    return T\n",
        "def f():\n    g = lambda i: T[0] + N + i\n    k = lambda: len(T)\n    print(g(0), k(), [g(i) for i in range(2)])\n",
        "def f() -> int:\n    return N * 2\n",
    ] {
        assert!(check_src(&with(body)).is_ok(), "{:?}\n--- {}", check_src(&with(body)), body);
    }
    // a parameter, a `var` local, a loop variable, a pattern's or a
    // lambda's binding of the same name is its own binding
    for body in [
        "def f(T: list[int]) -> int:\n    return len(T)\n",
        "def f():\n    var T = [5]\n    T.append(6)\n    print(T)\n",
        "def f():\n    for var T in [[3]]:\n        T = [4]\n        print(T)\n",
        "def f():\n    match Some(3):\n        case Some(T):\n            print(T)\n        case None:\n            pass\n",
        "def f():\n    g = lambda T: len(T)\n    print(g([1]), [T for T in [7, 8]])\n",
        "def f():\n    var T = [5]\n    def inner():\n        print(T)\n    inner()\n",
        "def f(T: var list[int]):\n    T.append(1)\n",
    ] {
        assert!(check_src(&with(body)).is_ok(), "{:?}\n--- {}", check_src(&with(body)), body);
    }
    // `var` bindings change freely, a scalar as a list
    let src = "var T = [1]\nvar N = 5\n\ndef f():\n    T.append(2)\n    T[0] = 7\n    T = [3]\n    N += 1\n    N = N * 2\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
}

/// A function with a declared result other than none returns a value on
/// every path: a path that can reach the body's end is a compile error at
/// the statement where it goes on to the end, with words naming it
/// (fixed bug: the compiled modes gave 0 there, the interpreter none).
/// A function binds each name once (spec/ownership.md §2): every form
/// of declaration of a bound name is an error naming the earlier
/// binding; a block that ended frees its names; `_`, a built-in's
/// name, a std function's and a module-level binding's are a local's.
#[test]
fn a_function_binds_each_name_once() {
    let rejected = |src: &str, want: &str| {
        let err = check_src(src).expect_err(src);
        assert!(err.contains(want), "want {:?} in\n{}\n--- {}", want, err, src);
    };
    rejected("def f(n: int) -> int:\n    var n = n + 1\n    return n\n", "`n` is already bound in this function (the parameter `n`)");
    rejected("def f(n: int) -> int:\n    var n = n + 1\n    return n\n", "help: give this binding another name (`n2`)");
    rejected("def f():\n    var x = 1\n    var x = 2\n    print(x)\n", "`x` is already bound in this function (bound at line 2:5)");
    rejected("def f():\n    x = 1\n    var x = 2\n    print(x)\n", "`x` is already bound in this function (bound at line 2:5)");
    rejected("def f():\n    var x = 1\n    while x < 3:\n        var x = 5\n        print(x)\n", "`x` is already bound in this function (bound at line 2:5)");
    rejected("def f():\n    var x = 1\n    unsafe:\n        var x = 2\n        print(x)\n", "`x` is already bound in this function (bound at line 2:5)");
    rejected("def f(xs: list[int]):\n    for xs in [[1]]:\n        print(xs)\n", "`xs` is already bound in this function (the parameter `xs`)");
    rejected("def f():\n    for i in range(2):\n        for i in range(3):\n            print(i)\n", "`i` is already bound in this function (bound at line 2:5)");
    rejected("def f():\n    v = Some(1)\n    match v:\n        case Some(v):\n            print(v)\n        case None:\n            pass\n", "`v` is already bound in this function (bound at line 2:5)");
    rejected("def f(e: int):\n    try:\n        print(e)\n    except ValueError as e:\n        print(e)\n", "`e` is already bound in this function (the parameter `e`)");
    rejected("def f(x: int) -> int:\n    g = lambda x: x + 1\n    return g(x)\n", "`x` is already bound in this function (the parameter `x`)");
    rejected("def f():\n    i = 3\n    print([i for i in range(2)])\n", "`i` is already bound in this function (bound at line 2:5)");
    rejected("def f():\n    i = 3\n    print({i: 1 for i in range(2)})\n", "`i` is already bound in this function (bound at line 2:5)");
    rejected("class C:\n    n: int\n\n    def go(self) -> int:\n        var self = C(1)\n        return self.n\n", "`self` is already bound in this function (the receiver `self`)");
    // a nested function binds its own names; a lambda inside it too
    rejected("def f():\n    def g(n: int) -> int:\n        var n = 2\n        return n\n    print(g(1))\n", "`n` is already bound in this function (the parameter `n`)");
    for src in [
        // blocks that ended: two branches, two loops in a row, a loop
        // then a local, a lambda's and a comprehension's own variables
        "def f(c: bool):\n    if c:\n        var x = 1\n        print(x)\n    else:\n        var x = 2\n        print(x)\n",
        "def f():\n    for i in range(2):\n        print(i)\n    for i in range(3):\n        print(i)\n    var i = 7\n    print(i)\n",
        "def f():\n    g = lambda x: x + 1\n    h = lambda x: x * 2\n    print(g(1), h(2), [y for y in range(2)], [y for y in range(3)])\n",
        "def f():\n    match Some(1):\n        case Some(v):\n            print(v)\n        case None:\n            pass\n    match Some(2):\n        case Some(v):\n            print(v)\n        case None:\n            pass\n",
        "def f():\n    unsafe:\n        var x = 1\n        print(x)\n    var x = 2\n    print(x)\n",
        // `_` binds again
        "def f():\n    for _ in range(2):\n        for _ in range(3):\n            print(1)\n",
        // a built-in's name, a module-level binding's
        "def f() -> int:\n    var len = 3\n    var print = 4\n    return len + print\n",
        "N = 5\n\ndef f() -> int:\n    var N = 2\n    return N\n",
        "def g() -> int:\n    return 1\n\ndef f(g: int) -> int:\n    return g\n",
    ] {
        assert!(check_src(src).is_ok(), "{:?}\n--- {}", check_src(src), src);
    }
}

#[test]
fn a_path_to_the_end_without_a_return() {
    let help = "help: every path of a function with a result (`-> int`) ends in a `return` of its value, a `raise` or a `panic(...)`";
    for (src, want) in [
        // the fixed bug's function
        ("def f(x: int) -> int:\n    if x > 0:\n        return 1\n", "2:5: `f` can reach its end without a `return`: the `if` at line 2 has no `else` (when its condition is false, the path goes on to the end)"),
        ("def f(x: int) -> int:\n    if x > 0:\n        return 1\n    elif x < 0:\n        return 2\n", "2:5: `f` can reach its end without a `return`: the `if` at line 2 has no `else` (when none of its conditions holds, the path goes on to the end)"),
        // the branch that goes on, inside the `if`
        ("def f(x: int) -> int:\n    if x > 0:\n        return 1\n    else:\n        print(x)\n", "5:9: `f` can reach its end without a `return`: nothing returns after the statement at line 5"),
        ("def f(x: int) -> int:\n    if x > 0:\n        print(x)\n    elif x < 0:\n        return 1\n    else:\n        return 2\n", "3:9: `f` can reach its end without a `return`: nothing returns after the statement at line 3"),
        // loops: a condition, the items, a `break`
        ("def f(x: int) -> int:\n    while x > 0:\n        return 1\n", "2:5: `f` can reach its end without a `return`: the `while` loop at line 2 ends when its condition is false"),
        ("def f(xs: list[int]) -> int:\n    for x in xs:\n        return x\n", "2:5: `f` can reach its end without a `return`: the `for` loop at line 2 ends when its items run out"),
        ("def f(x: int) -> int:\n    while true:\n        if x > 3:\n            break\n        return 1\n", "4:13: `f` can reach its end without a `return`: the `break` at line 4 leaves the `while true` loop of line 2"),
        // a match arm
        ("def f(x: int) -> int:\n    match x:\n        case 0:\n            return 1\n        case _:\n            pass\n", "6:13: `f` can reach its end without a `return`: nothing returns after the statement at line 6"),
        // a handler, an `else` of a `try`
        ("def g() -> int throws ValueError:\n    return 1\n\ndef f() -> int:\n    try:\n        return g()\n    except ValueError:\n        print(0)\n", "8:9: `f` can reach its end without a `return`: nothing returns after the statement at line 8"),
        ("def g() -> int throws ValueError:\n    return 1\n\ndef f() -> int:\n    try:\n        print(g())\n    except ValueError:\n        return 0\n    else:\n        print(1)\n", "10:9: `f` can reach its end without a `return`: nothing returns after the statement at line 10"),
        // a body of its docstring alone, at the function
        ("def f() -> int:\n    \"\"\"F.\"\"\"\n", "1:1: `f` can reach its end without a `return`: its body has no statement besides its docstring"),
        // a method, an operator, a nested function, an async function
        ("class A:\n    x: int\n\n    def get(self) -> int:\n        if self.x > 0:\n            return 1\n", "5:9: `A.get` can reach its end without a `return`: the `if` at line 5 has no `else`"),
        ("class V:\n    x: int\n\n    @trait(Add)\n    operator +(self: V, other: V) -> V:\n        print(other.x)\n", "6:9: `operator +` of `V` can reach its end without a `return`: nothing returns after the statement at line 6"),
        ("def f(x: int) -> int:\n    def g(y: int) -> int:\n        print(y)\n    return g(x)\n", "3:9: `g` can reach its end without a `return`: nothing returns after the statement at line 3"),
        ("async def f(x: int) -> int:\n    if x > 0:\n        return 1\n", "2:5: `f` can reach its end without a `return`: the `if` at line 2 has no `else`"),
    ] {
        let err = check_src(src).unwrap_err();
        assert!(err.contains(want), "{}\nwant {:?}\ngot {:?}", src, want, err);
        if !src.contains("-> V") {
            assert!(err.contains(help), "{}", err);
        }
    }
    for src in [
        "def f(x: int) -> int:\n    if x > 0:\n        return 1\n    elif x < 0:\n        return 2\n    else:\n        return 3\n",
        "def f(x: int) -> int:\n    if x > 0:\n        return 1\n    return 0\n",
        // `raise` and `panic` end a path
        "def f(x: int) -> int throws ValueError:\n    if x > 0:\n        return 1\n    raise ValueError(\"x\")\n",
        "def f(x: int) -> int:\n    if x > 0:\n        return 1\n    panic(\"negative\")\n",
        // a loop nothing leaves; a `break` of an inner loop leaves that one
        "def f(x: int) -> int:\n    var n = x\n    while true:\n        n += 1\n        if n > 9:\n            return n\n",
        "def f(xs: list[int]) -> int:\n    while true:\n        for x in xs:\n            if x > 0:\n                break\n        return 1\n",
        // every arm of a match ends
        "def f(o: Option[int]) -> int:\n    match o:\n        case Some(v):\n            return v\n        case None:\n            panic(\"none\")\n",
        // a try: its body and its handlers end, or its body and its `else`
        "def g() -> int throws ValueError:\n    return 1\n\ndef f() -> int:\n    try:\n        return g()\n    except ValueError:\n        return 0\n",
        "def g() -> int throws ValueError:\n    return 1\n\ndef f() -> int:\n    try:\n        print(g())\n    except ValueError:\n        return 0\n    else:\n        return 1\n",
        "def g() -> int throws ValueError:\n    return 1\n\ndef f() -> int:\n    try:\n        print(g())\n    except ValueError:\n        print(0)\n    finally:\n        return 7\n",
        // a `with` block whose body ends
        "def f() -> int throws IoError:\n    with var h = open(\"a.txt\", \"r\"):\n        return len(h.read())\n",
        // no result, `-> none`, a generator
        "def f(x: int):\n    if x > 0:\n        print(x)\n",
        "def f(x: int) -> none:\n    if x > 0:\n        return\n",
        "def f(n: int) -> Iterator[int]:\n    for i in range(n):\n        yield i\n",
        // a lambda's body is a value
        "def f() -> int:\n    g = lambda y: y + 1\n    return g(1)\n",
        // an extern declaration has no body
        "extern \"C\":\n    fn strlen(s: str) -> int\n",
    ] {
        assert!(check_src(src).is_ok(), "{}\n{:?}", src, check_src(src));
    }
}

/// A declared type name that is not a type of the language is refused,
/// in a result as anywhere else (fixed bug: `-> void` was accepted, and
/// the runtime library's own `-> type` annotations went through the same
/// hole, so `type` stays a type).
#[test]
fn an_unknown_type_name_is_refused() {
    for src in [
        "def f() -> void:\n    pass\n",
        "def f(x: void):\n    pass\n",
        "var x: void = 1\n",
        "def f() -> list[void]:\n    return []\n",
        "class A:\n    x: void\n",
        "def f() -> dict[str, void]:\n    return {}\n",
    ] {
        let err = check_src(src).unwrap_err();
        assert!(err.contains("unknown type `void`"), "{}\ngot {:?}", src, err);
    }
    for src in [
        "def f() -> type:\n    return int\n",
        "def f() -> none:\n    return\n",
        "def f() -> int:\n    return 1\n",
    ] {
        assert!(check_src(src).is_ok(), "{}\n{:?}", src, check_src(src));
    }
}

/// `move lambda` captures by value: the captured name is moved (fixed
/// bug: `move lambda` was a parse error), so using it afterwards is a
/// use-after-move, and a plain `lambda` still borrows it.
#[test]
fn a_move_lambda_captures_by_value() {
    let err = check_src("def f():\n    var xs = [1, 2]\n    g = move lambda: len(xs)\n    print(xs)\n").unwrap_err();
    assert!(err.contains("use of moved value `xs`"), "{:?}", err);
    assert!(check_src("def f():\n    var xs = [1, 2]\n    g = move lambda: len(xs)\n    return g()\n").is_ok());
    assert!(check_src("def f(xs: list[int]):\n    g = lambda: len(xs)\n    print(xs)\n    return g()\n").is_ok());
}

/// A comparison chain may stop before an operand (Python's chain): the
/// checks still count every operand, whatever the path. A raising
/// operand to the right of a comparison needs the function's `throws`
/// or a `try`; a name moved there is moved for what follows.
#[test]
fn a_chain_operand_counts_whatever_the_path() {
    let boom = "def boom(n: int) -> int throws ValueError:\n    if n < 0:\n        raise ValueError(\"x\")\n    return n\n\n";
    let err = check_src(&format!("{}def main():\n    print(1 < 0 < boom(-1))\n", boom)).unwrap_err();
    assert!(err.contains("call to `boom` can raise `ValueError`"), "{}", err);
    assert!(check_src(&format!("{}def main() throws ValueError:\n    print(1 < 0 < boom(-1))\n", boom)).is_ok());
    let err = check_src("def main():\n    var xs = [1]\n    var b = [2] == [3] == move xs\n    print(len(xs))\n").unwrap_err();
    assert!(err.contains("use of moved value `xs`"), "{:?}", err);
}

/// A task handle the checker sees ends by `join()` or `detach()` (a
/// `spawn_local` handle by `await` or `detach()`), or is handed on, on
/// every normal path; dropped otherwise, it is an error at the point of
/// the drop, naming the handle and its spawn. A raise leaving a block
/// detaches what it drops: no error on that path.
#[test]
fn task_handles_end_by_join_or_detach() {
    let hdr = "def work(n: int) -> int:\n    return n * 2\n\ndef fails(n: int) -> int throws ValueError:\n    if n > 0:\n        raise ValueError(\"x\")\n    return n\n\n";
    // main's `def` is line 9; its body starts at line 10
    let err = |body: &str| check_src(&format!("{}def main():\n{}", hdr, body)).unwrap_err();
    let ok = |body: &str| {
        let r = check_src(&format!("{}def main():\n{}", hdr, body));
        assert!(r.is_ok(), "{}: {:?}", body, r);
    };
    let help = "help: end it with `t.join()` (wait for its result) or `t.detach()` (let it run on)";
    // a binding: dropped at the end of its block
    let e = err("    var t = spawn work(1)\n    print(1)\n");
    assert!(e.starts_with("11:5: the task `t` (spawned at line 10) is dropped at the end of its block without `join()` or `detach()`"), "{}", e);
    assert!(e.contains(help), "{}", e);
    // an `if` without `else`
    let e = err("    var t = spawn work(1)\n    if len(\"a\") > 0:\n        print(t.join())\n");
    assert!(e.starts_with("11:5: the task `t` (spawned at line 10) is dropped at the end of its block without `join()` or `detach()` (on the path where the `if` at line 11 takes no branch)"), "{}", e);
    // a `match` arm that does not end it
    let e = err("    var t = spawn work(1)\n    match Some(1):\n        case Some(v):\n            print(t.join())\n        case None:\n            print(0)\n");
    assert!(e.starts_with("11:5: the task `t` (spawned at line 10) is dropped at the end of its block"), "{}", e);
    assert!(e.contains("(on a path through the `match` at line 11)"), "{}", e);
    // a loop's body: every pass ends its own
    let e = err("    for i in range(2):\n        var t = spawn work(i)\n        print(i)\n");
    assert!(e.starts_with("12:9: the task `t` (spawned at line 11) is dropped at the end of its block"), "{}", e);
    let e = err("    var i = 0\n    while i < 2:\n        var t = spawn work(i)\n        i += 1\n");
    assert!(e.starts_with("13:9: the task `t` (spawned at line 12) is dropped at the end of its block"), "{}", e);
    // ended only inside a loop that may run no pass
    let e = err("    var t = spawn work(1)\n    for i in range(2):\n        print(t.join())\n");
    assert!(e.contains("(when the `for` loop at line 11 runs no pass)"), "{}", e);
    // `break`, `continue`, `return` out of a block holding one
    let e = err("    for i in range(2):\n        var t = spawn work(i)\n        if i == 1:\n            break\n        print(t.join())\n");
    assert!(e.starts_with("13:13: the task `t` (spawned at line 11) is dropped by this `break` without `join()` or `detach()`"), "{}", e);
    let e = err("    for i in range(2):\n        var t = spawn work(i)\n        if i == 1:\n            continue\n        print(t.join())\n");
    assert!(e.starts_with("13:13: the task `t` (spawned at line 11) is dropped by this `continue`"), "{}", e);
    let e = check_src(&format!("{}def f() -> int:\n    var t = spawn work(1)\n    if len(\"a\") > 0:\n        return 1\n    return t.join()\n", hdr)).unwrap_err();
    assert!(e.starts_with("12:9: the task `t` (spawned at line 10) is dropped by this `return`"), "{}", e);
    // `del`, a reassignment, a reassignment in a later pass
    let e = err("    var t = spawn work(1)\n    del t\n");
    assert!(e.starts_with("11:5: `del t` drops the task `t` (spawned at line 10) without `join()` or `detach()`"), "{}", e);
    let e = err("    var t = spawn work(1)\n    t = spawn work(2)\n    print(t.join())\n");
    assert!(e.starts_with("11:5: assigning `t` drops the task `t` (spawned at line 10) without `join()` or `detach()`"), "{}", e);
    assert!(e.contains("help: end it first with `t.join()`"), "{}", e);
    let e = err("    var t = spawn work(1)\n    for i in range(2):\n        t = spawn work(i)\n    print(t.join())\n");
    assert!(e.starts_with("12:9: assigning `t` drops the task `t` (spawned at line 10)"), "{}", e);
    ok("    var t = spawn work(1)\n    for i in range(2):\n        print(t.join())\n        t = spawn work(i)\n    print(t.join())\n");
    // a field this body assigned, assigned again while its task runs
    let e = check_src(&format!("{}class Box:\n    t: Task[int]\n\ndef main():\n    var b = Box(spawn work(1))\n    b.t = spawn work(2)\n    b.t = spawn work(3)\n    print(b.t.join())\n", hdr)).unwrap_err();
    assert!(e.starts_with("15:5: assigning `b.t` drops the task `b.t` (spawned at line 14)"), "{}", e);
    // an `own` parameter
    let e = check_src(&format!("{}def take(t: own Task[int]):\n    print(1)\n", hdr)).unwrap_err();
    assert!(e.starts_with("10:5: the task `t` (the parameter `own t`) is dropped at the end of its block"), "{}", e);
    // a handle an expression statement discards; detached, it runs on
    let e = err("    spawn work(1)\n");
    assert!(e.starts_with("10:5: the task spawned here is dropped at once, without `join()` or `detach()`: its handle is discarded"), "{}", e);
    assert!(e.contains("`(spawn f(...)).detach()` lets it run on"), "{}", e);
    ok("    (spawn work(1)).detach()\n");
    // spawn_local handles: `await` or `detach()`
    let lhdr = "from std.future import spawn_local, block_on\n\nasync def job(n: int) -> int:\n    return n\n\n";
    let e = check_src(&format!("{}async def run() -> int:\n    var h = spawn_local(job(1))\n    return 1\n", lhdr)).unwrap_err();
    assert!(e.starts_with("8:5: the spawn_local future `h` (started at line 7) is dropped by this `return` without `await` or `detach()`"), "{}", e);
    let e = check_src(&format!("{}async def run() -> int:\n    spawn_local(job(1))\n    return 1\n", lhdr)).unwrap_err();
    assert!(e.starts_with("7:5: the future spawn_local starts here is dropped at once"), "{}", e);
    check_src(&format!("{}async def run() -> int:\n    spawn_local(job(1)).detach()\n    var h = spawn_local(job(2))\n    return await h\n", lhdr)).unwrap();
    // `detach` consumes the handle
    let e = err("    var t = spawn work(1)\n    t.detach()\n    print(t.join())\n");
    assert!(e.contains("use of moved value `t`"), "{}", e);
    // ended on every path, or handed on: no error
    ok("    var t = spawn work(1)\n    if len(\"a\") > 0:\n        print(t.join())\n    else:\n        t.detach()\n");
    ok("    var ts: list[Task[int]] = []\n    var t = spawn work(1)\n    ts.append(move t)\n    for u in ts:\n        print(u.join())\n");
    ok("    var t = spawn work(1)\n    var f = lambda: t.join()\n    print(f())\n");
    ok("    var t = spawn work(1)\n    while true:\n        print(t.join())\n        break\n");
    ok("    var t = spawn fails(1)\n    try:\n        print(t.join())\n    except ValueError as e:\n        print(e)\n");
    check_src(&format!("{}def make() -> Task[int]:\n    var t = spawn work(1)\n    return t\n", hdr)).unwrap();
    // a raise leaving the block detaches: no error on that path
    check_src(&format!("{}def f() -> int throws ValueError:\n    var t = spawn work(1)\n    var n = fails(1)\n    t.detach()\n    return n\n", hdr)).unwrap();
    // a raise between its spawn and its join: the handler's path holds it
    let e = err("    var t = spawn work(1)\n    try:\n        print(fails(1))\n        print(t.join())\n    except ValueError as e:\n        print(e)\n");
    assert!(e.contains("(on a path through the `try` at line 11)"), "{}", e);
}

/// A function reads a module-level binding of its module wherever the
/// binding is written (spec/modules.md, Namespaces): a function, a
/// method and a top-level lambda above the binding check, at the
/// binding's type; a name bound nowhere is still undefined.
#[test]
fn functions_read_bindings_bound_below() {
    let ok = [
        "def f() -> float:\n    return COEFFS[0]\n\nCOEFFS = [1.5, 2.5]\n",
        "class C:\n    n: int\n\n    def get(self) -> str:\n        return NAME\n\nNAME = \"c\"\n",
        "G = lambda: N + 1\nN = 2\n\ndef main():\n    print(G())\n",
        "def bump():\n    COUNT += 1\n\nvar COUNT = 0\n",
    ];
    for src in ok {
        assert!(check_src(src).is_ok(), "{:?}: {:?}", src, check_src(src));
    }
    let err = check_src("def f() -> int:\n    return COEFFS[0]\n\nCOEFFS = [1.5, 2.5]\n").unwrap_err();
    assert!(err.contains("type mismatch"), "{}", err);
    let err = check_src("def f() -> int:\n    return NOPE\n\nCOEFFS = [1.5]\n").unwrap_err();
    assert!(err.contains("undefined name `NOPE`"), "{}", err);
}

/// A list repeated by an int is a list of its element type, either way
/// round, when the element is `Clone` (a copy of each element); a
/// non-`Clone` element, a float count and two lists are refused.
#[test]
fn list_repetition_needs_clone_elements() {
    for src in [
        "def main():\n    var xs = [-1] * 3\n    var ys: list[float] = 2 * [1.5]\n    var g = [[0] * 3] * 2\n    print(xs, ys, g)\n",
        "def main():\n    var xs = [\"a\"]\n    xs *= 2\n    print(xs)\n",
        "@clone\nclass Q:\n    xs: list[int]\n\ndef main():\n    print(len([Q([1])] * 2))\n",
        "def rep[T: Clone](xs: list[T], n: int) -> list[T]:\n    return xs * n\n",
    ] {
        assert!(check_src(src).is_ok(), "{:?}: {:?}", src, check_src(src));
    }
    let err = check_src("class P:\n    x: int\n\ndef main():\n    print(len([P(1)] * 2))\n").unwrap_err();
    assert!(err.contains("no operator `*` for list[P] and int: the repetition copies each element, and P is not `Clone`"), "{}", err);
    let err = check_src("def main():\n    print([1] * 2.0)\n").unwrap_err();
    assert!(err.contains("no operator `*`"), "{}", err);
    let err = check_src("def main():\n    print([1] * [2])\n").unwrap_err();
    assert!(err.contains("no operator `*`"), "{}", err);
}

/// A call gives every parameter without a default an argument, by
/// position or by keyword, to a function, a method or a function value;
/// the error names the parameters left out and the callee, at the call.
#[test]
fn calls_missing_arguments_are_refused() {
    let f = "def f(a: int, b: int, c: int = 0) -> int:\n    return a + b + c\n\n";
    let m = "class C:\n    n: int\n\n    def add(self, a: int, b: int = 2) -> int:\n        return self.n + a + b\n\n";
    for body in ["print(f(1, 2))", "print(f(1, b = 2))", "print(f(c = 3, b = 2, a = 1))"] {
        let src = format!("{}def main():\n    {}\n", f, body);
        assert!(check_src(&src).is_ok(), "{}: {:?}", body, check_src(&src));
    }
    for (body, want) in [
        ("print(f(1))", "5:11: missing argument `b` to `f`"),
        ("print(f(1, c = 2))", "5:11: missing argument `b` to `f`"),
        ("print(f())", "5:11: missing arguments `a`, `b` to `f`"),
        ("print(f(1, 2, 3, 4))", "5:11: too many arguments: expected 3, got 4"),
    ] {
        let src = format!("{}def main():\n    {}\n", f, body);
        assert_eq!(check_src(&src).unwrap_err(), want, "{}", body);
    }
    assert!(check_src(&format!("{}def main():\n    print(C(1).add(1), C(1).add(b = 3, a = 1))\n", m)).is_ok());
    let err = check_src(&format!("{}def main():\n    print(C(1).add(b = 3))\n", m)).unwrap_err();
    assert_eq!(err, "8:11: missing argument `a` to `C.add`");
    let err = check_src("def main():\n    var g = lambda x, y: x + y\n    print(g(1))\n").unwrap_err();
    assert_eq!(err, "3:11: missing argument: `g` takes 2 arguments, got 1");
    let err = check_src("def apply(h: fn(int, int) -> int) -> int:\n    return h(1)\n").unwrap_err();
    assert_eq!(err, "2:12: missing argument: `h` takes 2 arguments, got 1");
    // a prelude builtin takes each of its arguments
    let err = check_src("def main():\n    print(read_csv(\"x.csv\"))\n").unwrap_err();
    assert_eq!(err, "2:11: missing argument `sep` to `read_csv`: read_csv(path, sep)");
    let err = check_src("def main():\n    print(format(3))\n").unwrap_err();
    assert_eq!(err, "2:11: missing argument `spec` to `format`: format(x, spec)");
    // an optional last argument may be left out, not passed by keyword
    check_src("def main():\n    print(listen_unix(\"s\"))\n").unwrap();
    let err = check_src("def main():\n    print(listen_unix(\"s\", mode = 384))\n").unwrap_err();
    assert_eq!(err, "2:35: `listen_unix` takes its arguments by position, not as `mode=`: listen_unix(path, mode=…)");
    // a function of the program's own of a builtin's name keeps its own
    check_src("def format(x: int) -> str:\n    return \"\"\n\n\ndef main():\n    print(format(3))\n").unwrap();
}

/// A float's encoding: `to_bits()` gives the unsigned type of its width,
/// `float_from_bits` and its kin take it (not an int, not another width).
#[test]
fn float_bits_are_typed_by_width() {
    for body in [
        "var u: uint64 = (1.5).to_bits()",
        "var u: uint32 = float32(1.5).to_bits()",
        "var u: uint16 = float16(1.5).to_bits()",
        "var u: uint16 = bfloat16(1.5).to_bits()",
        "var x: float = float_from_bits(0x3ff0000000000000)",
        "var x: float32 = float32_from_bits(uint32(1))",
        "var x: float16 = float16_from_bits(uint16(1))",
        "var x: bfloat16 = bfloat16_from_bits(uint16(1))",
    ] {
        let src = format!("def main():\n    {}\n", body);
        assert!(check_src(&src).is_ok(), "{}: {:?}", body, check_src(&src));
    }
    for body in ["var u: uint32 = (1.5).to_bits()", "var x = float32_from_bits(uint64(1))", "var n = (3).to_bits()"] {
        let src = format!("def main():\n    {}\n", body);
        assert!(check_src(&src).is_err(), "{}", body);
    }
}

/// `-> Never`: the end of the body is proved unreachable; a call is a
/// statement or a branch, and ends the caller's path; the name is a
/// result's alone.
#[test]
fn never_is_the_result_of_what_does_not_return() {
    const DIE: &str = "def die() -> Never:\n    exit(1)\n\n\n";
    for body in [
        "def f() -> Never:\n    while true:\n        pass\n",
        "def f(n: int) -> Never throws ValueError:\n    if n > 0:\n        raise ValueError(\"n\")\n    die()\n",
        "def f(n: int) -> int:\n    if n > 0:\n        return n\n    die()\n",
        "def f(n: int) -> int:\n    return n if n > 0 else die()\n",
        "def f(n: int) -> int:\n    exit(1) if n > 0 else die()\n",
        "def f(n: int) -> int:\n    return try int(\"1\") except die()\n",
        "def f(n: int):\n    return die()\n",
        "def f(n: int) -> int:\n    def g() -> Never:\n        exit(n)\n    g()\n",
        "def f(s: own str, c: bool) -> str:\n    if c:\n        t = move s\n        die()\n    return s\n",
        "def ap(g: fn() -> none):\n    g()\n\n\ndef f():\n    ap(die)\n    ap(lambda: die())\n",
        "class Never:\n    x: int\n\n\ndef f() -> Never:\n    return Never(x=1)\n",
        "trait Stop:\n    def stop(self) -> Never\n\n\ndef f[T: Stop](a: T) -> int:\n    a.stop()\n",
    ] {
        // (a class of that name is another type: without `die`)
        let src = if body.starts_with("class Never") { body.to_string() } else { format!("{}{}", DIE, body) };
        assert!(check_src(&src).is_ok(), "{}: {:?}", body, check_src(&src));
    }
    for (body, want) in [
        ("def f():\n    x = die()\n", "`die(...)` does not return (`-> Never`): there is no value to use here"),
        ("def f():\n    print(exit(1))\n", "`exit(...)` does not return"),
        ("def f():\n    t = spawn die()\n", "`die(...)` does not return"),
        ("def f(n: int) -> Never:\n    if n > 0:\n        die()\n", "`f` is declared `-> Never` and can reach its end: the `if` at line 6 has no `else`"),
        ("def f() -> Never:\n    print(1)\n", "can reach its end: the path goes on after the statement at line 6"),
        ("def f() -> Never:\n    return\n", "`return` in a function declared `-> Never`"),
        ("async def f() -> Never:\n    die()\n", "`f` is async"),
        ("def f(x: list[Never]):\n    pass\n", "`Never` is the result of a function that does not return"),
        ("def f(g: fn() -> Never):\n    pass\n", "`Never` is the result of a function that does not return"),
        ("def f():\n    var x: Never = 1\n", "`Never` is the result of a function that does not return"),
        ("def f() -> int:\n    var g = die\n    g()\n", "`f` can reach its end without a `return`"),
        ("trait Stop:\n    def stop(self) -> Never\n\n\nclass A:\n    x: int\n\n    @trait(Stop)\n    def stop(self):\n        pass\n", "`A.stop` implements `Stop.stop`, which does not return: declare it `-> Never`"),
    ] {
        let err = check_src(&format!("{}{}", DIE, body)).unwrap_err();
        assert!(err.contains(want), "{}: {}", body, err);
    }
}

/// `@panics("text")`: on a test of the module, once, with its text.
#[test]
fn panics_goes_on_a_test() {
    assert!(check_src("@panics(\"boom\")\ndef test_a():\n    panic(\"boom\")\n").is_ok());
    let misplaced = "`@panics` goes on a test, a module's function that `pat test` runs";
    let text = "`@panics` takes a part of the panic's message, a string literal";
    for (src, want) in [
        ("@panics(\"a\")\ndef f():\n    pass\n", misplaced),
        ("@panics(\"a\")\ndef test_a(n: int):\n    pass\n", misplaced),
        ("def f():\n    @panics(\"a\")\n    def test_a():\n        pass\n    test_a()\n", misplaced),
        ("if true:\n    @panics(\"a\")\n    def test_a():\n        pass\n", misplaced),
        ("class C:\n    n: int\n\n    @panics(\"a\")\n    def test_a(self):\n        pass\n", misplaced),
        ("class C:\n    n: int\n\n    @staticmethod\n    @panics(\"a\")\n    def test_a():\n        pass\n", misplaced),
        ("@panics(\"a\")\nclass C:\n    n: int\n", misplaced),
        ("@panics(\"a\")\n@panics(\"b\")\ndef test_a():\n    pass\n", "`@panics` is given twice"),
    ] {
        let err = check_src(src).unwrap_err();
        assert!(err.contains(want), "{}: {}", src, err);
    }
    for (src, want) in [
        ("@panics\ndef test_a():\n    pass\n", text),
        ("@panics(3)\ndef test_a():\n    pass\n", text),
        ("@panics(f\"{1}\")\ndef test_a():\n    pass\n", text),
        ("@panics(\"a\")\nexport def test_a():\n    pass\n", "an exported function takes"),
    ] {
        let err = parser::parse(lexer::lex(src).unwrap()).unwrap_err();
        assert!(err.message.contains(want), "{}: {}", src, err.message);
    }
}

/// `ptr_of(TABLE)`: a top-level binding without `var`, of a type laid out
/// as data, inside `unsafe`.
#[test]
fn ptr_of_takes_a_table_of_the_module() {
    const HEAD: &str = "from std.ptr import ptr_of\nXS = [1, 2]\nvar VS = [1]\nTEXTS = [\"a\"]\nN = 3\nHELLO = \"hello\"\nNONE = []\n";
    let program = |body: &str| format!("{}def main():\n    unsafe:\n        {}\n", HEAD, body);
    for body in ["p: ptr[int] = ptr_of(XS)", "p: ptr[uint8] = ptr_of(HELLO)", "p = ptr_of[int](XS)"] {
        assert!(check_src(&program(body)).is_ok(), "{}: {:?}", body, check_src(&program(body)));
    }
    for (body, want) in [
        ("p = ptr_of(VS)", "`VS` is a `var`, whose value changes while the program runs"),
        ("p = ptr_of(TEXTS)", "a list of str is no table in memory"),
        ("p = ptr_of(N)", "`N` is of type int, not a list or a str"),
        ("ys = [1]\n        p = ptr_of(ys)", "`ys` is no binding of a module's top level"),
        ("p = ptr_of([1])", "`ptr_of` takes the name of a constant table of a module"),
        ("p = ptr_of(XS, 1)", "`ptr_of` takes one argument"),
        ("p: ptr[uint8] = ptr_of(XS)", "expected uint8, found int"),
    ] {
        let err = check_src(&program(body)).unwrap_err();
        assert!(err.contains(want), "{}: {}", body, err);
    }
    let err = check_src(&format!("{}def main():\n    p = ptr_of(XS)\n", HEAD)).unwrap_err();
    assert!(err.contains("`ptr_of` works on raw memory: call it inside an `unsafe` block"), "{}", err);
}

/// `K.wrapping(x)` takes one integer, of any type, and is on the integer
/// types only; `ptr_at` takes an int or a uint64.
#[test]
fn a_wrapping_conversion_takes_an_integer() {
    for body in ["var u: uint8 = uint8.wrapping(300)", "var n: int = int.wrapping(0xffffffffffffffff)", "var u: uint64 = uint64.wrapping(int8(-1))"] {
        let src = format!("def main():\n    {}\n", body);
        assert!(check_src(&src).is_ok(), "{}: {:?}", body, check_src(&src));
    }
    for (body, want) in [
        ("print(uint8.wrapping(1.5))", "2:26: `uint8.wrapping` takes an integer, not float"),
        ("print(uint8.wrapping(true))", "2:26: `uint8.wrapping` takes an integer, not bool"),
        ("print(uint8.wrapping())", "2:11: `uint8.wrapping` takes one argument, the integer whose low bits it gives: `uint8.wrapping(x)`"),
        ("print(float32.wrapping(1))", "2:11: `type` has no attribute or method `wrapping`"),
        ("print((1.5).swap_bytes())", "2:11: `float` has no attribute or method `swap_bytes`"),
    ] {
        assert_eq!(check_src(&format!("def main():\n    {}\n", body)).unwrap_err(), want);
    }
    let at = |a: &str| check_src(&format!("from std.ptr import ptr_at\n\n\ndef main():\n    unsafe:\n        p: ptr[int] = ptr_at({})\n        print(p.addr())\n", a));
    for a in ["4096", "uint64(4096)", "0xfffffffffffff000"] {
        assert!(at(a).is_ok(), "{}: {:?}", a, at(a));
    }
    assert!(at("int32(4096)").is_err() && at("1.5").is_err());
}

/// `p.parse_float(i, j)` reads raw memory: a `ptr[uint8]`'s, inside
/// `unsafe` only.
#[test]
fn a_byte_range_parses_inside_unsafe() {
    let ok = "def main():\n    var s = \"1.5\"\n    unsafe:\n        var p = s.text_ptr()\n        var x: Option[float] = p.parse_float(0, s.byte_len())\n        print(x)\n";
    assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
    let outside = "def main():\n    var p: ptr[uint8] = null()\n    print(p.parse_float(0, 0))\n";
    assert!(check_src(outside).unwrap_err().contains("`parse_float` works on raw memory"), "{:?}", check_src(outside));
    let wide = "def main():\n    var p: ptr[uint16] = null()\n    unsafe:\n        print(p.parse_float(0, 0))\n";
    assert!(check_src(wide).is_err());
}

/// A local's annotation names the value parameters of its function as
/// the signature does (fixed bug: `var b: simd[T, N]` was "expected N,
/// found N"): a simd, a ptr of one, a class taking the values, an
/// ndarray of rank N, an annotated rebind; a value other than N is still
/// a mismatch.
#[test]
fn a_local_annotation_names_the_value_parameters() {
    for body in [
        "    var b: simd[T, N] = a + a\n    return 0\n",
        "    unsafe:\n        var p: ptr[simd[T, N]] = alloc(1)\n        p[0] = a\n        p.free()\n    return 0\n",
        "    var b: simd[T, N] = a\n    b: simd[T, N] = a + a\n    return 0\n",
        "    var g: Grid[N, 2] = Grid([1.0])\n    var h: Grid[2, N] = Grid(g.cells.clone())\n    return len(h.cells)\n",
    ] {
        let src = format!(
            "class Grid[R: int, C: int]:\n    cells: list[float]\n\ndef f[T: Copy, N: int](a: simd[T, N]) -> int:\n{}\ndef main():\n    var a: simd[float, 4] = simd([1.0, 2.0, 3.0, 4.0])\n    print(f(a))\n",
            body
        );
        assert!(check_src(&src).is_ok(), "{}\n{:?}", src, check_src(&src));
    }
    let src = "def g[N: int](a: ndarray[float, N]) -> int:\n    var b: ndarray[float, N] = a\n    return N\n";
    assert!(check_src(src).is_ok(), "{:?}", check_src(src));
    let err = check_src("def f[T: Copy, N: int](a: simd[T, N]) -> int:\n    var b: simd[T, 8] = a\n    return 0\n").unwrap_err();
    assert!(err.contains("type mismatch: expected 8, found N"), "{:?}", err);
}

/// `p[i] op= v` through a `ptr` parameter is a store through the
/// pointer, as `p[i] = v` is: the binding `p` is unchanged, so every
/// augmented operator is accepted on an immutable one (fixed bug: it was
/// "cannot mutate immutable binding `p`"), a `ptr[simd]`'s too; an
/// element of a list parameter is still the list's.
#[test]
fn an_augmented_store_through_a_ptr_parameter_is_accepted() {
    for op in ["+=", "-=", "*=", "//=", "%=", "**=", "<<=", ">>=", "&=", "|=", "^="] {
        let src = format!("def f(p: ptr[int], i: int):\n    unsafe:\n        p[i] {} 1\n", op);
        assert!(check_src(&src).is_ok(), "{}\n{:?}", src, check_src(&src));
    }
    for src in [
        "def f(p: ptr[float], i: int):\n    unsafe:\n        p[i] /= 2.0\n        p[i] += 1\n",
        "def f(v: ptr[simd[int32, 4]], i: int):\n    unsafe:\n        v[i] += v[0]\n        v[i] *= 3\n",
    ] {
        assert!(check_src(src).is_ok(), "{}\n{:?}", src, check_src(src));
    }
    let err = check_src("def f(xs: list[int], i: int):\n    xs[i] += 1\n").unwrap_err();
    assert!(err.contains("cannot mutate through a shared borrow of `xs` (a parameter)"), "{:?}", err);
}

/// A method taken without its call where a value is expected is refused,
/// naming the missing `()`: `len(b.shape)`, `print(b.shape)`, an
/// f-string's `{b.shape}`, `var s: list[int] = b.shape`. A method passed
/// where a function type is expected, a field holding a function and a
/// called method stay accepted.
#[test]
fn a_method_used_as_a_value_names_the_missing_call() {
    let class = "class Box:\n    n: int\n    f: fn() -> int\n\n    def shape(self) -> list[int]:\n        return [self.n]\n\n";
    for (body, shown) in [
        ("    print(len(b.shape))\n", "`b.shape` is a method, not a value: call it, `b.shape()`"),
        ("    print(b.shape)\n", "`b.shape` is a method, not a value: call it, `b.shape()`"),
        ("    print(f\"{b.shape}\")\n", "`b.shape` is a method, not a value: call it, `b.shape()`"),
        ("    var s: list[int] = b.shape\n", "help: `b.shape` is a method: call it, `b.shape()`"),
    ] {
        let src = format!("{}def main(b: Box):\n{}", class, body);
        let err = check_src(&src).unwrap_err();
        assert!(err.contains(shown), "{}\n{:?}", src, err);
    }
    for body in [
        "    print(len(b.shape()))\n",
        "    print(apply(b.shape))\n",
        "    var g = b.shape\n    print(len(g()))\n",
        "    print(b.f())\n",
    ] {
        let src = format!("{}def apply(g: fn() -> list[int]) -> int:\n    return len(g())\n\ndef main(b: Box):\n{}", class, body);
        assert!(check_src(&src).is_ok(), "{}\n{:?}", src, check_src(&src));
    }
}

/// A field write through a `ptr` parameter, `q[i].field = v` and
/// `q[i].field op= v` (and a field's element, `q[i].xs[j] = v`), is a
/// store through the pointer, accepted as `p[i] = v` is; a field of an
/// immutable local stays refused.
#[test]
fn a_field_write_through_a_ptr_parameter_is_accepted() {
    let class = "class C:\n    n: int\n    xs: list[int]\n\n";
    for body in ["q[i].n = 1\n", "q[i].n += 1\n", "q[i].n <<= 2\n", "q[i].xs[0] = 3\n", "q[i].xs[0] -= 3\n"] {
        let src = format!("{}def f(q: ptr[C], i: int):\n    unsafe:\n        {}", class, body);
        assert!(check_src(&src).is_ok(), "{}\n{:?}", src, check_src(&src));
    }
    let err = check_src("class P:\n    x: int\n\ndef main():\n    c = P(1)\n    c.x = 2\n").unwrap_err();
    assert!(err.contains("cannot assign to field of immutable binding `c`"), "{:?}", err);
}

/// `lambda var g: ...` takes a mutable borrow from the caller: its body
/// calls `var self` methods on g; without `var` that is the immutable
/// error, whose help names `lambda var`; a builtin that calls its
/// function argument with copies refuses it.
#[test]
fn lambda_var_parameters() {
    let ctr = "class C:\n    n: int\n\n    def bump(var self) -> int:\n        self.n += 1\n        return self.n\n\n";
    let ok = format!("{}def run(f: fn(var C, int) -> int, c: var C) -> int:\n    return f(c, 2)\n\ndef main():\n    var c = C(0)\n    print(run(lambda var g, k: g.bump() * k, c))\n    var h: fn(var list[int]) -> none = lambda var l: l.append(1)\n    var xs = [0]\n    h(xs)\n", ctr);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    let plain = format!("{}def main():\n    var c = C(0)\n    var f: fn(C) -> int = lambda g: g.bump()\n    print(f(c))\n", ctr);
    let err = check_src(&plain).unwrap_err();
    assert!(err.contains("cannot call mutating method `bump` on immutable binding `g` (a lambda parameter)") && err.contains("lambda var g: ..."), "{}", err);
    let mapped = "def main():\n    var xs = [[1], [2]]\n    print(xs.map(lambda var l: l.append(3)))\n";
    let err = check_src(mapped).unwrap_err();
    assert!(err.contains("this lambda takes `var l`, and this builtin calls it with copies"), "{}", err);
}

/// `@staticmethod` makes a method of the type, called `C.make(...)`
/// (and `C.make` inside C's methods); `Default` is a trait of static
/// `default() -> Self`, the builtins' zero or empty value, called
/// `V.default()` through a bound. Each misuse is an error naming its fix.
#[test]
fn static_methods_and_default() {
    let c = "class C:\n    n: int\n\n    @staticmethod\n    def make(n: int) -> C:\n        return C(n)\n\n    def next(self) -> C:\n        return C.make(self.n + 1)\n\n";
    let ok = format!("{}def zero[V: Default]() -> V:\n    return V.default()\n\ndef main():\n    var a = C.make(1)\n    var f = C.make\n    print(a.next().n, f(2).n)\n    var z: tuple[int, str, list[int], Option[float]] = zero()\n    print(z)\n", c);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    let cases = [
        (format!("{}def main():\n    print(C(1).make(2).n)\n", c), "`make` is a static method of `C`: call it on the type, `C.make(...)`"),
        ("class D:\n    n: int\n\n    def make(n: int) -> int:\n        return n\n".to_string(), "help: a function of the type that needs no instance is `@staticmethod def make(...)`, called `D.make(...)`"),
        ("class D:\n    n: int\n\n    @staticmethod\n    def make(self) -> int:\n        return 1\n".to_string(), "`@staticmethod` `D.make` takes `self`"),
        ("def zero[V]() -> V:\n    return V.default()\n".to_string(), "type parameter `V` has no static function `default` (bounds: none)"),
        ("class D:\n    n: int\n\n    @trait(Default)\n    def default(self) -> D:\n        return D(0)\n".to_string(), "a Default impl is `@trait(Default) @staticmethod def default() -> D`"),
        ("class D:\n    n: int\n\n    @trait(Default)\n    @staticmethod\n    def default() -> int:\n        return 0\n".to_string(), "a Default impl is `@trait(Default) @staticmethod def default() -> D` (found `default`)"),
        ("@clone\nclass D:\n    n: int\n\ndef zero[V: Default]() -> V:\n    return V.default()\n\ndef main():\n    var d: D = zero()\n".to_string(), "Default"),
    ];
    for (src, want) in cases {
        let err = check_src(&src).expect_err(&src);
        assert!(err.contains(want), "{}\n{}", src, err);
    }
}

/// `[V = CellVal]`: a use that leaves V open takes the default, an
/// inferred V wins, an annotation may omit it; the defaulted parameters
/// come last and a default satisfies its bounds.
#[test]
fn default_type_parameters() {
    let g = "enum CellVal:\n    I(int)\n\nclass Graph[V: Clone = CellVal]:\n    vals: dict[int, V]\n\ndef empty[T = str]() -> list[T]:\n    return []\n\n";
    let ok = format!("{}def size(g: Graph) -> int:\n    return len(g.vals)\n\ndef main():\n    var g = Graph({{}})\n    var c: CellVal = g.vals[0]\n    var h = Graph({{}})\n    h.vals[0] = 5\n    var k: Graph = Graph({{}})\n    var e = empty()\n    var s: str = e[0]\n    print(size(g), size(k), c, h, s)\n", g);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    // the default is CellVal: an int value is the mismatch
    let bad = format!("{}def main():\n    var g: Graph = Graph({{}})\n    g.vals[0] = 5\n", g);
    assert!(check_src(&bad).unwrap_err().contains("CellVal"), "{:?}", check_src(&bad));
    let order = "class P[A = int, B]:\n    a: A\n    b: B\n";
    let err = parser::parse(lexer::lex(order).unwrap()).unwrap_err().message;
    assert!(err.contains("type parameter `B` follows `A`, which has a default: the parameters with a default come last"), "{}", err);
    let bound = "class D:\n    n: int\n\nclass G[V: Hash = D]:\n    v: V\n";
    let err = check_src(bound).unwrap_err();
    assert!(err.contains("the default `D` of `V` does not satisfy its bound `Hash`"), "{}", err);
}

/// A function type carries its parameters' modes: a function fits only
/// the type with its own modes, a call through the value takes its
/// arguments as a direct call does, and a `var` function bound to a
/// local is refused by a builtin as the `def` or the inline lambda is.
#[test]
fn function_types_carry_modes() {
    let pre = "class Ctr:\n    n: int\n\ndef bump(c: var Ctr) -> int:\n    c.n += 1\n    return c.n\n\ndef take(xs: own list[int]) -> int:\n    return len(xs)\n\ndef run(f: fn(Ctr) -> int, c: Ctr) -> int:\n    return f(c)\n\n";
    let ok = format!("{}def apply(f: fn(var Ctr) -> int, c: var Ctr) -> int:\n    return f(c)\n\ndef main():\n    var c = Ctr(0)\n    var f: fn(var Ctr) -> int = bump\n    var g = bump\n    var t: fn(own list[int]) -> int = take\n    print(f(c), g(c), apply(bump, c), apply(lambda var k: k.n, c), run(lambda k: k.n, c), t([1]))\n", pre);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    let cases = [
        ("c = Ctr(0)\n    var f: fn(var Ctr) -> int = bump\n    print(f(c))", "cannot mutably borrow immutable binding `c`"),
        ("c = Ctr(0)\n    f: fn(Ctr) -> int = bump\n    print(f(c))", "type mismatch: expected fn(Ctr) -> int, found fn(var Ctr) -> int: a parameter's mode (`var`, `own`) is part of a function's type, and this function's type is `fn(var Ctr) -> int`"),
        ("var ys = [1]\n    var t: fn(own list[int]) -> int = take\n    print(t(ys))\n    print(ys)", "use of moved value `ys`"),
        ("var t: fn(list[int]) -> int = take", "this function's type is `fn(own list[int]) -> int`"),
        ("var f: fn(Ctr) -> int = lambda var g: g.n", "this function's type is `fn(var Ctr) -> int`"),
        ("print(run(bump, Ctr(0)))", "this function's type is `fn(var Ctr) -> int`"),
        ("var ys = [[1]]\n    g = lambda var xs: xs.append(9)\n    ys.map(g)", "`g` takes a `var` parameter, and this builtin calls it with copies (its writes would be lost)"),
        ("var c = Ctr(0)\n    var fs = [bump]\n    print(fs.map(lambda f: 0), [c].map(bump))", "`bump` takes a `var` parameter, and this builtin calls it with copies"),
    ];
    for (body, want) in cases {
        let src = format!("{}def main():\n    {}\n", pre, body);
        let err = check_src(&src).expect_err(&src);
        assert!(err.contains(want), "{}\n{}", src, err);
    }
    // `ref` is a return's mode, not a parameter's
    let err = parser::parse(lexer::lex("def f(g: fn(ref int) -> int):\n    pass\n").unwrap()).unwrap_err().message;
    assert!(err.contains("a parameter is a shared borrow by default: write `T`, not `ref T`"), "{}", err);
}

/// `int()`, `float()`, `bool()`, `str()` are their types' empty values;
/// the fixed-width conversions and `char` take their argument, and none
/// takes two.
#[test]
fn zero_argument_conversions() {
    let ok = "def main():\n    var i: int = int()\n    var f: float = float()\n    var b: bool = bool()\n    var s: str = str()\n    print(i, f, b, s)\n";
    assert!(check_src(ok).is_ok(), "{:?}", check_src(ok));
    let cases = [
        ("print(uint64())", "uint64() takes 1 argument, the number to convert (its zero is `uint64(0)`)"),
        ("print(char())", "char() takes 1 argument"),
        ("print(int(1, 2))", "int(...) takes one argument, the value to convert, or none (`int()` is 0)"),
        ("print(str(1, 2))", "str(...) takes one argument, the value to convert, or none (`str()` is \"\")"),
        ("var s: str = int()", "type mismatch"),
    ];
    for (body, want) in cases {
        let src = format!("def main():\n    {}\n", body);
        let err = check_src(&src).expect_err(&src);
        assert!(err.contains(want), "{}\n{}", src, err);
    }
}

/// A type argument nothing fixes is an error at its use, naming the
/// parameter and both fixes; the arguments, an annotation, a later use,
/// brackets or a default fix it.
#[test]
fn unfixed_type_arguments() {
    let g = "class G[V]:\n    d: dict[str, V]\n\nclass H[V = str]:\n    d: dict[str, V]\n\ndef empty[T]() -> list[T]:\n    return []\n\n";
    let ok = format!("{}def main():\n    var a: G[int] = G({{}})\n    var b = G[str]({{}})\n    var c = G({{}})\n    c.d[\"x\"] = 1.5\n    var h = H({{}})\n    var e = empty()\n    e.append(3)\n    var f: list[str] = empty()\n    print(a, b, c, h, e, f, empty[int]())\n", g);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
    let cases = [
        ("var g = G({})\n    print(len(g.d))", "nothing fixes the type parameter `V` of `G` here: give the type it stands for, in an annotation (`var x: G[int] = G(...)`) or at the construction (`G[int](...)`)"),
        ("print(len(empty()))", "nothing fixes the type parameter `T` of `empty` here: give the type it stands for, in an annotation (`var x: list[int] = empty(...)`) or at the call (`empty[int](...)`)"),
    ];
    for (body, want) in cases {
        let src = format!("{}def main():\n    {}\n", g, body);
        let err = check_src(&src).expect_err(&src);
        assert!(err.contains(want), "{}\n{}", src, err);
    }
}

/// Python's names of str methods pat names otherwise get a hint.
#[test]
fn python_str_method_names_hint_pat_ones() {
    for (py, pat) in [("strip", "trim"), ("lstrip", "trim_start"), ("rstrip", "trim_end"), ("startswith", "starts_with"), ("endswith", "ends_with")] {
        let err = check_src(&format!("def main():\n    print(\"a \".{}())\n", py)).unwrap_err();
        assert!(err.contains(&format!("has no attribute or method `{}`", py)) && err.contains(&format!("Python's `{}` is pat's `{}`", py, pat)), "{}", err);
    }
}

/// `Iterable[T]`, `Iterator[T]` and `GpuBuffer[T]` are types without a
/// constructor: a call is an error naming them, as `Iterable(xs)` is.
#[test]
fn native_types_without_constructor_are_not_called() {
    for t in ["Iterable", "Iterator", "GpuBuffer"] {
        let err = check_src(&format!("def main():\n    xs = [1, 2]\n    it = {}[int](xs)\n", t)).unwrap_err();
        assert!(err.contains(&format!("undefined name `{}`", t)), "{}", err);
    }
}

/// A generic class or enum whose field (or payload) leads back to it at
/// a larger type argument, directly or through another, would need
/// instances without end: an error at that field. A field at the same
/// argument, or a larger one that does not lead back, is fine.
#[test]
fn growing_generic_types_are_errors() {
    for (src, want) in [
        ("class Foo[T]:\n    x: Foo[list[T]]\n", "field `x` of `Foo` uses `Foo[list[T]]`"),
        ("class Foo[T]:\n    x: list[Foo[list[T]]]\n", "field `x` of `Foo` uses `Foo[list[T]]`"),
        ("class A[T]:\n    b: Option[B[T]]\n\nclass B[T]:\n    a: list[A[tuple[T, T]]]\n", "field `a` of `B` uses `A[(T, T)]`"),
        ("enum E[T]:\n    A(list[E[Option[T]]])\n    B\n", "variant `A` of `E` uses `E[Option[T]]`"),
    ] {
        let err = check_src(src).unwrap_err();
        assert!(err.contains(want) && err.contains("ever larger types"), "{}: {}", src, err);
    }
    for src in [
        "class Tree[T]:\n    value: T\n    kids: list[Tree[T]]\n",
        "class A[T]:\n    b: Option[B[T]]\n\nclass B[T]:\n    a: list[A[T]]\n",
        "class P[T]:\n    x: Q[list[T]]\n\nclass Q[T]:\n    y: T\n",
        "class S[K, V]:\n    other: Option[S[V, K]]\n",
        "enum L[T]:\n    Cons(T, L[T])\n    Nil\n",
    ] {
        assert!(check_src(src).is_ok(), "{}: {:?}", src, check_src(src));
    }
}

/// A function value (a local, a nested `def`, a call's result) takes its
/// arguments by position: a keyword is an error at the checker (every
/// mode panicked at run time).
#[test]
fn function_values_take_no_keywords() {
    let f = "def f(a: int, b: int) -> int:\n    return a + b\n\n";
    let err = check_src(&format!("{}def main():\n    var g = f\n    print(g(1, b = 2))\n", f)).unwrap_err();
    assert!(err.contains("`b=`: a function value is called with its arguments by position"), "{}", err);
    let err = check_src("def main():\n    def inner(x: int, y: int) -> int:\n        return x - y\n    print(inner(5, y = 2))\n").unwrap_err();
    assert!(err.contains("`y=`"), "{}", err);
    assert!(check_src(&format!("{}def main():\n    print(f(1, b = 2))\n", f)).is_ok());
}

/// A class whose own `eq`, `lt`, ... methods build a value of the class
/// (std.dataframe's DfExpr) has no use for the operators that give a
/// bool: each is an error naming the method, or the operator (`~`, `&`,
/// `|`), to write.
#[test]
fn expression_classes_name_the_comparison_method() {
    let class = "class E:\n    s: str\n    def eq(self, o: E) -> E:\n        return E(self.s + o.s)\n    def ne(self, o: E) -> E:\n        return E(self.s + o.s)\n    \
                 def lt(self, o: E) -> E:\n        return E(self.s + o.s)\n    def le(self, o: E) -> E:\n        return E(self.s + o.s)\n    \
                 def gt(self, o: E) -> E:\n        return E(self.s + o.s)\n    def ge(self, o: E) -> E:\n        return E(self.s + o.s)\n\n";
    for (expr, help) in [
        ("a == b", "`a.eq(b)`"),
        ("a != b", "`a.ne(b)`"),
        ("a < b", "`a.lt(b)`"),
        ("a <= b", "`a.le(b)`"),
        ("a > b", "`a.gt(b)`"),
        ("a >= b", "`a.ge(b)`"),
        ("a > 3", "`a.gt(b)`"),
        ("not a", "`~e`"),
        ("a and b", "`a & b`"),
        ("a or b", "`a | b`"),
    ] {
        let err = check_src(&format!("{}def main():\n    a = E(\"a\")\n    b = E(\"b\")\n    print({})\n", class, expr)).unwrap_err();
        assert!(err.contains("a E is an expression") && err.contains(help), "{}: {}", expr, err);
    }
    let ok = format!("{}def main():\n    a = E(\"a\")\n    print(a.gt(E(\"b\")).s)\n", class);
    assert!(check_src(&ok).is_ok(), "{:?}", check_src(&ok));
}

/// A str literal given for a char parameter, or a char literal for a str
/// one (read_csv's and read_df's separators), gets a help showing the
/// literal of the right kind.
#[test]
fn a_literal_in_the_other_quotes_shows_the_right_one() {
    let f = "def f(sep: str) -> str:\n    return sep\n\ndef g(sep: char) -> str:\n    return str(sep)\n\n";
    for (call, help) in [
        ("f('\\t')", "help: a str literal is in double quotes: `\"\\t\"`"),
        ("f(sep = ',')", "help: a str literal is in double quotes: `\",\"`"),
        ("g(\"\\t\")", "help: a char literal is in single quotes: `'\\t'`"),
        ("g(sep = \"'\")", "help: a char literal is in single quotes: `'\\''`"),
    ] {
        let err = check_src(&format!("{}def main():\n    print({})\n", f, call)).unwrap_err();
        assert!(err.contains(help), "{}: {}", call, err);
    }
    let err = check_src(&format!("{}def main():\n    print(g(\"ab\"))\n", f)).unwrap_err();
    assert!(err.contains("help: a char is one character in single quotes: `','`"), "{}", err);
}

/// `p.read_volatile(i)` and `p.write_volatile(i, v)`: in an `unsafe`
/// block, called with an int index and a value of the element's type, on
/// an element of 1, 2, 4 or 8 bytes.
#[test]
fn volatile_accesses_are_checked() {
    let src = |t: &str, block: &str, body: &str| format!("def main():\n    var p: ptr[{}] = null()\n    {}:\n        {}\n", t, block, body);
    for t in ["int", "float", "float32", "int8", "uint8", "int16", "uint16", "int32", "uint32", "int64", "uint64", "ptr[uint8]", "ptr[str]"] {
        check_src(&src(t, "unsafe", "p.write_volatile(-1, p.read_volatile(1))")).unwrap_or_else(|e| panic!("{}: {}", t, e));
    }
    let bad = [
        ("uint32", "if true", "p.read_volatile(0)", "call it inside an `unsafe` block"),
        ("uint32", "if true", "p.write_volatile(0, 1)", "call it inside an `unsafe` block"),
        ("str", "unsafe", "p.read_volatile(0)", "which a `ptr[str]` does not have"),
        ("list[int]", "unsafe", "p.read_volatile(0)", "which a `ptr[list[int]]` does not have"),
        ("float16", "unsafe", "p.read_volatile(0)", "which a `ptr[float16]` does not have"),
        ("bfloat16", "unsafe", "p.read_volatile(0)", "which a `ptr[bfloat16]` does not have"),
        ("bool", "unsafe", "p.write_volatile(0, true)", "a `bool` takes 8 bytes behind a `ptr[bool]`"),
        ("char", "unsafe", "p.read_volatile(0)", "a `char` takes 8 bytes behind a `ptr[char]`"),
        ("simd[int, 2]", "unsafe", "p.read_volatile(0)", "does not have"),
        ("uint32", "unsafe", "p.write_volatile(0, 1.5)", "expected uint32, found float"),
        ("uint8", "unsafe", "p.write_volatile(0, 256)", "does not fit uint8"),
        ("uint32", "unsafe", "p.read_volatile(\"a\")", "expected int, found str"),
        ("uint32", "unsafe", "p.read_volatile()", "`read_volatile` takes 1 argument, got 0"),
        ("uint32", "unsafe", "p.write_volatile(1)", "`write_volatile` takes 2 arguments, got 1"),
        ("uint32", "unsafe", "f = p.read_volatile", "is a method, not a value"),
    ];
    for (t, block, body, text) in bad {
        let err = check_src(&src(t, block, body)).err().unwrap_or_default();
        assert!(err.contains(text), "{} {}: {}", t, body, err);
    }
}
