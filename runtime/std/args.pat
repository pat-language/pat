# names: getopt
"""std.args's Pat part (the compiled modes): `getopt`, glibc-getopt-style
option parsing, over the prelude's strings, sets and dicts. `argv()` is
native (the backends declare the runtime's `pat_argv`), so this module
carries only `getopt`; the interpreter implements both (its reference
semantics keep their own values, src/interp)."""

def __args_getopt(
    args: list[str],
    valued: str,
) -> (set[str], dict[str, str], list[str]) throws ValueError:
    """Split a command line as glibc's getopt does.

    Options anywhere, short letters grouped (`-2s13`), a valued option's
    argument joined (`-s13`) or the next argument, `--` ends the options,
    `-` alone is a file, `--name` a long flag, `--name=v` (or the next
    argument when `name` is valued) its value.

    args: the arguments (argv() without the program name).
    valued: the option names (one char each) that take an argument.
    returns: (the flags met, by name; the valued options' arguments, by
        name; the other arguments, in order).
    throws ValueError: a valued option is last, or `--name=v` on a flag.
    """
    var flags: set[str] = set()
    var values: dict[str, str] = {}
    var files: list[str] = []
    var i = 0
    var opts_done = false
    while i < len(args):
        var a = args[i]
        i += 1
        if opts_done or len(a) < 2 or a[0] != '-':
            files.append(a)
        elif a == "--":
            opts_done = true
        elif a.starts_with("--"):
            var name = a.byte_slice(2, a.byte_len())
            var eq = name.find("=")
            var key = name
            if eq >= 0:
                key = name.byte_slice(0, eq)
            if valued.contains(key):
                if eq >= 0:
                    values[key] = name.byte_slice(eq + 1, name.byte_len())
                elif i < len(args):
                    values[key] = args[i]
                    i += 1
                else:
                    raise ValueError(f"option requires an argument -- '{key}'")
            else:
                if eq >= 0:
                    raise ValueError(f"option '--{key}' does not take an argument")
                flags.add(key)
        else:
            var k = 1
            while k < len(a):
                var c = str(a[k])
                k += 1
                if valued.contains(c):
                    if k < len(a):
                        values[c] = a[k:]
                    elif i < len(args):
                        values[c] = args[i]
                        i += 1
                    else:
                        raise ValueError(f"option requires an argument -- '{c}'")
                    k = len(a)
                else:
                    flags.add(c)
    return (flags, values, files)
