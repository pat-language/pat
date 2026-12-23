# Introduction to Pat

## Meta-introduction

Pat began as an experimental project whose goal was to test the limits of an autonomous agent on a very ambitious context: the creation of a new language.

As Pat developed, rethinking several mechanisms of Rust or Python turned out to be very attractive. Pat is not the only language claiming this double parentage; Mojo is another example. At present, comparing Pat to Mojo is difficult because Pat remains an experiment while Mojo is a stable language.

Here are the main differences:
- Mojo favors efficiency, Pat favors clarity:
  - destruction happens at the last use in Mojo, at the end of the block (notably of a `with:` block) in Pat (a borrow, for its part, ends at its last use),
  - Mojo marks a move (change of ownership) with the `^` suffix, Pat uses the `move` keyword,
- Mojo has a hardware preference for execution and runs natively on the GPUs it supports; Pat is hardware-neutral but offers `std.gpu` for GPU management (wgpu on top of Vulkan, Metal and DX12).
- Pat is neutral, belongs to no commercial structure and will remain so. Mojo is the property of Modular and therefore of Qualcomm.
- Mojo aims to be a natural extension of Python; Pat aims to be close to Python but changes a few points to gain better grammatical purity: thus Python's `None` has two roles that Pat distinguishes: `none` (lowercase, like the basic types `int`, `float`, `bool` and the canonical values `true` and `false`) for "nothing", value and type, and `None` for the empty `Option`,
- Mojo reuses Python's typical functions such as `__add__()`, `__init__()`, whereas Pat prefers to avoid magic functions (whose effect is tied to the name by convention) in favor of explicit declarations: `operator +()`.
- Mojo is under the Apache 2.0 license (with the LLVM exceptions), Pat is dual-licensed under Apache 2.0 or MIT, at your option.

The two languages resemble each other in many respects:
- both are compiled,
- they use the notion of ownership,
- they are strongly typed with many specific types (`Float32` in Mojo, `float32` in Pat),
- both declare classes with their attributes in the class body (in Pat: `x: float` under `class Vec:`).

## Introduction

Pat is designed as a dialogue language between AI and human, and also as an efficient language. It inherits the advantages of several established languages:
- the readability (hence the syntax) and error handling of Python,
- the typing and ownership of Rust (for the excellence of its memory management),
- the practicality and parallelism of Go for threads, as well as its code presentation discipline,
- certain notions of multiple dispatch from Julia (reduced to operators).

It is designed from the start as a language with a compiler (`patc`) and a runner (`pat`). The compiler's purpose is to create programs; `pat run` executes a source directly by compiling it on the fly (JIT), which makes it possible to test concepts and grasp how the language works, notably introspection, which is very pleasant in Python. An interpreter (`pat run --interp`), noticeably slower, serves as the reference: it is the witness of the language's expected behavior.

## Hello world

```pat
print("Hello world!")
```

The syntax is very similar to Python's; strings are delimited by single or double quotes, preferably double, triple quotes if the string spans several lines. One syntax limit: code nested deeper than 64 levels is a parse error naming the limit, in every tool (`pat run`, `patc`, the language server); the deepest code in the standard library, the examples and the companion projects nests 24 levels.

Single-character strings surrounded by single quotes are of type character (and not string type).

## Running a Pat program

There are three ways to run a Pat program: the interactive loop (REPL), the just-in-time compiler (JIT) — the REPL is just the JIT in an interactive loop —, and the compiler.

### The interpreter

With the interactive loop (the simplest way to test a statement):
```sh
pat
pat 0.7.10 — interactive, compiled in memory (ctrl-D to exit)
>>> print("Hello world!")
Hello world!
>>> 
```

In execution mode:
```sh
cat << EOF > helloworld.pat
"""Hello world"""

print("Hello world!")
EOF
pat run --interp helloworld.pat
```

Unlike the interactive loop, a complete Pat program carries a program documentation string (which is mandatory in Pat): the first line `"""Hello world"""`.

This interpreter is interesting for testing language elements, but it offers no optimization and is only used as the language reference and for small-scale tests. The just-in-time compiler below is strongly recommended.

### The just-in-time compiler

This mode looks a lot like the interpreter in execution mode.

```sh
pat run helloworld.pat
```

It uses a compilation, but a very fast one that creates no binary. The performance of the just-in-time compiler (or JIT) is markedly higher than that of the interpreter.

### Producing an executable

Unlike Python, Pat is a compiled language. Producing an executable offers many advantages (maximum optimization, code encapsulation, source obfuscation) and is recommended in production for Pat.

```sh
patc helloworld.pat -o helloworld
./helloworld
```

## Basic types

