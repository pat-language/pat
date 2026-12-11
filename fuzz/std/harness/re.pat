"""Fuzz harness for std.re: the input's first line is a pattern, the
rest a text; the pattern is compiled and each method run on the text."""

from std.args import argv
from std.crypto import decode_utf8_lossy

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    var text = decode_utf8_lossy(read_bytes(argv()[0])?)
    var pattern = text
    var subject = ""
    var nl = text.find("\n")
    if nl >= 0:
        pattern = text[:nl]
        subject = text[nl + 1:]
    # a text holding a NUL with a `$` pattern is a documented panic on
    # macOS (regexec matches `$` before a NUL): not a finding
    if pattern.contains("$") and subject.contains("\0"):
        subject = subject.replace("\0", " ")
    match regex(pattern):
        case Ok(r):
            print("matches", r.matches(subject))
            print("find", r.find(subject))
            print("groups", r.groups(subject))
            print("find_all", r.find_all(subject))
            print("replace", r.replace(subject, "<\\0|\\1>"))
            print("split", r.split(subject))
        case Err(e):
            print("ValueError", e.message().split("\0")[0])
