# Shows: reading every stdin line, a custom error type, throws/raise/try, stderr and the exit code.
"""Validate `name;age;email` records: print the valid ones, report the others, exit 1 if any."""

class RecordError:
    """A record that does not follow the format.

    line: the line number, from 1.
    reason: what is wrong.
    """
    line: int
    reason: str

    @trait(Error)
    def message(self) -> str:
        """The report printed on stderr.

        returns: `line N: reason`.
        """
        return f"line {self.line}: {self.reason}"

def parse_record(text: str, line: int) -> str throws RecordError:
    """Check one record and render it.

    text: the line, without its newline.
    line: its number, for the report.
    returns: the record as `name (age) <email>`.
    throws RecordError: a wrong field count, a bad age or a bad email.
    """
    fields = text.split(";")
    if len(fields) != 3:
        raise RecordError(line, f"expected 3 fields, found {len(fields)}")
    name = fields[0].trim()
    if name == "":
        raise RecordError(line, "empty name")
    age = match fields[1].trim().parse_int():
        case Some(v): v
        case None: -1
    if age < 0 or age > 150:
        raise RecordError(line, f"bad age '{fields[1]}'")
    email = fields[2].trim()
    if not email.contains("@") or email.starts_with("@"):
        raise RecordError(line, f"bad email '{email}'")
    return f"{name} ({age}) <{email}>"

def main() throws IoError:
    """Read the records on stdin and check each one; exit 1 if any is invalid.

    throws IoError: stdin cannot be read.
    """
    lines = open("/dev/stdin", "r")?.lines()?
    var bad = 0
    for i, text in enumerate(lines, 1):
        if text.trim() == "":
            continue
        try:
            print(parse_record(text, i))
        except RecordError as e:
            eprint("error:", e.message())
            bad += 1
    if bad > 0:
        eprint(f"{bad} invalid record(s)")
        exit(1)
