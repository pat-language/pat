"""Fuzz harness for std.datetime: each line of the input read by the
three `fromisoformat` functions; a value read is written back with
`isoformat` and must read again as itself."""

from std.args import argv
from std.crypto import decode_utf8_lossy
from std.datetime import date_fromisoformat, datetime_fromisoformat, time_fromisoformat

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    var text = decode_utf8_lossy(read_bytes(argv()[0])?)
    for line in text.split("\n"):
        try:
            var d = date_fromisoformat(line)
            print("date", d, d.toordinal(), d.isocalendar())
            if date_fromisoformat(d.isoformat()) != d:
                panic("date round trip: " + line)
        except ValueError as e:
            print("date ValueError", e.message().split("\0")[0])
        try:
            var t = time_fromisoformat(line)
            print("time", t)
            if time_fromisoformat(t.isoformat()) != t:
                panic("time round trip: " + line)
        except ValueError as e:
            print("time ValueError", e.message().split("\0")[0])
        try:
            var dt = datetime_fromisoformat(line)
            print("datetime", dt, dt.weekday(), dt.utcoffset())
            if datetime_fromisoformat(dt.isoformat()) != dt:
                panic("datetime round trip: " + line)
        except ValueError as e:
            print("datetime ValueError", e.message().split("\0")[0])
