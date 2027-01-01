"""The archives tests/data/zip/read.pat reads, made by Python's zipfile
in the current directory: plain.zip (stored, deflated, empty, a
directory, a UTF-8 name, bzip2), z64.zip (ZIP64 extra fields and end
records, forced), cp437.zip (a name without the UTF-8 flag), badcrc.zip
(a stored entry's byte changed), cut.zip (plain.zip cut short), big.zip
(entries over 1 MiB), bigsize.zip (plain.zip with an entry's size made
2 GiB in its central directory), and expected.txt (what read.pat prints: each entry as Python reads it)."""
import zipfile

data = bytes((i * 7 + i // 13) % 256 for i in range(20000))
text = b"".join(b"line %d\n" % i for i in range(3000))
when = (2020, 5, 17, 13, 45, 58)


def add(z, name, b, method, date_time=when, force=False):
    zi = zipfile.ZipInfo(name, date_time)
    zi.compress_type = method
    with z.open(zi, "w", force_zip64=force) as f:
        f.write(b)


with zipfile.ZipFile("plain.zip", "w") as z:
    add(z, "stored.bin", data, zipfile.ZIP_STORED)
    add(z, "deflated.txt", text, zipfile.ZIP_DEFLATED, (2021, 12, 31, 23, 59, 2))
    add(z, "empty.txt", b"", zipfile.ZIP_DEFLATED, (1980, 1, 1, 0, 0, 0))
    z.writestr(zipfile.ZipInfo("dir/", (2022, 2, 2, 2, 2, 2)), b"")
    add(z, "dir/été.txt", "café".encode(), zipfile.ZIP_DEFLATED)
    add(z, "bz.txt", b"bzip2", zipfile.ZIP_BZIP2)

with zipfile.ZipFile("cp437.zip", "w") as z:
    add(z, "Ab.txt", b"cp437", zipfile.ZIP_STORED)
raw = open("cp437.zip", "rb").read().replace(b"Ab.txt", b"\x80\x94.txt")
open("cp437.zip", "wb").write(raw)

# ZIP64 everywhere: with its limits at 0, zipfile writes the ZIP64 extra
# fields of every entry and the ZIP64 end records
zipfile.ZIP64_LIMIT = 0
zipfile.ZIP_FILECOUNT_LIMIT = 0
with zipfile.ZipFile("z64.zip", "w") as z:
    add(z, "a.bin", data, zipfile.ZIP_STORED, force=True)
    add(z, "b.txt", text, zipfile.ZIP_DEFLATED, force=True)
    add(z, "c.txt", b"", zipfile.ZIP_DEFLATED, force=True)

raw = bytearray(open("plain.zip", "rb").read())
info = zipfile.ZipFile("plain.zip").getinfo("stored.bin")
raw[info.header_offset + 30 + len("stored.bin") + 100] ^= 1
open("badcrc.zip", "wb").write(bytes(raw))
open("cut.zip", "wb").write(open("plain.zip", "rb").read()[:5000])

# entries over the first room a whole read takes (1 MiB), stored and
# deflated, one of them of that room's size exactly (zipfile's limits
# back to theirs: no ZIP64 there)
zipfile.ZIP64_LIMIT = (1 << 31) - 1
zipfile.ZIP_FILECOUNT_LIMIT = (1 << 16) - 1
noise = bytes((i * i * 31 + i // 7) % 251 for i in range(1200001))
with zipfile.ZipFile("big.zip", "w") as z:
    add(z, "s.bin", noise, zipfile.ZIP_STORED)
    add(z, "d.bin", noise + text, zipfile.ZIP_DEFLATED)
    add(z, "m.bin", data[:16384] * 64, zipfile.ZIP_DEFLATED)

# deflated.txt's size in the central directory made 2 GiB less 36,646
# bytes: read and found short, with no room of that size taken first
raw = bytearray(open("plain.zip", "rb").read())
at = raw.find(b"PK\x01\x02")
while raw[at + 46 : at + 46 + len("deflated.txt")] != b"deflated.txt":
    at = raw.find(b"PK\x01\x02", at + 1)
raw[at + 24 : at + 28] = (2147447002).to_bytes(4, "little")
open("bigsize.zip", "wb").write(bytes(raw))



def line(i, rest):
    d = ", ".join(str(x) for x in i.date_time)
    return f"{i.filename} {i.file_size} {i.compress_size} {i.compress_type} ({d}) {i.CRC} {str(i.is_dir()).lower()} {rest}\n"


# what read.pat prints, each entry as Python reads it (the sum of its
# bytes), the errors as std.zip words them
with open("expected.txt", "w", encoding="utf-8", newline="\n") as out:
    for f in ["plain.zip", "z64.zip", "cp437.zip", "badcrc.zip", "big.zip", "bigsize.zip"]:
        out.write(f"== {f}\n")
        for i in zipfile.ZipFile(f).infolist():
            if f == "bigsize.zip" and i.filename == "deflated.txt":
                rest = f'IoError("zip read {i.filename} in {f}: {len(text)} bytes where the archive gives {i.file_size}")'
            elif i.compress_type == zipfile.ZIP_BZIP2:
                rest = f'IoError("zip read {i.filename} in {f}: compression method 12 is not supported (stored and deflated are)")'
            elif f == "badcrc.zip" and i.filename == "stored.bin":
                rest = f'IoError("zip read {i.filename} in {f}: bad CRC-32")'
            else:
                rest = f"{sum(zipfile.ZipFile(f).read(i))} true"
            out.write(line(i, rest))
    out.write("""== cut.zip
IoError("zip_open cut.zip: not a zip file")
== missing.zip
IoError("zip_open missing.zip: No such file or directory (os error 2)")
== read.pat
IoError("zip_open read.pat: not a zip file")
[stored.bin, deflated.txt, empty.txt, dir/, dir/\u00e9t\u00e9.txt, bz.txt]
Err(IoError("zip read nope in plain.zip: no such entry"))
true false
Ok(café)
28890
Err(IoError("zip read stored.bin in plain.zip: not UTF-8 text"))
10
Err(IoError("zip read stored.bin in plain.zip: the archive is closed"))
""")
