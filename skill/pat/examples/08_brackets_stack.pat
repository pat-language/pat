# Shows: a stack (append/pop returning Option), char matching with match, a small class as a stack element.
"""Check the brackets ()[]{} of each stdin line; report the first error with its column."""

class Open:
    """An opening bracket waiting for its partner.

    ch: the bracket.
    col: its column, from 1.
    """
    ch: char
    col: int

def partner(close: char) -> char:
    """The opening bracket a closing one needs.

    close: one of `)`, `]`, `}`.
    returns: its opening bracket, or a space for any other char.
    """
    return match close:
        case ')': '('
        case ']': '['
        case '}': '{'
        case _: ' '

def check(line: str) -> str:
    """Check one line.

    line: the text.
    returns: `ok (depth N)` or a description of the first error.
    """
    var stack: list[Open] = []
    var deepest = 0
    var col = 0
    for c in line:
        col += 1
        if c == '(' or c == '[' or c == '{':
            stack.append(Open(c, col))
            deepest = max(deepest, len(stack))
        elif c == ')' or c == ']' or c == '}':
            match stack.pop():
                case None:
                    return f"error: col {col}: unexpected '{c}'"
                case Some(top):
                    if top.ch != partner(c):
                        return f"error: col {col}: '{c}' closes '{top.ch}' from col {top.col}"
    if len(stack) > 0:
        top = stack[-1]
        return f"error: '{top.ch}' from col {top.col} is never closed"
    return f"ok (depth {deepest})"

def main() throws IoError:
    """Check every line on stdin.

    throws IoError: stdin cannot be read.
    """
    for line in open("/dev/stdin", "r")?.lines()?:
        print(f"{line:<24} {check(line)}")