Unlike Python, Pat is statically typed: the type of each variable is known before execution. Typing is generally implicit; `=` is used for assignment (tests use `==`):

```pat
a = 'a'
b = "Hello world!"
c = 2
d = 3.0
```

Here `a` is a character type (with single quotes), `b` a string type (canonical writing with double quotes; single quotes are tolerated for strings longer than one character), `c` an integer and `d` a float (float 64 by default). Converting a float to an integer with `int(x)` panics if the value is out of the `int` range or is NaN ("panic: RuntimeError: integer overflow"). With no argument, `int()`, `float()`, `bool()` and `str()` are Python's empty values — `0`, `0.0`, `false` and `""` (likewise `list()`, `set()` and `dict()`); they are the same values as `T.default()` (traits chapter).

Like Rust, by default variables are not mutable. In the example above, the four variables are constants; their value cannot be changed.

A mutable variable is declared with `var`:

```pat
var x = 2

x += 1
# x += 0.1 would be an error because x is an integer (int)
print(x)
```

## Compound types

The two main compound types are lists (or growable arrays) and dictionaries (or mappings).

```pat
l = [0, 1, 2]

var d = {'a': "Anatole", 'b': "Bernard"}
```

These compound types are declared implicitly. The example source above is equivalent to:

```pat
l: list[int] = [0, 1, 2]

var d: dict[char, str] = {'a': "Anatole", 'b': "Bernard"}
```

In fact, it is forbidden to make a list with different types or a dictionary with incoherent types.

There are also several compound types with the same consistency rule:

```pat
# sets
s = {"chat", "chien", "tortue"}

# tuples
t = (0, 1)
```

Compound types behave as in Python; an element can be added (if the variable is mutable, declared with `var`, of course):

```pat
var l = [0, 1, 2]

l.append(3)
assert l == [0, 1, 2, 3]

var s = {"chat", "chien", "tortue"}

s.add("poule")
# a set is unordered, so the following assertion holds
assert s == {"tortue", "chien", "poule", "chat"}

s.add("poule")
# a set contains no duplicate elements, so adding "poule" again does nothing
assert s == {"tortue", "chien", "poule", "chat"}
```

NB These compound types are described in the stdlib. They use efficient memory representations (arrays), and some actions are not possible, such as removing an element from a list (apart from `l.pop()`); in a set, `s.remove(x)` removes an element.

## Functions

Functions are also strongly typed. Their syntax resembles Python's type information or type hints, but unlike Python, it is mandatory in Pat.

Here is an example:

```pat
def double(x: int) -> int:
    """Take an integer and multiply it by two.

    x: an integer
    returns: the double of this integer
    """
    return x * 2
```

Several elements stand out: the function declares the type of its input elements (here x, of integer type) and declares its return type, here int.

In this example the function body is simply `return x * 2`.

The function is documented, that is, the function definition block begins with a multi-line string, a docstring as in Python. In Pat, the presence of this docstring is mandatory.


### Function, mutability and references

A function's inputs are not mutable. It is of course possible to declare a mutable copy:

```pat
def double(x: int) -> int:
    """Take an integer and multiply it by two.

    x: an integer
    returns: the double of this integer
    """
    var y = x
    y *= 2
    return y
```
NB: in this specific case this writing has no interest, but for a more complex transformation it can make the writing more readable.

Now, let us imagine work on a list. Let us code our own `sum` (a module function may bear the name of a prelude function):

```pat
def sum(l: list[int]) -> int:
    """Sum a list.

    l: a list of integer
    returns: the sum of the list items.
    """
    var s = 0
    for i in l:
        s += i
    return s
```

Unlike what happens for simple types (int, float, char, bool), Pat automatically passes the list value by reference.

This reference (a pointer) is read-only; modifying the list is forbidden. This will matter for the notion of ownership to come, because while it is possible to create as many read-only references to a variable as desired, only one mutable reference can exist at a given moment.

Let us now code the equivalent of Python's `extend()` function, which adds one list to another:

```pat
def extend(l1: var list[int], l2: list[int]):
    """Add all the elements of l2 to l1.

    l1: the list that will be extended
    l2: the list that provides the new elements (and is not modified)
    """
    for i in l2:
        l1.append(i)
```

Here the keyword `var` was added in front of the type declaration, which indicates a mutable reference.

Finally, it is possible to "consume" the input variable, which means it is no longer usable after the call to this function — a notion that will become clearer with the ownership rule.

Here is an example:

```pat
def fuse(l1: var list[int], l2: own list[int]):
    """Add all the elements of l2 to l1.

    l1: the list that will be extended
    l2: the list that provides the new elements (and is consumed in the process)
    """
    for i in l2:
        l1.append(i)
```

