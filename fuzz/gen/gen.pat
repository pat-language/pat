"""A generator of small random pat programs for differential testing
(tools/fuzz_diff.sh): well typed and terminating, each printing a digest
of every value it makes.

usage: gen SEED OUT.pat

- Ints stay small: every variable, element and field holds a value
  reduced modulo 10007, every product and shift is reduced at once, so no
  expression overflows.
- Floats stay finite: their operands are bounded the same way and a
  division's divisor is at least 1.
- Strings mix ASCII and non-ASCII text and are cut to 40 characters when
  stored; lists are never empty; loops run at most 8 times, nested at
  most twice; recursion is at most 30 deep.
- Exceptions are raised by the helper functions that declare them and
  caught where they are called.
- Module-level globals are named `g_...`, apart from any name std uses.
"""

from std.args import argv
from std.random import Rng, pcg32

# the reduction of ints
M = 10007

class Gen:
    """The program being written.

    rng: the generator.
    out: the lines written.
    indent: the current indentation, in levels.
    fresh: the next fresh name's number.
    names: the variables in scope.
    types: their types, by position.
    funcs: the helper functions: name, parameter types, return type,
        whether it raises.
    loops: the loops the current statement is in.
    frozen: the lists a loop iterates (not appended to inside it).
    """
    rng: Rng
    out: list[str]
    indent: int
    fresh: int
    names: list[str]
    types: list[str]
    funcs: list[(str, list[str], str, bool)]
    loops: int
    frozen: list[str]

    def emit(var self, line: str):
        """Write a line at the current indentation.

        line: the line.
        """
        self.out.append("    " * self.indent + line)

    def pick(var self, n: int) -> int:
        """A number in [0, n).

        n: the bound.
        returns: the number.
        """
        return self.rng.randrange(0, n)

    def chance(var self, percent: int) -> bool:
        """True with a probability.

        percent: the probability, in percent.
        returns: the draw.
        """
        return self.rng.randrange(0, 100) < percent

    def name(var self, prefix: str) -> str:
        """A fresh name.

        prefix: its first letters.
        returns: the name.
        """
        self.fresh += 1
        return f"{prefix}{self.fresh}"

    def vars_of(self, t: str) -> list[str]:
        """The variables in scope of a type.

        t: the type.
        returns: their names.
        """
        var out: list[str] = []
        for i in range(len(self.names)):
            if self.types[i] == t:
                out.append(self.names[i])
        return out

    def var_of(var self, t: str) -> Option[str]:
        """A variable in scope of a type, at random.

        t: the type.
        returns: its name, or None when there is none.
        """
        var vs = self.vars_of(t)
        if len(vs) == 0:
            return None
        return Some(vs[self.pick(len(vs))])

    def int_atom(var self) -> str:
        """An int expression of at most 10007 in size, without operators.

        returns: the expression.
        """
        var k = self.pick(10)
        if k < 3:
            var v = self.var_of("int")
            if v.is_some():
                return v.unwrap()
        if k == 3:
            var v = self.var_of("str")
            if v.is_some():
                return f"len({v.unwrap()})"
        if k == 4:
            var v = self.var_of("list[int]")
            if v.is_some():
                var xs = v.unwrap()
                if self.chance(50):
                    return f"{xs}[{self.int_atom()} % len({xs})]"
                return f"(sum({xs}) % {M})"
        if k == 5:
            var v = self.var_of("C")
            if v.is_some():
                return f"{v.unwrap()}.a"
        if k == 6:
            var v = self.var_of("tuple[int, str]")
            if v.is_some():
                return f"{v.unwrap()}[0]"
        if k == 7:
            var v = self.var_of("dict[str, int]")
            if v.is_some():
                var d = v.unwrap()
                if self.chance(50):
                    return f"len({d})"
                var key = self.str_expr(0)
                return f"{d}.get({key}).unwrap_or(-1)"
        if k == 8:
            return "g_k"
        return str(self.rng.randint(-50, 1000))

    def int_expr(var self, depth: int) -> str:
        """An int expression; each product, shift and call reduced.

        depth: how many operators deep it may go.
        returns: the expression.
        """
        if depth <= 0 or self.chance(25):
            return self.int_atom()
        var a = self.int_expr(depth - 1)
        var b = self.int_expr(depth - 1)
        var k = self.pick(18)
        if k < 3:
            return f"({a} + {b})"
        if k < 5:
            return f"({a} - {b})"
        if k < 7:
            return f"(({a} * {b}) % {M})"
        if k == 7:
            return f"({a} // (abs({b}) % 7 + 1))"
        if k == 8:
            return f"({a} % (abs({b}) % 9 + 1))"
        if k == 9:
            return f"({a} & {b})"
        if k == 10:
            return f"({a} | {b})"
        if k == 11:
            return f"({a} ^ {b})"
        if k == 12:
            return f"(({a} << (abs({b}) % 5)) % {M})"
        if k == 13:
            return f"({a} >> (abs({b}) % 5))"
        if k == 14:
            return f"{['min', 'max'][self.pick(2)]}({a}, {b})"
        if k == 15:
            return f"(-{a})"
        if k == 16:
            return f"(int({self.float_expr(0)}) % {M})"
        # a helper function's call
        var call = self.call_of("int")
        if call.is_some():
            return call.unwrap()
        return f"({a} if {self.bool_expr(0)} else {b})"

    def float_atom(var self) -> str:
        """A float expression of at most about 10007 in size, without
        operators.

        returns: the expression.
        """
        var k = self.pick(6)
        if k < 2:
            var v = self.var_of("float")
            if v.is_some():
                return v.unwrap()
        if k == 2:
            return f"float({self.int_atom()})"
        if k == 3:
            var v = self.var_of("C")
            if v.is_some():
                return f"{v.unwrap()}.f"
        var lits = [
            "0.1",
            "1.5",
            "-2.25",
            "1e-3",
            "3.0",
            "0.3",
            "1234.5678",
            "-0.0",
            "2.5e2",
            "7.0e-5",
        ]
        if self.chance(50):
            return lits[self.pick(len(lits))]
        return f"{self.rng.randint(-1000, 1000)}.{self.rng.randint(0, 999)}"

    def float_expr(var self, depth: int) -> str:
        """A float expression, finite.

        depth: how many operators deep it may go.
        returns: the expression.
        """
        if depth <= 0 or self.chance(25):
            return self.float_atom()
        var a = self.float_expr(depth - 1)
        var b = self.float_expr(depth - 1)
        var k = self.pick(12)
        if k < 3:
            return f"({a} + {b})"
        if k < 5:
            return f"({a} - {b})"
        if k < 7:
            return f"(({a} * {b}) % {M}.0)"
        if k == 7:
            return f"({a} / (abs({b}) + 1.0))"
        if k == 8:
            return f"sqrt(abs({a}))"
        if k == 9:
            return f"round({a}, {self.pick(4)})"
        if k == 10:
            return f"{['min', 'max'][self.pick(2)]}({a}, {b})"
        var call = self.call_of("float")
        if call.is_some():
            return call.unwrap()
        return f"(-{a})"

    def str_atom(var self) -> str:
        """A str expression without operators.

        returns: the expression.
        """
        var k = self.pick(8)
        if k < 3:
            var v = self.var_of("str")
            if v.is_some():
                return v.unwrap()
        if k == 3:
            var v = self.var_of("C")
            if v.is_some():
                return f"{v.unwrap()}.s"
        if k == 4:
            var v = self.var_of("tuple[int, str]")
            if v.is_some():
                return f"{v.unwrap()}[1]"
        if k == 5:
            var v = self.var_of("list[str]")
            if v.is_some():
                var xs = v.unwrap()
                return f"{xs}[{self.int_atom()} % len({xs})]"
        if k == 6:
            return "g_s"
        var lits = [
            "\"abc\"",
            "\"é\"",
            "\"日本語\"",
            "\"😀x\"",
            "\"\"",
            "\"a\\tb\"",
            "\"q\\\"s\"",
            "\"\\\\\"",
            "\"Zürich, ünïcode\"",
            "\"a,b,,c\"",
            "\"x y  z\"",
        ]
        return lits[self.pick(len(lits))]

    def str_expr(var self, depth: int) -> str:
        """A str expression.

        depth: how many operators deep it may go.
        returns: the expression.
        """
        if depth <= 0 or self.chance(25):
            return self.str_atom()
        var a = self.str_expr(depth - 1)
        var k = self.pick(14)
        if k < 3:
            return f"({a} + {self.str_expr(depth - 1)})"
        if k == 3:
            return f"str({self.int_expr(depth - 1)})"
        if k == 4:
            return f"str({self.float_expr(depth - 1)})"
        if k == 5:
            return f"f\"{{{self.int_expr(0)}}}-{{{a}}}|{{{self.float_expr(0)}:.3f}}|{{{self.int_atom()}:5}}\""
        if k == 6:
            return f"{a}.upper()"
        if k == 7:
            return f"{a}.replace(\"a\", \"é\")"
        if k == 8:
            return f"{a}[{self.int_atom() if self.chance(70) else ''}:{self.int_atom()}]"
        if k == 9:
            var v = self.var_of("list[str]")
            if v.is_some():
                return f"\", \".join({v.unwrap()})"
            return f"{a}.reversed()"
        if k == 10:
            return f"({a} * (abs({self.int_atom()}) % 3))"
        if k == 11:
            return f"{a}.trim()"
        if k == 12:
            var call = self.call_of("str")
            if call.is_some():
                return call.unwrap()
        return f"({a} if {self.bool_expr(0)} else {self.str_atom()})"

    def bool_expr(var self, depth: int) -> str:
        """A bool expression.

        depth: how many operators deep it may go.
        returns: the expression.
        """
        var k = self.pick(9)
        var ops = ["<", "<=", "==", "!=", ">", ">="]
        if k < 3:
            return f"({self.int_expr(1)} {ops[self.pick(6)]} {self.int_expr(1)})"
        if k == 3:
            return f"({self.float_expr(1)} {ops[self.pick(6)]} {self.float_expr(1)})"
        if k == 4:
            return f"({self.str_expr(1)} {ops[self.pick(6)]} {self.str_expr(1)})"
        if k == 5:
            var v = self.var_of("list[int]")
            if v.is_some():
                return f"({self.int_atom()} in {v.unwrap()})"
        if k == 6:
            var v = self.var_of("dict[str, int]")
            if v.is_some():
                return f"({self.str_atom()} in {v.unwrap()})"
        if k == 7 and depth > 0:
            return f"({self.bool_expr(depth - 1)} {['and', 'or'][self.pick(2)]} {self.bool_expr(depth - 1)})"
        if k == 8 and depth > 0:
            return f"(not {self.bool_expr(depth - 1)})"
        var v = self.var_of("bool")
        if v.is_some():
            return v.unwrap()
        return ["true", "false"][self.pick(2)]

    def list_expr(var self, t: str) -> str:
        """A list expression, never empty.

        t: list[int] or list[str].
        returns: the expression.
        """
        var v = self.var_of(t)
        var k = self.pick(5)
        if t == "list[int]":
            if k == 0 and v.is_some():
                return f"{v.unwrap()}.clone()"
            if k == 1 and v.is_some():
                return f"sorted({v.unwrap()})"
            if k == 2 and v.is_some():
                return f"[(x * {self.int_atom()} + {self.int_atom()}) % {M} for x in {v.unwrap()}]"
            if k == 3:
                return f"[(i * i) % {M} for i in range(1, {self.pick(6) + 2})]"
            var items = [self.int_expr(1) for _ in range(self.pick(4) + 1)]
            return "[" + ", ".join(items) + "]"
        if k == 0 and v.is_some():
            return f"{v.unwrap()}.clone()"
        if k == 1 and v.is_some():
            return f"sorted({v.unwrap()}, reverse = true)"
        if k == 2:
            return f"{self.str_expr(1)}.split(\",\")"
        if k == 3:
            var w = self.var_of("list[int]")
            if w.is_some():
                return f"[str(x) for x in {w.unwrap()}]"
        var items = [self.str_expr(1) for _ in range(self.pick(4) + 1)]
        return "[" + ", ".join(items) + "]"

    def expr_of(var self, t: str) -> str:
        """An expression of a type, its value reduced as a variable holds
        it.

        t: the type.
        returns: the expression.
        """
        if t == "int":
            return f"({self.int_expr(2)}) % {M}"
        if t == "float":
            return f"({self.float_expr(2)}) % {M}.0"
        if t == "str":
            return f"({self.str_expr(2)})[:40]"
        if t == "bool":
            return self.bool_expr(2)
        if t == "list[int]" or t == "list[str]":
            return self.list_expr(t)
        if t == "dict[str, int]":
            var v = self.var_of("list[str]")
            if v.is_some() and self.chance(50):
                return f"{{s: (len(s) * {self.int_atom()}) % {M} for s in {v.unwrap()}}}"
            var n = self.pick(3) + 1
            var items: list[str] = []
            for _ in range(n):
                items.append(f"{self.str_atom()}: ({self.int_expr(1)}) % {M}")
            return "{" + ", ".join(items) + "}"
        if t == "tuple[int, str]":
            return f"(({self.int_expr(1)}) % {M}, ({self.str_expr(1)})[:40])"
        if t == "C":
            return f"C(({self.int_expr(1)}) % {M}, ({self.float_expr(1)}) % {M}.0, ({self.str_expr(1)})[:40])"
        return "0"

    def call_of(var self, ret: str) -> Option[str]:
        """A call of a helper function returning a type that does not
        raise.

        ret: the return type.
        returns: the call, or None when no such function exists.
        """
        var ok: list[int] = []
        for i in range(len(self.funcs)):
            if self.funcs[i][2] == ret and not self.funcs[i][3]:
                ok.append(i)
        if len(ok) == 0:
            return None
        var f = self.funcs[ok[self.pick(len(ok))]].clone()
        var args: list[str] = []
        for p in f[1]:
            args.append(self.arg_of(p))
        return Some(f"{f[0]}(" + ", ".join(args) + ")")

    def arg_of(var self, t: str) -> str:
        """An argument of a type.

        t: the type.
        returns: the expression.
        """
        if t == "list[int]":
            var v = self.var_of("list[int]")
            if v.is_some():
                return v.unwrap()
            return f"[{self.int_atom()}, {self.int_atom()}]"
        return self.expr_of(t)

    def show(var self, n: str, t: str):
        """Print a variable's digest.

        n: the variable.
        t: its type.
        """
        if t == "C":
            self.emit(f"print(\"{n}\", {n}.a, {n}.f, {n}.s, {n}.m({self.int_atom()}))")
        elif t == "float":
            self.emit(f"print(\"{n}\", {n}, f\"{{{n}:.6e}}\")")
        else:
            self.emit(f"print(\"{n}\", {n})")

    def declare(var self):
        """A new variable of a random type, printed."""
        var all = [
            "int",
            "int",
            "float",
            "str",
            "str",
            "bool",
            "list[int]",
            "list[str]",
            "dict[str, int]",
            "tuple[int, str]",
            "C",
        ]
        var t = all[self.pick(len(all))]
        var n = self.name("v")
        self.emit(f"var {n} = {self.expr_of(t)}")
        self.names.append(n)
        self.types.append(t)
        self.show(n, t)

    def mutate(var self):
        """A change to a variable in scope, printed."""
        if len(self.names) == 0:
            self.declare()
            return
        var i = self.pick(len(self.names))
        var n = self.names[i]
        var t = self.types[i]
        if n in self.frozen or n.starts_with("p"):
            self.declare()
            return
        if t == "list[int]":
            self.emit(f"{n}.append(({self.int_expr(1)}) % {M})")
        elif t == "list[str]":
            self.emit(f"{n}.append(({self.str_expr(1)})[:40])")
        elif t == "dict[str, int]":
            self.emit(f"{n}[{self.str_atom()}] = ({self.int_expr(1)}) % {M}")
        elif t == "C":
            var k = self.pick(3)
            if k == 0:
                self.emit(f"{n}.a = ({self.int_expr(1)}) % {M}")
            elif k == 1:
                self.emit(f"{n}.bump({self.int_expr(1)})")
            else:
                self.emit(f"{n}.s = ({self.str_expr(1)})[:40]")
        elif t == "int" and self.chance(40):
            self.emit(f"{n} = ({n} + {self.int_expr(1)}) % {M}")
        else:
            self.emit(f"{n} = {self.expr_of(t)}")
        self.show(n, t)

    def block(var self, depth: int, n: int):
        """An indented block of statements; the variables it declares end
        with it.

        depth: how many blocks deep its statements may nest.
        n: its statements.
        """
        var keep = len(self.names)
        self.indent += 1
        for _ in range(n):
            self.statement(depth)
        self.indent -= 1
        while len(self.names) > keep:
            self.names.pop()
            self.types.pop()

    def statement(var self, depth: int):
        """A statement.

        depth: how many blocks deep it may nest.
        """
        var k = self.pick(20)
        if depth <= 0 or k < 6:
            self.declare()
        elif k < 10:
            self.mutate()
        elif k == 10 or k == 11:
            self.emit(f"if {self.bool_expr(1)}:")
            self.block(depth - 1, self.pick(3) + 1)
            if self.chance(50):
                self.emit(f"elif {self.bool_expr(1)}:")
                self.block(depth - 1, self.pick(2) + 1)
            if self.chance(50):
                self.emit("else:")
                self.block(depth - 1, self.pick(2) + 1)
        elif k == 12:
            var i = self.name("i")
            self.emit(f"for {i} in range({self.pick(8) + 1}):")
            self.names.append(i)
            self.types.append("int")
            self.frozen.append(i)
            self.loops += 1
            self.block(depth - 1, self.pick(3) + 1)
            self.loops -= 1
            self.frozen.pop()
            self.names.pop()
            self.types.pop()
        elif k == 13:
            var v = self.var_of("list[int]")
            if v.is_none():
                self.declare()
                return
            var x = self.name("x")
            self.emit(f"for {x} in {v.unwrap()}:")
            self.names.append(x)
            self.types.append("int")
            self.frozen.append(x)
            self.frozen.append(v.unwrap())
            self.loops += 1
            self.block(depth - 1, self.pick(3) + 1)
            self.loops -= 1
            self.frozen.pop()
            self.frozen.pop()
            self.names.pop()
            self.types.pop()
        elif k == 14:
            var w = self.name("w")
            self.emit(f"var {w} = 0")
            self.emit(f"while {w} < {self.pick(8) + 1}:")
            self.indent += 1
            self.emit(f"{w} += 1")
            self.indent -= 1
            self.names.append(w)
            self.types.append("int")
            self.frozen.append(w)
            self.loops += 1
            self.block(depth - 1, self.pick(3) + 1)
            self.loops -= 1
            self.frozen.pop()
            self.names.pop()
            self.types.pop()
        elif k == 15:
            self.emit(f"match ({self.int_expr(1)}) % 4:")
            self.indent += 1
            for c in ["0", "1", "_"]:
                self.emit(f"case {c}:")
                self.block(depth - 1, self.pick(2) + 1)
            self.indent -= 1
        elif k == 16:
            self.try_statement(depth)
        elif k == 17 and self.loops > 0:
            self.emit(f"if {self.bool_expr(0)}:")
            self.indent += 1
            self.emit(["break", "continue"][self.pick(2)] if not self.while_loop() else "break")
            self.indent -= 1
        elif k == 18:
            var o = self.var_of("dict[str, int]")
            if o.is_some():
                var key = self.name("k")
                self.emit(f"match {o.unwrap()}.get({self.str_atom()}):")
                self.indent += 1
                self.emit(f"case Some({key}):")
                self.names.append(key)
                self.types.append("int")
                self.frozen.append(key)
                self.block(depth - 1, 1)
                self.frozen.pop()
                self.names.pop()
                self.types.pop()
                self.emit("case None:")
                self.block(depth - 1, 1)
                self.indent -= 1
            else:
                self.declare()
        else:
            self.mutate()

    def while_loop(self) -> bool:
        """Whether the innermost loop may be a `while` (its counter is
        stepped at the top, so `continue` is safe too; kept to `break`
        for clarity).

        returns: true inside any while loop.
        """
        for n in self.frozen:
            if n.starts_with("w"):
                return true
        return false

    def try_statement(var self, depth: int):
        """A try statement around a raising helper's call, or a raise of
        its own.

        depth: how many blocks deep its statements may nest.
        """
        var raising: list[int] = []
        for i in range(len(self.funcs)):
            if self.funcs[i][3]:
                raising.append(i)
        self.emit("try:")
        self.indent += 1
        if len(raising) > 0 and self.chance(70):
            var f = self.funcs[raising[self.pick(len(raising))]].clone()
            var args: list[str] = []
            for p in f[1]:
                args.append(self.arg_of(p))
            var r = self.name("r")
            self.emit(f"var {r} = {f[0]}(" + ", ".join(args) + ")")
            self.show(r, f[2])
        else:
            self.emit(f"if {self.bool_expr(1)}:")
            self.indent += 1
            self.emit(f"raise ValueError({self.str_expr(1)})")
            self.indent -= 1
        self.indent -= 1
        self.block(depth - 1, self.pick(2))
        self.emit("except ValueError as e:")
        self.indent += 1
        self.emit("print(\"caught\", e.message())")
        self.indent -= 1
        if self.chance(40):
            self.emit("finally:")
            self.indent += 1
            self.emit(f"print(\"finally\", {self.int_atom()})")
            self.indent -= 1

    def helper(var self, k: int):
        """A helper function: random parameters, a body, a result; some
        raise a ValueError on a condition.

        k: its number.
        """
        var name = f"f{k}"
        var all = ["int", "int", "float", "str", "list[int]"]
        var params: list[str] = []
        for _ in range(self.pick(3) + 1):
            params.append(all[self.pick(len(all))])
        var rets = ["int", "float", "str"]
        var ret = rets[self.pick(3)]
        var raises = self.chance(35)
        var sig: list[str] = []
        var doc: list[str] = []
        for i in range(len(params)):
            sig.append(f"p{i}: {params[i]}")
            doc.append(f"    p{i}: a value.")
        self.emit(
            f"def {name}(" + ", ".join(sig) + f") -> {ret}" + (" throws ValueError:" if raises else ":"),
        )
        self.emit("    \"\"\"A helper.")
        self.emit("")
        for d in doc:
            self.emit(d)
        self.emit("    returns: a value.")
        if raises:
            self.emit("    throws ValueError: on a condition.")
        self.emit("    \"\"\"")
        self.names = []
        self.types = []
        for i in range(len(params)):
            self.names.append(f"p{i}")
            self.types.append(params[i])
        self.indent = 1
        for _ in range(self.pick(4)):
            self.statement(1)
        if raises:
            self.emit(f"if {self.bool_expr(1)}:")
            self.emit(f"    raise ValueError(\"{name}: \" + {self.str_expr(1)})")
        self.emit(f"return {self.expr_of(ret)}")
        self.indent = 0
        self.emit("")
        self.funcs.append((name, params, ret, raises))

