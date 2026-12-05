"""Float fields read as float(s) reads them: f.csv's column x against the
correctly rounded bits in its columns hi and lo (the high and low 32 bits),
through read_df and through `p.parse_float` on each line."""

from std.dataframe import read_df
from std.fs import read_file

def main() throws IoError, ValueError:
    """Count the fields whose value differs from the expected bits.

    throws IoError: the file cannot be read.
    throws ValueError: the file does not parse.
    """
    var df = read_df("f.csv")
    var xs = df.column("x").unwrap().floats()
    var his = df.column("hi").unwrap().floats()
    var los = df.column("lo").unwrap().floats()
    var bad_df = 0
    for i in range(len(xs)):
        var want = (uint64(int(his[i])) << 32) | uint64(int(los[i]))
        if xs[i].to_bits() != want:
            if bad_df < 3:
                print("read_df", i, xs[i], f"{want:016x}")
            bad_df += 1
    var text = read_file("f.csv")?
    var n = text.byte_len()
    var bad_ptr = 0
    var row = -1
    var start = 0
    unsafe:
        var p = text.text_ptr()
        for i in range(n):
            if p[i] == uint8(10):
                start = i + 1
                row += 1
            elif p[i] == uint8(44) and start >= 0 and row >= 0:
                var x = p.parse_float(start, i).unwrap()
                var want = (uint64(int(his[row])) << 32) | uint64(int(los[row]))
                if x.to_bits() != want:
                    bad_ptr += 1
                start = -1
    print(len(xs), "fields:", bad_df, "differ through read_df,", bad_ptr, "through parse_float")
