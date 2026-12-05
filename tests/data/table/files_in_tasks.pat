"""Files opened, read, written and closed by 8 tasks at once, 8,000
times: std.fs flushes every stream before it opens a file while other
tasks close theirs, and std.table's readers open and close their own."""

from std.table import byte_reader, line_reader
from std.task import set_threads

def touch(i: int) -> int throws IoError:
    """Read the shared file three ways, write and read back a file of one's own.

    i: the task's number.
    returns: the bytes read.
    throws IoError: a file cannot be read or written.
    """
    var n = len(read_file("tasks_shared.txt")?)
    var lr = line_reader("tasks_shared.txt")
    while lr.next_line():
        n += lr.len()
    lr.close()
    var br = byte_reader("tasks_shared.txt")
    n += br.read_at(0, 4)
    br.close()
    var mine = f"tasks_{i % 8}.txt"
    write_file(mine, "x")?
    return n

def main() throws IoError:
    """Run the tasks; print the bytes they read.

    throws IoError: a file cannot be read or written.
    """
    set_threads(8)
    write_file("tasks_shared.txt", "ab\ncd\n")?
    var total = 0
    for round in range(4):
        for n in par_map(list(range(2000)), lambda i: touch(i)):
            total += n
    print(total)
    remove("tasks_shared.txt")?
    for i in range(8):
        remove(f"tasks_{i}.txt")?