def class_text() -> list[str]:
    """The program's class: three fields and two methods.

    returns: its lines.
    """
    return [
        "@clone",
        "class C:",
        "    \"\"\"A class.",
        "",
        "    a: an int.",
        "    f: a float.",
        "    s: a str.",
        "    \"\"\"",
        "    a: int",
        "    f: float",
        "    s: str",
        "",
        "    def m(self, k: int) -> int:",
        "        \"\"\"A method.",
        "",
        "        k: a value.",
        "        returns: a value.",
        "        \"\"\"",
        f"        return (self.a * (k % {M}) + len(self.s) + g_k) % {M}",
        "",
        "    def bump(var self, k: int):",
        "        \"\"\"A mutating method.",
        "",
        "        k: a value.",
        "        \"\"\"",
        f"        self.a = (self.a + k) % {M}",
        f"        self.f = (self.f * 1.5 + float(k)) % {M}.0",
        "",
    ]

def recursion_text() -> list[str]:
    """Two recursive functions, of bounded depth.

    returns: their lines.
    """
    return [
        "def rec(n: int, acc: int) -> int:",
        "    \"\"\"A recursion n deep.",
        "",
        "    n: the depth.",
        "    acc: the value so far.",
        "    returns: the value.",
        "    \"\"\"",
        "    if n <= 0:",
        f"        return acc % {M}",
        f"    return rec(n - 1, (acc * 3 + n) % {M})",
        "",
        "def fib(n: int) -> int:",
        "    \"\"\"A doubly recursive function.",
        "",
        "    n: its argument.",
        "    returns: the value.",
        "    \"\"\"",
        "    if n < 2:",
        "        return n",
        f"    return (fib(n - 1) + fib(n - 2)) % {M}",
        "",
    ]

