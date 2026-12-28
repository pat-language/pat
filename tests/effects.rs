//! `@no_alloc` and `@no_panic` (spec/effects.md): what each construct does,
//! as the compiler judges it; the objects of the bare targets, which refer
//! to nothing of the runtime's that allocates, counts or panics; and the
//! intervals, on programs made at random.

use cranelift_object::object::{self, Object, ObjectSection, ObjectSymbol};
use patc::lir::effects::{verdict, Promise};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("pat_effects_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(c: &mut Command) -> String {
    let o = c.output().unwrap();
    let err: Vec<String> = String::from_utf8_lossy(&o.stderr).lines().filter(|l| !l.contains(": warning: ")).map(String::from).collect();
    assert!(o.status.success(), "{:?}:\n{}{}", c, String::from_utf8_lossy(&o.stdout), err.join("\n"));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// The two answers for each function of a program: for `@no_alloc`, for
/// `@no_panic`; an empty text where it keeps the promise.
fn judge(file: &PathBuf, functions: &[String]) -> Vec<(String, String)> {
    // (the names of a program's files are the process's)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let program = patc::modules::load_program_auto(file, &|_| None).unwrap_or_else(|e| panic!("{}", e));
    let hir = patc::modules::link(&program).unwrap_or_else(|e| panic!("{}", e));
    let hir = patc::codegen::with_runtime_library(&hir).unwrap();
    let (m, trusted) = patc::codegen::judged_lir(&hir).unwrap_or_else(|e| panic!("{}: {}", file.display(), e));
    let answer = |f: &String, p| {
        let i = m.funcs.iter().position(|x| x.notes.label == *f).unwrap_or_else(|| panic!("no {}", f));
        // the reason, then the program's own functions on the way
        verdict(&m, i, p, &trusted).err().map_or(String::new(), |r| {
            let (_, text) = r.message.split_once("`, but ").unwrap();
            let (why, path) = text.rsplit_once(&format!(": `{}` (", f)).unwrap_or_else(|| panic!("{}", r.message));
            let file = file.file_name().unwrap().to_str().unwrap();
            let own = path.split(" -> ").skip(1).filter(|s| s.contains(file)).map(|s| s.split(" (").next().unwrap());
            std::iter::once(why).chain(own).collect::<Vec<_>>().join(" -> ")
        })
    };
    functions.iter().map(|f| (answer(f, Promise::NoAlloc), answer(f, Promise::NoPanic))).collect()
}

const HEAD: &str = r#""""Functions to judge."""

from std.math import sin, sqrt
from std.ptr import alloc, ptr_at, ptr_of, static_alloc

TABLE: list[int] = [1, 2, 3, 4]
TEXT = "text"
REGION: ptr[uint8] = static_alloc(64)
N = 10
var count = 0
var words = ["a", "b"]
var late = len(words)

@copy
class Point:
    """A point.

    x: its x.
    y: its y.
    """
    x: int
    y: int

    def sum(self) -> int:
        """x + y, wrapped.

        returns: the sum.
        """
        return self.x.wrapping_add(self.y)

class Ring:
    """A ring.

    head: the next place.
    buf: the places.
    """
    head: int
    buf: list[int]

    def bump(var self, by: int) -> none:
        """Move the head.

        by: how far.
        """
        self.head = self.head.wrapping_add(by)

class Closing:
    """A value with a destructor."""

    def drop(own self) -> none:
        """The destructor."""
        pass

class Money:
    """An amount.

    cents: the cents.
    """
    cents: int

    @trait(Eq)
    operator ==(self, other: Money) -> bool:
        """The same amount.

        other: the other.
        returns: whether it is.
        """
        return self.cents == other.cents

def halt() -> Never:
    """Wait for ever."""
    while true:
        pass

trait Area:
    """What has an area."""
    def area(self) -> int

class Square:
    """A square.

    side: its side.
    """
    side: int

    @trait(Area)
    def area(self) -> int:
        """The area.

        returns: the area.
        """
        return self.side.wrapping_mul(self.side)

extern "C":
    fn getpid() -> int32
    fn abort() -> Never

def next_of(n: int) -> int:
    """The next integer.

    n: an integer.
    returns: the next.
    """
    return n + 1

def pick[T](xs: list[T], i: int) -> ref T:
    """An element.

    xs: the list.
    i: its index.
    returns: the element.
    """
    return xs[i]

def area_of[S: Area](s: S) -> int:
    """The area of any shape.

    s: the shape.
    returns: its area.
    """
    return s.area()

def even(n: int) -> bool:
    """Mutual recursion.

    n: an integer.
    returns: whether it is even.
    """
    if n <= 0:
        return true
    return odd(n - 1)

def odd(n: int) -> bool:
    """Mutual recursion.

    n: an integer.
    returns: whether it is odd.
    """
    if n <= 0:
        return false
    return even(n - 1)

def small(n: int) -> int throws ValueError:
    """An error for a large integer.

    n: an integer.
    returns: it.
    throws ValueError: when it is above 3.
    """
    if n > 3:
        raise ValueError("large")
    return n
"#;

const DOC: &str = r#"    """One construct.

    a: an int.
    b: an int.
    x: a byte.
    u: a word.
    s: a text.
    xs: a list.
    r: an object.
    k: a float.
    p: a copy type.
    q: a pointer.
    c: a char.
    w: an amount.
    f: a function.
    returns: a number.
    """
"#;

/// A construct: its name, the function's body, and what `@no_alloc` and
/// `@no_panic` say of it (`judge`).
const CASES: &[(&str, &str, &str, &str)] = &[
    ("const", "return 1+2", "", ""),
    ("add", "return a + 1", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("mask", "return 8 + a % 256", "", ""),
    ("u8", "return int(x) + 1", "", ""),
    ("u8add", "return int(x + 1)", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("u8conv", "return int(uint8(a & 0xff))", "", ""),
    ("u8wrap", "return int(uint8.wrapping(a)) + 1", "", ""),
    ("u64wrap", "return int(uint64.wrapping(a & 7)) + int.wrapping(u >> 1)", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("wrap_fits", "return int(uint64.wrapping(a & 7)) + int(int8.wrapping(b & 3))", "", ""),
    ("swap", "return a.swap_bytes()", "", ""),
    ("swap_x", "return int(x.swap_bytes()) + 1", "", ""),
    ("swap_range", "return (a & 1).swap_bytes() + 1", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("ptr_of", "unsafe:\n        return ptr_of(TABLE)[2] + int(ptr_of(TEXT)[0])", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("ptr_of_text", "unsafe:\n        return int(ptr_of(TEXT)[0]) + 1", "", ""),
    ("ptr_u64", "unsafe:\n        p2: ptr[int] = ptr_at(u)\n        return p2.read_volatile(0)", "", ""),
    ("u8bad", "return int(uint8(a))", "", "`uint8(...)` can overflow: its argument is not known to fit"),
    ("guard", "if a < 100:\n        return a + 1\n    return 0", "", ""),
    ("guard2", "if a > 0 and a < 100:\n        return a * a\n    return 0", "", ""),
    ("chain", "if 0 <= a < 4:\n        return TABLE[a]\n    return 0", "", ""),
    ("oror", "if a < 0 or a >= 4:\n        return 0\n    return TABLE[a]", "", ""),
    ("notg", "if not (a >= 0 and a < 4):\n        return 0\n    return TABLE[a]", "", ""),
    ("neg", "return -a", "", "the negation can overflow"),
    ("div", "return a // b", "", "the divisor of `//` is not known to be positive"),
    ("div2", "return a // 4", "", ""),
    ("divg", "if b > 0:\n        return a // b\n    return 0", "", ""),
    ("fdiv", "return int(a / b)", "", "the divisor of `/` is not known to be positive"),
    ("shl", "return a << b", "", "the count of `<<` is not known to be within the width"),
    ("shl2", "return a << 3", "", ""),
    ("shr", "return a >> (b & 63)", "", ""),
    ("rng", "var t = 0\n    for i in range(4):\n        t = t.wrapping_add(TABLE[i])\n    return t", "", ""),
    ("rngn", "var t = 0\n    for i in range(a):\n        t = t.wrapping_add(i * 2)\n    return t", "", "`*` can overflow (`a.wrapping_mul(b)` wraps, `a.checked_mul(b)` gives an Option)"),
    ("rngstep", "var t = 0\n    for i in range(0, 10, b):\n        t = t.wrapping_add(i)\n    return t", "", "the step of `range` is not known to be other than zero"),
    ("while", "var i = 0\n    while i < 10:\n        i += 1\n    return i", "", ""),
    ("whilebad", "var i = 0\n    while a > i:\n        i += 1\n    return i", "", ""),
    ("count", "var n = 0\n    for i in range(10):\n        n += 1\n    return n", "", "`+=` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("mod", "var j = 0\n    for i in range(100):\n        j = (j + 1) % 8\n    return j", "", ""),
    ("list", "return xs[0]", "", "`panic(\"IndexError: list index out of bounds\")` can be reached"),
    ("len", "return len(xs)", "", ""),
    ("append", "xs2 = [1, 2]\n    return len(xs2)", "this call allocates memory (the runtime's `pat_box_new`)", "this call allocates memory (the runtime's `pat_box_new`), which can fail"),
    ("iter", "var t = 0\n    for v in xs:\n        t = t.wrapping_add(v)\n    return t", "", "`panic(\"IndexError: list index out of bounds\")` can be reached"),
    ("strlen", "return len(s)", "", ""),
    ("streq", "if s == \"abc\":\n        return 1\n    return 0", "this call releases a value, which changes its reference count and may free it", "this call releases a value, whose `drop` may panic"),
    ("fstr", "return len(f\"{a}\")", "`alloc(...)` allocates memory (the runtime's `calloc`)", "`alloc(...)` allocates memory (the runtime's `calloc`), which can fail"),
    ("print", "print(a)\n    return 0", "`alloc(...)` allocates memory (the runtime's `calloc`)", "`alloc(...)` allocates memory (the runtime's `calloc`), which can fail"),
    ("str", "t = \"abc\"\n    return 0", "this `return` releases a value, which changes its reference count and may free it", "this `return` releases a value, whose `drop` may panic"),
    ("table_iter", "var t = 0\n    for v in TABLE:\n        t = t.wrapping_add(v)\n    return t", "", ""),
    ("table_twice", "var t = 0\n    for v in TABLE:\n        t = t.wrapping_add(v)\n    for v in TABLE:\n        t = t ^ v\n    for i in range(4):\n        t = t ^ TABLE[i]\n    return t", "", ""),
    ("rng_nested", "var t = 0\n    for i in range(4):\n        for j in range(2):\n            t = t ^ TABLE[(i + j) % 4]\n    for i in range(3, -1, -1):\n        for v in TABLE:\n            t = t ^ v ^ TABLE[i]\n    return t", "", ""),
    ("rng_after", "var t = 0\n    for i in range(4):\n        t = t ^ i\n    for i in range(5):\n        t = t ^ TABLE[i]\n    return t", "", "this call can panic (IndexError: list index out of bounds)"),
    ("nest_three", "var t = 0\n    for i in range(4):\n        for j in range(2):\n            for m in range(3):\n                t = (i + j + m) % 7\n    return t", "", ""),
    ("nest_while", "var t = 0\n    var i = 0\n    while i < 4:\n        var j = 0\n        while j < 3:\n            t = i + j\n            j += 1\n        i += 1\n    return t", "", ""),
    ("nest_changed", "var t = 0\n    for i in range(4):\n        for j in range(2):\n            t = t + 1\n    return t", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("nest_carried", "var t = 0\n    var n = 0\n    for i in range(9):\n        for j in range(2):\n            t = n + 1\n        n = a\n    return t", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("nest_swap", "var t = 0\n    var n = 1\n    for i in range(9):\n        var was = n\n        n = a\n        for j in range(2):\n            t = was + 1\n    return t", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("nest_inner", "var n = 0\n    for i in range(9):\n        while n < 5:\n            n += 1\n        n += 1\n    return n", "", "`+=` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("helper", "return next_of(a)", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option) -> `next_of`"),
    ("generic", "return pick(xs, a)", "", "`panic(\"IndexError: list index out of bounds\")` can be reached -> `pick__int`"),
    ("rec", "if even(a & 7):\n        return 1\n    return 0", "", ""),
    ("field", "return r.head", "", ""),
    ("fieldl", "return r.buf[0]", "", "`panic(\"IndexError: list index out of bounds\")` can be reached"),
    ("push", "r2 = r\n    return 0", "this statement changes a reference count", "this `return` releases a value, whose `drop` may panic"),
    ("copy", "return p.x", "", ""),
    ("copysum", "return p.sum()", "", ""),
    ("mk", "z = Point(a, b)\n    return z.sum()", "", ""),
    ("tuple", "(m, n) = (a, b)\n    return m.wrapping_add(n)", "", ""),
    ("opt", "return a.checked_add(b).unwrap_or(0)", "", ""),
    ("optm", "match a.checked_add(b):\n        case Some(v):\n            return v\n        case None:\n            return 0", "", ""),
    ("unwrap", "return a.checked_add(b).unwrap()", "", "`.unwrap(...)` can panic"),
    ("catch", "try:\n        return small(a)\n    except ValueError:\n        return 0", "`ValueError(...)` raises an error, which is allocated -> `__try1` -> `small`", "`ValueError(...)` raises an error, which is allocated -> `__try1` -> `small`"),
    ("assert", "assert a > 0\n    return 0", "", "`assert` can panic"),
    ("panic", "panic(\"no\")", "", "`panic(\"no\")` can be reached"),
    ("lambda", "h = lambda z: z\n    return h(a)", "a function value allocates memory (the runtime's `pat_closure_new`)", "a function value allocates memory (the runtime's `pat_closure_new`), which can fail"),
    ("ext", "unsafe:\n        return int(getpid())", "", ""),
    ("ptr", "unsafe:\n        return q[a]", "", ""),
    ("vol", "unsafe:\n        q.write_volatile(0, 1)\n        return q.read_volatile(1)", "", ""),
    ("alloc", "unsafe:\n        z: ptr[int] = alloc(4)\n        z.free()\n    return 0", "`alloc(...)` allocates memory (the runtime's `calloc`)", "`alloc(...)` allocates memory (the runtime's `calloc`), which can fail"),
    ("region", "unsafe:\n        REGION[3] = 4\n        return int(REGION[a % 64])", "", ""),
    ("glob", "count = count.wrapping_add(N)\n    return count", "", ""),
    ("sqrt", "return 0 if sqrt(k) > 1.0 else 1", "", ""),
    ("sin", "return 0 if sin(k) > 1.0 else 1", "", ""),
    ("fl", "return int(k)", "", "`int(...)` can overflow: a float may be outside the integers"),
    ("flm", "z = k * 2.0 + 1.0\n    return 0 if z / k > 3.0 else 1", "", ""),
    ("char", "return int(c) + 1", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("minmax", "return min(max(a, 0), 3) + 1", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("absx", "return abs(a)", "", "the negation can overflow"),
    ("pow", "return a ** 2", "", "`**` can overflow"),
    ("cond", "return a + 1 if a < 5 else 0", "", ""),
    ("tern", "i = a if a < 4 else 3\n    return i + 1", "", ""),
    ("u64", "return int(u & 0xffff) + 1", "", ""),
    ("u64b", "return int(u >> 1)", "", ""),
    ("u64c", "return int(u)", "", "`int(...)` can overflow: its argument is not known to fit"),
    ("bits", "return ((a >> 4) & 15) * 1000", "", ""),
    ("xor", "return ((a & 7) ^ 5) + 1", "", ""),
    ("neq", "if x != 0:\n        return int(x - 1)\n    return 0", "", ""),
    ("lensub", "return TABLE[len(TABLE) - 1]", "", ""),
    ("tneg", "return TABLE[-1]", "", ""),
    ("early", "if a > 1000:\n        return 0\n    if a < -1000:\n        return 0\n    return a * a + 1", "", ""),
    ("nested", "if a >= 0:\n        if a < 4:\n            return TABLE[a]\n    return 0", "", ""),
    ("break", "var i = 0\n    while true:\n        if i >= 10:\n            break\n        i += 1\n    return i", "", ""),
    ("minlen", "if a < len(xs):\n        return a + 1\n    return 0", "", ""),
    ("eq", "if a == 3:\n        return a + 1\n    return 0", "", ""),
    ("f32", "return 0 if float32(k) * float32(2.0) > float32(1.0) else 1", "", ""),
    ("strc", "for ch in s:\n        return int(ch)\n    return 0", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("dict", "d = {1: 2}\n    return d[1]", "this call allocates memory (the runtime's `pat_box_new`)", "this call allocates memory (the runtime's `pat_box_new`), which can fail"),
    ("set", "count = 4\n    return count", "", ""),
    ("rebindp", "var n = a % 10\n    n = n * 100\n    n = n + 5\n    return n", "", ""),
    ("matchi", "match a:\n        case 1:\n            return a + 1\n        case _:\n            return 0", "", ""),
    ("inop", "return 1 if a in [1, 2, 3] else 0", "this call allocates memory (the runtime's `pat_box_new`)", "this call allocates memory (the runtime's `pat_box_new`), which can fail"),
    ("late", "return late", "", "the module variable `late` may be read before it has its value (a number or a pointer declared with a constant always has it)"),
    ("call_value", "return f(a)", "it calls a function value, whose code is not known here", "it calls a function value, whose code is not known here"),
    ("generic_static", "return area_of(Square(a))", "`Square(...)` allocates memory (the runtime's `pat_class_new`)", "`Square(...)` allocates memory (the runtime's `pat_class_new`), which can fail"),
    ("eq_method", "if w == w:\n        return 1\n    return 0", "", ""),
    ("method_var", "r.bump(a)\n    return r.head", "", ""),
    ("owned", "z = Closing()\n    return 0", "`Closing(...)` allocates memory (the runtime's `pat_class_new`)", "`Closing(...)` allocates memory (the runtime's `pat_class_new`), which can fail"),
    ("append_to", "xs.append(a)\n    return 0", "`.resize(...)` allocates memory (the runtime's `pat_ptr_realloc`)", "`.resize(...)` allocates memory (the runtime's `pat_ptr_realloc`), which can fail"),
    ("setitem", "xs[0] = a\n    return 0", "this call releases a value, which changes its reference count and may free it", "`panic(\"IndexError: list index out of bounds\")` can be reached"),
    ("realloc", "unsafe:\n        var z: ptr[int] = null()\n        z = z.resize(8)\n    return 0", "`.resize(...)` allocates memory (the runtime's `pat_ptr_realloc`)", "`.resize(...)` allocates memory (the runtime's `pat_ptr_realloc`), which can fail"),
    ("free", "unsafe:\n        q.free()\n    return 0", "`.free(...)` frees memory", ""),
    ("panic_f", "if a > 3:\n        panic(f\"bad {a}\")\n    return 0", "`alloc(...)` allocates memory (the runtime's `calloc`)", "`alloc(...)` allocates memory (the runtime's `calloc`), which can fail"),
    ("mod_neg", "return a % -4", "", ""),
    ("fields", "r.head = a\n    return r.head", "", ""),
    ("narrow_global", "if count < 4:\n        return count + 1\n    return 0", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option)"),
    ("narrow_copy", "n = count\n    if n < 4:\n        return n + 1\n    return 0", "", ""),
    ("two", "if a < b:\n        return b - a\n    return 0", "", "`-` can overflow (`a.wrapping_sub(b)` wraps, `a.checked_sub(b)` gives an Option)"),
    ("two_ok", "if 0 <= a and a < b:\n        return b - a\n    return 0", "", ""),
    ("words", "return len(words)", "`words` changes a reference count", "the module variable `words` may be read before it has its value (a number or a pointer declared with a constant always has it)"),
    ("xs_guard", "if 0 <= a and a < len(xs):\n        return xs[a]\n    return 0", "", "`panic(\"IndexError: list index out of bounds\")` can be reached"),
    ("slice", "return len(xs[1:])", "this call allocates memory (the runtime's `pat_box_new`)", "this call allocates memory (the runtime's `pat_box_new`), which can fail"),
    ("concat", "return len(s + \"x\")", "this call allocates memory (the runtime's `pat_box_new`)", "this call allocates memory (the runtime's `pat_box_new`), which can fail"),
    ("int32", "return int(int32(a % 1000) * int32(1000))", "", ""),
    ("int32_bad", "return int(int32(a % 1000000) * int32(1000000))", "", "`*` can overflow (`a.wrapping_mul(b)` wraps, `a.checked_mul(b)` gives an Option)"),
    ("wide", "return int(u % 100) - 1", "", ""),
    ("u_sub", "return int(u - 1)", "", "`-` can overflow (`a.wrapping_sub(b)` wraps, `a.checked_sub(b)` gives an Option)"),
    ("shift_big", "return 1 << 70", "", "the count of `<<` is not known to be within the width"),
    ("step", "var t = 0\n    for i in range(10, 0, -2):\n        t = t.wrapping_add(TABLE[i % 4])\n    return t", "", ""),
    ("down", "var i = 10\n    while i > 0:\n        i -= 1\n    return i", "", ""),
    ("ring", "if count.wrapping_sub(a) < 64:\n        unsafe:\n            REGION[count % 64] = x\n        count = count.wrapping_add(1)\n    return 0", "", ""),
    ("scale", "return a // 256 + 1 + (a >> 8)", "", ""),
    ("bit_or", "return ((a & 7) | (b & 8)) + 1", "", ""),
    ("offset", "unsafe:\n        return q.offset(a & 7)[0]", "", ""),
    ("assert_proved", "if a > 0:\n        assert a > 0\n    return 0", "", ""),
    ("some_unwrap", "v = a.checked_add(b)\n    if v.is_some():\n        return v.unwrap()\n    return 0", "`.unwrap(...)` changes a reference count", "`.unwrap(...)` can panic"),
    ("for_continue", "var t = 0\n    for i in range(9):\n        if i > 3:\n            continue\n        t = TABLE[i]\n    return t", "", ""),
    ("range_vars", "var t = 0\n    for i in range(a, b):\n        t = t.wrapping_add(i + 1)\n    return t", "", ""),
    ("argument", "return next_of(a & 7)", "", "`+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option) -> `next_of`"),
    ("wrap_neg", "return a.wrapping_neg()", "", ""),
    ("text_index", "return int(s[0])", "", "`panic(\"IndexError: string index out of bounds\")` can be reached"),
    ("dict_get", "return 0 if (a, b) == (b, a) else 1", "this expression allocates memory (the runtime's `pat_box_int`)", "this expression allocates memory (the runtime's `pat_box_int`), which can fail"),
    ("reset", "for i in range(100):\n        if count == 5:\n            count = 0\n    return count", "", ""),
    ("while_two", "var i = 0\n    var j = 100\n    while i < j:\n        i += 1\n        j -= 1\n    return i", "", ""),
    ("late_check", "var n = b\n    if n > 100:\n        n = 100\n    if n < 0:\n        n = 0\n    return n + 1", "", ""),
    ("in_table", "return 1 if a in TABLE else 0", "`TABLE` changes a reference count", "the module variable `TABLE` may be read before it has its value (a number or a pointer declared with a constant always has it)"),
    ("total", "return sum(xs)", "this call changes a reference count", "this call allocates memory (the runtime's `pat_iter_next`), which can fail"),
    ("sort", "xs.sort()\n    return 0", "`alloc(...)` allocates memory (the runtime's `calloc`)", "`alloc(...)` allocates memory (the runtime's `calloc`), which can fail"),
    ("no_case", "if a > 3:\n        panic(\"RuntimeError: non-exhaustive match\")\n    return 0", "", "`panic(\"RuntimeError: non-exhaustive match\")` can be reached"),
    ("never", "if a > 0:\n        return 1\n    halt()", "", ""),
    ("never_branch", "n = a if a > 0 else halt()\n    return n - 1", "", ""),
    ("never_c", "if a > 0:\n        return 1\n    unsafe:\n        abort()", "", ""),
    ("exit", "exit(3)\n    return 0", "`exit(...)` ends the program", "`exit(...)` ends the program"),
];

fn program(cases: &[(&str, &str, &str, &str)]) -> String {
    let mut text = HEAD.to_string();
    for (name, body, ..) in cases {
        let _ = write!(text, "\ndef c_{}(a: int, b: int, x: uint8, u: uint64, s: str, xs: var list[int], r: var Ring, k: float, p: Point, q: ptr[int], c: char, w: Money, f: fn(int) -> int) -> int:\n{}    {}\n", name, DOC, body);
    }
    text + "\ndef main():\n    \"\"\"Nothing.\"\"\"\n    pass\n"
}

#[test]
fn each_construct_has_its_answer() {
    let dir = Dir::new("cases");
    let file = dir.write("cases.pat", &program(CASES));
    let names: Vec<String> = CASES.iter().map(|c| format!("c_{}", c.0)).collect();
    let mut wrong = String::new();
    for ((name, _, alloc, panic), (a, p)) in CASES.iter().zip(judge(&file, &names)) {
        for (which, want, got) in [("no_alloc", alloc, a), ("no_panic", panic, p)] {
            if *want != got {
                let _ = writeln!(wrong, "{} @{}:\n  want {}\n  got  {}", name, which, want, got);
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong);
}

/// A small generator of pat functions over integers, always the same ones.
struct Random {
    state: u64,
    /// the variables in reach: (name, type)
    vars: Vec<(String, usize)>,
    made: usize,
}

const TYPES: [(&str, i128, i128); 5] = [("int", i64::MIN as i128, i64::MAX as i128), ("uint8", 0, 255), ("uint64", 0, u64::MAX as i128), ("int32", i32::MIN as i128, i32::MAX as i128), ("int8", -128, 127)];

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.state >> 33) as usize) % n
    }

    fn constant(&mut self, t: usize) -> String {
        let (name, lo, hi) = TYPES[t];
        let all = [0, 1, 2, 3, 4, 7, 8, 10, 63, 64, 100, 127, 128, 255, 256, 1000, 65535, i32::MAX as i128, 1 << 31, 1 << 62, hi, hi - 1, -1, -2, -3, -8, -128, -1000, lo + 1];
        loop {
            // (the small ones more often)
            let k = if self.below(3) > 0 { self.below(16) } else { self.below(all.len()) };
            let x = all[k];
            if (lo..=hi).contains(&x) {
                let text = if x < 0 { format!("({})", x) } else { x.to_string() };
                return if t == 0 { text } else { format!("{}({})", name, text) };
            }
        }
    }

    fn var(&mut self, t: usize) -> Option<String> {
        let of: Vec<String> = self.vars.iter().filter(|v| v.1 == t).map(|v| v.0.clone()).collect();
        if of.is_empty() { None } else { Some(of[self.below(of.len())].clone()) }
    }

    fn expr(&mut self, t: usize, depth: usize) -> String {
        if depth == 0 || self.below(5) == 0 {
            return if self.below(4) > 0 { self.var(t) } else { None }.unwrap_or_else(|| self.constant(t));
        }
        let a = self.expr(t, depth - 1);
        match self.below(18) {
            0 | 1 => format!("({} % {})", a, self.constant(t)),
            2 | 3 => format!("({} & {})", a, self.constant(t)),
            4 => format!("({} >> {})", a, self.below(9)),
            5 => format!("({} << {})", a, self.below(9)),
            6 => format!("({} // {})", a, self.constant(t)),
            7 => format!("({} | {})", a, self.constant(t)),
            8 => format!("({} ^ {})", a, self.constant(t)),
            9 => format!("({} if {} else {})", a, self.cond(depth - 1), self.expr(t, depth - 1)),
            10 => {
                // a conversion that may not fit
                let from = self.below(TYPES.len());
                let x = self.expr(from, depth - 1);
                // (a literal is converted by the checker, which refuses it)
                if x.contains(|c: char| c.is_ascii_lowercase()) { format!("{}({})", TYPES[t].0, x) } else { a }
            }
            11 => format!("({} * {})", a, self.constant(t)),
            12 => format!("({} - {})", a, self.expr(t, depth - 1)),
            13 if t == 0 => format!("TABLE[{}]", a),
            14 if TYPES[t].1 < 0 => format!("(-{})", a),
            15 => format!("({}).swap_bytes()", a),
            16 => {
                let from = self.below(TYPES.len());
                format!("{}.wrapping({})", TYPES[t].0, self.expr(from, depth - 1))
            }
            _ => format!("({} + {})", a, self.expr(t, depth - 1)),
        }
    }

    fn cond(&mut self, depth: usize) -> String {
        if depth > 0 && self.below(3) == 0 {
            let (a, b) = (self.cond(depth - 1), self.cond(depth - 1));
            return match self.below(3) {
                0 => format!("({} and {})", a, b),
                1 => format!("({} or {})", a, b),
                _ => format!("(not {})", a),
            };
        }
        let t = self.below(TYPES.len());
        let a = self.var(t).unwrap_or_else(|| self.constant(t));
        let b = if self.below(4) == 0 { self.expr(t, depth.min(1)) } else { self.constant(t) };
        let op = ["<", "<=", ">", ">=", "==", "!="][self.below(6)];
        if self.below(6) == 0 { format!("({} <= {} < {})", self.constant(t), a, b) } else { format!("({} {} {})", a, op, b) }
    }

    fn block(&mut self, out: &mut String, indent: usize, depth: usize, in_loop: bool) {
        let kept = self.vars.len();
        let pad = "    ".repeat(indent);
        for _ in 0..1 + self.below(3) {
            let t = self.below(TYPES.len());
            // (a loop's own variable is not assigned)
            let assigned: Vec<(String, usize)> = self.vars.iter().filter(|v| v.0.starts_with('v')).cloned().collect();
            match self.below(9) {
                0..=2 => {
                    self.made += 1;
                    let (name, value) = (format!("v{}", self.made), self.expr(t, 2));
                    let _ = writeln!(out, "{}var {}: {} = {}", pad, name, TYPES[t].0, value);
                    self.vars.push((name, t));
                }
                3 | 4 if !assigned.is_empty() => {
                    let (n, t) = assigned[self.below(assigned.len())].clone();
                    let op = ["=", "=", "+=", "-="][self.below(4)];
                    let _ = writeln!(out, "{}{} {} {}", pad, n, op, self.expr(t, 2));
                }
                5 | 6 if depth > 0 => {
                    let _ = writeln!(out, "{}if {}:", pad, self.cond(2));
                    self.block(out, indent + 1, depth - 1, in_loop);
                    if self.below(2) == 0 {
                        let _ = writeln!(out, "{}else:", pad);
                        self.block(out, indent + 1, depth - 1, in_loop);
                    }
                }
                7 if depth > 0 => {
                    self.made += 1;
                    let i = format!("i{}", self.made);
                    let (from, to, step) = (self.below(20) as i64 - 9, self.below(20) as i64 - 9, [1, 2, 3, -1, -2][self.below(5)]);
                    let _ = writeln!(out, "{}for {} in range({}, {}, {}):", pad, i, from, to, step);
                    self.vars.push((i, 0));
                    self.block(out, indent + 1, depth - 1, true);
                    self.vars.pop();
                }
                8 if depth > 0 => {
                    // a loop that ends: its counter is its own
                    self.made += 1;
                    let i = format!("w{}", self.made);
                    let _ = writeln!(out, "{}var {} = 0\n{}while {} < {}:\n{}    {} += 1", pad, i, pad, i, 1 + self.below(12), pad, i);
                    self.vars.push((i, 0));
                    self.block(out, indent + 1, depth - 1, true);
                    self.vars.pop();
                }
                _ if in_loop && self.below(3) == 0 => {
                    let _ = writeln!(out, "{}if {}:\n{}    {}", pad, self.cond(1), pad, ["break", "continue"][self.below(2)]);
                }
                _ => {
                    let _ = writeln!(out, "{}if {}:\n{}    return {}", pad, self.cond(2), pad, self.expr(0, 1));
                }
            }
        }
        self.vars.truncate(kept);
    }
}

/// Functions made at random: one that is accepted for `@no_panic` panics
/// for no argument, and gives the same results with its checks left out.
#[test]
fn an_accepted_function_does_not_panic() {
    let rounds: usize = std::env::var("PAT_EFFECTS_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    let first: usize = std::env::var("PAT_EFFECTS_FIRST").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    let dir = Dir::new("random");
    for round in first..first + rounds {
        let mut r = Random { state: round as u64 * 7919, vars: Vec::new(), made: 0 };
        let mut functions = Vec::new();
        for k in 0..if rounds > 1 { 400 } else { 100 } {
            r.vars = vec![("a".to_string(), 0), ("b".to_string(), 0), ("x".to_string(), 1), ("u".to_string(), 2), ("d".to_string(), 3), ("e".to_string(), 4)];
            let mut body = String::new();
            r.block(&mut body, 1, 3, false);
            let result = r.expr(0, 1);
            functions.push(format!("def r_{}(a: int, b: int, x: uint8, u: uint64, d: int32, e: int8) -> int:\n    \"\"\"Random.\"\"\"\n{}    return {}\n", k, body, result));
        }
        let head = "\"\"\"Random functions.\"\"\"\n\nTABLE: list[int] = [3, -1, 4, 1, -5, 9, 2, 6]\n\n";
        let file = dir.write("all.pat", &format!("{}{}\ndef main():\n    \"\"\"Nothing.\"\"\"\n    pass\n", head, functions.join("\n")));
        let start = std::time::Instant::now();
        let names: Vec<String> = (0..functions.len()).map(|k| format!("r_{}", k)).collect();
        let accepted: Vec<usize> = judge(&file, &names).iter().enumerate().filter(|(_, (_, p))| p.is_empty()).map(|(k, _)| k).collect();
        assert!(accepted.len() * 10 > functions.len(), "{} accepted", accepted.len());
        let judged = start.elapsed();
        let mut main = "\ndef main():\n    \"\"\"Every function on the limits of its types.\"\"\"\n    ints: list[int] = [0, 1, -1, 2, 3, 5, -7, 8, 63, 64, 100, 127, -128, 255, 256, -1000, 65535, 2147483647, -2147483648, 4611686018427387904, 9223372036854775807, -9223372036854775807 - 1]\n    bytes: list[uint8] = [0, 1, 7, 127, 128, 255]\n    words: list[uint64] = [0, 1, 100, 4294967296, 18446744073709551615]\n    halves: list[int32] = [0, 1, -1, 1000, -1000, 2147483647, -2147483648]\n    small: list[int8] = [0, 1, -1, 7, 127, -128]\n    var n = 0\n    var sum = 0\n".to_string();
        for k in &accepted {
            let _ = write!(main, "    sum = 0\n    for a in ints:\n        for b in ints:\n            n += 1\n            sum = sum.wrapping_mul(31).wrapping_add(r_{}(a, b, bytes[n % 6], words[n % 5], halves[n % 7], small[n * 5 % 6]))\n    print({}, sum)\n", k, k);
        }
        let mut results = Vec::new();
        for (mark, flags) in [("", &[][..]), ("@no_alloc\n@no_panic\n", &[]), ("@no_alloc\n@no_panic\n", &["--release"])] {
            let text: String = accepted.iter().map(|k| format!("{}{}\n", mark, functions[*k])).collect();
            let file = dir.write(if mark.is_empty() { "plain.pat" } else { "marked.pat" }, &format!("{}{}{}", head, text, main));
            let bin = file.with_extension("bin");
            run(Command::new(env!("CARGO_BIN_EXE_patc")).arg(&file).args(flags).arg("-o").arg(&bin));
            let o = Command::new(&bin).output().unwrap();
            if !o.status.success() {
                let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                let next = accepted[out.lines().count()];
                panic!("round {}: {}{}", round, err, functions[next]);
            }
            results.push(String::from_utf8_lossy(&o.stdout).into_owned());
        }
        assert!(results[0] == results[1] && results[0] == results[2], "round {}: the checks left out change a result", round);
        // the other lowering keeps the promises too
        for target in ["aarch64-none", "x86_64-none"] {
            run(Command::new(env!("CARGO_BIN_EXE_patc")).args(["--target", target]).arg(dir.0.join("marked.pat")).arg("-o").arg(dir.0.join("marked.o")));
        }
        if rounds > 1 {
            println!("round {}: {} accepted of {}, judged in {:?}, all in {:?}", round, accepted.len(), functions.len(), judged, start.elapsed());
        }
    }
}

/// The constructs that both decorators accept, as exported functions of the
/// arguments C has: in the objects of the bare targets, what each one
/// reaches is code and data of the program's, the functions it declares,
/// and the mathematical functions.
#[test]
fn the_objects_refer_to_nothing_that_allocates_counts_or_panics() {
    let dir = Dir::new("objects");
    let c_has = |body: &str| body.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').all(|w| !["s", "xs", "r", "p", "c", "w", "f", "h"].contains(&w));
    let cases: Vec<&(&str, &str, &str, &str)> = CASES.iter().filter(|c| c.2.is_empty() && c.3.is_empty() && c_has(c.1)).collect();
    assert!(cases.len() > 50, "{}", cases.len());
    let mut text = HEAD.replace("var words = [\"a\", \"b\"]\nvar late = len(words)\n", "");
    for (name, body, ..) in &cases {
        let _ = write!(text, "\n@no_alloc\n@no_panic\nexport def c_{}(a: int, b: int, x: uint8, u: uint64, k: float, q: ptr[int]) -> int:\n    \"\"\"One construct.\"\"\"\n    {}\n", name, body);
    }
    let file = dir.write("objects.pat", &text);
    for target in ["aarch64-none", "x86_64-none"] {
        let object = dir.0.join("objects.o");
        run(Command::new(env!("CARGO_BIN_EXE_patc")).args(["--target", target]).arg(&file).arg("-o").arg(&object));
        let bytes = std::fs::read(&object).unwrap();
        let f = object::File::parse(&*bytes).unwrap();
        for (name, ..) in &cases {
            // the sections from the function's own on
            let (mut seen, mut left, mut outside) = (BTreeSet::new(), vec![format!(".text.c_{}", name)], BTreeSet::new());
            while let Some(n) = left.pop() {
                if !seen.insert(n.clone()) {
                    continue;
                }
                let s = f.section_by_name(&n).unwrap_or_else(|| panic!("{}: no {}", target, n));
                for (_, r) in s.relocations() {
                    let object::RelocationTarget::Symbol(i) = r.target() else { continue };
                    let symbol = f.symbol_by_index(i).unwrap();
                    match symbol.section_index() {
                        Some(i) => left.push(f.section_by_index(i).unwrap().name().unwrap().to_string()),
                        None => {
                            outside.insert(symbol.name().unwrap().to_string());
                        }
                    }
                }
            }
            let allowed = ["abort", "getpid", "cr_sin"];
            let not: Vec<&String> = outside.iter().filter(|n| !allowed.contains(&n.as_str())).collect();
            assert!(not.is_empty(), "{}: c_{} refers to {:?}", target, name, not);
            assert!(!seen.iter().any(|n| n.contains("pat_ptr_dbg")), "{}: c_{} looks at PAT_DEBUG_PTR's flag", target, name);
        }
    }
}

const TIMER: &str = r#""""A deadline."""

var deadline = 0

def timer_next(period: int) -> int:
    """Move the deadline.

    period: by how much.
    returns: the new one.
    """
    deadline = ADD
    return deadline
"#;

const HANDLER: &str = r#""""An interrupt handler, called as the device would."""

from std.ptr import static_alloc
from timer import timer_next

SIZE = 8
RING: ptr[uint32] = static_alloc(SIZE)
var head = 0
var tail = 0
var lost = 0
DEVICE: ptr[uint32] = static_alloc(8)

@no_alloc
@no_panic
export def on_interrupt(device: ptr[uint32]) -> none:
    """Acknowledge the device, keep its word, move the deadline.

    device: its registers.
    """
    unsafe:
        word = device.read_volatile(3)
        device.write_volatile(4, word)
        if head.wrapping_sub(tail) < SIZE:
            RING[head % SIZE] = word
            head = head.wrapping_add(1)
        else:
            lost = lost.wrapping_add(1)
    timer_next(1000)

def main():
    """Ten interrupts."""
    for i in range(10):
        unsafe:
            DEVICE[3] = uint32(i * 7)
        on_interrupt(DEVICE)
    unsafe:
        print(head, tail, lost, timer_next(1), DEVICE[4], RING[7])
"#;

/// The same program has the same answer from every command, whatever its
/// options: the error at the program's line with the way there, or the
/// same output.
#[test]
fn every_command_gives_the_same_answer() {
    let dir = Dir::new("commands");
    dir.write("pat.toml", "[package]\nname = \"handler\"\nentry = \"main.pat\"\n");
    dir.write("main.pat", HANDLER);
    let (pat, patc) = (env!("CARGO_BIN_EXE_pat"), env!("CARGO_BIN_EXE_patc"));
    let commands: [(&str, &[&str]); 11] = [
        (pat, &["check"]),
        (pat, &["run", "main.pat"]),
        (pat, &["run", "--interp", "main.pat"]),
        (pat, &["test"]),
        (patc, &["main.pat", "--check"]),
        (patc, &["main.pat", "-o", "bin"]),
        (patc, &["main.pat", "--no-overflow-checks", "-o", "bin"]),
        (patc, &["main.pat", "--release", "-o", "bin"]),
        (patc, &["main.pat", "--target", "aarch64-none", "-o", "main.o"]),
        (patc, &["main.pat", "--target", "x86_64-none", "-o", "main.o"]),
        (patc, &["main.pat", "--lib", "-o", "lib.a"]),
    ];
    for (add, accepted) in [("deadline + period", false), ("deadline.wrapping_add(period)", true)] {
        dir.write("timer.pat", &TIMER.replace("ADD", add));
        for (command, args) in &commands {
            for debug in [false, true] {
                let mut c = Command::new(command);
                c.args(*args).current_dir(&dir.0);
                if debug {
                    c.env("PAT_DEBUG_PTR", "1");
                }
                let o = c.output().unwrap();
                let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                let err = err.lines().filter(|l| !l.contains(": warning: ")).collect::<Vec<_>>().join("\n");
                assert_eq!(o.status.success(), accepted, "{:?}: {}{}", args, out, err);
                if !accepted {
                    let want = "timer.pat:11:16: error: `on_interrupt` is `@no_panic`, but `+` can overflow (`a.wrapping_add(b)` wraps, `a.checked_add(b)` gives an Option): `on_interrupt` (main.pat:28) -> `timer_next` (timer.pat:11)";
                    assert!(err.contains(want) || out.contains(want), "{:?}: {}{}", args, out, err);
                } else if args[0] == "run" {
                    assert_eq!(out, "8 0 2 10001 63 49\n", "{:?}: {}", args, err);
                } else if args.contains(&"bin") {
                    assert_eq!(run(Command::new(dir.0.join("bin")).env("PAT_DEBUG_PTR", if debug { "1" } else { "" })), "8 0 2 10001 63 49\n", "{:?}", args);
                }
            }
        }
    }
}

/// The lists of the runtime's functions against the runtime's core as the
/// C compiler has it, unoptimized: what each quiet function reaches does
/// not allocate, free or panic, and one that may panic allocates for the
/// panic's text only.
#[test]
fn the_lists_say_what_the_runtime_does() {
    use patc::lir::effects::{PANICS, QUIET};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = Dir::new("lists");
    let object = dir.0.join("core.o");
    let cc = std::env::var("CC").ok().filter(|c| !c.is_empty()).unwrap_or("cc".into());
    let mut c = Command::new(cc);
    c.args(["-O0", "-ffreestanding", "-fno-builtin", "-ffunction-sections", "-DPAT_FREESTANDING", "-w", "-I"]).arg(root.join("runtime/c/freestanding"));
    // (an ELF object where the compiler is clang: a function a section)
    if cfg!(target_os = "macos") {
        c.arg("--target=x86_64-none-elf");
    }
    run(c.arg("-c").arg(root.join("runtime/c/core.c")).arg("-o").arg(&object));
    let bytes = std::fs::read(&object).unwrap();
    let f = object::File::parse(&*bytes).unwrap();
    let reached = |name: &str, stop: &[&str]| -> Option<BTreeSet<String>> {
        f.section_by_name(&format!(".text.{}", name))?;
        let (mut seen, mut left) = (BTreeSet::new(), vec![name.to_string()]);
        while let Some(n) = left.pop() {
            if stop.contains(&n.as_str()) || !seen.insert(n.clone()) {
                continue;
            }
            let Some(s) = f.section_by_name(&format!(".text.{}", n)) else { continue };
            for (_, r) in s.relocations() {
                let object::RelocationTarget::Symbol(i) = r.target() else { continue };
                let symbol = f.symbol_by_index(i).unwrap();
                match symbol.section_index().map(|i| f.section_by_index(i).unwrap().name().unwrap().to_string()) {
                    Some(section) => left.extend(section.strip_prefix(".text.").map(String::from)),
                    None => {
                        seen.insert(symbol.name().unwrap().to_string());
                    }
                }
            }
        }
        Some(seen)
    };
    let memory = ["malloc", "calloc", "realloc", "free", "strdup"];
    let panics = ["pat_panic_msg", "pat_panic_obj", "pat_panic_take", "pat_panic_end", "pat_exit_now"];
    let (mut found, mut wrong) = (0, Vec::new());
    for (names, not, stop) in [(QUIET, [&memory[..], &panics[..]].concat(), &[][..]), (PANICS, memory.to_vec(), &["pat_panic_msg", "pat_unwrap_bad"][..])] {
        for n in names {
            let Some(r) = reached(n, stop) else { continue };
            found += 1;
            wrong.extend(not.iter().filter(|x| r.contains(**x)).map(|x| format!("{} reaches {}", n, x)));
        }
    }
    assert!(found > 20, "{} functions", found);
    assert!(wrong.is_empty(), "{:?}", wrong);
}
