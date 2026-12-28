# Error handling

## The Python way

Pat seeks Rust's efficiency and Python's readability, which turns out to be particularly delicate for error handling, so different are these two languages' approaches on the subject: for Rust the error flow is part of the function's standard flow, whereas in Python the error flow is a parallel flow to be handled separately. One common point: there are two kinds of functions, those liable to raise an error and the others.

In Python, a function can raise an error either because it calls a function that can raise one, or because it explicitly raises one.

In Pat, the principle is identical except that a function liable to raise an error must declare it (which is reminiscent of Java):

```pat
def risky(x: int) -> int throws ValueError:
    """A risky function.

    x: int
    returns: x inverted time 10
    """
    if x == 0:
        raise ValueError("division by zero")
    return 10 / x
```

A function that calls `risky()` must do something with the error, since it is declared: either declare that it can itself raise this error (with the `throws` declaration), or handle it by catching the error:

```pat
def yolo() -> int throws ValueError:
    """This function launch risky without managing the error

    returns: never returns anything
    throws ValueError: always throws a ValueError
    """
    return risky(0)

def safe() -> int:
    """This function launch risky but catch the error, so it's safe

    returns: always 0
    """
    try:
        return risky(0)
    except ValueError:
        return 0
```

What happens if we don't test x for zero?

```pat
"""I'm about to panic"""

def risky2(x: int) -> int:
    """A risky function.

    x: int
    returns: x inverted time 10.
    """
    return 10 / x

def main():
    """This will panic"""
    risky2(0)
```

Here the `/` operator raises a RuntimeError that cannot be caught. The code will "panic", that is, stop dead with an error.

```sh
$ /tmp/risky2
panic: RuntimeError: division by zero
$
```

NB: you cannot raise these errors yourself. On the other hand it is possible to trigger a panic with the `panic("Hello panicking world!")` instruction. A function that always ends so, or with `exit(code)`, is declared `-> Never`: the compiler then knows that nothing runs after a call to it. A function that must never stop the program (an interrupt handler, a real-time loop) says so with the `@no_panic` decorator, and the compiler refuses what may panic in it or in anything it calls, such as a `+` that it cannot prove to fit (spec/effects.md; `@no_alloc` does the same for memory).

Here is the list of errors that can neither be caught nor raised: `RuntimeError`, `IndexError`, `KeyError`, `AssertError`, `TypeError`, `NameError`, `AttributeError`, `PoisonError`, and `ImportError`.

## The Rust way

In Rust a function with an error returns a `Result[T, Error]` (T here stands for a generic type, that is any type); you must then check whether the Result holds an error or a result before you can access the actual returned type, T.

In Pat you can do the same, and in fact Python-style error handling uses this paradigm underneath.

```pat
def safe(x: int) -> Result[int, ValueError]:
    """Return the invert of x time 10 - or an error if x is null.

    x: the value to be inverted
    returns: a Result holding either the inverted value or a ValueError
    """
    if x == 0:
        return Err(ValueError("division by 0"))
    return Ok(10 / x)
```

In this writing the Result class offers two constructors, the `Ok()` constructor with the result and the `Err()` constructor if there is an error.

Here is how to use such a function:

```pat
"""Calling a safe inverter"""

def safe(x: int) -> Result[int, ValueError]:
    """Return the invert of x time 10 - or an error if x is null.

    x: the value to be inverted
    returns: a Result holding either the inverted value or a ValueError
    """
    if x == 0:
        return Err(ValueError("division by 0"))
    return Ok(10 / x)

def main():
    """I will safely invert 0"""
    match safe(0):
        case Err(e):
            print(f"I would not say it's an error, I would say it didn't work: {e.message()}")
        case Ok(v):
            # this path is never used
            print(v)
```

## Optional results

Some functions or operations may not have a result all the time, without that being associated with an error. Typically a function that returns either something or nothing. Let us imagine a mailbox system, message queue style:

```pat
class Queue:
    """A message queue."""
    q: list[str] = []

    def add_message(var self, message: str):
        """Add a new message to the queue.

        message: a str
        """
        self.q.append(message)

    def get_message(var self) -> Option[str]:
        """Check the message queue for a new message.

        returns: a message if there is one, None if not.
        """
        if len(self.q) == 0:
            return None
        else:
            return self.q.pop()
```

The interesting function here is get_message():
- if the queue is empty (`len(self.q)==0`) it returns `None`. Beware: here `None` is not the null object (`none`), it is an empty option,
- if the queue is not empty, it returns the last term of the list: `self.q.pop()` already returns an option, a full one since the queue is not empty

This preserves Pat's strong typing: whether the queue is full or empty, the function always returns a string option: either the empty option, or the option containing the string.

You can (as in Rust) unwrap an option with `.unwrap()` if you are sure it is full (unwrapping an empty option panics the program). Here the `.pop()` function already returns an option — `["a"].pop()` is `Some(a)`, then `None` —, so you can simply write:

```pat
class Queue:
    """A message queue."""
    q: list[str] = []

    def add_message(var self, message: str):
        """Add a new message to the queue.

        message: a str
        """
        self.q.append(message)

    def get_message(var self) -> Option[str]:
        """Check the message queue for a new message.

        returns: a message if there is one, None if not.
        """
        return self.q.pop()

def main():
    """Populate and consume a queue"""
    var queue = Queue()
    queue.add_message("dog")
    queue.add_message("cat")

    print("What do we have here?")
    while true:
        match queue.get_message():
            case Some(message):
                print(f"Oh we have a {message}!")
            case None:
                print("I'm afraid we don't have anything right now.")
                break
```

This is the very Rust-like way to use options; you can also use a more direct way that is perfectly equivalent:

```pat
while true:
    message = queue.get_message()
    if message.is_none():
        print("I'm afraid we don't have anything right now.")
        break
    else:
        print(f"Oh we have a {message.unwrap()}!")
```