Here the parameter l2 has its type decorated with the keyword `own`, which indicates that the function takes ownership of the variable. The body is the same as `extend`'s, but the call changes meaning: after `fuse`, the list passed second no longer belongs to the caller.

```pat
var a = [1, 2]
var b = [3, 4]
fuse(a, b)
print(a)  # [1, 2, 3, 4]
# print(b)  # ERROR: b was consumed by fuse (use of moved value `b`)
```

### The mandatory documentation string (docstring)

The presence of a documentation string (docstring), located between the function definition line and the body, with triple quotes as in Python, is mandatory in a Pat function (unlike Python). The same holds for classes, enums, traits and the module itself (a docstring at the top of the file). This string must follow a simple schema: a one-or-more-line summary, then the function's arguments and its return value must be explained (not by their type, which is already known, but by their meaning with respect to the function's use).

A missing docstring is an error; an undocumented argument or result only gives a warning, and `patfmt` inserts the skeleton to be completed.

The only place where a function can do without a docstring is the interpreter in free mode, i.e. `pat` launched without arguments.

## Classes

Pat classes are declared with the `class` keyword. Like functions, they require documentation. The class body begins with the class attributes:

```pat
class Vec:
    """A bidimensional vector"""
    x: float
    y: float
```
NB: by convention, classes have an uppercase letter, unlike attributes or instances, but this is not an obligation.

The constructor is built automatically (specialized constructors will be accepted in the future):

```pat
var v1 = Vec(1.0, 0.0)

print(v1.x)
```

The class methods are implemented in the body, after the attributes:

```pat
"""A test program on vectors"""

class Vec:
    """A bidimensional vector"""
    x: float
    y: float

    def module(self) -> float:
        """Compute the module of the vector.

        returns: the module value
        """
        return (self.x ** 2 + self.y ** 2) ** 0.5

def main():
    """Launch the different tests"""
    v1 = Vec(3.0, 4.0)

    assert v1.module() == 5.0
```

The opportunity to present here several elements of a real Pat program:
- first of all, the documentation requirement, better illustrated here:
  - a module-level documentation (the first line),
  - a class-level documentation (the line under `class Vec:`),
  - a method-level documentation (the multi-line paragraph under `def module(self) ...`),
  - a function-level documentation (the line under `def main():`)
- then the fact that a Pat program contains a `main()` function, which is traditional in all compiled languages and less usual in Python. It is this function that runs when the program is executed.
- finally the `assert` keyword familiar to Python programmers, which triggers an error and stops the program if the test that follows is false.

## Operators

Operators represent the usual mathematical operations, addition, subtraction, comparison, etc. Formally they are functions, with a difference in polymorphism: the `+` sign, for example, will call different functions depending on the types it is applied to.

In Python, the approach relies on a conventional name `def __add__(self, other)`, which opens the possibility of polymorphism, but through a new reserved name that is implicitly tied to the operation.

Pat prefers a more explicit definition, which declares the implemented trait: `@trait(Add)` on the line above `operator +(self, other: Vec) -> Vec`.

We can thus extend our `class Vec` with this operator:

```pat
"""A test program on vectors"""

class Vec:
    """A bidimensional vector"""
    x: float
    y: float

    def module(self) -> float:
        """Compute the module of the vector.

        returns: the module value
        """
        return (self.x ** 2 + self.y ** 2) ** 0.5

    @trait(Add)
    operator +(self, other: Vec) -> Vec:
        """Vec addition operator.

        other: another Vec
        returns: a new Vec with each coordinate summed.
        """
        return Vec(self.x + other.x, self.y + other.y)

def main():
    """Launch the different tests"""
    v1 = Vec(3.0, 4.0)

    assert v1.module() == 5.0

    v2 = v1 + Vec(1.0, 1.0)

    assert v2 == Vec(4.0, 5.0)
```

The redefinable operators are `+ - * / // % ** ^ & | << >>`, unary minus and bitwise complement (`-a`, `~a`), comparisons `== != < > <= >=`, read indexing `a[i]` (`Index`, `operator []`) and write indexing `a[i] = v` (`IndexMut`, `def set`), the call `f(args)` (`Call`, `operator ()`) and membership `x in c` (`Contains`, `def contains`); a comparison that builds a value of any type is declared `Compare` (`operator >[T](self, other: T) -> R`).

## The name

The name Pat is short and nice, and was also chosen as a tribute to the late Patrick Lecointre (1972-2024), a family member of one of the creators of the language. Pat inherits from Patrick a deep friendliness, strong values and honor — making Pat a friendly yet rigorous language — and an elegant outlook demanding a neat style, from which Pat derives its strong coding rules and readability. On a lighter note, though none of the language's founders are Irish, we think Ireland is a great country and Irish people are very cool.