def generate(seed: int) -> str:
    """A whole program.

    seed: its seed.
    returns: its text.
    """
    var g = Gen(pcg32(uint64(seed)), [], 0, 0, [], [], [], 0, [])
    g.emit(f"\"\"\"A generated program (seed {seed}).\"\"\"")
    g.emit("")
    g.emit("from std.math import sqrt")
    g.emit("")
    g.emit(f"g_k = {g.rng.randint(1, 100)}")
    g.emit("g_s = \"gé\"")
    g.emit("")
    for line in class_text():
        g.emit(line)
    for line in recursion_text():
        g.emit(line)
    for k in range(g.pick(4) + 1):
        g.helper(k)
    g.emit("def main():")
    g.emit("    \"\"\"Run the program.\"\"\"")
    g.names = []
    g.types = []
    g.indent = 1
    g.emit(f"print(\"rec\", rec({g.pick(30)}, {g.pick(100)}), fib({g.pick(15)}))")
    for _ in range(g.pick(20) + 8):
        g.statement(2)
    g.indent = 0
    return "\n".join(g.out) + "\n"

def main() throws IoError:
    """Write the program of a seed to a file.

    throws IoError: it cannot be written.
    """
    var args = argv()
    if len(args) != 2:
        print("usage: gen SEED OUT.pat")
        return
    write_file(args[1], generate(args[0].parse_int().unwrap_or(0)))?
