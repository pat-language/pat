# names: Figure Axes Layer colormap pcoa_from_dist
# calls: stats names
"""std.plot: scientific graphs in pure pat, written as SVG, PNG or PDF.

A `Figure` holds `Axes`; an axes holds `Layer`s (line, scatter, bars,
heat, radar, km, annotations...). `fig.savefig("out.svg")`, `("out.png")`
or `("out.pdf")` renders. Everything is pure pat — the same code runs in
the interpreter and in every compiled mode, so the output files are
byte-identical. PNG and PDF use zlib through the runtime's extern C
symbols, and a file is written as std.fs writes one (`pat_fs_fopen`,
`pat_stream_write`).

A figure is laid out into a scene of primitives (paths, circles, texts,
cells); the three writers draw the same scene. The plots follow
docs/design/plot.md's bioinformatics gallery.
"""

extern "C":
    fn __c_memcpy(dest: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]
    fn __c_memset(dest: ptr[uint8], c: int32, n: int) -> ptr[uint8]
    fn __c_compress2(dest: ptr[uint8], dest_len: ptr[int], src: ptr[uint8], n: int, level: int32) -> int32
    fn __c_crc32(crc: int, buf: ptr[uint8], n: uint32) -> int
    fn __c_pat_fs_fopen(path: str, n: int, mode: str) -> int
    fn __c_pat_stream_write(f: ptr[uint8], text: ptr[uint8], n: int) -> int
    fn __c_pat_fclose(f: ptr[uint8]) -> int32

# ---------------------------------------------------------------- buffers

def __pbuf_new() -> ptr[int]:
    """An empty byte buffer: its words are the bytes' address, the length
    and the capacity.

    returns: it.
    """
    unsafe:
        var b: ptr[int] = alloc(3)
        var t: ptr[uint8] = alloc(64)
        b[0] = t.addr()
        b[2] = 64
        return b

def __pbuf_room(b: ptr[int], n: int) -> ptr[uint8]:
    """Make room for more bytes.

    b: the buffer.
    n: how many.
    returns: where they go (the buffer's end).
    """
    unsafe:
        var t: ptr[uint8] = ptr_at(b[0])
        if b[2] - b[1] < n:
            var cap = b[2] * 2
            while cap - b[1] < n:
                cap = cap * 2
            t = t.resize(cap)
            b[0] = t.addr()
            b[2] = cap
        return t.offset(b[1])

def __pbuf_tag(b: ptr[int], typ: str):
    """Append a 4-letter PNG chunk tag's bytes.

    b: the buffer.
    typ: the tag.
    """
    unsafe:
        var r = __pbuf_room(b, 4)
        for k in range(4):
            r[k] = typ.byte(k)
        b[1] = b[1] + 4

def __pbuf_putb(b: ptr[int], src: ptr[uint8], n: int):
    """Append n raw bytes.

    b: the buffer.
    src: the bytes.
    n: how many.
    """
    unsafe:
        __c_memcpy(__pbuf_room(b, n), src, n)
        b[1] = b[1] + n

def __pbuf_free(b: ptr[int]):
    """Free a buffer and its bytes.

    b: the buffer.
    """
    unsafe:
        var t: ptr[uint8] = ptr_at(b[0])
        t.free()
        b.free()

def __pbuf_text(b: ptr[int], s: str):
    """Append a string's bytes.

    b: the buffer.
    s: the string.
    """
    var n = s.byte_len()
    if n > 0:
        unsafe:
            __pbuf_putb(b, s.text_ptr(), n)

def __pbuf_save(b: ptr[int], path: str) throws IoError:
    """Write a buffer to a file, then free it.

    b: the buffer.
    path: the file (created or truncated).
    throws IoError: it cannot be opened, or not written whole.
    """
    if __name_holds_nul(path):
        __pbuf_free(b)
        raise __nul_error("std.plot: cannot open", path)
    __files_settle()
    unsafe:
        var opened = __c_pat_fs_fopen(path, path.byte_len(), "wb")
        if opened < 0:
            __pbuf_free(b)
            raise IoError("std.plot: cannot open " + path + " for writing")
        var f: ptr[uint8] = ptr_at(opened)
        var e = __c_pat_stream_write(f, ptr_at(b[0]), b[1])
        var shut = __c_pat_fclose(f)
        __pbuf_free(b)
        if e != 0 or int(shut) != 0:
            raise IoError("std.plot: cannot write " + path)

def __compressed(to: ptr[uint8], src: ptr[uint8], n: int) -> int:
    """Compress bytes with zlib, as a PNG's are.

    to: where they go, `__compressed_room(n)` bytes.
    src: the bytes.
    n: how many.
    returns: how many there are compressed.
    """
    unsafe:
        var len: ptr[int] = alloc(1)
        len[0] = __compressed_room(n)
        if int(__c_compress2(to, len, src, n, 6)) != 0:
            # zlib has no room to work in
            panic("out of memory")
        var done = len[0]
        len.free()
        return done

def __compressed_room(n: int) -> int:
    """The most bytes that n bytes compressed take.

    n: how many.
    returns: the room for them.
    """
    return n + n / 1000 + 64

def __pbuf_deflate(b: ptr[int]) -> ptr[int]:
    """A buffer's bytes compressed with zlib, as a PNG's are.

    b: the buffer (freed).
    returns: the compressed bytes' buffer.
    """
    unsafe:
        var n = b[1]
        var z = __pbuf_new()
        z[1] = __compressed(__pbuf_room(z, __compressed_room(n)), ptr_at(b[0]), n)
        __pbuf_free(b)
        return z

def __sb_new() -> list[str]:
    """An empty string-parts buffer (the SVG builder).

    returns: it.
    """
    return []

def __sb_puts(b: var list[str], s: str):
    """Append a string.

    b: the buffer.
    s: the string.
    """
    b.append(s)

def __sb_puti(b: var list[str], x: int):
    """Append an int as decimal text.

    b: the buffer.
    x: the int.
    """
    __sb_puts(b, str(x))

def __sb_putf(b: var list[str], x: float, nd: int):
    """Append a float as fixed-decimal text.

    b: the buffer.
    x: the float.
    nd: the decimals.
    """
    __sb_puts(b, __fmtf(x, nd))

def __sb_str(b: var list[str]) -> str:
    """The parts joined into one string.

    b: the buffer.
    returns: the string.
    """
    return "".join(b)
# ---------------------------------------------------------------- numbers

def __absf(x: float) -> float:
    """|x|.

    x: the float.
    returns: its absolute value.
    """
    if x < 0.0:
        return -x
    return x

def __fmtf(x: float, nd: int) -> str:
    """A float as fixed-decimal text (no exponent; deterministic in every
    mode, unlike str(float)).

    x: the float.
    nd: the decimals.
    returns: the text.
    """
    if isnan(x):
        return "nan"
    var neg = false
    var ax = x
    if ax < 0.0:
        neg = true
        ax = -ax
    var scale = 1.0
    for i in range(nd):
        scale = scale * 10.0
    var v = floor(ax * scale + 0.5)
    var ip = floor(v / scale)
    var rem = v - ip * scale
    var s = str(int(ip))
    if nd > 0:
        s = s + "."
        var fs = str(int(rem))
        while fs.len() < nd:
            fs = "0" + fs
        s = s + fs
    if neg:
        s = "-" + s
    return s

def __lgamma(x: float) -> float:
    """log Gamma(x), the Lanczos approximation.

    x: the argument (> 0).
    returns: ln Gamma(x).
    """
    var c = [
        0.99999999999980993,
        676.5203681218851,
        -1259.1392167224028,
        771.32342877765313,
        -176.61502916214059,
        12.507343278686905,
        -0.13857109526572012,
        9.9843695780195716e-6,
        1.5056327351493116e-7,
    ]
    if x < 0.5:
        return log(pi / sin(pi * x)) - __lgamma(1.0 - x)
    var xx = x - 1.0
    var a = c[0]
    var t = xx + 7.5
    for i in range(1, 9):
        a = a + c[i] / (xx + float(i))
    return 0.5 * log(2.0 * pi) + (xx + 0.5) * log(t) - t + log(a)

def __gammq(a: float, x: float) -> float:
    """The regularized upper incomplete gamma Q(a, x) = Gamma(a, x) /
    Gamma(a); the chi-square survival function is Q(df/2, x/2).

    a: the shape (> 0).
    x: the argument (>= 0).
    returns: Q(a, x).
    """
    if x < 0.0 or a <= 0.0:
        return 1.0
    if x == 0.0:
        return 1.0
    if x < a + 1.0:
        # series for P(a, x); Q = 1 - P
        var ap = a
        var sum = 1.0 / a
        var dlt = sum
        var i = 0
        while i < 1000:
            ap = ap + 1.0
            dlt = dlt * (x / ap)
            sum = sum + dlt
            if __absf(dlt) < __absf(sum) * 1e-14:
                break
            i = i + 1
        var p = sum * exp(-x + a * log(x) - __lgamma(a))
        return 1.0 - p
    # continued fraction for Q(a, x)
    var b = x + 1.0 - a
    var c = 1e30
    var d = 1.0 / b
    var h = d
    var i = 1
    while i < 1000:
        var an = -float(i) * (float(i) - a)
        b = b + 2.0
        d = an * d + b
        if __absf(d) < 1e-30:
            d = 1e-30
        c = b + an / c
        if __absf(c) < 1e-30:
            c = 1e-30
        d = 1.0 / d
        var dlt2 = d * c
        h = h * dlt2
        if __absf(dlt2 - 1.0) < 1e-14:
            break
        i = i + 1
    return exp(-x + a * log(x) - __lgamma(a)) * h

def __argsort(xs: list[float]) -> list[int]:
    """The indices that would sort xs (mergesort, stable).

    xs: the values.
    returns: the permutation.
    """
    var n = xs.len()
    var idx: list[int] = []
    for i in range(n):
        idx.append(i)
    var aux: list[int] = []
    for i in range(n):
        aux.append(0)
    var w = 1
    while w < n:
        var i = 0
        while i < n:
            var lo = i
            var mid = i + w
            if mid > n:
                mid = n
            var hi = i + 2 * w
            if hi > n:
                hi = n
            var a = lo
            var b = mid
            var k = lo
            while a < mid and b < hi:
                if xs[idx[b]] < xs[idx[a]]:
                    aux[k] = idx[b]
                    b = b + 1
                else:
                    aux[k] = idx[a]
                    a = a + 1
                k = k + 1
            while a < mid:
                aux[k] = idx[a]
                a = a + 1
                k = k + 1
            while b < hi:
                aux[k] = idx[b]
                b = b + 1
                k = k + 1
            i = i + 2 * w
        var tmp = idx
        idx = aux
        aux = tmp
        w = w * 2
    return idx.clone()

# ---------------------------------------------------------------- colors

def __rgb_hex(c: int) -> str:
    """A packed 0xRRGGBB color as "#rrggbb".

    c: the packed color.
    returns: the hex text.
    """
    var r = (c >> 16) & 0xFF
    var g = (c >> 8) & 0xFF
    var b = c & 0xFF
    var h = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f"]
    return "#" + h[r >> 4] + h[r & 15] + h[g >> 4] + h[g & 15] + h[b >> 4] + h[b & 15]

def __cmap_color(lut: list[int], t: float) -> int:
    """A colormap lookup with linear interpolation.

    lut: the 256-entry lookup table of packed colors.
    t: the position in [0, 1].
    returns: the packed color.
    """
    var tt = t
    if isnan(tt) or tt < 0.0:
        tt = 0.0
    if tt > 1.0:
        tt = 1.0
    var x = tt * 255.0
    var i = int(floor(x))
    if i > 254:
        i = 254
    var f = x - float(i)
    var c0 = lut[i]
    var c1 = lut[i + 1]
    var r = int(float((c0 >> 16) & 0xFF) * (1.0 - f) + float((c1 >> 16) & 0xFF) * f)
    var g = int(float((c0 >> 8) & 0xFF) * (1.0 - f) + float((c1 >> 8) & 0xFF) * f)
    var b = int(float(c0 & 0xFF) * (1.0 - f) + float(c1 & 0xFF) * f)
    return (r << 16) | (g << 8) | b

VIRIDIS = [
    0x440154,
    0x440256,
    0x450457,
    0x450559,
    0x46075a,
    0x46085c,
    0x460a5d,
    0x460b5e,
    0x470d60,
    0x470e61,
    0x471063,
    0x471164,
    0x471365,
    0x481467,
    0x481668,
    0x481769,
    0x48186a,
    0x481a6c,
    0x481b6d,
    0x481c6e,
    0x481d6f,
    0x481f70,
    0x482071,
    0x482173,
    0x482374,
    0x482475,
    0x482576,
    0x482677,
    0x482878,
    0x482979,
    0x472a7a,
    0x472c7a,
    0x472d7b,
    0x472e7c,
    0x472f7d,
    0x46307e,
    0x46327e,
    0x46337f,
    0x463480,
    0x453581,
    0x453781,
    0x453882,
    0x443983,
    0x443a83,
    0x443b84,
    0x433d84,
    0x433e85,
    0x423f85,
    0x424086,
    0x424186,
    0x414287,
    0x414487,
    0x404588,
    0x404688,
    0x3f4788,
    0x3f4889,
    0x3e4989,
    0x3e4a89,
    0x3e4c8a,
    0x3d4d8a,
    0x3d4e8a,
    0x3c4f8a,
    0x3c508b,
    0x3b518b,
    0x3b528b,
    0x3a538b,
    0x3a548c,
    0x39558c,
    0x39568c,
    0x38588c,
    0x38598c,
    0x375a8c,
    0x375b8d,
    0x365c8d,
    0x365d8d,
    0x355e8d,
    0x355f8d,
    0x34608d,
    0x34618d,
    0x33628d,
    0x33638d,
    0x32648e,
    0x32658e,
    0x31668e,
    0x31678e,
    0x31688e,
    0x30698e,
    0x306a8e,
    0x2f6b8e,
    0x2f6c8e,
    0x2e6d8e,
    0x2e6e8e,
    0x2e6f8e,
    0x2d708e,
    0x2d718e,
    0x2c718e,
    0x2c728e,
    0x2c738e,
    0x2b748e,
    0x2b758e,
    0x2a768e,
    0x2a778e,
    0x2a788e,
    0x29798e,
    0x297a8e,
    0x297b8e,
    0x287c8e,
    0x287d8e,
    0x277e8e,
    0x277f8e,
    0x27808e,
    0x26818e,
    0x26828e,
    0x26828e,
    0x25838e,
    0x25848e,
    0x25858e,
    0x24868e,
    0x24878e,
    0x23888e,
    0x23898e,
    0x238a8d,
    0x228b8d,
    0x228c8d,
    0x228d8d,
    0x218e8d,
    0x218f8d,
    0x21908d,
    0x21918c,
    0x20928c,
    0x20928c,
    0x20938c,
    0x1f948c,
    0x1f958b,
    0x1f968b,
    0x1f978b,
    0x1f988b,
    0x1f998a,
    0x1f9a8a,
    0x1e9b8a,
    0x1e9c89,
    0x1e9d89,
    0x1f9e89,
    0x1f9f88,
    0x1fa088,
    0x1fa188,
    0x1fa187,
    0x1fa287,
    0x20a386,
    0x20a486,
    0x21a585,
    0x21a685,
    0x22a785,
    0x22a884,
    0x23a983,
    0x24aa83,
    0x25ab82,
    0x25ac82,
    0x26ad81,
    0x27ad81,
    0x28ae80,
    0x29af7f,
    0x2ab07f,
    0x2cb17e,
    0x2db27d,
    0x2eb37c,
    0x2fb47c,
    0x31b57b,
    0x32b67a,
    0x34b679,
    0x35b779,
    0x37b878,
    0x38b977,
    0x3aba76,
    0x3bbb75,
    0x3dbc74,
    0x3fbc73,
    0x40bd72,
    0x42be71,
    0x44bf70,
    0x46c06f,
    0x48c16e,
    0x4ac16d,
    0x4cc26c,
    0x4ec36b,
    0x50c46a,
    0x52c569,
    0x54c568,
    0x56c667,
    0x58c765,
    0x5ac864,
    0x5cc863,
    0x5ec962,
    0x60ca60,
    0x63cb5f,
    0x65cb5e,
    0x67cc5c,
    0x69cd5b,
    0x6ccd5a,
    0x6ece58,
    0x70cf57,
    0x73d056,
    0x75d054,
    0x77d153,
    0x7ad151,
    0x7cd250,
    0x7fd34e,
    0x81d34d,
    0x84d44b,
    0x86d549,
    0x89d548,
    0x8bd646,
    0x8ed645,
    0x90d743,
    0x93d741,
    0x95d840,
    0x98d83e,
    0x9bd93c,
    0x9dd93b,
    0xa0da39,
    0xa2da37,
    0xa5db36,
    0xa8db34,
    0xaadc32,
    0xaddc30,
    0xb0dd2f,
    0xb2dd2d,
    0xb5de2b,
    0xb8de29,
    0xbade28,
    0xbddf26,
    0xc0df25,
    0xc2df23,
    0xc5e021,
    0xc8e020,
    0xcae11f,
    0xcde11d,
    0xd0e11c,
    0xd2e21b,
    0xd5e21a,
    0xd8e219,
    0xdae319,
    0xdde318,
    0xdfe318,
    0xe2e418,
    0xe5e419,
    0xe7e419,
    0xeae51a,
    0xece51b,
    0xefe51c,
    0xf1e51d,
    0xf4e61e,
    0xf6e620,
    0xf8e621,
    0xfbe723,
    0xfde725,
]
MAGMA = [
    0x000004,
    0x010005,
    0x010106,
    0x010108,
    0x020109,
    0x02020b,
    0x02020d,
    0x03030f,
    0x030312,
    0x040414,
    0x050416,
    0x060518,
    0x06051a,
    0x07061c,
    0x08071e,
    0x090720,
    0x0a0822,
    0x0b0924,
    0x0c0926,
    0x0d0a29,
    0x0e0b2b,
    0x100b2d,
    0x110c2f,
    0x120d31,
    0x130d34,
    0x140e36,
    0x150e38,
    0x160f3b,
    0x180f3d,
    0x19103f,
    0x1a1042,
    0x1c1044,
    0x1d1147,
    0x1e1149,
    0x20114b,
    0x21114e,
    0x221150,
    0x241253,
    0x251255,
    0x271258,
    0x29115a,
    0x2a115c,
    0x2c115f,
    0x2d1161,
    0x2f1163,
    0x311165,
    0x331067,
    0x341069,
    0x36106b,
    0x38106c,
    0x390f6e,
    0x3b0f70,
    0x3d0f71,
    0x3f0f72,
    0x400f74,
    0x420f75,
    0x440f76,
    0x451077,
    0x471078,
    0x491078,
    0x4a1079,
    0x4c117a,
    0x4e117b,
    0x4f127b,
    0x51127c,
    0x52137c,
    0x54137d,
    0x56147d,
    0x57157e,
    0x59157e,
    0x5a167e,
    0x5c167f,
    0x5d177f,
    0x5f187f,
    0x601880,
    0x621980,
    0x641a80,
    0x651a80,
    0x671b80,
    0x681c81,
    0x6a1c81,
    0x6b1d81,
    0x6d1d81,
    0x6e1e81,
    0x701f81,
    0x721f81,
    0x732081,
    0x752181,
    0x762181,
    0x782281,
    0x792282,
    0x7b2382,
    0x7c2382,
    0x7e2482,
    0x802582,
    0x812581,
    0x832681,
    0x842681,
    0x862781,
    0x882781,
    0x892881,
    0x8b2981,
    0x8c2981,
    0x8e2a81,
    0x902a81,
    0x912b81,
    0x932b80,
    0x942c80,
    0x962c80,
    0x982d80,
    0x992d80,
    0x9b2e7f,
    0x9c2e7f,
    0x9e2f7f,
    0xa02f7f,
    0xa1307e,
    0xa3307e,
    0xa5317e,
    0xa6317d,
    0xa8327d,
    0xaa337d,
    0xab337c,
    0xad347c,
    0xae347b,
    0xb0357b,
    0xb2357b,
    0xb3367a,
    0xb5367a,
    0xb73779,
    0xb83779,
    0xba3878,
    0xbc3978,
    0xbd3977,
    0xbf3a77,
    0xc03a76,
    0xc23b75,
    0xc43c75,
    0xc53c74,
    0xc73d73,
    0xc83e73,
    0xca3e72,
    0xcc3f71,
    0xcd4071,
    0xcf4070,
    0xd0416f,
    0xd2426f,
    0xd3436e,
    0xd5446d,
    0xd6456c,
    0xd8456c,
    0xd9466b,
    0xdb476a,
    0xdc4869,
    0xde4968,
    0xdf4a68,
    0xe04c67,
    0xe24d66,
    0xe34e65,
    0xe44f64,
    0xe55064,
    0xe75263,
    0xe85362,
    0xe95462,
    0xea5661,
    0xeb5760,
    0xec5860,
    0xed5a5f,
    0xee5b5e,
    0xef5d5e,
    0xf05f5e,
    0xf1605d,
    0xf2625d,
    0xf2645c,
    0xf3655c,
    0xf4675c,
    0xf4695c,
    0xf56b5c,
    0xf66c5c,
    0xf66e5c,
    0xf7705c,
    0xf7725c,
    0xf8745c,
    0xf8765c,
    0xf9785d,
    0xf9795d,
    0xf97b5d,
    0xfa7d5e,
    0xfa7f5e,
    0xfa815f,
    0xfb835f,
    0xfb8560,
    0xfb8761,
    0xfc8961,
    0xfc8a62,
    0xfc8c63,
    0xfc8e64,
    0xfc9065,
    0xfd9266,
    0xfd9467,
    0xfd9668,
    0xfd9869,
    0xfd9a6a,
    0xfd9b6b,
    0xfe9d6c,
    0xfe9f6d,
    0xfea16e,
    0xfea36f,
    0xfea571,
    0xfea772,
    0xfea973,
    0xfeaa74,
    0xfeac76,
    0xfeae77,
    0xfeb078,
    0xfeb27a,
    0xfeb47b,
    0xfeb67c,
    0xfeb77e,
    0xfeb97f,
    0xfebb81,
    0xfebd82,
    0xfebf84,
    0xfec185,
    0xfec287,
    0xfec488,
    0xfec68a,
    0xfec88c,
    0xfeca8d,
    0xfecc8f,
    0xfecd90,
    0xfecf92,
    0xfed194,
    0xfed395,
    0xfed597,
    0xfed799,
    0xfed89a,
    0xfdda9c,
    0xfddc9e,
    0xfddea0,
    0xfde0a1,
    0xfde2a3,
    0xfde3a5,
    0xfde5a7,
    0xfde7a9,
    0xfde9aa,
    0xfdebac,
    0xfcecae,
    0xfceeb0,
    0xfcf0b2,
    0xfcf2b4,
    0xfcf4b6,
    0xfcf6b8,
    0xfcf7b9,
    0xfcf9bb,
    0xfcfbbd,
    0xfcfdbf,
]
INFERNO = [
    0x000004,
    0x010005,
    0x010106,
    0x010108,
    0x02010a,
    0x02020c,
    0x02020e,
    0x030210,
    0x040312,
    0x040314,
    0x050417,
    0x060419,
    0x07051b,
    0x08051d,
    0x09061f,
    0x0a0722,
    0x0b0724,
    0x0c0826,
    0x0d0829,
    0x0e092b,
    0x10092d,
    0x110a30,
    0x120a32,
    0x140b34,
    0x150b37,
    0x160b39,
    0x180c3c,
    0x190c3e,
    0x1b0c41,
    0x1c0c43,
    0x1e0c45,
    0x1f0c48,
    0x210c4a,
    0x230c4c,
    0x240c4f,
    0x260c51,
    0x280b53,
    0x290b55,
    0x2b0b57,
    0x2d0b59,
    0x2f0a5b,
    0x310a5c,
    0x320a5e,
    0x340a5f,
    0x360961,
    0x380962,
    0x390963,
    0x3b0964,
    0x3d0965,
    0x3e0966,
    0x400a67,
    0x420a68,
    0x440a68,
    0x450a69,
    0x470b6a,
    0x490b6a,
    0x4a0c6b,
    0x4c0c6b,
    0x4d0d6c,
    0x4f0d6c,
    0x510e6c,
    0x520e6d,
    0x540f6d,
    0x550f6d,
    0x57106e,
    0x59106e,
    0x5a116e,
    0x5c126e,
    0x5d126e,
    0x5f136e,
    0x61136e,
    0x62146e,
    0x64156e,
    0x65156e,
    0x67166e,
    0x69166e,
    0x6a176e,
    0x6c186e,
    0x6d186e,
    0x6f196e,
    0x71196e,
    0x721a6e,
    0x741a6e,
    0x751b6e,
    0x771c6d,
    0x781c6d,
    0x7a1d6d,
    0x7c1d6d,
    0x7d1e6d,
    0x7f1e6c,
    0x801f6c,
    0x82206c,
    0x84206b,
    0x85216b,
    0x87216b,
    0x88226a,
    0x8a226a,
    0x8c2369,
    0x8d2369,
    0x8f2469,
    0x902568,
    0x922568,
    0x932667,
    0x952667,
    0x972766,
    0x982766,
    0x9a2865,
    0x9b2964,
    0x9d2964,
    0x9f2a63,
    0xa02a63,
    0xa22b62,
    0xa32c61,
    0xa52c60,
    0xa62d60,
    0xa82e5f,
    0xa92e5e,
    0xab2f5e,
    0xad305d,
    0xae305c,
    0xb0315b,
    0xb1325a,
    0xb3325a,
    0xb43359,
    0xb63458,
    0xb73557,
    0xb93556,
    0xba3655,
    0xbc3754,
    0xbd3853,
    0xbf3952,
    0xc03a51,
    0xc13a50,
    0xc33b4f,
    0xc43c4e,
    0xc63d4d,
    0xc73e4c,
    0xc83f4b,
    0xca404a,
    0xcb4149,
    0xcc4248,
    0xce4347,
    0xcf4446,
    0xd04545,
    0xd24644,
    0xd34743,
    0xd44842,
    0xd54a41,
    0xd74b3f,
    0xd84c3e,
    0xd94d3d,
    0xda4e3c,
    0xdb503b,
    0xdd513a,
    0xde5238,
    0xdf5337,
    0xe05536,
    0xe15635,
    0xe25734,
    0xe35933,
    0xe45a31,
    0xe55c30,
    0xe65d2f,
    0xe75e2e,
    0xe8602d,
    0xe9612b,
    0xea632a,
    0xeb6429,
    0xeb6628,
    0xec6726,
    0xed6925,
    0xee6a24,
    0xef6c23,
    0xef6e21,
    0xf06f20,
    0xf1711f,
    0xf1731d,
    0xf2741c,
    0xf3761b,
    0xf37819,
    0xf47918,
    0xf57b17,
    0xf57d15,
    0xf67e14,
    0xf68013,
    0xf78212,
    0xf78410,
    0xf8850f,
    0xf8870e,
    0xf8890c,
    0xf98b0b,
    0xf98c0a,
    0xf98e09,
    0xfa9008,
    0xfa9207,
    0xfa9407,
    0xfb9606,
    0xfb9706,
    0xfb9906,
    0xfb9b06,
    0xfb9d07,
    0xfc9f07,
    0xfca108,
    0xfca309,
    0xfca50a,
    0xfca60c,
    0xfca80d,
    0xfcaa0f,
    0xfcac11,
    0xfcae12,
    0xfcb014,
    0xfcb216,
    0xfcb418,
    0xfbb61a,
    0xfbb81d,
    0xfbba1f,
    0xfbbc21,
    0xfbbe23,
    0xfac026,
    0xfac228,
    0xfac42a,
    0xfac62d,
    0xf9c72f,
    0xf9c932,
    0xf9cb35,
    0xf8cd37,
    0xf8cf3a,
    0xf7d13d,
    0xf7d340,
    0xf6d543,
    0xf6d746,
    0xf5d949,
    0xf5db4c,
    0xf4dd4f,
    0xf4df53,
    0xf4e156,
    0xf3e35a,
    0xf3e55d,
    0xf2e661,
    0xf2e865,
    0xf2ea69,
    0xf1ec6d,
    0xf1ed71,
    0xf1ef75,
    0xf1f179,
    0xf2f27d,
    0xf2f482,
    0xf3f586,
    0xf3f68a,
    0xf4f88e,
    0xf5f992,
    0xf6fa96,
    0xf8fb9a,
    0xf9fc9d,
    0xfafda1,
    0xfcffa4,
]
PLASMA = [
    0x0d0887,
    0x100788,
    0x130789,
    0x16078a,
    0x19068c,
    0x1b068d,
    0x1d068e,
    0x20068f,
    0x220690,
    0x240691,
    0x260591,
    0x280592,
    0x2a0593,
    0x2c0594,
    0x2e0595,
    0x2f0596,
    0x310597,
    0x330597,
    0x350498,
    0x370499,
    0x38049a,
    0x3a049a,
    0x3c049b,
    0x3e049c,
    0x3f049c,
    0x41049d,
    0x43039e,
    0x44039e,
    0x46039f,
    0x48039f,
    0x4903a0,
    0x4b03a1,
    0x4c02a1,
    0x4e02a2,
    0x5002a2,
    0x5102a3,
    0x5302a3,
    0x5502a4,
    0x5601a4,
    0x5801a4,
    0x5901a5,
    0x5b01a5,
    0x5c01a6,
    0x5e01a6,
    0x6001a6,
    0x6100a7,
    0x6300a7,
    0x6400a7,
    0x6600a7,
    0x6700a8,
    0x6900a8,
    0x6a00a8,
    0x6c00a8,
    0x6e00a8,
    0x6f00a8,
    0x7100a8,
    0x7201a8,
    0x7401a8,
    0x7501a8,
    0x7701a8,
    0x7801a8,
    0x7a02a8,
    0x7b02a8,
    0x7d03a8,
    0x7e03a8,
    0x8004a8,
    0x8104a7,
    0x8305a7,
    0x8405a7,
    0x8606a6,
    0x8707a6,
    0x8808a6,
    0x8a09a5,
    0x8b0aa5,
    0x8d0ba5,
    0x8e0ca4,
    0x8f0da4,
    0x910ea3,
    0x920fa3,
    0x9410a2,
    0x9511a1,
    0x9613a1,
    0x9814a0,
    0x99159f,
    0x9a169f,
    0x9c179e,
    0x9d189d,
    0x9e199d,
    0xa01a9c,
    0xa11b9b,
    0xa21d9a,
    0xa31e9a,
    0xa51f99,
    0xa62098,
    0xa72197,
    0xa82296,
    0xaa2395,
    0xab2494,
    0xac2694,
    0xad2793,
    0xae2892,
    0xb02991,
    0xb12a90,
    0xb22b8f,
    0xb32c8e,
    0xb42e8d,
    0xb52f8c,
    0xb6308b,
    0xb7318a,
    0xb83289,
    0xba3388,
    0xbb3488,
    0xbc3587,
    0xbd3786,
    0xbe3885,
    0xbf3984,
    0xc03a83,
    0xc13b82,
    0xc23c81,
    0xc33d80,
    0xc43e7f,
    0xc5407e,
    0xc6417d,
    0xc7427c,
    0xc8437b,
    0xc9447a,
    0xca457a,
    0xcb4679,
    0xcc4778,
    0xcc4977,
    0xcd4a76,
    0xce4b75,
    0xcf4c74,
    0xd04d73,
    0xd14e72,
    0xd24f71,
    0xd35171,
    0xd45270,
    0xd5536f,
    0xd5546e,
    0xd6556d,
    0xd7566c,
    0xd8576b,
    0xd9586a,
    0xda5a6a,
    0xda5b69,
    0xdb5c68,
    0xdc5d67,
    0xdd5e66,
    0xde5f65,
    0xde6164,
    0xdf6263,
    0xe06363,
    0xe16462,
    0xe26561,
    0xe26660,
    0xe3685f,
    0xe4695e,
    0xe56a5d,
    0xe56b5d,
    0xe66c5c,
    0xe76e5b,
    0xe76f5a,
    0xe87059,
    0xe97158,
    0xe97257,
    0xea7457,
    0xeb7556,
    0xeb7655,
    0xec7754,
    0xed7953,
    0xed7a52,
    0xee7b51,
    0xef7c51,
    0xef7e50,
    0xf07f4f,
    0xf0804e,
    0xf1814d,
    0xf1834c,
    0xf2844b,
    0xf3854b,
    0xf3874a,
    0xf48849,
    0xf48948,
    0xf58b47,
    0xf58c46,
    0xf68d45,
    0xf68f44,
    0xf79044,
    0xf79143,
    0xf79342,
    0xf89441,
    0xf89540,
    0xf9973f,
    0xf9983e,
    0xf99a3e,
    0xfa9b3d,
    0xfa9c3c,
    0xfa9e3b,
    0xfb9f3a,
    0xfba139,
    0xfba238,
    0xfca338,
    0xfca537,
    0xfca636,
    0xfca835,
    0xfca934,
    0xfdab33,
    0xfdac33,
    0xfdae32,
    0xfdaf31,
    0xfdb130,
    0xfdb22f,
    0xfdb42f,
    0xfdb52e,
    0xfeb72d,
    0xfeb82c,
    0xfeba2c,
    0xfebb2b,
    0xfebd2a,
    0xfebe2a,
    0xfec029,
    0xfdc229,
    0xfdc328,
    0xfdc527,
    0xfdc627,
    0xfdc827,
    0xfdca26,
    0xfdcb26,
    0xfccd25,
    0xfcce25,
    0xfcd025,
    0xfcd225,
    0xfbd324,
    0xfbd524,
    0xfbd724,
    0xfad824,
    0xfada24,
    0xf9dc24,
    0xf9dd25,
    0xf8df25,
    0xf8e125,
    0xf7e225,
    0xf7e425,
    0xf6e626,
    0xf6e826,
    0xf5e926,
    0xf5eb27,
    0xf4ed27,
    0xf3ee27,
    0xf3f027,
    0xf2f227,
    0xf1f426,
    0xf1f525,
    0xf0f724,
    0xf0f921,
]

TAB10 = [
    0x1f77b4,
    0xff7f0e,
    0x2ca02c,
    0xd62728,
    0x9467bd,
    0x8c564b,
    0xe377c2,
    0x7f7f7f,
    0xbcbd22,
    0x17becf,
]

def colormap(name: str) -> list[int] throws ValueError:
    """A colormap's 256-entry lookup table of packed 0xRRGGBB colors.

    name: "viridis", "magma", "inferno", "plasma", "rdbu" (diverging,
        blue-white-red) or "gray".
    returns: the table.
    throws ValueError: unknown name.
    """
    match name:
        case "viridis":
            return VIRIDIS.clone()
        case "magma":
            return MAGMA.clone()
        case "inferno":
            return INFERNO.clone()
        case "plasma":
            return PLASMA.clone()
        case "rdbu":
            return __rdbu()
        case "gray":
            var g: list[int] = []
            for i in range(256):
                g.append((i << 16) | (i << 8) | i)
            return g
        case _:
            pass
    raise ValueError("std.plot: unknown colormap " + name)

# FONT-BEGIN (generated by tools/plot_font.py; do not edit)
# Glyph outlines of Arimo (Regular, Bold): Copyright 2026 The Arimo
# Project Authors (https://github.com/googlefonts/arimo), licensed under
# the SIL Open Font License 1.1 (runtime/std/plot_font.OFL.txt).

FONT_CHARS = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~−×µ°±≤≥·–—αβγδΔκλμσχ⁰¹²³⁴⁵⁶⁷⁸⁹⁻ ¡¢£¤¥¦§¨©ª«¬­®¯´¶¸º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖØÙÚÛÜÝÞßàáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿŒœŸ‘’‚“”„‹›…€‰•′″  "

FONT_REGULAR = [
    "Ec",
    "EcAEWBTAVpLGTVLGS9TAAEV9JkV9IAS5IAS5Jk",
    "FsAEaBTAZrPjXdPjXJTAAEURTAT5PjRtPjRZTA",
    "I6AcVBLMTtIAR/IATTLMQJLMQJMCTrMCU5O6Q9O6Q9PwVPPwWpS8YVS8W9PwcpPweBS8fvS8eXPwhpPwhpO6eBO6czMCg3MCg3LMcdLMbFIAZVIAatLMAEVZMCbFMCcRO6WpO6",
    "I6A2YHIKUwIOS1I8Q4JoQXK+TBLQTYKUUpJ2V4JYYHJUYHNMXMNUWdNaVuNhVNNoUoNuUTN0SsOOSDOxRWPURXQLRWRYTHSEU4SwYHS0YHT2aDT2aDS0cASydVSgesSOfhRsgYRKg1QUeFQEdwQzc1RNb4RoaDRtaDOObcOEcdN6dcNweBNof0NOgjMohSMChTLGhSJ0fZJCdgIQaDIKaDG5YHG5AJUDQMUCPuUdPaU0PGVnO4WYOqYHOcYHRuUCRnALenLFemLmeNL6dyMQdBMecQMraDM+aDJUcQJYdbJ1emKS",
    "OOAOWLTGbETGbFPobEN7Z1NAYkMGWHMGToMGSZNARIN6RJPoRIRXSXSPTkTGAEmtTAYRIAV1IAkPTAAQYxPoYwRAYLRoXkSQWLSQUsSQUFRpTcRBTdPoTcORUFNoUsM+WJM+XgM+YJNoYwOSAQrVLZrUJuqFI0oyH6mVH6j4H6ipIyhYJqhZLZhYNLinODjyO6mZO6o8O6qJOBrUNIAQpBLZpAMyobNbn0ODmZODk8ODkVNcjsM0jtLZjsKEkVJak8IxmXIxnuIxoZJbpAKE",
    "KrAwRJK6RIL/SfM0T0NqWhOQV+OvVnPaVOQEVPQnVORyWrSbYETEatTEdETEehSef8R4f9Q2f8QUffP1e+PXd5O7dGOocDOWbAOEZlNybQMNeJKkf6L4g1NyjFNciILgfxJyhQJAjBJAkIJAk3JIk3IFkAH6ipH6hQH6gHIKe8IaeBI6bkH2YNH2U0H2S/IqRIJeAQdlQ2dkRac1RxcASIatSIZMSIYZRuXoRUXpQnXoPvYpOtasPIbpPbcoPudHQFdkQcAOcdJsa4KnZpLgYYMZXdNRTwMeTxK6TwJ+U/JbWMI4YRI4ZYI4ahJFbmJT",
    "DEAEUhTAULPjR9PjRpTA",
    "FVAYXxEsVyFwUhG6TOIDSnJWSAKoSBMISANqSpO8TQQQUhRZV0SiXxTmafTmXkR+WNQJU0OUU1MJU0KtVbJaWAIIXRG9YgFyafEs",
    "FVAYQNEsSKFyTbG9UqIIVRJaV2KsV3MJV2OUUfQJTIR+QNTmS7TmU4SiWLRYXcQPYFO8YsNqYtMKYsKpYFJWXcICWLG5U4FwS7Es",
    "GOAPadN9YlNZWRPaT1NaR9N+U5P6QhQeRPRiVZQsVNTAXVTAXJQtbRRgb9QeXlP6",
    "JWAMahMwahJaYNJaYNMwRlMwRlN5YNN5YNRPahRPahN5hJN5hJMw",
    "EcANWBIaWAHkVvHBVcGeU1F9S5F9ToGfT/HAUWHgUXIAS/IAS/JuWBJu",
    "FVAEZRM4ZRLoRdLoRdM4",
    "EcAEV/JuV/IAS9IAS9Ju",
    "EcAEY5TmSjH2QBH2WdTm",
    "I6AQglNggkKwenJTcqH2Y5H2VEH2TLJSRQKvRRNgRQQWTHRwU8TLY9TLc2TLetRwgkQUAWdtNgdsPGdPQGcwRGbtRkaoSCY9SCXQSCWLRkVERHUnQHUGPIUHNgUGL8UnK8VIJ8WNJeXQJAY5JAbYJAcjKGdsLO",
    "I6ALgRJMgRIASdIASdJMYFJMYFRqTFP5TFROYTTAa5TAa5JM",
    "I6AvgNJMgNIARpIARpJASaJ6TjKnUsLUV9L4XQMcYhM7ZINKZrNaaONqavN5buOYcXO6c8Pcc9QHc8RBb5Rha0SBY9SBXISBV/RiU0RCUpQKRxQSSERnT/SZV6TLY9TLcQTLeFSZf2Rmf3QKf2PhfRO4esOQdhNoc8NUb1M0auMUZHLqXUK7WRKVVMJwUtJM",
    "I6A0gZLCgYJhedIscgH2Y9H2VkH2TnImRmJWRPK1UJK+UsJAY9JAbEJAcRJideKEdfLGdeL/cHMfasNAYHNAWhNAWhOOYDOOaWOObpOuc4POc5QHc4RAb3Rga0SBYxSBW6SBVxRiUoREUdQMRnQUR6RqT3SaVwTLY1TLcITLd9SafyRofzQQfyPNenOjdcN4bNNqbNNodoNffBMygYMG",
    "I6ALdxKgdxIAbJIAbJKgQxKgQxLma1TAdxTAdxLmg5Lmg5KgALTVLmbJLmbJQAbIQWbJQtbIREbNRba0RFalQ3aSQqaFQg",
    "I6AngdLmgcJ2eZI2cUH2YpH2VkH2TtIhRyJMRTKeUJKoUkJ0VvJaW4JAYtJAa+JAcRJrdiKXdjLkdiMmcRNPa8N4YxN4XoN4WpNsVqNhUtNGR9NGSrTAfNTAfNR0VPR0U1OUWoPCZXPCbgPCdJOmesOKflNYgcMn",
    "I6AfgZLmgYJ3ehI2coH2ZTH2VkH2TnJORoKnRpNQRoQHTtRpVuTLZhTLcATLdlSnfISDfzQ8dHQscSSCZfSCXESCVxQ6UcPyUdNqVMOYWlOwX+PIZxPIc0PIenOKgYNOASdjLidiMvcZNYbMOCZHOCXIOCV7NdUsM4UtL4UsLCVTKYV4JuW5JWX4I+ZNI+bOI+cZJqdiKW",
    "I6AVgNR4egQldVPkcIOkbdN1aCMYZXK8YoJiYpIAVtIAVsJGWLKOWoLWXpMmYkNwaBPDbcQWdfR0RpR0RpTAgNTA",
    "I6AigbLEgaJjefIsciH2Y7H2VYH2TZIsRYJhRZLERYMISpM4T4NmVzNwVzNyUAOAS9OtR6PaR7QWR6RnTzSZVsTLY3TLcGTLd/Saf4Rpf5QWf4PZe1OsdwN/b9N0b9NyeENmfRM4gaMKAMc9QQc8SIY3SIUySIUzQQUyPUV3O0W8OUY5OUa4OUb7Oyc8PPAQdhLNdgMOcRMwbENRY3NRWsNRVhMtUUMKUVLLUUKCVfJeWoI6Y9I6bQI6cZJddgKA",
    "I6AhgTNugSK5ePJYcIH2YVH2VwH2UNIZSoI8R9KJUpKWVgI+YZI+ayI+cJKGdcLOdhNUc4MnbZMMZ2LwYDLwWELwUnMOTIMsSVNhRgOWRhPeRgRMTdSMVYTLY1TLcgTLeZR0gSQdASdPPGdOQacBROaySCYxSCWsSCVjRWUYQqUZPeUYORVjNkWsM4YtM4Z8M4a9NKb+NccnN8dOOc",
    "EcAEV/QdV/O2S9O2S9QdAEV/JoV/IAS9IAS9Jo",
    "EcAEWBQdWBO2S/O2S/QdANWBIaWAHkVvHBVcGeU1F9S5F9ToGfT/HAUWHgUXIAS/IAS/JoWBJo",
    "JWAHhJKahJJNRlMeRlOEhJRVhJQITvNR",
    "JWAEhJP2hJOsRlOsRlP2AEhJL2hJKsRlKsRlL2",
    "JWAHhJMeRlJNRlKafBNRRlQIRlRVhJOE",
    "I6AlgpQEgoPMf3OkfGN8dNNQb9MyZuL/ZtK8W/K8XALqXjMKYCMqY1NAZmNWadNpbUN+cFOSc2OmdVPAdwPadxQAdwQ5clRabWR7ZLR7W+R7VtRYUaQ1UNP4RVP+RuRhTxSWVyTLZJTLcoTLepSWgoRiAEZ5JkZ5IAW3IAW3Jk",
    "QQBctvN6tuMcs1LSr8KGqVJdouI0mxI0lMI0kXJKjgJgjhKMjgKUjjKejiKmjlKvjdKvicJyg7JTfYI0dpI0bKI0Z1JnYcKaYdL0YcNGZfONagPUcTP9eGQmgVQmjsQmlBPMlHPMltQcoJQcmVMelwLOlxKglwKImFJ9mYJxnBJxoSJxpVKUqYK2rBLyrmMvrnN4rmPSqZQYpMRcm9SCkqSnhpSnd4Sna9RyYCQ8WZPXUuNyUvL2UuKUV9JMXMICZhHab0Gye7GyhMGyjhHFl0HYoVIEpNHMm8GgkTGJhoFye7FybIFyYVGiVgHSUBIqSgKCShL2SgOBUfP0WcRmZ5SmdUTmhnTmlYTmoHS5q0SMsTQ5tuPmAYkRN2kQOojPPIiMPngfPne4PndrPHccOobxNvbCM3bDL2bCK6bzKYcgJ2eFJ2fSJ2gbKLhgKgiZLFjALfjbMAj0MikDNCkQNi",
    "KrAIVtLOTLIAQFIAZFTAcdTAlTIAiRIAfvLOALatR4acRcaFQ6ZsQYZZP+WnMYe1MYcBQBbyQSbdQybERS",
    "KrATjrLGjqJohhI0fYIAblIASpIASpTAapTAegTAgdSWiYRriZQWiYPXhTOsgMOCeNN0g0NqiRM7jqMNALfZQKfYRDeLRcc8R0apR0VpR0VpOVapOVdAOVeNOyfYPOAJgpLOgoNKbNNKVpNKVpJMbbJMeIJMfZJtgoKO",
    "LkAmchJEhIJEjdLXl5KwkiJViFImfoH2cZH2ZAH2WpIiUMJPS7KhRoL0RpNkRoPUS7QkUMR1WnSgZATLcXTLf4TLiPSfkkRzltQci5P+iGQ8gbRcesR9cZR9YuR9WtQyUqPmUrNkUqMOVpLNWkKMYXJoaGJE",
    "LkANllNolkL4kPKoi4JXgfIseEIAa5IASpIASpTAZ7TAfgTAijRnlkQNANilNoikPqgXQveGR0Z3R0VpR0VpJMahJMc+JMezJvgkKShlLRikMQ",
    "KrAMj/JOj/IASpIASpTAjVTAjVRyVpRyVpOQiZOQiZNEVpNEVpJO",
    "JyAKVpMeVpIASpIASpTAiRTAiRRyVpRyVpNsh5Nsh5Me",
    "McAoctJEe4JEgvJYimJujxKSjxMQdNMQdNNgmhNgmhJukwI0iPIVfsH2ctH2ZQH2WzIiUUJPS9KhRoL0RpNkRoQPUhRtXYTLclTLgOTLihSkkyR8mBQljNQKiQRGgnRie8R9chR9YsR9WrQzUoPqUpNkUoLeWzKRY8JE",
    "LkAMVpNGVpIASpIASpTAVpTAVpOWhhOWhhTAkhTAkhIAhhIAhhNG",
    "EcAEV9TAV9IAS9IAS9TA",
    "IAAWXJH2UWH2StIkRCJSQhKvTdK+TsKEUtJkVsJEXLJEYyJEZvJnaqKLarLQarRyWdRyWdTAdpTAdpLSdoJsb5IxaKH2",
    "KrAMVpMOVpIASpIASpTAVpTAVpNggPTAjxTAaZOOlBIAhTIAYhNU",
    "I6AGgxJOgxIASpIASpTAVpTAVpJO",
    "NVAkVTPWVTIASpIASpTAWlTAcbLYcuK6dBKZdUJ3dZJodgJ2dtKNd8KleJK7eYLRedLYkNTAoDTAoDIAlXIAlXPWlWP9lZQilcRIlhRslGRAkxQckcP5kJPgedIAcVIAWlPgVNRsVMRGVRQhVSP8",
    "LkAQVTPUVTIASpIASpTAWHTAiBJkh0LHh1Lyh1TAkhTAkhIAg7IAVJRYVKQ3VPQWVSP1",
    "McAYnZNknYLymDKgksJOiRIifyH2cdH2ZEH2WnIiUKJOS3KgRgLyRhNkRgPUS1QlUIR1WlSgZATLcdTLf0TLiTSgkuR2mDQmnYPWASkVNkkUPniRQygMR9cdR9YsR9WpQzUkPpUlNkUkMMVhLLWcKKYNJnZ8JEcdJEgQJEiTKPkULa",
    "KrAPjrPsjqOqixN5h0NIgJMtecMScFMSVpMSVpIASpIASpTAb5TAfmTAhpSJjqRSAJgrPsgqR0bjR0VpR0VpNebrNeeKNefbOBgqOk",
    "McAlnZNknYMAmVK0lQJojRI4hSIJehH9fIG+gNGihOGGi1GGjsGGkpGMkpFKjME+h1E+feE+d9FpccGUbdH4YUH9WFIrT4JZStKpRgL5RhNkRgPUS1QlUIR1WlSgZATLcdTLf8TLiZSfk0R0mFQjnYPSASkVNkkUPniRQygMR9cdR9YsR9WpQzUkPpUlNkUkMMVhLLWcKKYNJnZ8JEcdJEgQJEiTKPkULa",
    "LkAQVpMkVpIASpIASpTAdBTAgsTAivSLkwRWkxP3kwOojVNzh4M+fZMwlpIAiNIAcfMkALhxP2hwQ0gdRUfIR0ctR0VpR0VpNwc1NwfMNwgfOThwO2",
    "KrBEj5LCj4JhhhIsfIH2azH2SwH2RdKpUXK8U2J8WfJeYGJAa5JAdyJAfXJgg8KAg9K+g8LggdL2f8MLfFMZeKMnc9MwbsM6aNNFYcNSXTNeWINqVZN3UoOEUHOTTUOqS7PISgPnShQOSgRpUrSaW0TLa3TLemTLglSmikSCjZQpgdQYf8RQelRqdOSDa1SDYMSDWzRnVYRLVZQUVYPzV9PeWePIXhO6YcOsbjOWc0OMeDOCfQN4gZNohANghnNTiMNHipM3jMMijjMGj4Lp",
    "JyAIbRRybRIAYTIAYTRyQvRyQvTAi1TAi1Ry",
    "LkAabdH2YuH2WtIWUsI2TlJySeKtSfMASfTAVdTAVdMIVcKoXBJ2YgJEbbJEeYJEgDJ3hsKrhtMOhtTAkpTAkpMJkoK0jhJ2iYI4gVIXeQH2",
    "KrAPlNTAcPIAZJIAQJTATTTAZZLQZwKyaFKSaYJzatJUbAJzbXKVbsK3cBLQiFTA",
    "PGAreBO9aNIAWpIAQJTATRTAXNMBXkLXX5KsYMKAYhJUYoJmY3KFZEKjZTLCZgLiZtL4dtTAglTAkZMKk0LUlNKnlgJ5lxJUmAJymRKUmgK2mxLSm+LunFL6rBTAuHTAnpIAkFIAgRPAgEPUfzP6fgQgfJRWfAQ8ezQdekP+eXPkeIPK",
    "KrAMaxM0UBIAQvIAZHNuRZTAUrTAazOsgxTAkDTAchNyktIAhZIA",
    "KrAJcJMkcJIAZNIAZNMkQtTAUBTAatNxhZTAkpTA",
    "JyAKilJOilIARBIARBJIedRySLRySLTAh1TAh1R7UbJO",
    "EcAIYpFsYpEsSTEsSTTmYpTmYpSmVBSmVBFs",
    "EcAESfTmY5H2WZH2QBTm",
    "EcAIWpTmWpEsQREsQRFsT5FsT5SmQRSmQRTm",
    "HgAHQLNQV7TAZFTAe5NQcVNQXfSNStNQ",
    "I6AEiLF2iLE0PhE0PhF2",
    "FVAGYTRiYTRYW1RYRrTkRrTyU5Ty",
    "I6AuWfH2T8H2SpIhRYJMRZKXRYLrTHMYU0NFYrNIcdNKcdNoccOqblPGasPiY1PiW8PiWFPOVOO6VFOMSJOVS0QnY5QncEQndtP4fUPKfVNxfVKIfUJgfpJMf8I4g5I4hUI4h1I7h1IDhQH/gvH9gMH7fpH7eEH7dXIVcoIwclJocdJobYIqZ9IQYgH2AScdMLZZMJXaMIWZL8VWLwU1LXUQK+URKWUQJqVBJSVwI6XJI6YsI6Z5JQbEJmbxKOccK1cdLe",
    "I6AkgdMRgcKEe7I9dWH2aRH2YUH2XDIMVwIiU/JUU9JUU8JKU7I3U4IkU3IUU0IEUzIASFIASIIOSJIpSKJFSLJwSLTmU/TmU/QSU+QCU9PvU8PcU7PGU/PGVwP6XDQQYUQnaRQndcQne9PigcOdAQdhMOdgOAclOwboPiZhPiXIPiWFOuU+N6U/MIU+KeWDJrXGI4ZhI4boI4clJrdgKd",
    "IAAkYpH2VGH2TPI+RYKGRZMPRYOYTRPfVIQnYpQnbMQnc7P8eoPRfFOGcNN+b8OsbFPGaMPgYjPgWUPgVVOxUUOCUVMRUUKlVZJxWcI9YlI9aEI9bFJXcEJxcVKnfLKhe8JteFJGdMIgb1ILacH2",
    "I6AhdFIAdAIGc/IVc8Ikc7I2c4JJc5JXc1JXcEIjaxIMZeH2XlH2UYH2S3I7RWKARXMMRWOaS7PgUcQnXlQnZgQnaxQQcEP6c1PJc5PJc1QGc1TmfpTmfpJwfoJFfrIpfsIOfxIAAQUVMPUUKeVRJsWMI8YTI8asI8bxJwc0Kmc1MVc0OAbxOyasPkYVPkWMPkVROyUUOA",
    "I6AZUVL8UUKeVhJsWuI6ZDI6a4I6b/JRdEJoddKMf9J2eaH2ZDH2VSH2TVI+RYKFRZMSRYOYTVPgVSQnY9QncqQnehPfgYOXgZMIgZL8AJdfNAdQOWcJO9bAPkY5PkW0PkVpO5UcONUXNA",
    "EcAYVpPcVpIAS1IAS1PcQdPcQdQdS1QdS1RaS0SkT3TEU4TlW9TlYITlY9TfY9SaYMSeXtSeWoSeWJSNVoR8VpROVpQdY9QdY9Pc",
    "I6AuYlEsV0EsULFOSgFxSFGxU5G+VKGYWJGEXEFwYpFwawFwbzGYc2G/c3IOc3Jkc1JkcAIwapIWZQH8XZH8UQH8S1I+RWKARXMORWOdS7PhUgQmXtQmZgQma1QLcIPxc3PAc5PAc4PKc7Pgc8P1dBQIdCQbdFQdfxQdfoQCfpOtfpIQfoGed5FkcIEsAQc3MOc2NxbnOqaUPiYZPiWOPiVROwUQN+URMOUQKgVNJvWGI+YVI+aUI+bnJ2c2Ku",
    "I6AfU9PAV4P2XJQOYaQnaZQndIQnebP5fuPMfvNofvIAc5IAc5NXc4OgcHPBbSPiZbPiXcPiWPO2VCOKVDM/VDIASPIASPTmVDTmVDQlVCQRVBP7U+PkU9PUU8PEU7PA",
    "DkAEU9TmU9SQSJSQSJTmAEU9QdU9IASJIASJQd",
    "DkAEU9TmU9SQSJSQSJTmASRNEsQAEsPPEwPPF2PeF0PtF0P8FyQNFyRQFyRtGESIGWSJHKSJQdU9QdU9G9U8FwUBFOTEEs",
    "IAAMU/LAU/IASLIASLTmU/TmU/MWcZQdftQdY1M0gFIAcxIAXDL3",
    "DkAEU/TmU/IASLIASLTm",
    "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",
    "EKAEVdTmVdEnS5EnS5Tm",
    "FWAsQjFsRfFsS4FsThGHUIGiUJHYUJKKUIK7U9LdVwL/XJMJXJMKV0MUU/M2UINYUJOIUJQ6UIRwThSLS4SmRfSmQjSmQjTmSnTmUoTmVtTAWuSaWvRUWvOeWuNkXlNIYYMqaJMoaJLpYYLnXjLKWuKtWvJyWvG+WuF5VrFSUkEsSnEsQjEs",
    "JWAedNMUcIMUa/MgZ2MqYtM4WsNOVVNOUQNOTZNEScM6RdMiRdNqTMOUVlOUWYOUXZONX4OKYpOCZYN7aZNwa4Nqb1NhcwNZddNZfcNZhROHhRM8gWMofdMeegMU",
    "JWAEhJN5hJMwRlMwRlN5",
    "JWAMZZMiT1JwSPKlXxNWSRQGT5Q6ZXOJe1Q4gdQEbBNWghKme5Jy",
    "JOAoSNEsSNQdVBQdVBLGVAKBV3JeWsI8YlI8akI8btJnc0KSc1Lkc1QdfpQdfpKFfoJff9JOgMI8g5I8hQI8htJAhtIAhMH7gxH4gUH2f9H2egH2dzIOdCIlc9JXc7JXcEIma7IOZwH2YRH2XMH2WXIAVgIKVBIeVBEs",
    "GaAYa5Q8a4QVaRP0ZqPUYpPBXoOuWZOuVMOuULPCTIPVShP1R6QWR7Q8R6RkShSETISkUJS4VITLWZTLXoTLYrS4ZsSlaTSFa4RkAQZNQ8ZMRiYZR8XkSWWZSWVOSWUbR8ToRiTpQ8ToQYUdP9VQPiWZPiXkPiYZP9ZMQX",
    "IyAMZ9NUZ9KOXpKOXpNURBNURBOcXpOcXpRiZ9RiZ9OcglOcglNUAEglJIglIARBIARBJI",
    "IyAHglLCglJ2RBM8RBOiglRoglQaTLNuAEgjJIgjIARBIARBJI",
    "IyAHglM8RBJ2RBLCedNuRBQaRBRoglOiAEglJIglIARBIARBJI",
    "FVAEW3NNW3LfT1LfT1NN",
    "I6AEhzMmhzLiQBLiQBMm",
    "QAAEwBMmwBLiQBLiQBMm",
    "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",
    "FVAEZtQGZtPUQ/PUQ/QG",
    "Ec",
    "FVAEW5QdW5O4T3O4T3QdAETzFcULNWWfNWW3Fc",
    "I6AoZVKKa0KKb1Kkc0K+dFL0f7LufoKmeJJ5coJMaXJEaXHwYbHwYbJEVUJOTtKVSILcSJNcSIPbTtQjVURqYbRzYbTAaXTAaXRzckRseBRCfYQYf1PTc9PMcsP5b1QUa8QuZTQuXEQuWFP+VEPPVFNeVELyWJK+XMKK",
    "I6AvhRKchAJQfpIoeQIAcBIARFIARFJNSeJkTJKMT0K0T1LwT1M4Q7M4Q7N5T1N5T1QFT0RmVdSZXCTLaHTLcYTLd9StfgSOgFRYdVQ8dARccJRubQSBaLSBYYSBXhRkWoRIWpQJWpN5dBN5dBM4WpM4WpL6WoK+V7KQVMJhUBJMbjJMc4JMdtJiegJ4etKk",
    "I6AcSJNWSIObTZPUR1QGTdQ6U/QHWwQwY9QwbEQwc5QIeZQ4gBQEehPUfwOZfxNWfwMQefLYgDKmedJyc5KkbEJ9Y9J9WuJ9VBKlTZJwRxKlTZLYSIMRAYUlNXUkMwVLMQVwLwWxLeXwLLY9LLaILLbJLecILwcvMQdUMwdVNXdUN+cvOecIO+bJPRaIPkY9PkXwPkWxPRVwO+VLOeUkN+",
    "I6AXaTKYaTIAXhIAXhKYRlKYRlLXXhLXXjMkRlMkRlNiWlNiP/TATFTAY5N9exTAh3TAbRNigRNigRMkaTMkaTLXgRLXgRKY",
    "EKAEVdTmVdNhS5NhS5TmAEVdKsVdEnS5EnS5Ks",
    "I6BIZNTmb4TmdlTFfOSkfpRkdJRac8SAb9SSa8SlZNSlXQSlWPSRVOR+VPRaVORCVtQwWMQfXDQSX8QFZ9P2cKPkddPQeqO6fVOdgAOAgBNXgAMmfFMAeILaclLOeUK2fJKWf6J2f7JIf6H+eHHUcUGqZBGqVwGqUDHLSUHsR1IyUVJCUoIUVtIAWwHsZBHsbIHscTICdaIYdbJAdaJdc7JwcYKEbdKSaeKgYHKzVELKTvLwSYMYSZNQSYN8TXOhUUPGV9PVUcPlTnQGSuQoSvRTSuSYUZS/WATmASdjNMdiNwcdOKbYOkYpO4W6O1V7OaU4OAU5NWU4M+VZMrV0MZWtMMXkL+ZlLubcLucfMIdiMh",
    "FVAEZbS+ZbRiW5RiW5S+AETTS+TTRiQtRiQtS+",
    "LyAYnFNinEMBllKtkEJYhdIoe0H4bzH4YuH4WFIqTcJdR9KwQgMDQhNiQgPCSBQWTgRqWJSaYwTLbzTLe0TLhdSakERqllQWnEPCAYlpNiloO2kVP+jARGgvRxecScbzScZKScW5RyUmRHTTP+R+O1R/NiR+MMTVLEUoJ7W5JRZIInbzInecIngvJRjAJ7kVLEloMNAeXzNiXyMVY5LqaALAb9LAecLAfnMOhZL8gcLAfHKmdyKMb9KMZAKMXZLEVwL8VxNiVwPIXVP/Y4Q2b3Q2fqQ2hLPOfZO+e4Pgd/PxdEQCb5QCZ4QCY3PaXyOy",
    "F7AsUFNGSYNGRZNiQaOAQbOzQaQqVTQsYFQuYFRMYER0XhSHW+SaVtSaUqSaUDSLTYR8TRRWQ9RbRMSQSbSuTqTMVtTMX8TMZJStaUSOaVRPaVO1aUOYahOMawN/bTN/bcN/bnOAbwOBb9ODb9NPbMNIarNIZgNIY5NcYQNuYNOPYJOPXANGAMUtN9WEN9XFOaYEO4YFPgYFQAV7P+UEP7TbPqSwPaSxO6SwN9",
    "I6AJghJVghJGd3JGYlL9YlMcd3PWgfPWgfPGbNMMAJZNJVZNJGWlJGRVL9RVMcWlPWZLPWZLPGT9MM",
    "JWAGhJN5hJJae3Jae3MwRlMwRlN5",
    "FVAEZRM4ZRLoRdLoRdM4",
    "LyAYnFNinEMBllKtkEJYhdIoe0H4bzH4YuH4WFIqTcJdR9KwQgMDQhNiQgPCSBQWTgRqWJSaYwTLbzTLe0TLhdSakERqllQWnEPCAYlpNiloO2kVP+jARGgvRxecScbzScZKScW5RyUmRHTTP+R+O1R/NiR+MMTVLEUoJ7W5JRZIInbzInecIngvJRjAJ7kVLEloMNAQZVM4ZVKQXVKQXVQwcJQweUQwfhQQgsPxgtO6gsOGf5NofENJdxNAhNKQe9KQb1M4ALetO4esPbd/PtdOP/b9P/ZVP/ZVNocJNodYNoeFN+esOT",
    "I2AEh9UFh9TWPxTWPxUF",
    "FVAGXxTkSnRYRJRYRJRiUhTyXxTy",
    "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",
    "DAAEVZTAS9O9RVO9SVTA",
    "FqAEVZTAS9O9RVO9SVTAAEaxTAYRO9WtO9XtTA",
    "DN",
    "DN",
]

FONT_BOLD = [
    "Ec",
    "FVAEXpTAXJLVThLVTBTAAEXhKHXhIATBIATBKH",
    "HmAEdFTAcpPBZNPBYxTAAEWZTAV9PBSjPBSJTA",
    "I6AcVZK+UJIARxIAS/K+QlK+QlMJThMJUlOvRXOvRXP5VFP5WZS6YxS6XhP5cTP5dnS6gDS6evP5hTP5hTOveNOvdJMJghMJghK+cpK+bZIAY9IAaNK+AEV5MJavMJb1OvXBOv",
    "I6A2YJIKUwIOS5I9RAJsQdLMUdLkUuKrVnKRWgJ2YJJyYJM1XiM6WvNBV6NIVJNRUWNaT1NkSkN+R3OkRIPLRJQDRIRWS7SEUsSxYJS1YJT4Z1T4Z1S1bwSydJSiegSSfZRtgSRIg1QGctPyccQebxQ2bEROZ1RTZ1OjaMOha7OcboOWcxOKfENygNNDhWMUhXLOhWJ0fdJCdkIQZ1IMZ1G0YJG0AJVPQFVOPuVfPgVwPOWZPFXAO8YJOvYJRVVOROALdTLMdSLldBL1cwMEcNMOboMYZ1MpZ1JybkJ2cbKMdSKi",
    "OOAOWZTIb4TIb5Pob4N8afNCZEMIWVMITkMISNNBQ0N6Q1PoQ0RaSJSRTgTIAEnFTAYpIAVbIAjzTAAQYhPoYgQ4YBRZXiR7WZR7VIR7UpRZUKQ4ULPoUKOaUrN4VMNWWXNWXgNWYBN4YgOaAQrpLYroJrqNIyo0H4mFH4jUH4h9IxgkJqglLYgkNIh5OAjQO4mJO4o8O4qTOAroNHAQoRLYoQMonzNKnUNsmJNsk4NskbNJj8Mmj9LYj8KIkdJnk8JGmJJGnQJGnxJooQKK",
    "LkAwRbLARaMEStM5T8NuWtOWWIO8V1PfViQCVjQiViRwXFSaYmTEbdTEeETEflSchGR0hHQwhGQKghPqf4PMexOxeMOkdROTcUOCa/NuciMWezLGgaMWhRN8khNZjeLmhhKHi0JikTJilUJimJJqmJIFlQH6kFH6iuH6hZIKgAIZe7I2cQH2ZBH2VYH2TZIrRaJgAQdnQvdmRMdBRecaRwbZRwaMRwZlRaY8REY9QhY8P2ZxPAbcPXcJPmc0P2dPQIdmQZAOcVJ7bAKpZ9LYY4MIYFM4VYMPVZLCVYKRWZJzXaJVZLJVaMJVbBJhb0Jt",
    "D0AEV9TAVjPBSJPBRtTA",
    "FVAYWREsUoF3TlHBSkIMSFJcRmKsRnMKRmNmSFO3SkQHTlRRUoSbWRTmapTmYKR0XDQDV8OSV9MJV8KuWbJeW4IPX9HEY+F6apEs",
    "FVAYQDEsRsF6SxHETwIPURJeUwKuUxMJUwOSTpQESgR1QDTmUdTmWESaXHRQYIQGYnO2ZENmZFMKZEKtYnJdYIIMXHHCWEF4UdEs",
    "GOAPbdOAYlNEWRPCT9NERDOBUBPqQHQJRLRsU5Q4UpTAX/TAXtQ4bZRscdQJYhPq",
    "JWAMbJMcbJJQXlJQXlMcRXMcRXOMXlOMXlRYbJRYbJOMhZOMhZMc",
    "EcANWxIhWwHlWXG3V8GJVFFiSNFiTGGFTtGwUQHaURIASRIASRKYWxKY",
    "FVAEZZNGZZLMRRLMRRNG",
    "EcAEWtKYWtIASNIASNKY",
    "EcAEYlTmUJHsQVHsU5Tm",
    "I6AQghNgggKuelJScqH2Y1H2VEH2TLJRRQKsRRNgRQQaTFRyU4TLY9TLc4TLetRwggQWAWcFNgcEPAb1P3bkQua5RGaMRdY9RdXmRdW5RFWMQuV7P2VqO/VrNgVqMCV9LLWMKUW7J8XmJkY5JkawJkbbKecELY",
    "I6ALg7Jog7IASBIASBJoXfJoXfRJSNPgSNROXtTAb5TAb5Jo",
    "I6AvghJ0ghIARJIARJJiRsKKSlKxTeLYUvL/V8MmXlNQYsNuZhOGaUOfazOybQPGbhPZbuPsbvP/buQtbBREaQRbY1RbXcRbWtRDV8QqVvP6RVQCRsRkTnSYVgTLY1TLcYTLeRSXgMRjgNQFgMPQfhOme0N8dxNYc4M6bxMeaqMDZpLpYiLNXpKwWwKUWVJ0",
    "I6A0gpLEgoJgepIqckH0Y1H0VSH0TNIpRGJdQxLAVNLMVoJmY1JmaYJmbRKAcIKYcJLMcIL7bFMUaAMtX9MtWZMtWZOeX1OeZuOeatO3boPQbpP+boQqa5RCaIRbYrRbXURbWfRDVoQrVhP/RJQJRcRkTfSYVgTLYxTLcMTLeJSZgERogFQQgEPOe5OjdqN4bZNqbZNod6NffTMzgoMI",
    "I6ALetKQetIAahIAahKQQhKQQhL5ZzTAetTAetL4hpL4hpKQALUFL4ahL4ahPeagP6alQZaoQ4apRCacQ0aFQfZsQLZNPw",
    "I6Ang7Lqg6J6evI4ckH2YxH2VcH2TdImRcJWRBKwVZK8VuKOWnJ6XeJmY1JmacJmbbKHcYKocZLocYMfbfNAakNiY5NiYANiXRNWWgNLV7M0RpM0SZTAfpTAfpRYWZRYWBOmXoPTaBPTcGPTdrO3fMOagFNmg6My",
    "I6AfgpLmgoJ2etI2csH2ZRH2VWH2TRJNRMKkRNNQRMQMTTRsVaTLZXTLcITLdxSkfYR8gFQpb7QWbURcZRRcXgRcWfQkVePrVfN4WMOeXdOyYsPGaRPGdMPGe9OKgoNOAScRLicQMebZM+agNeZBNeXiNeWrNAVyMiVzLyVyLIWNKoWoKIXZJ2YIJkZHJkakJkbbKFcQKn",
    "I6AVgZRRe6QGdnPAcQN6bTMyaULrZvKgZKJUZLIAUlIAUkJQVJKZVsLhW5MxXoNlY9OoaMPrcVRNRZRNRZTAgZTA",
    "I6Aig1LGg0JkexItcuH2Y9H2VKH2THIsRAJjRBLGRAMJSRM3TcNmVhNwVhNyTuN/SpOrRiPXRjQQRiRnTdSZVYTLY5TLccTLeXSagQRqgRQQgQPWfNOqeGN/cRN0cRNyeYNmfnM6g0MNAMbxQIbwRoY5RoWARoWBQIWAPWWxO8XcOjY5OjaUOjbDO6bwPSAQcRLScQMJbbMlakNAY1NAXQNAWZMkViMGVjLQViKSWZJ2XOJZY9JZaqJZbfJ2cQKS",
    "I6AhgpNsgoKwefJTcUH2YZH2VgH2T3IeSMJGRhKcVpKuWQJkYdJkaSJkbTKdcQLWcVNEbsMfaXMKZAL0XdL0VgL0UFMRSqMuR5NiRIOXRJPfRIROTJSMVITLY1TLcwTLetRzgoQcASb/POb+QQbFQ2aMRdYtRdXQRdWbQ7VkQaVlPeVkOkWZOAXONdYtNdZoNdaZNrbIN5bjOSb+Os",
    "FVAEXlQFXlN4TFN4TFQFAEXlKMXlIATFIATFKM",
    "FVAEXpQFXpN4TJN4TJQFANXpIhXoHlXPG3W0GJV9FiTFFiUEGKUnGzVIHcVJIATJIATJKMXpKM",
    "JWAHhZKwhZI+RXMCRXOjhZRmhZP0UZNS",
    "JWAEhZQUhZOlRVOlRVQUAEhZMAhZKSRVKSRVMA",
    "JWAHhZMCRXI+RXKweXNSRXP0RXRmhZOj",
    "JyAlhtQBhsPQhDOqgWOEehNZdVM+bQMObJLVW/LVXCL3XbMUXyMxYhNKZMNkaRN7bYOUcDOocsO8dBPQdSPkdTP7dSQncZRAbgRaZ1RaYQRaXNQ8WIQfV9PuRfP0R4RaUFSSWQTLZxTLdeTLfnSVhsRgAEbZKHbZIAW3IAW3KH",
    "PmBctXNqtWMQsZLErYJ6ppJPn4Ill1IlkYIljpI8i2JSi3J7i2KEi5KNi4KVi9Kci3KciEJogjJGfAIldZIla8IlZlJYYOKKYPLmYOM2ZRN+aQPGcDPvd0QYgDQYjEQYkLPAkRPAk5QMnVQMlfMQk4K6k5KYk4J+lRJ0loJqmJJqnYJqohKMpoKvqVLpq+Mkq/Nqq+PCpzQEomRImXRskESQhHSQdWSQahRcXoQoWBPEUYNiUZLmUYKGVpI8W4HyZHHMbWGmeZGmgsGmi/G6lQHNnlH0olG2l8GHjbFyg6FeeRFeakFeXzGOU+G+TbIYR0JyR1LmR0N0T1PmVyRZZRSYcwTXhFTXk4TXnpSqqcR8r5QqtWPYAYjRNojQOYiVO2hYPUf7PUecPUdTO1cIOWbfNca0Mja1Lma0KublKMcUJsd5Jse8Jsf7KBg4KWhpK+iKLYihL4i4MYjFM2jQNU",
    "LkAIXZK0VbIAQ1IAY1TAeRTAmRIAhtIAfxK0ALblRUbYRAbJQka0QIatP8YZMjevMjcXQBcIQWb9QqbwRA",
    "LkATlrLJlqJpjbI0hKIAdLIASJIASJTAcPTAgQTAiVSUkYRnkZQQkYPUjXOqiUOBgNNyi4NokRM9lqMRALfxP8fwQre1Q/d4RTcBRTWxRTWxOkcDOkeAOke5O6fwPQAJhDLUhCM4cnM4WxM4WxJucxJufAJugBKHhCKh",
    "LkAmcdJqgoJqiPLwmRLAk8JaidIof8H2cdH2Y4H2WbIhT8JMSpKeRULwRVNkRUPYSlQoT0R4WRShYsTLcPTLgGTLijSZk+Rol9QHh5PkhYQYf5Q4eYRXcVRXZMRXXlQZV8PbV9NkV8MSWtLbXcKkY5KHaUJq",
    "LkANlxNmlwL0kbKkjCJUgpIqeMIAbFIASJIASJTAaJTAfsTAivRnlwQNANhJNmhIPXfTQTdcROaBROWxROWxJyarJycoJyeHKQfiKugVLkhIMa",
    "KrAMkHJykHIASJIASJTAjdTAjdROWxROWxOeihOeihMsWxMsWxJy",
    "JyAKWxMCWxIASJIASJTAiZTAiZROWxROWxN0iBN0iBMC",
    "McAocnJqeYJqgFJ6hwKLitKlitMGdVMGdVN0m7N0m7JwlKI3iXIWfkH2cfH2Y4H2WbIhT6JMSpKdRULvRVNkRUQSUPRuXITLclTLgcTLi9SdlYRwmdQUiNPqhgQggDQ8ekRXclRXZURXXpQYV8PZV9NkV8LsXtKrZcJq",
    "LkAMWxMuWxIASJIASJTAWxTAWxOogXOogXTAk9TAk9IAgXIAgXMu",
    "EcAEWxTAWxIASJIASJTA",
    "I6AWYNH2UwH2S9ImRGJVQhK/VFLUVWKeWJKEW4JqYPJqZmJqaVKHbAKkbBLcbBRNWpRNWpTAfpTAfpLffoJxdrI0bsH2",
    "LkAMWxMBWxIASJIASJTAWxTAWxOBgtTAmFTAcpOWm1IAhZIAZfNE",
    "JyAGilJyilIASJIASJTAWxTAWxJy",
    "NVAkWROrWRIASJIASJTAYVTAcRM2cgMWc1L0dELTdXKydgLFdtLYd0LqeBL+eKMQeVMjiZTAohTAohIAkdIAkdOrkcO6kfPlkgQRklREkCQCjpPSjMOki9OJe/IAbtIAXvOJWFREWIQKWNPkWQO+",
    "LkAQWROgWRIASJIASJTAXbTAhJKeg4Lqg5Mng5TAk9TAk9IAflIAV9QeWGP3WLPXWQO4",
    "McAYnlNknkL2mLKjkyJRiTIkfwH2cZH2Y8H2WdIiT+JOSpKgRULyRVNkRUPUSpQlT8R2WdSgY8TLcdTLf8TLibSgk4R0mPQknkPUASi3Nki2PWhLQWfeRXcdRXZURXXpQXV8PWV9NkV8MWWxLeXgKmY/KIaaJqcZJqfgJqhLKri2Ls",
    "KrAPkRPikQOdjTNoiUM0ghMWesL4cPL4WxL4WxIASJIASJTAcDTAgATAiJSGkQRMAJfpPffoRObhROWxROWxNqbpNqdkNqelOIfoOm",
    "McAlnlNknkMGmlK8lmJyjxJDh8ITfZICf4HQg3G6h0GkjlGkkgGklbGqlZFEjcE2hnE2fEE2dZFkbsGSatH7XuIEVpIyTiJgSdKuRUL8RVNkRUPUSpQlT8R2WdSgY8TLcdTLf8TLibSgk4R0mPQknkPUASi3Nki2PWhLQWfeRXcdRXZURXXpQXV8PWV9NkV8MWWvLeXgKmY9KIaYJqcZJqfgJqhLKqi2Ls",
    "LkAQWxMMWxIASJIASJTAdJTAhETAjPSKlYRUlZPulYOkkFNviwM5ghMomdIAhRIAcLMMALgvPoguQbftQ0esROcrROWxROWxN+czN+euN+fvOaguO2",
    "KrBEkHLLkGJkhtItfUH2arH2SUH2Q9K4VZLPV0KXXJJ+YcJkazJkdMJkebJ8foKUfpLCfoLgfFL0egMIdhMUdAMbcDMjbEMqZpM0X+NAXDNJWGNSVjNaU+NiUdNsTQODSpOoR8POR9QGR8RmUNSYWcTLavTLe0TLg5Sii8R5jhQafFQHesQ0drRMcmRiapRiYiRiXhROWcQ4WdQOWcPzW5PiXUPQYNPEZCO4bxOldUOaefOQfoOGgVN+hAN0hjNqiENfidNTjQM6jtMZkGL3",
    "JyAIcFROcFIAXfIAXfROQZROQZTAjNTAjNRO",
    "LkAabVH2YQH2WNIWUEI2TBJzR8KwR9MIR9TAWjTAWjMUWiLAXzKVZAJqbdJqd4JqfPKXgkLEglMYglTAlLTAlLMQlKK2kBJ4i0I4gpIXecH2",
    "KrAPlJTAdDIAYZIAQPTAVDTAZlL8ZyLmaFLFaYKkavJ3bQK2bfLSbsLub3L8gZTA",
    "PGAreNOhbNIAVtIAQDTAUtTAXxMRX+L2YPLSYcKuYpKMYwKjY7K5ZCLQZNLlZUL7ZfMQclTAhxTAk1Mgk+MLlNLjlcK7lpKMl0KomBK/mKLVmVLrmgMCmtMephTAuNTAohIAjBIAgDOYfwO8fjPhfUQGfJQufAQYe1P8eoPeedPGeSOs",
    "KrAMatMYVLIAQTIAX7NyQ9TAV1TAatPIflTAkdTAdxNylFIAgPIA",
    "KrAJdBMhdBIAYZIAYZMhQlTAVZTAarOWgBTAk1TA",
    "JyAKipJ0ipIAQ9IAQ9Joc5RNSJRNSJTAiBTAiBRaWFJ0",
    "FVAIaRGLaREsR1EsR1TmaRTmaRSHV9SHV9GL",
    "EcAEUFTmYnHsU1HsQVTm",
    "FVAIY5TmY5EsQZEsQZGLUxGLUxSHQZSHQZTm",
    "JWAHQtMBW1TAb3TAiBMBebMBZVR5URMB",
    "I6AEiFGqiFGDPtGDPtGq",
    "FVAGZBRfZBRQWXRQRDTaRDTvVFTv",
    "I6AuWJH2TsH2SVIhQ8JMQ9KZQ8LtSrMYUYNEXpNGbRNIbRNkbQOYatOyaGPMYzPMXkPMXBO6WcOoWTOARtOGSkQnY/QncMQnd7P0foPCfpNlfpKgfoJyf/JhgSJQhDJQhiJQiBJTiBIHhMIAgpH9gCH6fNH6diH6cxIUb8Iub1JgbtJgayIsZZIRYAH2ASbRL6ZBL6XcL3W1LvWMLmV3LUVgLCVhKkVgJ+WFJrWoJYXlJYYkJYZdJqaSJ8axKcbQK8bRLf",
    "JyAkiRMQiQKKglJAe4H2bxH2Z8H2YpIPXUIoWpJXWnJXWmJMWlI5WiImWhIWWcIGWZIASJIASMIYSNI2SQJVSRJ8SRTmWpTmWpQXWoQBWnPrWkPVWlO/WpO/XYPzYvQNaEQncDQnfCQngpPeiQOWAQdrMQdqNsc1OZb+PGaNPGYcPGXhOWWkNmWlMMWkK2XfKGYYJWaNJWb8JWczKEdqKz",
    "I6AkZTH2VcH2TXI/RQKIRRMMRQOSTZPcVeQnZXQncUQneTP3gQPHgxNycVNscIOVbZOuaoPGZRPGXkPGWtOZV4NsV5MRV4K0WvKFXmJWZVJWakJWbbJvcQKIcdK6g5K0goJ7fnJQekImc9IObUH2",
    "JyAhdNIAdKIFdHIVdCIldBI4c8JLc9JYc5JYcMIna1IOZgH2XhH2UiH2S9JARUKKRVMORUOUTBPeUsQnX1QnZoQna7QPcOP3c9PIc9PIc9Qgc9TmhVTmhVJ2hUJdhXJAhYIihdIAAQV5MOV4KyWxKEXoJWZXJWbEJWcDKHdAK4dBMSdANpcFOYbKPIZZPIXoPIWxOaV4Ns",
    "I6AZV5L0V4KkWzJ8XsJUZZJUaiJUbTJkcAJ0cVKUgdKJeqH2ZLH2VWH2TVI+RQKGRRMRRQOXTVPfVaQnZPQnc4QnezPagsOMgtL4gtL0AJcdNMcUONbfOuaoPOZLPOXoPOWzOsV8OKV5NM",
    "FVAYXZO+XZIATBIATBO+QlO+QlQdTBQdTBRWTASfURTCVcTmX9TmZOTmavTeavSEaGSIZdSIYUSIX3R6XYRsXZRIXZQdavQdavO+",
    "JyAuZVEnWOEnUXFNScFySBG4WbHJWoGoXbGWYMGEZdGEbQGEcJGoc8HMc9ISdBJkc9JkcQIya5IaZgIBXhIBUkIBS9JIRUKPRVMTRUOYTBPgUqQoX3QoZsQoa/QPcQP3c9PGdDPGdCPSdFPkdGP2dLQGdMQXdRQdhbQdhUPnhVOghVIQhUGdfRFidOEnAQdBMWdANqcFOYbIPHZbPHXqPHWzOaV4NtV5MTV4K7WxKPXoJiZZJibIJicFKRdALA",
    "JyAfWlOxXcPvY1QLaIQncBQnesQngJPyhkO9hlNXhlIAdNIAdNMvdMN2cdOabsO+aNO+YkO+XnOSWoNmWpMiWpIASRIASRTmWpTmWpQcWoQKWpP4WmPmWlPUWkPCWhOx",
    "EcAEWpTmWpR+SRR+SRTmAEWpQdWpIASRIASRQd",
    "EcAEWpTmWpR+SRR+SRTmASSLEsQoEsPhEwPhGTPsGSP7GSQGGRQVGRRcGRR3GhSQGwSRHiSRQdWpQdWpHAWoF4VhFSUYEs",
    "I6AMWpLLWpIASRIASRTmWpTmWpM9crQdhZQdbdNKh1IAdDIAYhL1",
    "EcAEWpTmWpIASRIASRTm",
    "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",
    "EeAEWjTmWjEcSdEcSdTm",
    "GOAsQtGLRlGLTAGLTpGlUQG+URH0URKKUQK4VJLaWAL9XhMIXhMKWEMUVLM2UQNYUROIURQeUQRTTpRtTASHRlSHQtSHQtTmTxTmV6TmXJTAYYSaYZRQYZOsYYN0ZPNYaEM8b/M5b/LYaELWZPK6YYKcYZJlYZHBYYF6XJFTV4EsTxEsQtEs",
    "JWAedVMCcIMCbBMMZ4MXYtMkWkM8VRM8UIM8TPMxSSMmRRMQRRN6TCOkVhOkXIOkZTOMaUOBbDN6bwNycJNwcgNsc5NrdQNqdpNqfsNqhhOYhhMqggMUflMLeqMC",
    "JWAEhZOMhZMcRVMcRVOM",
    "JWAMZZMHT1JURXKjW7NWRbQGT5RUZZOle5RVhXQGb3NVhXKme5JW",
    "JmAoSHErSHQdWhQdWhLuWgKkXLKCX0JgZPJgaoJgbVKGcAKscBL8cBQdgZQdgZKggYJygtJhhAJQhxJQiQJQivJTivIHh6IAhVH9gwH6f7H6eQH6dfIQcsImchJZcdJZb6IhbDIMaKH2Y9H2YIH2XfICW2IOWhIjWhEr",
    "GaAYbdQsbcQCaxPdaEO5Y9OjX0OOWbOOVCOOT7OiSwO4SHPbRaP/RbQrRaRWSFR6SwSeT5SzVCTIWbTIX0TIY9S0aESeaxR7bcRYAQY9QrY8ROYPRmXgR+WbR+VUR+UlRmT0ROT1QrT0QIUlPwVWPXWbPXXcPXYNPwY8QI",
    "IyAMajNiajK3XDK3XDNiQxNiQxPRXDPRXDR7ajR7ajPRg1PRg1NiAEg1Jwg1IAQxIAQxJw",
    "IyAHg1MAg1KOQxM8QxPcg1SJg1QYT1OMAEgxJwgxIAQxIAQxJw",
    "IyAHg1M8QxKOQxMAdxOMQxQYQxSJg1PcAEg1Jwg1IAQxIAQxJw",
    "FVAEWtOiWtMKSNMKSNOi",
    "I6AEg1NGg1LgQ/LgQ/NG",
    "QAAEwBNGwBLgQBLgQBNG",
    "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",
    "FVAEZtQ0ZtP4RBP4RBQ0",
    "Ec",
    "FVAEXpQdXpOWTJOWTJQdAETDFcTjNHXJNHXpFc",
    "I6AoZNKqakKqbhLFccLgcpMShFMMguLAe/KNdOJaadJQadHwX7HwX7JPUkJaStKeQ0LiQ1NXQ0PLSpQSUeRYX7RkX7TAadTAadRkdERbezQsggP+g9OychOrcSPYbbPxaiQKZLQKXOQKWPPcVOOuVPNcVOMFWRLYXUKq",
    "I6AvhfK2hAJgfXIwdsIAbXIAQhIAQhJmSGKEStKoTQLMTRMATRMuQVMuQVODTJODTJP/TIRkUzSXWcTLZxTLcaTLd9SofcSGgJQ6chQicKRIbhRaa4RsZ3RsYcRsX1RPXMQyXNP0XNODbpODbpMuXNMuXNMBXMLOWjKpV4KEUVJoaRJob4JocvKBdkKad1LJ",
    "I6AcSHNWSGOSTDPEQ9QHTbRVVdQSXCQwY5QwayQwcVQSedRWg5QHexPEfsOSftNWfsMae1Lqg5KnedJXcXKaawJ9Y5J9XAJ9VdKaTXJVQ5KkTBLoSGMaAYVpNXVoM6WFMjWgMLXRL9YALuY5LuZyLuahL9bQMLbtMjcIM7cJNXcIN0btOMbQOjajOxZ0PAY5PAYAPAXROyWgOkWFOMVoN0",
    "I6AXbBJ2bBIAWxIAWxJ2RhJ2RhLAWxLAWzMQRhMQRhNaV1NaQJTAUpTAY5OWdJTAhrTAb/NagTNagTMQbBMQbBLAgTLAgTJ2",
    "EeAEWjTXWjNSSdNSSdTXAEWjKiWjEcSdEcSdKi",
    "I6BIZBTKcATKd3SmfsSDgJRAcZQ0cMRTbTRkaYR0ZBR0XQR0WbRmVmRXVnQ2VmQiWDQUWcQGXPP7YAPwaDPicmPPd9O6fMOmf3OHggNoghM9ggMOfpLreyLHddK6e2KmflKGgQJmgRI6gQHmeTG6cUGOYtGOVMGOTVGwRcHTQ1IeUjIwU2IIV1H1WwHiYtHiamHiblHzckIDclIrckJDcNJSb0JibBJsaMJ4XVKOUGKmSxLNRcL0RdMsRcNaSTN6TIOaUxOsTWO/SlPhR0QDR1QtR0R4TrSgVgTKASczMscyNQb5Nia6N2YPOGWsOAV9NtVMNaVNM6VMMlVpMXWEMKW1L/XkL1ZxLlbQLocDL5cyML",
    "FVAEadTFadRYXDRYXDTFAETnTFTnRYQRRYQRTF",
    "LyAYnHNinGMBlnKtkEJYhdIoe0H4b1H4YwH4WFIqTcJdR/KwQgMDQhNiQgPCSBQWTiRqWLSaYyTLb1TLe0TLhfSakGRqlnQWnGPCAYlXNilWO0kFP6iyRAglRoeWSSb1SSZWSSXLRqU+RETpP9SUO2SVNiSUMQTlLJU2KCXDJZZQIwb1IweYIwglJZi0KCkFLJlWMQAeYhNiYgMfZdL6aWLVcBLVeKLVfFMchlMFgqLGfVKqd8KOcBKOZAKOXXLGVsL+VtNiVsPIXTP9Y4Qyb5Qyf6QyhZPAe9OreiPKdzPadAPsb9PsaQPsZZPIYgOm",
    "F7AsUBNqSgNqRnOFQsOfQtPQQsQ2VJQ5XdQ6XdRPXcRsXDR8WoSKV1SKVASKUlR/UIRzUFRcRHRgRYSRSnSrT0TGV1TGX8TGZJSnaSSIaTRQaTPaaSPCadO1akOobFOpbQOqbfOqbqOrb3Osb3N1a2NsaBNsY4NsYRN+XoOQXjOvXhOvWYNqAMVJOsWEOsWxPEXcPcXdP8XdQKWBQJUoQIUJP8TqPwTrPWTqOs",
    "I6AJgZJYgZJGcpJGYpL7YpMecpPWgVPWgVPEcZMMAJZNJYZNJGVfJGRdL7RdMeVfPWZLPWZLPEVNMM",
    "JWAGhZOMhZJGd5JGd5McRVMcRVOM",
    "FVAEZZNGZZLMRRLMRRNG",
    "LyAYnHNinGMBlnKtkEJYhdIoe0H4b1H4YwH4WFIqTcJdR/KwQgMDQhNiQgPCSBQWTiRqWLSaYyTLb1TLe0TLhfSakGRqlnQWnGPCAYlXNilWO0kFP6iyRAglRoeWSSb1SSZWSSXLRqU+RETpP9SUO2SVNiSUMQTlLJU2KCXDJZZQIwb1IweYIwglJZi0KCkFLJlWMQAQZ1MxZ1KUXDKUXDQscNQsekQsfxQMg8Psg9Ozg8OEgNNmfcNJeRM8hlKUedKUbpMxALeJOyeIPOdlPec+Psb5PsZ1PsZ1NycFNydGNydpODeIOV",
    "I2AEh9UFh9TWPxTWPxUF",
    "FVAGZVTaUBRQRZRQRZRfVVTvZVTv",
    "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",
    "D2AEXJTAUpO9RVO9SVTA",
    "HqAEXJTAUpO9RVO9SVTAAEexTAcTO9Y/O9Z/TA",
    "DN",
    "DN",
]
# FONT-END

# ---------------------------------------------------------------- trees

def __tree_layout(t: PhyloTree) -> list[list[float]]:
    """Each node's position: the tips evenly spaced 0..ntips-1, an inner
    node at the middle of its first and last child (ggtree's rule), its
    depth the summed branch lengths from the root (the node count when
    the tree has no lengths).

    t: the tree.
    returns: [positions, depths], one number per node.
    """
    var n = t.names.len()
    var pos: list[float] = []
    var dep: list[float] = []
    for i in range(n):
        pos.append(0.0)
        dep.append(0.0)
    var order: list[int] = []
    var stack: list[int] = [t.root]
    while stack.len() > 0:
        var v = stack[stack.len() - 1]
        stack.pop()
        order.append(v)
        for k in t.kids[v]:
            stack.append(k)
    for v in order:
        if v != t.root:
            var bl = t.blen[v]
            if not t.lengths:
                bl = 1.0
            dep[v] = dep[t.parent[v]] + bl
    var tips = __tree_tips(t)
    for k in range(tips.len()):
        pos[tips[k]] = float(k)
    var j = order.len() - 1
    while j >= 0:
        var v = order[j]
        if t.kids[v].len() > 0:
            pos[v] = 0.5 * (pos[t.kids[v][0]] + pos[t.kids[v][t.kids[v].len() - 1]])
        j = j - 1
    if not t.lengths:
        # align the tips (a cladogram)
        var mx = 0.0
        for d in dep:
            mx = __maxf(mx, d)
        for v in tips:
            dep[v] = mx
    return [pos, dep]

# ---------------------------------------------------------------- model

@clone
class Layer:
    """One drawn layer of an axes.

    kind: "line", "scatter", "bars", "heat", "radar", "km", "hline",
        "vline", "note" (a text, with an arrow when it has two points),
        "segment", "hspan", "vspan"...
    xs, ys: the line's or scatter's points.
    groups: the scatter's color groups (one label per point).
    vals: the histogram's values; for km, the times.
    events: for km, 1 = event, 0 = censored, one per time.
    kgroups: for km, the curve's group label per time.
    matrix: the heatmap's rows of values.
    rrows: the radar's rows of values.
    raxes: the radar's axis labels.
    names: the radar's row names, or the heatmap's row labels.
    cnames: the heatmap's column labels.
    v: the hline/vline's position.
    color: the stroke/fill color (packed 0xRRGGBB); a value past
        0xFFFFFF takes the next color of the figure's palette.
    pal: explicit colors for the groups, in their sorted order (empty:
        the palette).
    cmap: the colormap name for value-colored layers.
    alpha: the fill opacity.
    size: the scatter point radius / the line width.
    dashed: draw the line dashed (reference lines).
    label: the legend entry (for grouped layers: the legend's title).
    bins: the histogram's bin count.
    risk_table, pval, conf_int: the km options.
    krisk_label, kpval_label: the km risk table's title and the text
        before its p-value.
    vmin, vmax: the computed value range (hist/heat).
    bedges, bcounts: the computed histogram.
    kgnames, kres, kpval: the computed km curves and log-rank p.
    gnames, gcolors: the resolved groups (sorted) and their colors.
    cats: the category of each observation (bar, box, violin, ridges,
        manhattan's chromosomes).
    ci: the computed category index of each observation.
    lo, hi: a ribbon's or a forest's interval ends.
    err: the error of each point or bar.
    wts: a forest's weights.
    cmat: a dot plot's color values.
    position: a bar layer's "dodge", "stack" or "fill".
    opt: the layer's switch (box points, violin box, density fill,
        errorbar line, regplot stats, forest pooled).
    refv: a forest's reference value; a ridgeline's scale.
    stats: computed box statistics, seven per category.
    kx, ky: computed curves (densities, fits, bands).
    num: computed scalars (AUC, r and p, lambda, hexagon geometry).
    hm, hrn, hcn: a heatmap's display matrix and labels (clustered).
    dend_r, dend_c: a heatmap's dendrogram segments.
    clus_r, clus_c: cluster a heatmap's rows / columns.
    tree_r, tree_c: draw the row / column dendrogram.
    vfix: a heatmap's value range is set (vmin, vmax).
    annot: print each heatmap cell's value.
    ellipse, hull: draw a scatter's group ellipses / hulls.
    polys: the computed ellipses or hulls, per group.
    hx: a hexbin's hexagons (u, v, count).
    slabel: a dot plot's size legend title; a scatter's shape legend's.
    strs: an alluvial diagram's rows of strata; the sets of an UpSet
        or Venn diagram; a swimmer's event kinds (one row).
    trees: a tree layer's tree.
    ecol: a swimmer's event colors.
    angle: a text's angle in degrees, counterclockwise.
    marker: a scatter's point shape.
    shapes: a scatter's shape groups (one label per point).
    snames: the resolved shape groups (sorted).
    marks: explicit shapes for them, in that order (empty: MARKERS).
    """
    kind: str
    xs: list[float] = []
    ys: list[float] = []
    groups: list[str] = []
    vals: list[float] = []
    events: list[int] = []
    kgroups: list[str] = []
    matrix: list[list[float]] = []
    rrows: list[list[float]] = []
    raxes: list[str] = []
    names: list[str] = []
    cnames: list[str] = []
    v: float = 0.0
    color: int = 0x1000000
    pal: list[int] = []
    cmap: str = ""
    alpha: float = 1.0
    size: float = 2.5
    dashed: bool = false
    label: str = ""
    bins: int = 30
    risk_table: bool = false
    pval: bool = false
    conf_int: bool = false
    krisk_label: str = "Number at risk"
    kpval_label: str = "Log-rank"
    vmin: float = 0.0
    vmax: float = 1.0
    bedges: list[float] = []
    bcounts: list[int] = []
    kgnames: list[str] = []
    kres: list[KMResult] = []
    kpval: float = (-1.0)
    gnames: list[str] = []
    gcolors: list[int] = []
    cats: list[str] = []
    ci: list[int] = []
    lo: list[float] = []
    hi: list[float] = []
    err: list[float] = []
    wts: list[float] = []
    cmat: list[list[float]] = []
    position: str = "dodge"
    opt: bool = false
    refv: float = 0.0
    stats: list[float] = []
    kx: list[list[float]] = []
    ky: list[list[float]] = []
    num: list[float] = []
    hm: list[list[float]] = []
    hrn: list[str] = []
    hcn: list[str] = []
    dend_r: list[float] = []
    dend_c: list[float] = []
    clus_r: bool = false
    clus_c: bool = false
    tree_r: bool = false
    tree_c: bool = false
    vfix: bool = false
    annot: bool = false
    ellipse: bool = false
    hull: bool = false
    polys: list[list[float]] = []
    hx: list[float] = []
    slabel: str = ""
    strs: list[list[str]] = []
    trees: list[PhyloTree] = []
    ecol: list[int] = []
    angle: float = 0.0
    marker: str = "circle"
    shapes: list[str] = []
    snames: list[str] = []
    marks: list[str] = []

@clone
class KMResult:
    """One Kaplan-Meier curve plus its stats.

    ts, ss: the step points (time, survival).
    cens: the censored times (tick marks).
    median: the median survival time (inf when never <= 0.5).
    lo, hi: the Greenwood CI at each step point (empty when off).
    """
    ts: list[float] = []
    ss: list[float] = []
    cens: list[float] = []
    median: float = inf
    lo: list[float] = []
    hi: list[float] = []

@clone
class Axes:
    """One plot area of a figure: layers plus scales, ranges and labels.

    layers: the drawn layers, in order.
    xscale, yscale: "linear" or "log".
    xmin, xmax, ymin, ymax: the ranges, in the transformed space (set
        at render time).
    xset, yset: whether the range was set explicitly.
    xl0, xl1, yl0, yl1: the explicit ranges.
    xcats, ycats: the categorical axes' categories (set at render).
    xtpos, xtlab, ytpos, ytlab: the axes' own ticks and labels, when
        categorical or custom (set at render).
    xhide, yhide: hide an axis's ticks, labels and grid.
    xgrid, ygrid: draw an axis's grid lines.
    ypct: label the y axis in percent (set at render).
    title, subtitle, xlabel, ylabel: the texts.
    legend: where the legend goes: "auto" (right, when there is
        something to name), "right", "none", or in the panel "topright"
        (also "inside"), "topleft", "bottomright" or "bottomleft".
    gx, gy, gw, gh: the panel rectangle in pixels (set at render time).
    risk_h: the risk table's height in pixels (set at render time).
    xtset, ytset: whether the ticks were set explicitly.
    xtat, ytat: the explicit ticks' positions, in data units.
    xtnames, ytnames: their labels (empty: the positions as numbers).
    xtilt: whether the x tick labels' angle was set.
    xangle: that angle, in degrees, counterclockwise.
    rows: a facet panel's rows: the indices of the observations that
        have its label (set by Figure.facet).
    strip: a facet panel's strip title, its label.
    """
    layers: list[Layer] = []
    xscale: str = "linear"
    yscale: str = "linear"
    xmin: float = 0.0
    xmax: float = 1.0
    ymin: float = 0.0
    ymax: float = 1.0
    xset: bool = false
    yset: bool = false
    xl0: float = 0.0
    xl1: float = 1.0
    yl0: float = 0.0
    yl1: float = 1.0
    xcats: list[str] = []
    ycats: list[str] = []
    xtpos: list[float] = []
    xtlab: list[str] = []
    ytpos: list[float] = []
    ytlab: list[str] = []
    xhide: bool = false
    yhide: bool = false
    xgrid: bool = true
    ygrid: bool = true
    ypct: bool = false
    title: str = ""
    subtitle: str = ""
    xlabel: str = ""
    ylabel: str = ""
    legend: str = "auto"
    gx: float = 0.0
    gy: float = 0.0
    gw: float = 0.0
    gh: float = 0.0
    risk_h: float = 0.0
    xtset: bool = false
    ytset: bool = false
    xtat: list[float] = []
    ytat: list[float] = []
    xtnames: list[str] = []
    ytnames: list[str] = []
    xtilt: bool = false
    xangle: float = 0.0
    rows: list[int] = []
    strip: str = ""

    def line(
        var self,
        xs: list[float],
        ys: list[float],
        color: int = 0x1000000,
        label: str = "",
        width: float = 1.5,
    ):
        """A line layer (decimated to the pixel grid at render).

        xs, ys: the points.
        color: the stroke color (the default: the palette's next).
        label: the legend entry.
        width: the stroke width in pixels.
        """
        var l = Layer("line")
        l.xs = xs.clone()
        l.ys = ys.clone()
        l.color = color
        l.label = label
        l.size = width
        self.layers.append(l)

    def scatter(
        var self,
        xs: list[float],
        ys: list[float],
        color_by: list[str] = [],
        color: int = 0x1000000,
        colors: list[int] = [],
        cmap: str = "viridis",
        size: float = 2.5,
        alpha: float = 1.0,
        label: str = "",
        marker: str = "circle",
        shape_by: list[str] = [],
        markers: list[str] = [],
        shape_label: str = "",
    ):
        """A scatter layer; above 20k points without color_by or shape_by it
        grid-bins into cells, whatever the marker.

        The markers: "circle", "triangle", "square", "diamond",
        "triangle_down", "plus", "cross", and the outlines "open_circle",
        "open_triangle", "open_square", "open_diamond" and
        "open_triangle_down". The filled ones have the same area at a
        given size, and an open one the outline of its filled one.

        xs, ys: the points.
        color_by: one group label per point (empty: one color).
        color: the point color when color_by is empty (the default: the
            palette's next).
        colors: the groups' colors, in the groups' sorted order (empty:
            the palette).
        cmap: the colormap for binned cells.
        size: the point radius in pixels.
        alpha: the point opacity.
        label: the legend entry (with color_by or shape_by: the legend's
            title).
        marker: the points' shape when shape_by is empty; an unknown
            name raises ValueError when the figure is rendered.
        shape_by: one group label per point (empty: one shape); one
            legend shows colors and shapes when it is the same list as
            color_by. At most 12 groups, and one label per point, else
            ValueError when the figure is rendered.
        markers: the shape groups' markers, in the groups' sorted order
            (empty: the order above).
        shape_label: the shape legend's title when it is not color_by's
            legend (empty: label, when there is no color_by).
        """
        var l = Layer("scatter")
        l.xs = xs.clone()
        l.ys = ys.clone()
        l.groups = color_by.clone()
        l.color = color
        l.pal = colors.clone()
        l.cmap = cmap
        l.size = size
        l.alpha = alpha
        l.label = label
        l.marker = marker
        l.shapes = shape_by.clone()
        l.marks = markers.clone()
        l.slabel = shape_label
        self.layers.append(l)

    def hist(var self, vals: list[float], bins: int = 30, color: int = 0x1000000, label: str = ""):
        """A histogram (binned at render).

        vals: the values.
        bins: the bin count.
        color: the bar color (the default: the palette's next).
        label: the legend entry.
        """
        var l = Layer("bars")
        l.vals = vals.clone()
        l.bins = bins
        l.color = color
        l.label = label
        self.layers.append(l)

    def heat(
        var self,
        matrix: list[list[float]],
        cmap: str = "viridis",
        row_labels: list[str] = [],
        col_labels: list[str] = [],
        label: str = "",
        cluster_rows: bool = false,
        cluster_cols: bool = false,
    ):
        """A heatmap layer (the matrix fills the panel, row 0 on top) with
        its colorbar; clustered rows or columns are reordered by average
        linkage on Euclidean distances (seaborn's clustermap, pheatmap)
        and get their dendrogram.

        matrix: the rows of values.
        cmap: the colormap.
        row_labels: one label per row (empty: none).
        col_labels: one label per column (empty: none).
        label: the colorbar's title.
        cluster_rows: cluster the rows.
        cluster_cols: cluster the columns.
        """
        var l = Layer("heat")
        l.matrix = matrix.clone()
        l.cmap = cmap
        l.names = row_labels.clone()
        l.cnames = col_labels.clone()
        l.label = label
        l.clus_r = cluster_rows
        l.clus_c = cluster_cols
        l.tree_r = cluster_rows
        l.tree_c = cluster_cols
        self.layers.append(l)

    def radar(
        var self,
        rows: list[list[float]],
        axes: list[str],
        names: list[str] = [],
        colors: list[int] = [],
    ):
        """A radar (spider) layer; each row is one polygon, each axis
        scaled to the rows' range.

        rows: one list of values per entity (one per axis).
        axes: the axis labels.
        names: the rows' legend entries (empty: no legend).
        colors: the polygons' colors (empty: the palette).
        """
        var l = Layer("radar")
        l.rrows = rows.clone()
        l.raxes = axes.clone()
        l.names = names.clone()
        l.pal = colors.clone()
        self.layers.append(l)

    def km(
        var self,
        times: list[float],
        events: list[int],
        groups: list[str],
        risk_table: bool = true,
        pval: bool = true,
        conf_int: bool = false,
        label: str = "",
        risk_label: str = "Number at risk",
        pval_label: str = "Log-rank",
    ):
        """Kaplan-Meier curves (OS/PFS): one step curve per group.

        times: the observation times.
        events: 1 = event, 0 = censored, one per time.
        groups: the group label per observation.
        risk_table: draw the number-at-risk table below.
        pval: annotate the log-rank p-value.
        conf_int: draw the Greenwood CI ribbons.
        label: the legend's title.
        risk_label: the risk table's title.
        pval_label: the text before the p-value ("" for the p-value
            alone).
        """
        var l = Layer("km")
        l.vals = times.clone()
        l.events = events.clone()
        l.kgroups = groups.clone()
        l.risk_table = risk_table
        l.pval = pval
        l.conf_int = conf_int
        l.label = label
        l.krisk_label = risk_label
        l.kpval_label = pval_label
        l.size = 1.5
        self.layers.append(l)

    def ma_plot(var self, a: list[float], b: list[float]):
        """An MA plot: x = mean, y = log2(a/b); points beyond |M| = 1 are
        colored, with the 0 and |M| = 1 reference lines.

        a, b: the two conditions' values per feature.
        """
        var n = a.len()
        var xs: list[float] = []
        var ys: list[float] = []
        var gs: list[str] = []
        for i in range(n):
            if a[i] > 0.0 and b[i] > 0.0:
                var m = log2(a[i] / b[i])
                xs.append(0.5 * (a[i] + b[i]))
                ys.append(m)
                if m > 1.0:
                    gs.append("up")
                elif m < -1.0:
                    gs.append("down")
                else:
                    gs.append("ns")
        self.scatter(
            xs,
            ys,
            color_by = gs,
            colors = [0x3B6FB6, 0xB3B3B3, 0xC0392B],
            size = 2.0,
            alpha = 0.7,
        )
        self.axhline(0.0, color = 0x4D4D4D, dashed = false)
        self.axhline(1.0)
        self.axhline(-1.0)

    def volcano(
        var self,
        log2fc: list[float],
        p: list[float],
        fc: float = 1.0,
        alpha: float = 0.05,
    ):
        """A volcano plot: x = log2FC, y = -log10(p); significant points
        (|x| > fc and p < alpha) colored by direction, with the threshold
        lines.

        log2fc: the log2 fold changes.
        p: the p-values.
        fc: the |log2FC| threshold.
        alpha: the p-value threshold.
        """
        var n = log2fc.len()
        var xs: list[float] = []
        var ys: list[float] = []
        var cols: list[str] = []
        for i in range(n):
            xs.append(log2fc[i])
            ys.append(-log10(p[i]))
            if p[i] < alpha and log2fc[i] > fc:
                cols.append("up")
            elif p[i] < alpha and log2fc[i] < -fc:
                cols.append("down")
            else:
                cols.append("ns")
        self.scatter(
            xs,
            ys,
            color_by = cols,
            colors = [0x3B6FB6, 0xB3B3B3, 0xC0392B],
            size = 2.0,
            alpha = 0.7,
        )
        self.axvline(fc)
        self.axvline(-fc)
        self.axhline(-log10(alpha))

    def axhline(var self, y: float, color: int = 0x7F7F7F, dashed: bool = true):
        """A horizontal reference line.

        y: the value.
        color: the line color.
        dashed: draw it dashed.
        """
        var l = Layer("hline")
        l.v = y
        l.color = color
        l.dashed = dashed
        l.size = 0.8
        self.layers.append(l)

    def axvline(var self, x: float, color: int = 0x7F7F7F, dashed: bool = true):
        """A vertical reference line.

        x: the value.
        color: the line color.
        dashed: draw it dashed.
        """
        var l = Layer("vline")
        l.v = x
        l.color = color
        l.dashed = dashed
        l.size = 0.8
        self.layers.append(l)

    def axhspan(var self, y0: float, y1: float, color: int = 0x7F7F7F, alpha: float = 0.2):
        """A shaded horizontal band across the panel. The automatic y range
        includes it; an infinite end (and, on a log axis, an end at or
        below 0) reaches the panel's edge.

        y0, y1: the band's ends, in either order.
        color: the fill color.
        alpha: the fill opacity.
        """
        var l = Layer("hspan")
        l.ys = [y0, y1]
        l.color = color
        l.alpha = alpha
        self.layers.append(l)

    def axvspan(var self, x0: float, x1: float, color: int = 0x7F7F7F, alpha: float = 0.2):
        """A shaded vertical band across the panel. The automatic x range
        includes it; an infinite end (and, on a log axis, an end at or
        below 0) reaches the panel's edge.

        x0, x1: the band's ends, in either order.
        color: the fill color.
        alpha: the fill opacity.
        """
        var l = Layer("vspan")
        l.xs = [x0, x1]
        l.color = color
        l.alpha = alpha
        self.layers.append(l)

    def text(
        var self,
        x: float,
        y: float,
        s: str,
        color: int = 0x1A1A1A,
        size: float = 0.0,
        ha: str = "center",
        va: str = "middle",
        bold: bool = false,
        angle: float = 0.0,
    ):
        """A text at a point of the data (ggplot2's geom_text). The
        automatic ranges include the point; a point outside the limits,
        or at or below 0 on a log axis, draws nothing. On a categorical
        axis the categories are at 0, 1, 2...

        x, y: the point.
        s: the text.
        color: the color.
        size: the font size in pixels (0: the tick labels' size).
        ha: which part of the text is at x: "left", "center" or "right".
        va: which part is at y: "bottom" (the baseline), "middle" or
            "top".
        bold: the bold weight.
        angle: the text's angle in degrees, counterclockwise.
        """
        var l = Layer("note")
        l.xs = [x]
        l.ys = [y]
        l.names = [s, ha, va]
        l.color = color
        l.size = size
        l.opt = bold
        l.angle = angle
        self.layers.append(l)

    def annotate(
        var self,
        s: str,
        xy: (float, float),
        xytext: (float, float),
        color: int = 0x1A1A1A,
        size: float = 0.0,
        ha: str = "center",
        va: str = "middle",
        bold: bool = false,
    ):
        """A text with an arrow from it to a point of the data. The
        automatic ranges include both points; a pointed-at point outside
        the limits, or either one at or below 0 on a log axis, draws
        nothing.

        s: the text.
        xy: the point the arrow ends at.
        xytext: the text's point.
        color: the text's and the arrow's color.
        size: the font size in pixels (0: the tick labels' size).
        ha: which part of the text is at xytext: "left", "center" or
            "right".
        va: which part is at its height: "bottom" (the baseline),
            "middle" or "top".
        bold: the bold weight.
        """
        var l = Layer("note")
        l.xs = [xytext[0], xy[0]]
        l.ys = [xytext[1], xy[1]]
        l.names = [s, ha, va]
        l.color = color
        l.size = size
        l.opt = bold
        self.layers.append(l)

    def segment(
        var self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        color: int = 0x333333,
        width: float = 1.0,
        dashed: bool = false,
    ):
        """A straight line between two points of the data, cut at the
        panel's edges. The automatic ranges include both points; an end
        at or below 0 on a log axis draws nothing.

        x0, y0: the first point.
        x1, y1: the second one.
        color: the color.
        width: the line width in pixels.
        dashed: draw it dashed.
        """
        var l = Layer("segment")
        l.xs = [x0, x1]
        l.ys = [y0, y1]
        l.color = color
        l.size = width
        l.dashed = dashed
        self.layers.append(l)

    def arrow(
        var self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        color: int = 0x333333,
        width: float = 1.0,
    ):
        """An arrow between two points of the data, cut at the panel's
        edges as `segment` is (its head is drawn when its end is in the
        panel).

        x0, y0: the tail.
        x1, y1: the head.
        color: the color.
        width: the line width in pixels.
        """
        self.segment(x0, y0, x1, y1, color, width)
        self.layers[self.layers.len() - 1].opt = true

    def bar(
        var self,
        cats: list[str],
        vals: list[float],
        groups: list[str] = [],
        position: str = "dodge",
        err: list[float] = [],
        colors: list[int] = [],
        label: str = "",
    ):
        """A bar chart over categories (ggplot2's geom_col): one value per
        observation, observations of the same category and group summed.

        cats: the category of each value (the x axis, in first-seen
            order).
        vals: the values.
        groups: the group of each value (empty: one group); groups take
            the palette in first-seen order.
        position: "dodge" (side by side), "stack" or "fill" (stacked to
            100%).
        err: an error per value, drawn as a bar on its top (dodge only;
            empty: none).
        colors: the groups' colors, in first-seen order (empty: the
            palette).
        label: the legend's title.
        """
        var l = Layer("bar")
        l.cats = cats.clone()
        l.vals = vals.clone()
        l.groups = groups.clone()
        l.position = position
        l.err = err.clone()
        l.pal = colors.clone()
        l.label = label
        self.layers.append(l)

    def waterfall(var self, pct: list[float], response: list[str] = [], colors: list[int] = []):
        """A waterfall plot (oncology best response): one bar per patient,
        sorted from the largest increase to the largest decrease, with the
        RECIST lines at +20% and -30%.

        pct: each patient's best change from baseline, in percent.
        response: each patient's response category (colors the bars).
        colors: the categories' colors, in first-seen order (empty: the
            palette).
        """
        var neg: list[float] = []
        for v in pct:
            neg.append(-v)
        var order = __argsort(neg)
        var cats: list[str] = []
        var vals: list[float] = []
        var gs: list[str] = []
        for k in range(order.len()):
            cats.append(str(k + 1))
            vals.append(pct[order[k]])
            if response.len() > 0:
                gs.append(response[order[k]])
        self.bar(cats, vals, groups = gs, colors = colors, label = "response")
        self.xhide = true
        self.axhline(20.0)
        self.axhline(-30.0)
        self.axhline(0.0, color = 0x4D4D4D, dashed = false)

    def box(var self, cats: list[str], vals: list[float], points: bool = true):
        """Box plots per category (ggplot2's geom_boxplot): the box spans
        the quartiles (type 7, as R), whiskers reach the furthest value
        within 1.5 IQR; with points, every value is jittered over the box,
        else the values beyond the whiskers are drawn.

        cats: the category of each value (the x axis, in first-seen
            order).
        vals: the values.
        points: overlay the jittered values.
        """
        var l = Layer("box")
        l.cats = cats.clone()
        l.vals = vals.clone()
        l.opt = points
        self.layers.append(l)

    def violin(var self, cats: list[str], vals: list[float], box: bool = true):
        """Violin plots per category (seaborn's violinplot): a Gaussian
        kernel density (R's bw.nrd0 bandwidth) mirrored, trimmed to the
        data's range, each violin as wide as the others; with box, the
        quartile bar and the median inside.

        cats: the category of each value (the x axis, in first-seen
            order).
        vals: the values.
        box: draw the inner quartile bar and median.
        """
        var l = Layer("violin")
        l.cats = cats.clone()
        l.vals = vals.clone()
        l.opt = box
        self.layers.append(l)

    def compare(var self, a: str, b: str):
        """A significance bracket between two categories of the axes' box
        or violin layer, labeled with the two-sided Wilcoxon rank-sum p
        (exact below 50 values per group without ties, else the normal
        approximation with continuity correction, as R's wilcox.test).

        a, b: the two categories.
        """
        var l = Layer("bracket")
        l.names = [a, b]
        self.layers.append(l)

    def density(
        var self,
        vals: list[float],
        color: int = 0x1000000,
        fill: bool = true,
        label: str = "",
    ):
        """A kernel density estimate (ggplot2's geom_density): Gaussian
        kernel, R's bw.nrd0 bandwidth, evaluated to 3 bandwidths past the
        data.

        vals: the values.
        color: the curve's color (the default: the palette's next).
        fill: fill under the curve (translucent).
        label: the legend entry.
        """
        var l = Layer("density")
        l.vals = vals.clone()
        l.color = color
        l.opt = fill
        l.label = label
        self.layers.append(l)

    def ridges(var self, cats: list[str], vals: list[float], scale: float = 1.6):
        """A ridgeline plot (ggridges): one density per category, stacked
        up the y axis (first category at the bottom) and overlapping.

        cats: the category of each value.
        vals: the values.
        scale: the tallest ridge's height, in category steps.
        """
        var l = Layer("ridges")
        l.cats = cats.clone()
        l.vals = vals.clone()
        l.refv = scale
        self.layers.append(l)

    def errorbar(
        var self,
        xs: list[float],
        ys: list[float],
        err: list[float],
        color: int = 0x1000000,
        line: bool = true,
        label: str = "",
    ):
        """Points with symmetric error bars (matplotlib's errorbar), joined
        by a line.

        xs, ys: the points.
        err: the error of each point (the bar spans y - err to y + err).
        color: the color (the default: the palette's next).
        line: join the points.
        label: the legend entry.
        """
        var l = Layer("errbar")
        l.xs = xs.clone()
        l.ys = ys.clone()
        l.err = err.clone()
        l.color = color
        l.opt = line
        l.label = label
        self.layers.append(l)

    def ribbon(
        var self,
        xs: list[float],
        lo: list[float],
        hi: list[float],
        color: int = 0x1000000,
        alpha: float = 0.25,
        label: str = "",
    ):
        """A band between two curves (matplotlib's fill_between, ggplot2's
        geom_ribbon).

        xs: the abscissas.
        lo, hi: the band's bottom and top at each abscissa.
        color: the fill color (the default: the palette's next).
        alpha: the fill opacity.
        label: the legend entry.
        """
        var l = Layer("ribbon")
        l.xs = xs.clone()
        l.lo = lo.clone()
        l.hi = hi.clone()
        l.color = color
        l.alpha = alpha
        l.label = label
        self.layers.append(l)

    def regplot(
        var self,
        xs: list[float],
        ys: list[float],
        color: int = 0x1000000,
        label: str = "",
        stats: bool = true,
    ):
        """A scatter with its least-squares line and the line's 95%
        confidence band (seaborn's regplot; the band from the t
        distribution, not bootstrapped), and with stats Pearson's r and
        its p in the corner (ggpubr's stat_cor).

        xs, ys: the points.
        color: the color (the default: the palette's next).
        label: the legend entry.
        stats: print r and p.
        """
        var l = Layer("reg")
        l.xs = xs.clone()
        l.ys = ys.clone()
        l.color = color
        l.label = label
        l.opt = stats
        self.layers.append(l)

    def roc(
        var self,
        scores: list[float],
        labels: list[int],
        color: int = 0x1000000,
        label: str = "",
    ):
        """A ROC curve (pROC, scikit-learn): the true against the false
        positive rate over every threshold, its AUC (trapezoids) in the
        legend, the chance diagonal and the Youden-optimal threshold.

        scores: the classifier's score per case (higher: more positive).
        labels: 1 for a positive case, 0 for a negative.
        color: the curve's color (the default: the palette's next).
        label: the legend entry (the AUC is appended).
        """
        var l = Layer("roc")
        l.vals = scores.clone()
        l.events = labels.clone()
        l.color = color
        l.label = label
        self.layers.append(l)

    def forest(
        var self,
        labels: list[str],
        est: list[float],
        lo: list[float],
        hi: list[float],
        weights: list[float] = [],
        ref_value: float = 1.0,
        log: bool = true,
        pooled: bool = false,
        header: str = "Estimate [95% CI]",
    ):
        """A forest plot (R's forestplot, metafor): one row per study, top
        down, its estimate a square sized by weight on its confidence
        interval; with pooled the last row is the summary, a diamond; the
        estimates and intervals are printed on the right.

        labels: the rows' names.
        est: the estimates.
        lo, hi: the confidence intervals.
        weights: the studies' weights (empty: equal squares).
        ref_value: the no-effect line (1 for ratios, 0 for differences).
        log: a log x axis (ratios).
        pooled: the last row is the pooled estimate.
        header: the right column's title.
        """
        var l = Layer("forest")
        l.names = labels.clone()
        l.vals = est.clone()
        l.lo = lo.clone()
        l.hi = hi.clone()
        l.wts = weights.clone()
        l.refv = ref_value
        l.opt = pooled
        l.label = header
        l.color = 0x34495E
        if log:
            self.xscale = "log"
        self.layers.append(l)

    def manhattan(
        var self,
        chrom: list[str],
        pos: list[float],
        p: list[float],
        threshold: float = 5e-8,
        suggestive: float = 1e-5,
        colors: list[int] = [],
    ):
        """A Manhattan plot (qqman): -log10(p) along the genome, the
        chromosomes end to end in first-seen order with alternating
        colors, the genome-wide and suggestive lines.

        chrom: each variant's chromosome.
        pos: each variant's position on its chromosome.
        p: each variant's p-value.
        threshold: the genome-wide significance line.
        suggestive: the suggestive line (0: none).
        colors: the alternating colors (empty: two blues).
        """
        var l = Layer("manhattan")
        l.cats = chrom.clone()
        l.xs = pos.clone()
        l.vals = p.clone()
        l.pal = colors.clone()
        if l.pal.len() == 0:
            l.pal = [0x2E5A88, 0x8DB3DA]
        l.size = 1.6
        self.layers.append(l)
        self.xgrid = false
        self.axhline(-log10(threshold), color = 0xC0392B)
        if suggestive > 0.0:
            self.axhline(-log10(suggestive), color = 0x3B6FB6)

    def qq(var self, p: list[float], color: int = 0x1000000, label: str = ""):
        """A QQ plot of p-values (qqman): observed against expected
        -log10(p), the identity line, the 95% band of the order
        statistics under the null, and the genomic inflation factor
        lambda.

        p: the p-values.
        color: the points' color (the default: the palette's next).
        label: the legend entry.
        """
        var l = Layer("qq")
        l.vals = p.clone()
        l.color = color
        l.label = label
        l.size = 1.8
        self.layers.append(l)

    def dotplot(
        var self,
        rows: list[str],
        cols: list[str],
        size: list[list[float]],
        color: list[list[float]],
        cmap: str = "viridis",
        size_label: str = "fraction",
        color_label: str = "",
    ):
        """A dot plot (Seurat's DotPlot): one dot per row and column, its
        area the size value (a fraction in [0, 1]), its color the color
        value; row 0 on top.

        rows: the row labels (e.g. clusters).
        cols: the column labels (e.g. genes).
        size: the size values, rows x cols, in [0, 1].
        color: the color values, rows x cols.
        cmap: the colormap.
        size_label: the size legend's title.
        color_label: the colorbar's title.
        """
        var l = Layer("dot")
        l.names = rows.clone()
        l.cnames = cols.clone()
        l.matrix = size.clone()
        l.cmat = color.clone()
        l.cmap = cmap
        l.slabel = size_label
        l.label = color_label
        self.layers.append(l)

    def corr(
        var self,
        cols: list[list[float]],
        names: list[str],
        cluster: bool = true,
        annotate: bool = true,
    ):
        """A correlation matrix heatmap (corrplot): Pearson's r between
        every two columns on a diverging blue-white-red scale fixed to
        [-1, 1], clustered by average linkage, each cell printed.

        cols: the variables, one list of values each (same length).
        names: the variables' names.
        cluster: order the variables by hierarchical clustering.
        annotate: print r in each cell.
        """
        var k = cols.len()
        var m: list[list[float]] = []
        for i in range(k):
            var row: list[float] = []
            for j in range(k):
                row.append(__plot_cor(cols[i], cols[j]))
            m.append(row)
        self.heat(m, cmap = "rdbu", row_labels = names, col_labels = names, label = "r")
        var li = self.layers.len() - 1
        self.layers[li].vfix = true
        self.layers[li].vmin = -1.0
        self.layers[li].vmax = 1.0
        self.layers[li].annot = annotate
        self.layers[li].clus_r = cluster
        self.layers[li].clus_c = cluster
        self.layers[li].tree_r = false
        self.layers[li].tree_c = false

    def pcoa(
        var self,
        coords: list[list[float]],
        groups: list[str],
        var_pct: list[float] = [],
        ellipses: bool = true,
        hulls: bool = false,
        label: str = "",
    ):
        """An ordination plot (vegan's ordiplot, ggforce's ellipses): one
        point per sample on its first two coordinates, colored by group,
        with each group's 95% normal ellipse or convex hull, the axes
        named with their share of the variance.

        coords: per sample its coordinates (at least two).
        groups: per sample its group.
        var_pct: the axes' percent of variance (empty: not shown).
        ellipses: draw the groups' 95% ellipses.
        hulls: draw the groups' convex hulls.
        label: the legend's title.
        """
        var xs: list[float] = []
        var ys: list[float] = []
        for c in coords:
            xs.append(c[0])
            ys.append(c[1])
        self.scatter(xs, ys, color_by = groups, size = 3.0, alpha = 0.85, label = label)
        var li = self.layers.len() - 1
        self.layers[li].ellipse = ellipses
        self.layers[li].hull = hulls
        if self.xlabel == "":
            self.xlabel = "PCo1"
            if var_pct.len() > 0:
                self.xlabel = "PCo1 (" + __fmtf(var_pct[0], 1) + "%)"
        if self.ylabel == "":
            self.ylabel = "PCo2"
            if var_pct.len() > 1:
                self.ylabel = "PCo2 (" + __fmtf(var_pct[1], 1) + "%)"

    def alluvial(var self, rows: list[list[str]], freq: list[float], stages: list[str]):
        """An alluvial diagram (ggalluvial): at each stage a stack of
        stratum boxes (height: the summed frequency), ribbons carrying
        each row from stage to stage, colored by its first stratum.

        rows: per alluvium its stratum at each stage.
        freq: per alluvium its frequency (count).
        stages: the stages' names (the x axis).
        """
        var l = Layer("alluvial")
        l.strs = rows.clone()
        l.vals = freq.clone()
        l.cnames = stages.clone()
        l.label = ""
        if stages.len() > 0:
            l.label = stages[0]
        self.layers.append(l)
        self.yhide = true
        self.xgrid = false
        self.ygrid = false

    def hexbin(
        var self,
        xs: list[float],
        ys: list[float],
        gridsize: int = 40,
        cmap: str = "viridis",
        label: str = "count",
    ):
        """A hexagonal binning of many points (matplotlib's hexbin): the
        panel tiled by hexagons, gridsize across, each colored by its
        point count.

        xs, ys: the points.
        gridsize: the hexagons across the panel.
        cmap: the colormap.
        label: the colorbar's title.
        """
        var l = Layer("hex")
        l.xs = xs.clone()
        l.ys = ys.clone()
        l.bins = gridsize
        l.cmap = cmap
        l.label = label
        self.layers.append(l)

    def tree(
        var self,
        t: own PhyloTree,
        layout: str = "circular",
        groups: list[str] = [],
        values: list[float] = [],
        colors: list[int] = [],
        label: str = "",
    ):
        """A tree (ggtree): "circular" (tips around the circle, labels along
        the radius) or "rectangular"; branch lengths give the depths (a
        tree without lengths aligns its tips); tip points colored by group
        and sized by value.

        t: the tree (see newick).
        layout: "circular" or "rectangular".
        groups: per tip, in t.tips() order, its group (empty: no points).
        values: per tip its value (point area; empty: equal points).
        colors: the groups' colors, in sorted order (empty: the palette).
        label: the legend's title.
        """
        var l = Layer("tree")
        l.trees.append(t)
        l.position = layout
        l.groups = groups.clone()
        l.vals = values.clone()
        l.pal = colors.clone()
        l.label = label
        self.layers.append(l)

    def upset(var self, sets: list[list[str]], names: list[str], max_bars: int = 20):
        """An UpSet plot (UpSetR): the sizes of the exclusive intersections
        as bars, largest first, over the membership matrix, with the set
        sizes on the left.

        sets: the sets' elements.
        names: the sets' names.
        max_bars: the most intersections shown.
        """
        var l = Layer("upset")
        l.strs = sets.clone()
        l.names = names.clone()
        l.bins = max_bars
        self.layers.append(l)

    def venn(var self, sets: list[list[str]], names: list[str], colors: list[int] = []):
        """An area-proportional Venn diagram of two or three sets
        (VennDiagram, eulerr), each region's count printed.

        sets: the sets' elements.
        names: the sets' names.
        colors: the sets' colors (empty: the palette).
        """
        var l = Layer("venn")
        l.strs = sets.clone()
        l.names = names.clone()
        l.pal = colors.clone()
        self.layers.append(l)

    def swimmer(
        var self,
        ids: list[str],
        durations: list[float],
        arms: list[str] = [],
        ongoing: list[bool] = [],
        event_ids: list[str] = [],
        event_times: list[float] = [],
        event_kinds: list[str] = [],
        colors: list[int] = [],
        event_colors: list[int] = [],
        label: str = "",
    ):
        """A swimmer plot: one lane per patient from 0 to its time on study
        (longest on top), colored by arm, an arrow when ongoing, a marker
        per event (shape and color by kind).

        ids: the patients.
        durations: each patient's time on study.
        arms: each patient's arm (empty: one color).
        ongoing: each patient still on study (empty: none).
        event_ids: each event's patient.
        event_times: each event's time.
        event_kinds: each event's kind (e.g. "PR", "CR", "PD").
        colors: the arms' colors, in first-seen order (empty: the
            palette).
        event_colors: the event kinds' colors, in first-seen order
            (empty: a dark qualitative set).
        label: the arms legend's title.
        """
        var l = Layer("swimmer")
        l.cats = ids.clone()
        l.xs = durations.clone()
        l.groups = arms.clone()
        l.pal = colors.clone()
        for b in ongoing:
            if b:
                l.err.append(1.0)
            else:
                l.err.append(0.0)
        l.names = event_ids.clone()
        l.lo = event_times.clone()
        l.strs = [event_kinds.clone()]
        l.ecol = event_colors.clone()
        l.label = label
        self.layers.append(l)

    def set_scale(var self, x: str = "linear", y: str = "linear"):
        """The axis scales.

        x, y: "linear" or "log" each.
        """
        self.xscale = x
        self.yscale = y

    def set_xlim(var self, lo: float, hi: float):
        """Set the x range explicitly.

        lo, hi: the range.
        """
        self.xl0 = lo
        self.xl1 = hi
        self.xset = true

    def set_ylim(var self, lo: float, hi: float):
        """Set the y range explicitly.

        lo, hi: the range.
        """
        self.yl0 = lo
        self.yl1 = hi
        self.yset = true

    def set_xticks(var self, at: list[float], labels: list[str] = []):
        """Set the x axis's ticks and grid lines; the ones outside the
        limits are not drawn (on a log axis, neither are the ones at or
        below 0). On a categorical axis the categories are at 0, 1, 2...,
        on a heatmap the columns are.

        at: the positions, in data units (empty: no ticks).
        labels: a label per position (empty: the positions as numbers);
            another count raises ValueError when the figure is rendered.
        """
        self.xtat = at.clone()
        self.xtnames = labels.clone()
        self.xtset = true

    def set_yticks(var self, at: list[float], labels: list[str] = []):
        """Set the y axis's ticks and grid lines, as `set_xticks` does (a
        heatmap's rows are at 0, 1, 2... from the top).

        at: the positions, in data units (empty: no ticks).
        labels: a label per position (empty: the positions as numbers).
        """
        self.ytat = at.clone()
        self.ytnames = labels.clone()
        self.ytset = true

    def set_xtick_angle(var self, degrees: float):
        """Set the x tick labels' angle; the bottom margin grows to fit.
        Without it, category names that do not fit side by side are drawn
        at 45 degrees.

        degrees: from 90 (read upward) to -90 (read downward); 0 is
            level. Another value raises ValueError when the figure is
            rendered.
        """
        self.xangle = degrees
        self.xtilt = true

    def set_title(var self, t: str):
        """The axes title.

        t: the text.
        """
        self.title = t

    def set_subtitle(var self, t: str):
        """The axes subtitle, under the title.

        t: the text.
        """
        self.subtitle = t

    def set_xlabel(var self, t: str):
        """The x axis label.

        t: the text.
        """
        self.xlabel = t

    def set_ylabel(var self, t: str):
        """The y axis label.

        t: the text.
        """
        self.ylabel = t

    def show_legend(var self, position: str = "right"):
        """Draw the legend (labeled layers, groups, km curves).

        position: "right" (outside the panel), "none", or in the panel
            "topright" (also "inside"), "topleft", "bottomright" or
            "bottomleft".
        """
        self.legend = position

class Figure:
    """A figure: a pixel size, a theme and its axes.

    width, height: the canvas in pixels (a PNG is rendered at a scale of
        this, see savefig).
    axes: the axes, in reading order: the ones moved in with attach()
        (add_axes and subplots create axes; attach puts each one in the
        figure).
    rows, cols: the grid the attached axes fill, row-major (1x1 after
        add_axes, rows x cols after subplots).
    theme: "bw" (white panel, frame, light grid; the default), "grey"
        (ggplot2's grey panel), "minimal" or "classic" (axis lines, no
        grid).
    palette: the discrete colors: "hue" (ggplot2's; the default),
        "okabe" (Okabe-Ito, color-blind safe) or "tab10".
    base: the base font size in pixels (the other texts scale with it).
    scale: a PNG's pixels per figure pixel (2: a 900x700 figure is an
        1800x1400 image); the SVG and the PDF ignore it.
    faceted: the axes are the panels of a facet grid.
    scales: a facet grid's ranges: "fixed", "free", "free_x" or "free_y".
    """
    width: int
    height: int
    axes: list[Axes] = []
    rows: int = 1
    cols: int = 1
    theme: str = "bw"
    palette: str = "hue"
    base: float = 14.0
    scale: float = 2.0
    faceted: bool = false
    scales: str = "fixed"

    def add_axes(var self) -> Axes:
        """A fresh axes covering the whole figure. It belongs to the caller
        until fig.attach(ax) moves it into the figure: draw on it, then
        attach it, then savefig.

        returns: the new axes.
        """
        self.rows = 1
        self.cols = 1
        self.faceted = false
        return Axes()

    def subplots(var self, rows: int, cols: int) -> list[list[Axes]]:
        """A fresh rows x cols grid of axes, row-major. Draw on each cell
        in place (`grid[0][0].bar(...)`), then move every cell into the
        figure, in reading order, before savefig:

            for row in move grid:
                for a in move row:
                    fig.attach(a)

        A cell is not moved out by index (`move grid[i][j]`): the loop
        over the grid moved whole takes each.

        rows, cols: the grid.
        returns: the axes, row-major.
        """
        self.rows = rows
        self.cols = cols
        self.faceted = false
        var out: list[list[Axes]] = []
        for r in range(rows):
            var row: list[Axes] = []
            for c in range(cols):
                var a = Axes()
                row.append(a)
            out.append(row)
        return out

    def facet(var self, labels: list[str], cols: int = 0, scales: str = "fixed") -> list[Axes]:
        """One panel per distinct label (ggplot2's facet_wrap), in
        first-seen order: each is an axes whose `rows` are the indices of
        the observations with its label. Draw them on it, then attach it:

            var panels = fig.facet(species, cols = 3)
            for var ax in move panels:
                ax.scatter([xs[i] for i in ax.rows], [ys[i] for i in ax.rows])
                fig.attach(ax)

        The label is the panel's strip title. The panels share their
        ranges, categories, colors and legend, and the ticks are labeled
        on the outer panels only. The title, the subtitle, the axis
        labels and the legend's position are the figure's: the first
        panel that sets one gives it; so is it for a shared axis's
        limits, ticks and tick angle, and a shared axis is logarithmic
        when one panel's is. Survival curves are drawn without their
        risk table.

        labels: the label of each observation.
        cols: the column count (0: 1 row up to 3 panels, 2 up to 6, 3 up
            to 12, then about a square).
        scales: "fixed" (shared ranges), "free" (each panel its own),
            "free_x" or "free_y" (its own on that axis); another value
            raises ValueError when the figure is rendered.
        returns: the panels.
        """
        var out: list[Axes] = []
        var at: dict[str, int] = {}
        for i in range(labels.len()):
            if not at.contains(labels[i]):
                at[labels[i]] = out.len()
                var a = Axes()
                a.strip = labels[i]
                out.append(a)
            out[at[labels[i]]].rows.append(i)
        var n = out.len()
        var c = cols
        if c < 1:
            if n <= 3:
                c = n
            elif n <= 6:
                c = (n + 1) / 2
            elif n <= 12:
                c = (n + 2) / 3
            else:
                c = int(ceil(sqrt(float(n))))
        self.cols = __maxi(c, 1)
        self.rows = __maxi((n + self.cols - 1) / self.cols, 1)
        self.faceted = true
        self.scales = scales
        return out

    def attach(var self, a: own Axes):
        """Move an axes into the figure (the savefig order is the attach
        order).

        a: the axes.
        """
        self.axes.append(a)

    def set_theme(var self, name: str):
        """The theme: "bw", "grey", "minimal" or "classic".

        name: the theme.
        """
        self.theme = name

    def set_palette(var self, name: str):
        """The discrete palette: "hue", "okabe" or "tab10".

        name: the palette.
        """
        self.palette = name

    def svg(var self) -> str throws ValueError:
        """The figure as SVG text (what `savefig("x.svg")` writes): a
        notebook shows it.

        returns: the SVG.
        throws ValueError: as `savefig`.
        """
        return __svg_scene_slow(__scene_slow(self))

    def savefig(var self, path: str) throws IoError, ValueError:
        """Render the figure to a file; the format is the extension (a PNG
        at `scale` pixels per figure pixel, a PDF page at 96 figure pixels
        per inch).

        path: the file (".svg", ".png" or ".pdf"; created or truncated).
        throws IoError: the file cannot be written, or the extension is
            not svg/png/pdf.
        throws ValueError: no axes attached, more axes attached than the
            grid has cells, a layer failed (bad colormap), ticks whose
            labels are not one per position, or an unknown theme,
            palette, text anchor or facet scales.
        """
        var parts = path.split(".")
        var ext = parts[parts.len() - 1]
        if ext != "svg" and ext != "png" and ext != "pdf":
            raise IoError("std.plot: savefig wants a .svg, .png or .pdf path, got ." + ext)
        var sc = __scene_slow(self)
        if ext == "svg":
            var s = __svg_scene_slow(sc)
            with var f = open(path, "w"):
                f.write(s)?
            return
        if ext == "pdf":
            __pdf_scene_slow(sc, path)
            return
        __png_scene_slow(sc, path, self.scale)

# ---------------------------------------------------------------- Kaplan-Meier

def __km_curve_slow(times: list[float], events: list[int]) -> KMResult:
    """One group's Kaplan-Meier curve with the Greenwood CI.

    times: the group's times.
    events: the group's event flags.
    returns: the curve.
    """
    var r = KMResult()
    var n = times.len()
    if n == 0:
        return r
    var order = __argsort(times)
    var i = 0
    var s = 1.0
    var gsum = 0.0
    r.ts.append(0.0)
    r.ss.append(1.0)
    r.lo.append(1.0)
    r.hi.append(1.0)
    while i < n:
        var t = times[order[i]]
        var at_risk = n - i  # sorted: indices i.. have time >= t
        var d = 0
        var nc = 0
        while i < n and times[order[i]] == t:
            if events[order[i]] == 1:
                d = d + 1
            else:
                nc = nc + 1
            i = i + 1
        if d > 0:
            s = s * (1.0 - float(d) / float(at_risk))
            if at_risk > d:
                gsum = gsum + float(d) / (float(at_risk) * float(at_risk - d))
            r.ts.append(t)
            r.ss.append(s)
            var se = s * sqrt(gsum)
            r.lo.append(s - 1.96 * se)
            r.hi.append(s + 1.96 * se)
            if s <= 0.5 and r.median == inf:
                r.median = t
        var k = 0
        while k < nc:
            r.cens.append(t)
            k = k + 1
    return r

def __logrank_slow(all_times: list[float], all_events: list[int], groups: list[str]) -> float:
    """The log-rank test across groups: the chi-square p-value.

    all_times, all_events, groups: the pooled observations.
    returns: the p-value.
    """
    var gnames: list[str] = []
    for g in groups:
        var found = false
        for n in gnames:
            if n == g:
                found = true
        if not found:
            gnames.append(g)
    var k = gnames.len()
    if k < 2:
        return 1.0
    var n = all_times.len()
    var order = __argsort(all_times)
    var ng = [0, 0, 0, 0, 0, 0, 0, 0]
    var kmax = k
    if kmax > 8:
        kmax = 8
    var gi = 0
    while gi < kmax:
        ng[gi] = 0
        gi = gi + 1
    for i in range(n):
        var g = groups[i]
        var gi2 = 0
        while gi2 < kmax:
            if g == gnames[gi2]:
                ng[gi2] = ng[gi2] + 1
            gi2 = gi2 + 1
    var o = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    var e = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    var v: list[list[float]] = []
    gi = 0
    while gi < 8:
        var row: list[float] = []
        var gj = 0
        while gj < 8:
            row.append(0.0)
            gj = gj + 1
        v.append(row)
        gi = gi + 1
    var i = 0
    while i < n:
        var t = all_times[order[i]]
        var j = i
        var D = 0
        var dg = [0, 0, 0, 0, 0, 0, 0, 0]
        while j < n and all_times[order[j]] == t:
            if all_events[order[j]] == 1:
                D = D + 1
                var g = groups[order[j]]
                var gi3 = 0
                while gi3 < kmax:
                    if g == gnames[gi3]:
                        dg[gi3] = dg[gi3] + 1
                    gi3 = gi3 + 1
            j = j + 1
        var N = n - i  # at risk at t: time >= t
        if D > 0 and N > 1:
            for a in range(kmax):
                e[a] = e[a] + float(D) * float(ng[a]) / float(N)
                o[a] = o[a] + float(dg[a])
                for b in range(kmax):
                    var va = (
                        float(D)
                        * float(N - D)
                        * float(ng[a])
                        * float(N - ng[a])
                        / (float(N) * float(N) * float(N - 1))
                    )
                    if a == b:
                        v[a][b] = v[a][b] + va
                    else:
                        v[a][b] = v[a][b] - va
        # subtract this run (time == t) from at-risk for the later times
        var jj = i
        while jj < j:
            var g2 = groups[order[jj]]
            var gi4 = 0
            while gi4 < kmax:
                if g2 == gnames[gi4]:
                    ng[gi4] = ng[gi4] - 1
                gi4 = gi4 + 1
            jj = jj + 1
        i = j
    # chi2 = (O-E)' V^-1 (O-E) on the first kmax-1 groups (drop the last)
    var m = kmax - 1
    if m < 1:
        return 1.0
    var a2: list[list[float]] = []
    var y: list[float] = []
    for a in range(m):
        var row: list[float] = []
        for b in range(m):
            row.append(v[a][b])
        a2.append(row)
        y.append(o[a] - e[a])
    # solve V x = y by Gaussian elimination with partial pivoting
    var x: list[float] = []
    for a in range(m):
        x.append(0.0)
    for col in range(m):
        var piv = col
        for r in range(col + 1, m):
            if __absf(a2[r][col]) > __absf(a2[piv][col]):
                piv = r
        if piv != col:
            var tr = a2[col].clone()
            a2[col] = a2[piv].clone()
            a2[piv] = tr
            var tv = y[col]
            y[col] = y[piv]
            y[piv] = tv
        var d = a2[col][col]
        if __absf(d) < 1e-30:
            d = 1e-30
        for r in range(col + 1, m):
            var f = a2[r][col] / d
            for c in range(col, m):
                a2[r][c] = a2[r][c] - f * a2[col][c]
            y[r] = y[r] - f * y[col]
    var ii = m - 1
    while ii >= 0:
        var ss = y[ii]
        var j2 = ii + 1
        while j2 < m:
            ss = ss - a2[ii][j2] * x[j2]
            j2 = j2 + 1
        x[ii] = ss / a2[ii][ii]
        ii = ii - 1
    var chi2 = 0.0
    for a in range(m):
        chi2 = chi2 + (o[a] - e[a]) * x[a]
    if chi2 < 0.0:
        chi2 = 0.0
    return __gammq(float(m) / 2.0, chi2 / 2.0)

# ---------------------------------------------------------------- render prep

def __minf(a: float, b: float) -> float:
    """The smaller of two floats.

    a, b: the floats.
    returns: the smaller.
    """
    if a < b:
        return a
    return b

def __maxf(a: float, b: float) -> float:
    """The larger of two floats.

    a, b: the floats.
    returns: the larger.
    """
    if a > b:
        return a
    return b

def __clampf(x: float, lo: float, hi: float) -> float:
    """x clamped to [lo, hi].

    x: the float.
    lo, hi: the bounds.
    returns: the clamped value.
    """
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x

def __hist_bins(vals: list[float], bins: int) -> list[int]:
    """Histogram counts over equal-width bins.

    vals: the values.
    bins: the bin count.
    returns: bins counts; the edges are [lo + i*w].
    """
    var counts: list[int] = []
    for i in range(bins):
        counts.append(0)
    if vals.len() == 0 or bins <= 0:
        return counts
    var lo = vals[0]
    var hi = vals[0]
    for v in vals:
        if v < lo:
            lo = v
        if v > hi:
            hi = v
    if hi == lo:
        counts[0] = vals.len()
        return counts
    var w = (hi - lo) / float(bins)
    for v in vals:
        var b = int((v - lo) / w)
        if b >= bins:
            b = bins - 1
        if b < 0:
            b = 0
        counts[b] = counts[b] + 1
    return counts

def __hist_lo_hi(vals: list[float]) -> list[float]:
    """The min and max of the values.

    vals: the values.
    returns: [lo, hi].
    """
    if vals.len() == 0:
        return [0.0, 1.0]
    var lo = vals[0]
    var hi = vals[0]
    for v in vals:
        if v < lo:
            lo = v
        if v > hi:
            hi = v
    if hi == lo:
        hi = lo + 1.0
    return [lo, hi]

def __distinct_sorted(xs: list[str]) -> list[str]:
    """The distinct labels, sorted (a discrete scale's levels, as ggplot2
    orders them).

    xs: the labels.
    returns: the levels.
    """
    var seen: set[str] = set()
    var out: list[str] = []
    for x in xs:
        if not seen.contains(x):
            seen.add(x)
            out.append(x)
    out.sort()
    return out

def __finite(xs: list[float]) -> list[float]:
    """The finite values of a list.

    xs: the values.
    returns: those that are neither NaN nor infinite, in order.
    """
    var out: list[float] = []
    for x in xs:
        if not (isnan(x) or isinf(x)):
            out.append(x)
    return out

def __prep_layer_slow(l: var Layer):
    """Compute a layer's render-time data (bins, KM curves, heat range,
    group levels).

    l: the layer (mutated).
    """
    match l.kind:
        case "bars":
            var fv = __finite(l.vals)
            var lh = __hist_lo_hi(fv)
            l.vmin = lh[0]
            l.vmax = lh[1]
            l.bcounts = __hist_bins(fv, l.bins)
            var w = (l.vmax - l.vmin) / float(l.bins)
            l.bedges = []
            for i in range(l.bins + 1):
                l.bedges.append(l.vmin + float(i) * w)
        case "km":
            l.kgnames = __distinct_sorted(l.kgroups)
            l.gnames = l.kgnames.clone()
            l.kres = []
            for g in l.kgnames:
                var ts: list[float] = []
                var es: list[int] = []
                for i in range(l.vals.len()):
                    if l.kgroups[i] == g:
                        ts.append(l.vals[i])
                        es.append(l.events[i])
                l.kres.append(__km_curve_slow(ts, es))
            if l.pval:
                l.kpval = __logrank_slow(l.vals, l.events, l.kgroups)
        case "scatter":
            if l.groups.len() > 0:
                l.gnames = __distinct_sorted(l.groups)
        case "radar":
            l.gnames = l.names.clone()
            if l.gnames.len() == 0:
                for i in range(l.rrows.len()):
                    l.gnames.append("#" + str(i + 1))
        case _:
            return

def __tlog(v: float) -> float:
    """log10 for a log axis (non-positive values pinned to 1e-12).

    v: the data value.
    returns: its log10.
    """
    if v <= 0.0:
        return -12.0
    return log10(v)

# ---------------------------------------------------------------- statistics

def __sorted_copy(xs: list[float]) -> list[float]:
    """A sorted copy.

    xs: the values.
    returns: them, ascending.
    """
    var s = xs.clone()
    s.sort()
    return s

def __kde_grid(vals: list[float], bw: float, lo: float, hi: float, m: int) -> list[float]:
    """A Gaussian kernel density on an even grid (std.stats's kde).

    vals: the values.
    bw: the bandwidth.
    lo, hi: the grid's ends.
    m: the grid's points.
    returns: the density at each grid point.
    """
    var at: list[float] = []
    for j in range(m):
        at.append(lo + (hi - lo) * float(j) / float(m - 1))
    return kde(vals, at, bw)

def __dendro(merges: list[float], order: list[int]) -> list[float]:
    """A dendrogram's segments: per merge a U (left position, left
    height, right position, right height, merge height), leaf positions
    0..n-1 in display order, heights relative to the root's.

    merges: the merges of std.stats hclust (left id, right id, height).
    order: the leaf display order.
    returns: five numbers per merge.
    """
    var n = order.len()
    var pos: list[float] = []
    var hgt: list[float] = []
    for i in range(2 * n - 1):
        pos.append(0.0)
        hgt.append(0.0)
    for k in range(n):
        pos[order[k]] = float(k)
    var top = 0.0
    for k in range(n - 1):
        top = __maxf(top, merges[3 * k + 2])
    if top <= 0.0:
        top = 1.0
    var out: list[float] = []
    for k in range(n - 1):
        var a = int(merges[3 * k])
        var b = int(merges[3 * k + 1])
        var h = merges[3 * k + 2] / top
        pos[n + k] = 0.5 * (pos[a] + pos[b])
        hgt[n + k] = h
        out.append(pos[a])
        out.append(hgt[a])
        out.append(pos[b])
        out.append(hgt[b])
        out.append(h)
    return out

def __transpose(m: list[list[float]]) -> list[list[float]]:
    """A matrix's transpose.

    m: the matrix (rows of equal length).
    returns: its transpose.
    """
    var out: list[list[float]] = []
    if m.len() == 0:
        return out
    for c in range(m[0].len()):
        var col: list[float] = []
        for r in range(m.len()):
            col.append(m[r][c])
        out.append(col)
    return out

def __ellipse95(xs: list[float], ys: list[float]) -> list[float]:
    """A group's 95% normal ellipse (ggplot2's stat_ellipse(type =
    "norm")): the mean plus sqrt(chi2_2(0.95)) along the covariance's
    axes, as a polygon.

    xs, ys: the group's points.
    returns: the polygon (x, y pairs; empty below three points).
    """
    var out: list[float] = []
    var n = xs.len()
    if n < 3:
        return out
    var mx = mean(xs)
    var my = mean(ys)
    var sxx = 0.0
    var syy = 0.0
    var sxy = 0.0
    for i in range(n):
        sxx = sxx + (xs[i] - mx) * (xs[i] - mx)
        syy = syy + (ys[i] - my) * (ys[i] - my)
        sxy = sxy + (xs[i] - mx) * (ys[i] - my)
    sxx = sxx / float(n - 1)
    syy = syy / float(n - 1)
    sxy = sxy / float(n - 1)
    var tr = sxx + syy
    var det = sxx * syy - sxy * sxy
    var disc = sqrt(__maxf(0.0, tr * tr / 4.0 - det))
    var l1 = tr / 2.0 + disc
    var l2 = __maxf(0.0, tr / 2.0 - disc)
    var vx = 1.0
    var vy = 0.0
    if __absf(sxy) > 1e-300:
        vx = l1 - syy
        vy = sxy
        var vn = sqrt(vx * vx + vy * vy)
        vx = vx / vn
        vy = vy / vn
    elif syy > sxx:
        vx = 0.0
        vy = 1.0
    var c = sqrt(-2.0 * log(0.05))
    var a = c * sqrt(l1)
    var b = c * sqrt(l2)
    for k in range(96):
        var t = 2.0 * pi * float(k) / 96.0
        var u = a * cos(t)
        var v = b * sin(t)
        out.append(mx + u * vx - v * vy)
        out.append(my + u * vy + v * vx)
    return out

def __hull(xs: list[float], ys: list[float]) -> list[float]:
    """The convex hull (Andrew's monotone chain).

    xs, ys: the points.
    returns: the hull's vertices, counterclockwise (x, y pairs).
    """
    var n = xs.len()
    var key: list[float] = []
    var span = 0.0
    for y in ys:
        span = __maxf(span, __absf(y))
    span = span * 4.0 + 1.0
    for i in range(n):
        key.append(xs[i] * span * 4.0 + ys[i])
    var o = __argsort(key)
    var h: list[int] = []
    for pass_ in range(2):
        var start = h.len()
        for k in range(n):
            var i = o[k]
            if pass_ == 1:
                i = o[n - 1 - k]
            while h.len() >= start + 2:
                var a = h[h.len() - 2]
                var b = h[h.len() - 1]
                var cr = (xs[b] - xs[a]) * (ys[i] - ys[a]) - (ys[b] - ys[a]) * (xs[i] - xs[a])
                if cr <= 0.0:
                    h.pop()
                else:
                    break
            h.append(i)
        h.pop()
    var out: list[float] = []
    for i in h:
        out.append(xs[i])
        out.append(ys[i])
    return out

def pcoa_from_dist(dm: list[list[float]], k: int = 2) -> PCoA:
    """Classical multidimensional scaling of a distance matrix, for
    Axes.pcoa: std.stats's pcoa.

    dm: the symmetric distance matrix.
    k: the axes kept.
    returns: the coordinates and their percents of variance.
    """
    return pcoa(dm, k)

def __plot_cor(a: list[float], b: list[float]) -> float:
    """Pearson's correlation for the correlation heatmap (0 when a side
    is constant).

    a, b: the paired values.
    returns: r.
    """
    var r = __s_pearson(a, b)
    if isnan(r):
        return 0.0
    return r

def __rdbu() -> list[int]:
    """The diverging blue-white-red lookup table (ColorBrewer RdBu,
    reversed: negative blue), 256 entries.

    returns: the table.
    """
    var stops = [
        0x053061,
        0x2166AC,
        0x4393C3,
        0x92C5DE,
        0xD1E5F0,
        0xF7F7F7,
        0xFDDBC7,
        0xF4A582,
        0xD6604D,
        0xB2182B,
        0x67001F,
    ]
    var out: list[int] = []
    for i in range(256):
        var t = float(i) / 255.0 * 10.0
        var k = int(floor(t))
        if k > 9:
            k = 9
        var f = t - float(k)
        var c0 = stops[k]
        var c1 = stops[k + 1]
        var r = int(float((c0 >> 16) & 0xFF) * (1.0 - f) + float((c1 >> 16) & 0xFF) * f + 0.5)
        var g = int(float((c0 >> 8) & 0xFF) * (1.0 - f) + float((c1 >> 8) & 0xFF) * f + 0.5)
        var b = int(float(c0 & 0xFF) * (1.0 - f) + float(c1 & 0xFF) * f + 0.5)
        out.append((r << 16) | (g << 8) | b)
    return out

def __jitter(i: int, k: int) -> float:
    """A deterministic jitter in [-1, 1) for the i-th value (a hash, the
    same in every mode).

    i: the value's index.
    k: a salt.
    returns: the offset.
    """
    var h = (i * 2654435761 + k * 40503 + 12345) % 1000003
    if h < 0:
        h = -h
    return float(h % 20000) / 10000.0 - 1.0

def __prep_layer2_slow(l: var Layer) throws ValueError:
    """Compute the render-time data of the second-generation layers
    (densities, box statistics, curves, fits, clustering).

    l: the layer (mutated).
    throws ValueError: a ragged heatmap matrix.
    """
    match l.kind:
        case "bar":
            l.gnames = []
            var seen: set[str] = set()
            for g in l.groups:
                if not seen.contains(g):
                    seen.add(g)
                    l.gnames.append(g)
        case "box":
            __prep_groups_by_cat(l)
            __prep_box_stats(l)
        case "violin":
            __prep_groups_by_cat(l)
            __prep_box_stats(l)
            __prep_cat_kde(l, true)
        case "ridges":
            __prep_groups_by_cat(l)
            __prep_cat_kde(l, false)
        case "density":
            var s = __sorted_copy(l.vals)
            l.kx = []
            l.ky = []
            if s.len() >= 2:
                var bw = bw_nrd0(s)
                var lo = s[0] - 3.0 * bw
                var hi = s[s.len() - 1] + 3.0 * bw
                l.ky.append(__kde_grid(l.vals, bw, lo, hi, 256))
                var gx: list[float] = []
                for j in range(256):
                    gx.append(lo + (hi - lo) * float(j) / 255.0)
                l.kx.append(gx)
        case "reg":
            __prep_reg(l)
        case "roc":
            __prep_roc(l)
        case "qq":
            __prep_qq(l)
        case "manhattan":
            __prep_manhattan(l)
        case "heat":
            __prep_heat_order(l)
        case "scatter":
            __prep_shapes(l)
            l.snames = __distinct_sorted(l.shapes)
            __check_markers(l)
        case "tree":
            l.gnames = __distinct_sorted(l.groups)
        case "upset":
            l.gnames = l.names.clone()
        case "venn":
            l.gnames = l.names.clone()
        case "swimmer":
            l.gnames = []
            var seen: set[str] = set()
            for g in l.groups:
                if not seen.contains(g):
                    seen.add(g)
                    l.gnames.append(g)
            l.cnames = []
            var seenk: set[str] = set()
            if l.strs.len() > 0:
                for k in l.strs[0]:
                    if not seenk.contains(k):
                        seenk.add(k)
                        l.cnames.append(k)
            l.num = []
        case "dot":
            var lo = inf
            var hi = -inf
            for row in l.cmat:
                for v in __finite(row):
                    lo = __minf(lo, v)
                    hi = __maxf(hi, v)
            if lo == inf:
                lo = 0.0
                hi = 1.0
            if hi == lo:
                hi = lo + 1.0
            l.vmin = lo
            l.vmax = hi
        case "note":
            if l.names[1] != "left" and l.names[1] != "center" and l.names[1] != "right":
                raise ValueError("std.plot: unknown ha " + l.names[1] + " (left, center or right)")
            if l.names[2] != "bottom" and l.names[2] != "middle" and l.names[2] != "top":
                raise ValueError("std.plot: unknown va " + l.names[2] + " (bottom, middle or top)")
        case "alluvial":
            l.gnames = []
            var seen: set[str] = set()
            for r in l.strs:
                if r.len() > 0 and not seen.contains(r[0]):
                    seen.add(r[0])
                    l.gnames.append(r[0])
        case _:
            return

def __prep_groups_by_cat(l: var Layer):
    """A categorical layer's groups: its categories, in first-seen order
    (box, violin and ridge colors follow the category).

    l: the layer (mutated: gnames).
    """
    l.gnames = []
    var seen: set[str] = set()
    for c in l.cats:
        if not seen.contains(c):
            seen.add(c)
            l.gnames.append(c)

def __cat_values(l: Layer, c: str) -> list[float]:
    """The values of one category.

    l: the layer.
    c: the category.
    returns: its values, in order.
    """
    var out: list[float] = []
    for i in range(l.cats.len()):
        if l.cats[i] == c:
            out.append(l.vals[i])
    return out

def __prep_box_stats(l: var Layer):
    """Per category: the quartiles (type 7), the whisker ends (the
    furthest values within 1.5 IQR) and the extremes, seven numbers
    each, in gnames order.

    l: the layer (mutated: stats).
    """
    l.stats = []
    for g in l.gnames:
        var s = __sorted_copy(__cat_values(l, g))
        var q1 = quantile(s, 0.25)
        var md = quantile(s, 0.5)
        var q3 = quantile(s, 0.75)
        var iqr = q3 - q1
        var wlo = q1
        var whi = q3
        for v in s:
            if v >= q1 - 1.5 * iqr and v < wlo:
                wlo = v
            if v <= q3 + 1.5 * iqr and v > whi:
                whi = v
        l.stats.append(q1)
        l.stats.append(md)
        l.stats.append(q3)
        l.stats.append(wlo)
        l.stats.append(whi)
        l.stats.append(s[0])
        l.stats.append(s[s.len() - 1])

def __prep_cat_kde(l: var Layer, trim: bool):
    """Per category a Gaussian density (bw.nrd0), 128 points over the
    data's range (trim) or 3 bandwidths past it.

    l: the layer (mutated: kx, ky).
    trim: stop at the data's range.
    """
    l.kx = []
    l.ky = []
    for g in l.gnames:
        var v = __cat_values(l, g)
        var s = __sorted_copy(v)
        var bw = bw_nrd0(s)
        var lo = s[0]
        var hi = s[s.len() - 1]
        if not trim:
            lo = lo - 3.0 * bw
            hi = hi + 3.0 * bw
        if hi <= lo:
            hi = lo + 1.0
        l.ky.append(__kde_grid(v, bw, lo, hi, 128))
        var gx: list[float] = []
        for j in range(128):
            gx.append(lo + (hi - lo) * float(j) / 127.0)
        l.kx.append(gx)

def __prep_reg(l: var Layer):
    """The least-squares line, its 95% band at 100 points (t quantile,
    n - 2 df), Pearson's r and its p.

    l: the layer (mutated: kx [grid], ky [fit, lo, hi], num [r, p,
        slope, intercept]).
    """
    var n = l.xs.len()
    l.kx = []
    l.ky = []
    l.num = []
    if n < 3:
        return
    var mx = mean(l.xs)
    var my = mean(l.ys)
    var sxx = 0.0
    var sxy = 0.0
    var syy = 0.0
    var xlo = inf
    var xhi = -inf
    for i in range(n):
        sxx = sxx + (l.xs[i] - mx) * (l.xs[i] - mx)
        sxy = sxy + (l.xs[i] - mx) * (l.ys[i] - my)
        syy = syy + (l.ys[i] - my) * (l.ys[i] - my)
        xlo = __minf(xlo, l.xs[i])
        xhi = __maxf(xhi, l.xs[i])
    if sxx <= 0.0:
        return
    var b = sxy / sxx
    var a = my - b * mx
    var rss = 0.0
    for i in range(n):
        var e = l.ys[i] - a - b * l.xs[i]
        rss = rss + e * e
    var df = float(n - 2)
    var s = sqrt(rss / df)
    var t = qt(0.975, df)
    var gx: list[float] = []
    var fit: list[float] = []
    var lo: list[float] = []
    var hi: list[float] = []
    for j in range(100):
        var x = xlo + (xhi - xlo) * float(j) / 99.0
        var y = a + b * x
        var se = s * sqrt(1.0 / float(n) + (x - mx) * (x - mx) / sxx)
        gx.append(x)
        fit.append(y)
        lo.append(y - t * se)
        hi.append(y + t * se)
    l.kx.append(gx)
    l.ky.append(fit)
    l.ky.append(lo)
    l.ky.append(hi)
    var r = 0.0
    if syy > 0.0:
        r = sxy / sqrt(sxx * syy)
    var p = 1.0
    if __absf(r) < 1.0:
        p = 2.0 * pt(-__absf(r * sqrt(df / (1.0 - r * r))), df)
    else:
        p = 0.0
    l.num = [r, p, b, a]

def __prep_roc(l: var Layer):
    """The ROC curve over every distinct threshold (ties stepped
    together), its AUC by trapezoids and the Youden-optimal point.

    l: the layer (mutated: xs [FPR], ys [TPR], num [auc, best fpr, best
        tpr, best threshold]).
    """
    var n = l.vals.len()
    var neg: list[float] = []
    var np = 0
    var nn = 0
    for i in range(n):
        neg.append(-l.vals[i])
        if l.events[i] == 1:
            np = np + 1
        else:
            nn = nn + 1
    l.xs = [0.0]
    l.ys = [0.0]
    l.num = [0.5, 0.0, 0.0, 0.0]
    if np == 0 or nn == 0:
        return
    var o = __argsort(neg)
    var tp = 0
    var fp = 0
    var auc = 0.0
    var best = -1.0
    var i = 0
    while i < n:
        var j = i
        while j < n and l.vals[o[j]] == l.vals[o[i]]:
            if l.events[o[j]] == 1:
                tp = tp + 1
            else:
                fp = fp + 1
            j = j + 1
        var fx = float(fp) / float(nn)
        var ty = float(tp) / float(np)
        var px = l.xs[l.xs.len() - 1]
        var py = l.ys[l.ys.len() - 1]
        auc = auc + (fx - px) * (ty + py) / 2.0
        l.xs.append(fx)
        l.ys.append(ty)
        if ty - fx > best:
            best = ty - fx
            l.num[1] = fx
            l.num[2] = ty
            l.num[3] = l.vals[o[i]]
        i = j
    l.num[0] = auc

def __prep_qq(l: var Layer):
    """The QQ points (expected against observed -log10 p, largest
    first), the null's 95% band at up to 120 ranks (beta order
    statistics) and lambda (median chi-square / 0.4549).

    l: the layer (mutated: xs, ys, kx [band x], ky [band lo, hi], num
        [lambda]).
    """
    var n = l.vals.len()
    var s = __sorted_copy(l.vals)
    l.xs = []
    l.ys = []
    for i in range(n):
        l.xs.append(-log10((float(i) + 0.5) / float(n)))
        l.ys.append(-log10(__maxf(s[i], 1e-300)))
    l.kx = []
    l.ky = []
    var bx: list[float] = []
    var blo: list[float] = []
    var bhi: list[float] = []
    var last = -1
    for k in range(120):
        # ranks spread evenly in log space, from 1 to n
        var i = int(floor(exp(log(float(n)) * float(k) / 119.0) + 0.5)) - 1
        if i <= last or i >= n:
            continue
        last = i
        var a = float(i + 1)
        var b = float(n - i)
        bx.append(-log10((float(i) + 0.5) / float(n)))
        blo.append(-log10(qbeta(0.975, a, b)))
        bhi.append(-log10(qbeta(0.025, a, b)))
    l.kx.append(bx)
    l.ky.append(blo)
    l.ky.append(bhi)
    var chi: list[float] = []
    for p in l.vals:
        var z = qnorm(__maxf(p, 1e-300) / 2.0)
        chi.append(z * z)
    var cs = __sorted_copy(chi)
    l.num = [quantile(cs, 0.5) / 0.4549364]

def __prep_manhattan(l: var Layer):
    """The genome-wide x of each variant (chromosomes end to end, in
    first-seen order) and its -log10 p; the chromosome index per
    variant; the chromosomes' centers and names.

    l: the layer (mutated: ci, ys, kx [x], names [chromosomes], num
        [centers]).
    """
    l.names = []
    var idx: dict[str, int] = {}
    var span: list[float] = []
    for i in range(l.cats.len()):
        var c = l.cats[i]
        if not idx.contains(c):
            idx[c] = l.names.len()
            l.names.append(c)
            span.append(0.0)
        var k = idx[c]
        span[k] = __maxf(span[k], l.xs[i])
    var off: list[float] = []
    var acc = 0.0
    l.num = []
    for k in range(span.len()):
        off.append(acc)
        l.num.append(acc + span[k] / 2.0)
        acc = acc + span[k]
    l.ci = []
    l.ys = []
    var gx: list[float] = []
    for i in range(l.cats.len()):
        var k = idx[l.cats[i]]
        l.ci.append(k)
        gx.append(off[k] + l.xs[i])
        l.ys.append(-log10(__maxf(l.vals[i], 1e-300)))
    l.kx = [gx]

def __prep_heat_order(l: var Layer) throws ValueError:
    """A heatmap's display matrix and labels: the input, or its rows and
    columns reordered by average-linkage clustering (Euclidean), with
    the dendrograms' segments.

    l: the layer (mutated: hm, hrn, hcn, dend_r, dend_c, vmin, vmax).
    throws ValueError: a ragged matrix.
    """
    var rows = l.matrix.len()
    var ro: list[int] = []
    for i in range(rows):
        ro.append(i)
    var cols = 0
    if rows > 0:
        cols = l.matrix[0].len()
    var co: list[int] = []
    for j in range(cols):
        co.append(j)
    l.dend_r = []
    l.dend_c = []
    if l.clus_r and rows > 1 and rows <= 400:
        var hc = hclust(dist_matrix(l.matrix, "euclidean"), "average")
        ro = hc.order.clone()
        l.dend_r = __dendro(hc.merges, ro)
    if l.clus_c and cols > 1 and cols <= 400:
        var hc = hclust(dist_matrix(__transpose(l.matrix), "euclidean"), "average")
        co = hc.order.clone()
        l.dend_c = __dendro(hc.merges, co)
    l.hm = []
    for i in ro:
        var row: list[float] = []
        for j in co:
            row.append(l.matrix[i][j])
        l.hm.append(row)
    l.hrn = []
    if l.names.len() == rows:
        for i in ro:
            l.hrn.append(l.names[i])
    l.hcn = []
    if l.cnames.len() == cols:
        for j in co:
            l.hcn.append(l.cnames[j])
    if not l.vfix:
        var lo = inf
        var hi = -inf
        for row in l.matrix:
            for v in __finite(row):
                lo = __minf(lo, v)
                hi = __maxf(hi, v)
        if lo == inf:
            lo = 0.0
            hi = 1.0
        if hi == lo:
            hi = lo + 1.0
        if l.cmap == "rdbu":
            # a diverging scale centers its white on 0
            var a = __maxf(__absf(lo), __absf(hi))
            lo = -a
            hi = a
        l.vmin = lo
        l.vmax = hi

# The point shapes, in the order shape_by's groups take them.
MARKERS = [
    "circle",
    "triangle",
    "square",
    "diamond",
    "triangle_down",
    "plus",
    "cross",
    "open_circle",
    "open_triangle",
    "open_square",
    "open_diamond",
    "open_triangle_down",
]

def __check_markers(l: Layer) throws ValueError:
    """Check a scatter's shapes.

    l: the layer, its shape groups resolved.
    throws ValueError: an unknown marker, a shape_by that is not one
        label per point, or more groups than markers.
    """
    var names = l.marks.clone()
    names.append(l.marker)
    for m in names:
        if not MARKERS.contains(m):
            raise ValueError("std.plot: unknown marker " + m + " (" + ", ".join(MARKERS) + ")")
    if l.shapes.len() > 0 and l.shapes.len() != l.xs.len():
        raise ValueError(f"std.plot: shape_by has {l.shapes.len()} labels for {l.xs.len()} points")
    if l.marks.len() == 0 and l.snames.len() > MARKERS.len():
        raise ValueError(
            f"std.plot: shape_by has {l.snames.len()} groups, there are {MARKERS.len()} markers",
        )

def __shape_of(l: Layer, g: str) -> str:
    """The marker of a scatter's shape group.

    l: the layer.
    g: the group (without shape_by: any).
    returns: the marker's name.
    """
    for k in range(l.snames.len()):
        if l.snames[k] == g:
            if l.marks.len() > 0:
                return l.marks[k % l.marks.len()].clone()
            return MARKERS[k % MARKERS.len()].clone()
    return l.marker.clone()

def __prep_shapes(l: var Layer):
    """A scatter's group ellipses (95% normal) or convex hulls, one
    polygon per group in gnames order (empty when off).

    l: the layer (mutated: polys).
    """
    l.polys = []
    if not l.ellipse and not l.hull:
        return
    var names = l.gnames.clone()
    if names.len() == 0:
        names = [""]
    for g in names:
        var gx: list[float] = []
        var gy: list[float] = []
        for i in range(l.xs.len()):
            if l.groups.len() == 0 or l.groups[i] == g:
                gx.append(l.xs[i])
                gy.append(l.ys[i])
        if l.ellipse:
            l.polys.append(__ellipse95(gx, gy))
        else:
            l.polys.append(__hull(gx, gy))

@clone
class Ext:
    """A data extent being gathered, in the transformed space.

    xlo, xhi, ylo, yhi: the extent.
    xfloor, yfloor: keep the low end exact (bars from 0, a survival
        curve from time 0): no expansion below it.
    xfix, yfix: no expansion at all (categorical axes, ROC's unit
        square).
    """
    xlo: float = inf
    xhi: float = (-inf)
    ylo: float = inf
    yhi: float = (-inf)
    xfloor: bool = false
    yfloor: bool = false
    xfix: bool = false
    yfix: bool = false

def __ex_x(e: var Ext, v: float, log: bool):
    """Widen the x extent to a value.

    e: the extent.
    v: the data value.
    log: a log axis.
    """
    var t = v
    if log:
        t = __tlog(t)
    if isnan(t) or isinf(t):
        return
    e.xlo = __minf(e.xlo, t)
    e.xhi = __maxf(e.xhi, t)

def __ex_y(e: var Ext, v: float, log: bool):
    """Widen the y extent to a value.

    e: the extent.
    v: the data value.
    log: a log axis.
    """
    var t = v
    if log:
        t = __tlog(t)
    if isnan(t) or isinf(t):
        return
    e.ylo = __minf(e.ylo, t)
    e.yhi = __maxf(e.yhi, t)

def __cats_of(ax: Axes, xaxis: bool) -> list[str]:
    """The categories of an axis, in first-seen order over its layers
    (a forest's and a dot plot's rows run top down: listed reversed).

    ax: the axes.
    xaxis: the x axis (else y).
    returns: the categories, from the axis's low end.
    """
    var out: list[str] = []
    var seen: set[str] = set()
    for l in ax.layers:
        var cs: list[str] = []
        if xaxis:
            match l.kind:
                case "bar":
                    cs = l.cats.clone()
                case "box":
                    cs = l.cats.clone()
                case "violin":
                    cs = l.cats.clone()
                case "dot":
                    cs = l.cnames.clone()
                case "alluvial":
                    cs = l.cnames.clone()
                case _:
                    pass
        else:
            match l.kind:
                case "ridges":
                    cs = l.cats.clone()
                case "forest":
                    var k = l.names.len() - 1
                    while k >= 0:
                        cs.append(l.names[k])
                        k = k - 1
                case "dot":
                    var k = l.names.len() - 1
                    while k >= 0:
                        cs.append(l.names[k])
                        k = k - 1
                case "swimmer":
                    for i in __argsort(l.xs):
                        cs.append(l.cats[i])
                case _:
                    pass
        for c in cs:
            if not seen.contains(c):
                seen.add(c)
                out.append(c)
    return out

def __prep_layers_slow(ax: var Axes) throws ValueError:
    """Compute every layer's render-time data.

    ax: the axes (mutated).
    throws ValueError: a layer's statistic failed (a ragged matrix), or
        a text's anchor is unknown.
    """
    for li in range(ax.layers.len()):
        __prep_layer_slow(ax.layers[li])
        __prep_layer2_slow(ax.layers[li])

def __prep_extent_slow(ax: var Axes, xc: list[str], yc: list[str]) -> Ext throws ValueError:
    """The axes' categories and their ticks, then the extent of its data
    in the transformed (log10 for a log axis) space, the significance
    brackets placed above it.

    ax: the axes (mutated), its layers prepared.
    xc, yc: the categories of each axis (empty: a numeric one).
    returns: the extent.
    throws ValueError: a bracket's test failed.
    """
    ax.xcats = xc.clone()
    ax.ycats = yc.clone()
    var xi: dict[str, int] = {}
    for i in range(xc.len()):
        xi[xc[i]] = i
    var yi: dict[str, int] = {}
    for i in range(yc.len()):
        yi[yc[i]] = i
    ax.xtpos = []
    ax.xtlab = []
    ax.ytpos = []
    ax.ytlab = []
    for i in range(xc.len()):
        ax.xtpos.append(float(i))
        ax.xtlab.append(xc[i])
    for i in range(yc.len()):
        ax.ytpos.append(float(i))
        ax.ytlab.append(yc[i])
    ax.ypct = false
    var xlog = ax.xscale == "log"
    var ylog = ax.yscale == "log"
    var e = Ext()
    if xc.len() > 0:
        e.xlo = -0.6
        e.xhi = float(xc.len()) - 0.4
        e.xfix = true
    if yc.len() > 0:
        e.ylo = -0.6
        e.yhi = float(yc.len()) - 0.4
        e.yfix = true
    for li in range(ax.layers.len()):
        __extent_slow(ax, li, e, xi, yi, xlog, ylog)
    # brackets go above everything else
    var nb = 0
    var span = e.yhi - e.ylo
    if span <= 0.0 or isinf(span):
        span = 1.0
    for li in range(ax.layers.len()):
        if ax.layers[li].kind == "bracket":
            ax.layers[li].v = e.yhi + span * (0.06 + 0.11 * float(nb))
            var bp = __bracket_p(ax, ax.layers[li].names[0], ax.layers[li].names[1])
            ax.layers[li].num = [bp]
            nb = nb + 1
    if nb > 0:
        e.yhi = e.yhi + span * (0.06 + 0.11 * float(nb))
    return e

def __prep_range_slow(ax: var Axes, e: var Ext, aspect: float):
    """The axes' ranges from its data's extent, in the transformed space:
    expanded by 5% on each side (ggplot2's default), a bar chart's floor
    and a survival curve's 0 kept exact, categorical axes from -0.6 to
    n - 0.4; then what depends on them.

    ax: the axes (mutated).
    e: the extent (mutated).
    aspect: the panel's expected height / width (hexagons come out
        regular).
    """
    var xlog = ax.xscale == "log"
    var ylog = ax.yscale == "log"
    if e.xlo == inf:
        e.xlo = 0.0
        e.xhi = 1.0
    if e.ylo == inf:
        e.ylo = 0.0
        e.yhi = 1.0
    if e.xhi == e.xlo:
        e.xhi = e.xlo + 1.0
    if e.yhi == e.ylo:
        e.yhi = e.ylo + 1.0
    var xlo = e.xlo
    var xhi = e.xhi
    var ylo = e.ylo
    var yhi = e.yhi
    if not e.xfix:
        var px = (xhi - xlo) * 0.05
        if e.xfloor:
            px = (xhi - xlo) * 0.02
        xlo = xlo - px
        xhi = xhi + px
    if not e.yfix:
        var py = (yhi - ylo) * 0.05
        if not e.yfloor:
            ylo = ylo - py
        yhi = yhi + py
    if ax.xset:
        xlo = ax.xl0
        xhi = ax.xl1
        if xlog:
            xlo = __tlog(xlo)
            xhi = __tlog(xhi)
    if ax.yset:
        ylo = ax.yl0
        yhi = ax.yl1
        if ylog:
            ylo = __tlog(ylo)
            yhi = __tlog(yhi)
    ax.xmin = xlo
    ax.xmax = xhi
    ax.ymin = ylo
    ax.ymax = yhi
    for li in range(ax.layers.len()):
        if ax.layers[li].kind == "heat" and ax.layers[li].hm.len() > 0:
            # column j is at x = j, row i at y = i, row 0 on top
            ax.xmin = -0.5
            ax.xmax = float(ax.layers[li].hm[0].len()) - 0.5
            ax.ymin = float(ax.layers[li].hm.len()) - 0.5
            ax.ymax = -0.5
        if ax.layers[li].kind == "hex":
            __prep_hex(ax.layers[li], [xlo, xhi, ylo, yhi], aspect)
        if ax.layers[li].kind == "manhattan":
            ax.xtpos = ax.layers[li].num.clone()
            ax.xtlab = []
            for c in ax.layers[li].names:
                if c.starts_with("chr"):
                    ax.xtlab.append(c.slice(3, c.len()))
                else:
                    ax.xtlab.append(c)
        if ax.layers[li].kind == "bar" and ax.layers[li].position == "fill":
            ax.ypct = true

def __bar_tops(l: Layer, xi: dict[str, int], ncat: int) -> list[float]:
    """A bar layer's per-observation bottom and top, stacked by
    category in group order for "stack" and "fill" (fill normalized to
    1); for "dodge" each bar from 0.

    l: the bar layer.
    xi: the x categories' indices.
    ncat: the category count.
    returns: bottom and top per observation (two numbers each).
    """
    var out: list[float] = []
    var tot: list[float] = []
    var acc: list[float] = []
    for c in range(ncat):
        tot.append(0.0)
        acc.append(0.0)
    for i in range(l.vals.len()):
        tot[xi[l.cats[i]]] = tot[xi[l.cats[i]]] + l.vals[i]
    # stacking order: the groups' first-seen order, then the input order
    var gi: dict[str, int] = {}
    for k in range(l.gnames.len()):
        gi[l.gnames[k]] = k
    var key: list[float] = []
    for i in range(l.vals.len()):
        var g = 0
        if l.groups.len() > 0:
            g = gi[l.groups[i]]
        key.append(float(g) * 1e9 + float(i))
    var order = __argsort(key)
    for i in range(l.vals.len()):
        out.append(0.0)
        out.append(l.vals[i])
    if l.position == "dodge":
        return out
    # stack top down: the first group on top, as ggplot2 stacks
    var k = order.len() - 1
    while k >= 0:
        var i = order[k]
        var c = xi[l.cats[i]]
        var v = l.vals[i]
        var b = acc[c]
        var t = b + v
        acc[c] = t
        if l.position == "fill" and tot[c] > 0.0:
            b = b / tot[c]
            t = t / tot[c]
        out[2 * i] = b
        out[2 * i + 1] = t
        k = k - 1
    return out

def __placed(l: Layer, xlog: bool, ylog: bool) -> bool:
    """Whether every point of an annotation has a place on the axes: its
    coordinates finite, and above 0 on a log axis.

    l: the layer.
    xlog, ylog: the axes' log flags.
    returns: they all have.
    """
    for x in l.xs:
        if isnan(x) or isinf(x) or (xlog and x <= 0.0):
            return false
    for y in l.ys:
        if isnan(y) or isinf(y) or (ylog and y <= 0.0):
            return false
    return true

def __extent_slow(
    ax: Axes,
    li: int,
    e: var Ext,
    xi: dict[str, int],
    yi: dict[str, int],
    xlog: bool,
    ylog: bool,
):
    """Widen the extent to one layer's data.

    ax: the axes.
    li: the layer's index.
    e: the extent.
    xi, yi: the categories' indices per axis.
    xlog, ylog: the axes' log flags.
    """
    var l = ax.layers[li]
    match l.kind:
        case "line":
            for i in range(l.xs.len()):
                __ex_x(e, l.xs[i], xlog)
                __ex_y(e, l.ys[i], ylog)
        case "scatter":
            for i in range(l.xs.len()):
                __ex_x(e, l.xs[i], xlog)
                __ex_y(e, l.ys[i], ylog)
            for p in l.polys:
                for k in range(p.len() / 2):
                    __ex_x(e, p[2 * k], xlog)
                    __ex_y(e, p[2 * k + 1], ylog)
        case "hex":
            for i in range(l.xs.len()):
                __ex_x(e, l.xs[i], xlog)
                __ex_y(e, l.ys[i], ylog)
        case "bars":
            if l.bcounts.len() > 0:
                __ex_x(e, l.vmin, xlog)
                __ex_x(e, l.vmax, xlog)
                var mc = 0
                for c in l.bcounts:
                    if c > mc:
                        mc = c
                __ex_y(e, float(mc), ylog)
                __ex_y(e, 0.0, ylog)
                e.yfloor = true
        case "km":
            __ex_x(e, 0.0, xlog)
            for t in l.vals:
                __ex_x(e, t, xlog)
            __ex_y(e, 0.0, ylog)
            __ex_y(e, 1.0, ylog)
            e.xfloor = true
        case "hline":
            __ex_y(e, l.v, ylog)
        case "vline":
            __ex_x(e, l.v, xlog)
        case "hspan":
            for y in l.ys:
                if y > 0.0 or not ylog:
                    __ex_y(e, y, ylog)
        case "vspan":
            for x in l.xs:
                if x > 0.0 or not xlog:
                    __ex_x(e, x, xlog)
        case "note":
            if __placed(l, xlog, ylog):
                for i in range(l.xs.len()):
                    __ex_x(e, l.xs[i], xlog)
                    __ex_y(e, l.ys[i], ylog)
        case "segment":
            if __placed(l, xlog, ylog):
                for i in range(l.xs.len()):
                    __ex_x(e, l.xs[i], xlog)
                    __ex_y(e, l.ys[i], ylog)
        case "bar":
            var bt = __bar_tops(l, xi, ax.xcats.len())
            var lowest = 0.0
            for i in range(l.vals.len()):
                var top = bt[2 * i + 1]
                if l.position == "dodge" and l.err.len() > i:
                    top = top + l.err[i]
                __ex_y(e, top, ylog)
                lowest = __minf(lowest, bt[2 * i + 1])
            __ex_y(e, 0.0, ylog)
            if lowest >= 0.0:
                e.yfloor = true
        case "box":
            for v in l.vals:
                __ex_y(e, v, ylog)
        case "violin":
            for v in l.vals:
                __ex_y(e, v, ylog)
        case "density":
            for gx in l.kx:
                for x in gx:
                    __ex_x(e, x, xlog)
            for gy in l.ky:
                for y in gy:
                    __ex_y(e, y, ylog)
            __ex_y(e, 0.0, ylog)
            e.yfloor = true
        case "ridges":
            for gx in l.kx:
                for x in gx:
                    __ex_x(e, x, xlog)
            e.yhi = __maxf(e.yhi, float(ax.ycats.len() - 1) + l.refv + 0.1)
            e.ylo = __minf(e.ylo, -0.3)
        case "errbar":
            for i in range(l.xs.len()):
                __ex_x(e, l.xs[i], xlog)
                var er = 0.0
                if i < l.err.len():
                    er = l.err[i]
                __ex_y(e, l.ys[i] - er, ylog)
                __ex_y(e, l.ys[i] + er, ylog)
        case "ribbon":
            for i in range(l.xs.len()):
                __ex_x(e, l.xs[i], xlog)
                __ex_y(e, l.lo[i], ylog)
                __ex_y(e, l.hi[i], ylog)
        case "reg":
            for i in range(l.xs.len()):
                __ex_x(e, l.xs[i], xlog)
                __ex_y(e, l.ys[i], ylog)
            if l.ky.len() == 3:
                for y in l.ky[1]:
                    __ex_y(e, y, ylog)
                for y in l.ky[2]:
                    __ex_y(e, y, ylog)
        case "roc":
            e.xlo = -0.02
            e.xhi = 1.02
            e.ylo = -0.02
            e.yhi = 1.02
            e.xfix = true
            e.yfix = true
        case "forest":
            for i in range(l.vals.len()):
                __ex_x(e, l.lo[i], xlog)
                __ex_x(e, l.hi[i], xlog)
            __ex_x(e, l.refv, xlog)
        case "manhattan":
            if l.kx.len() > 0:
                for x in l.kx[0]:
                    __ex_x(e, x, xlog)
            for y in l.ys:
                __ex_y(e, y, ylog)
            __ex_y(e, 0.0, ylog)
            e.yfloor = true
            e.xfloor = true
        case "qq":
            for i in range(l.xs.len()):
                __ex_x(e, l.xs[i], xlog)
                __ex_y(e, l.ys[i], ylog)
            if l.ky.len() == 2:
                for y in l.ky[1]:
                    __ex_y(e, y, ylog)
            __ex_x(e, 0.0, xlog)
            __ex_y(e, 0.0, ylog)
            e.xfloor = true
            e.yfloor = true
        case "swimmer":
            __ex_x(e, 0.0, xlog)
            for x in l.xs:
                __ex_x(e, x, xlog)
            for x in l.lo:
                __ex_x(e, x, xlog)
            e.xfloor = true
        case "alluvial":
            __ex_y(e, 0.0, ylog)
            __ex_y(e, __alluvial_height(l), ylog)
            e.yfix = true
        case _:
            pass

def __bracket_p(ax: Axes, a: str, b: str) -> float throws ValueError:
    """The Wilcoxon p between two categories of the axes' last box or
    violin layer.

    ax: the axes.
    a, b: the categories.
    returns: the p-value (1 when either is missing).
    throws ValueError: a group without values.
    """
    var va: list[float] = []
    var vb: list[float] = []
    for l in ax.layers:
        if l.kind == "box" or l.kind == "violin":
            va = __cat_values(l, a)
            vb = __cat_values(l, b)
    if va.len() == 0 or vb.len() == 0:
        return 1.0
    return wilcoxon_test(va, vb).p

def __prep_hex(l: var Layer, rng: list[float], aspect: float):
    """Bin a hexbin layer's points into pointy-top hexagons laid out in
    panel-fraction coordinates (gridsize across; rows spaced so that
    the hexagons are regular at the expected aspect).

    l: the layer (mutated: hx [u, v, count per hexagon], vmin, vmax).
    rng: the axes' ranges: x low, x high, y low, y high.
    aspect: the panel's expected height / width.
    """
    var gs = float(l.bins)
    var dx = 1.0 / gs
    var r = dx / sqrt(3.0)
    var dy = 1.5 * r / aspect
    var counts: dict[int, int] = {}
    var keys: list[int] = []
    for i in range(l.xs.len()):
        var u = (l.xs[i] - rng[0]) / (rng[1] - rng[0])
        var v = (l.ys[i] - rng[2]) / (rng[3] - rng[2])
        var row = floor(v / dy)
        var best = -1
        var bd = inf
        for dr in [0.0, 1.0]:
            var rr = row + dr
            var off = 0.0
            if int(rr) % 2 != 0:
                off = 0.5 * dx
            var col = floor((u - off) / dx + 0.5)
            var cu = col * dx + off
            var cv = rr * dy
            var d = (u - cu) * (u - cu) + (v - cv) * (v - cv) * aspect * aspect
            if d < bd:
                bd = d
                best = (int(rr) + 1000) * 100000 + int(col) + 1000
        if counts.contains(best):
            counts[best] = counts[best] + 1
        else:
            counts[best] = 1
            keys.append(best)
    l.hx = []
    var mx = 1
    for k in keys:
        var rr = k / 100000 - 1000
        var col = k % 100000 - 1000
        var off = 0.0
        if rr % 2 != 0:
            off = 0.5 * dx
        l.hx.append(float(col) * dx + off)
        l.hx.append(float(rr) * dy)
        l.hx.append(float(counts[k]))
        if counts[k] > mx:
            mx = counts[k]
    l.vmin = 0.0
    l.vmax = float(mx)
    l.num = [dx, r, dy]

# ---------------------------------------------------------------- theme and palette

class Theme:
    """The non-data look of a figure (ggplot2's theme elements).

    bg: the figure background.
    panel_bg: the panel's background.
    border: the panel border's color (-1: none).
    grid: the major grid lines' color (-1: none).
    grid_minor: the minor grid lines' color (-1: none).
    axis_line: the bottom and left axis lines' color (-1: none).
    ticks: the tick marks' color (-1: none).
    tick_text: the tick labels' color.
    text: the titles' and axis labels' color.
    strip: a facet strip's background (-1: none).
    strip_border: its border's color (-1: none).
    """
    bg: int = 0xFFFFFF
    panel_bg: int = 0xFFFFFF
    border: int = 0x333333
    grid: int = 0xEBEBEB
    grid_minor: int = 0xF5F5F5
    axis_line: int = (-1)
    ticks: int = 0x333333
    tick_text: int = 0x4D4D4D
    text: int = 0x1A1A1A
    strip: int = 0xD9D9D9
    strip_border: int = 0x333333

def __theme(name: str) -> Theme throws ValueError:
    """A named theme.

    name: "bw", "grey" (or "gray"), "minimal" or "classic".
    returns: the theme.
    throws ValueError: an unknown name.
    """
    var t = Theme()
    match name:
        case "bw":
            return t
        case "grey":
            t.panel_bg = 0xEBEBEB
            t.border = -1
            t.grid = 0xFFFFFF
            t.grid_minor = 0xF5F5F5
            t.strip_border = -1
            return t
        case "gray":
            t.panel_bg = 0xEBEBEB
            t.border = -1
            t.grid = 0xFFFFFF
            t.grid_minor = 0xF5F5F5
            t.strip_border = -1
            return t
        case "minimal":
            t.border = -1
            t.ticks = -1
            t.strip = -1
            t.strip_border = -1
            return t
        case "classic":
            t.border = -1
            t.grid = -1
            t.grid_minor = -1
            t.axis_line = 0x1A1A1A
            t.ticks = 0x1A1A1A
            t.strip = -1
            t.strip_border = 0x1A1A1A
            return t
        case _:
            pass
    raise ValueError("std.plot: unknown theme " + name)

def __srgb(c: float) -> int:
    """A linear-light channel as an 8-bit sRGB value.

    c: the channel in [0, 1] (clamped).
    returns: the 8-bit value.
    """
    var x = __clampf(c, 0.0, 1.0)
    var g = 12.92 * x
    if x > 0.0031308:
        g = 1.055 * (x ** (1.0 / 2.4)) - 0.055
    return int(floor(g * 255.0 + 0.5))

def __hcl(h: float, c: float, l: float) -> int:
    """A polar CIE-Luv (HCL) color as packed sRGB, D65 white (the space
    ggplot2's hue palette is laid out in).

    h: the hue in degrees.
    c: the chroma.
    l: the luminance (0..100).
    returns: the packed color.
    """
    var hr = h * pi / 180.0
    var u = c * cos(hr)
    var v = c * sin(hr)
    var y = (l + 16.0) / 116.0
    y = y * y * y
    if l <= 8.0:
        y = l / 903.3
    var un = 0.1978398
    var vn = 0.4683363
    var up = u / (13.0 * l) + un
    var vp = v / (13.0 * l) + vn
    var x = y * 9.0 * up / (4.0 * vp)
    var z = y * (12.0 - 3.0 * up - 20.0 * vp) / (4.0 * vp)
    var r = 3.2404542 * x - 1.5371385 * y - 0.4985314 * z
    var g = -0.9692660 * x + 1.8760108 * y + 0.0415560 * z
    var b = 0.0556434 * x - 0.2040259 * y + 1.0572252 * z
    return (__srgb(r) << 16) | (__srgb(g) << 8) | __srgb(b)

def __palette(name: str, n: int) -> list[int] throws ValueError:
    """n discrete colors of a named palette.

    name: "hue" (ggplot2's: n hues evenly spaced from 15 degrees, chroma
        100, luminance 65), "okabe" or "tab10" (both cycle past their
        length).
    n: how many.
    returns: the colors.
    throws ValueError: an unknown name.
    """
    var out: list[int] = []
    match name:
        case "hue":
            for i in range(n):
                out.append(__hcl(15.0 + 360.0 * float(i) / float(n), 100.0, 65.0))
            return out
        case "okabe":
            var ok = [
                0x0072B2,
                0xD55E00,
                0x009E73,
                0xCC79A7,
                0xE69F00,
                0x56B4E9,
                0xF0E442,
                0x000000,
            ]
            for i in range(n):
                out.append(ok[i % ok.len()])
            return out
        case "tab10":
            for i in range(n):
                out.append(TAB10[i % TAB10.len()])
            return out
        case _:
            pass
    raise ValueError("std.plot: unknown palette " + name)

def __auto_kind(kind: str) -> bool:
    """Whether a layer kind takes one palette color when it has none.

    kind: the layer's kind.
    returns: it does.
    """
    match kind:
        case "line":
            return true
        case "scatter":
            return true
        case "bars":
            return true
        case "bar":
            return true
        case "density":
            return true
        case "errbar":
            return true
        case "ribbon":
            return true
        case "reg":
            return true
        case "roc":
            return true
        case "qq":
            return true
        case "forest":
            return true
        case _:
            return false

def __color_keys(ax: Axes, keys: var list[str], seen: var set[str]):
    """Gather the levels of an axes' discrete color scale: the layers
    that take the palette (a layer without a color, keyed by its label)
    and the groups of grouped layers without explicit colors; a level
    shared by two layers is one.

    ax: the axes.
    keys: the levels, in order (extended).
    seen: the same as a set (extended).
    """
    for li in range(ax.layers.len()):
        var l = ax.layers[li]
        if l.gnames.len() > 0 and l.kind != "heat":
            if l.pal.len() == 0:
                for g in l.gnames:
                    if not seen.contains(g):
                        seen.add(g)
                        keys.append(g)
        elif l.color > 0xFFFFFF and __auto_kind(l.kind):
            var k = l.label
            if k == "":
                k = "#layer" + str(li)
            if not seen.contains(k):
                seen.add(k)
                keys.append(k)

def __color_apply(ax: var Axes, keys: list[str], pal: list[int], levels: list[list[str]]):
    """Resolve the axes' automatic colors from its color scale.

    ax: the axes (mutated: color, gcolors).
    keys: the scale's levels.
    pal: a color per level.
    levels: each layer's groups over all the panels of a facet grid, the
        ones its explicit colors are for (empty: its own groups).
    """
    for li in range(ax.layers.len()):
        if ax.layers[li].gnames.len() > 0 and ax.layers[li].kind != "heat":
            ax.layers[li].gcolors = []
            for gi in range(ax.layers[li].gnames.len()):
                var g = ax.layers[li].gnames[gi]
                if ax.layers[li].pal.len() > 0:
                    var at = gi
                    if li < levels.len():
                        for k in range(levels[li].len()):
                            if levels[li][k] == g:
                                at = k
                    ax.layers[li].gcolors.append(ax.layers[li].pal[at % ax.layers[li].pal.len()])
                else:
                    for ki in range(keys.len()):
                        if keys[ki] == g:
                            ax.layers[li].gcolors.append(pal[ki])
        elif ax.layers[li].color > 0xFFFFFF:
            var k = ax.layers[li].label
            if k == "":
                k = "#layer" + str(li)
            for ki in range(keys.len()):
                if keys[ki] == k:
                    ax.layers[li].color = pal[ki]
            if ax.layers[li].color > 0xFFFFFF:
                ax.layers[li].color = 0x333333

def __colors_slow(ax: var Axes, palette: str) throws ValueError:
    """Resolve the automatic colors of an axes on its own: one discrete
    scale over its layers.

    ax: the axes (mutated: color, gcolors).
    palette: the palette's name.
    throws ValueError: an unknown palette.
    """
    var keys: list[str] = []
    var seen: set[str] = set()
    __color_keys(ax, keys, seen)
    __color_apply(ax, keys, __palette(palette, keys.len()), [])

# ---------------------------------------------------------------- font

class PFont:
    """The embedded font, decoded (Arimo Regular then Bold).

    adv: each glyph's advance, in em.
    outl: each glyph's contours, in em: per contour its point count, then
        (on-curve flag, x, y) per point, y up.
    index: a character's code point to its regular glyph (bold: plus
        nchars).
    nchars: the glyph count of one weight.
    """
    adv: list[float] = []
    outl: list[list[float]] = []
    index: dict[int, int] = {}
    nchars: int = 0

def __b64v(c: uint8) -> int:
    """A base64 digit's value.

    c: the digit's byte.
    returns: its value (0..63).
    """
    var x = int(c)
    if x >= 97:
        return x - 71
    if x >= 65:
        return x - 65
    if x >= 48:
        return x + 4
    if x == 43:
        return 62
    return 63

def __v12(s: str, i: int) -> int:
    """A two-digit (12-bit) value of the font encoding.

    s: the glyph string.
    i: the first digit's offset.
    returns: the value.
    """
    return (__b64v(s.byte(i)) << 6) | __b64v(s.byte(i + 1))

def __font_glyphs(f: var PFont, table: list[str]):
    """Decode one weight's glyph strings into the font.

    f: the font (mutated).
    table: the glyph strings, in FONT_CHARS order.
    """
    for s in table:
        f.adv.append(float(__v12(s, 0)) / 1024.0)
        var g: list[float] = []
        var k = 2
        var n = s.byte_len()
        while k < n:
            var np = __v12(s, k)
            k = k + 2
            g.append(float(np))
            for j in range(np):
                var xv = __v12(s, k)
                var yv = __v12(s, k + 2)
                k = k + 4
                g.append(float(xv & 1))
                g.append(float((xv >> 1) - 512) / 1024.0)
                g.append(float(yv - 512) / 1024.0)
        f.outl.append(g)

def __font_load() -> PFont:
    """The embedded font, decoded.

    returns: it.
    """
    var f = PFont()
    var i = 0
    for ch in FONT_CHARS:
        f.index[int(ch)] = i
        i = i + 1
    f.nchars = i
    __font_glyphs(f, FONT_REGULAR)
    __font_glyphs(f, FONT_BOLD)
    return f

def __glyph_of(f: PFont, ch: char, bold: bool) -> int:
    """A character's glyph (a missing one shows as '?').

    f: the font.
    ch: the character.
    bold: the bold weight.
    returns: the glyph index.
    """
    var c = int(ch)
    var g = 31
    if f.index.contains(c):
        g = f.index[c]
    if bold:
        g = g + f.nchars
    return g

def __text_w(f: PFont, s: str, size: float, bold: bool) -> float:
    """A text's advance width.

    f: the font.
    s: the text.
    size: the font size in pixels.
    bold: the bold weight.
    returns: the width in pixels.
    """
    var w = 0.0
    for ch in s:
        w = w + f.adv[__glyph_of(f, ch, bold)]
    return w * size

# ---------------------------------------------------------------- scene

@clone
class Prim:
    """One drawing primitive of a scene, in figure pixels (y down).

    kind: 0 path, 1 circle, 2 text, 3 pixel-snapped rectangle.
    pts: a path's points (x, y pairs); a circle's center and radius; a
        rectangle's x, y, width, height; a text's anchor point.
    starts: a path's contour starts (point indices).
    closed: a path's contours are closed.
    fill, fill_a: the fill color (-1: none) and opacity.
    stroke, stroke_a, lw: the stroke color (-1: none), opacity, width.
    dash: the dash length (0: solid).
    clip: the clip rectangle's index in the scene (-1: none).
    text: a text's characters.
    size: a text's font size.
    anchor: a text's anchor: 0 start, 1 middle, 2 end.
    bold: a text's weight.
    rot: a text's rotation in degrees (clockwise on screen).
    """
    kind: int
    pts: list[float] = []
    starts: list[int] = []
    closed: bool = true
    fill: int = (-1)
    fill_a: float = 1.0
    stroke: int = (-1)
    stroke_a: float = 1.0
    lw: float = 1.0
    dash: float = 0.0
    clip: int = (-1)
    text: str = ""
    size: float = 10.0
    anchor: int = 0
    bold: bool = false
    rot: float = 0.0

class Scene:
    """A rendered figure, backend-neutral: the SVG and PNG writers draw
    the same primitives.

    width, height: the canvas in figure pixels.
    bg: the background color.
    prims: the primitives, in drawing order.
    clips: the clip rectangles (x, y, w, h per clip).
    fnt: the font the texts were measured with.
    """
    width: int
    height: int
    bg: int = 0xFFFFFF
    prims: list[Prim] = []
    clips: list[float] = []
    fnt: PFont = (PFont())

def __sc_rect(
    sc: var Scene,
    x: float,
    y: float,
    w: float,
    h: float,
    fill: int,
    alpha: float,
    stroke: int,
    lw: float,
    clip: int,
):
    """A rectangle.

    sc: the scene.
    x, y, w, h: the rectangle.
    fill: the fill color (-1: none).
    alpha: the fill opacity.
    stroke: the stroke color (-1: none).
    lw: the stroke width.
    clip: the clip index (-1: none).
    """
    var p = Prim(0)
    p.pts = [x, y, x + w, y, x + w, y + h, x, y + h]
    p.starts = [0]
    p.fill = fill
    p.fill_a = alpha
    p.stroke = stroke
    p.lw = lw
    p.clip = clip
    sc.prims.append(p)

def __sc_cell(sc: var Scene, x: float, y: float, w: float, h: float, fill: int):
    """A pixel-snapped filled rectangle (heatmap cells, colorbar slices:
    adjacent cells meet without seams).

    sc: the scene.
    x, y, w, h: the rectangle.
    fill: the color.
    """
    var p = Prim(3)
    p.pts = [x, y, w, h]
    p.fill = fill
    sc.prims.append(p)

def __sc_line(
    sc: var Scene,
    x0: float,
    y0: float,
    x1: float,
    y1: float,
    color: int,
    lw: float,
    dash: float,
    clip: int,
):
    """A line segment.

    sc: the scene.
    x0, y0, x1, y1: the ends.
    color: the color.
    lw: the width.
    dash: the dash length (0: solid).
    clip: the clip index (-1: none).
    """
    var p = Prim(0)
    p.pts = [x0, y0, x1, y1]
    p.starts = [0]
    p.closed = false
    p.stroke = color
    p.lw = lw
    p.dash = dash
    p.clip = clip
    sc.prims.append(p)

def __sc_path(
    sc: var Scene,
    pts: list[float],
    closed: bool,
    fill: int,
    alpha: float,
    stroke: int,
    lw: float,
    clip: int,
):
    """A one-contour path.

    sc: the scene.
    pts: the points (x, y pairs).
    closed: the contour is closed.
    fill: the fill color (-1: none).
    alpha: the fill opacity.
    stroke: the stroke color (-1: none).
    lw: the stroke width.
    clip: the clip index (-1: none).
    """
    var p = Prim(0)
    p.pts = pts.clone()
    p.starts = [0]
    p.closed = closed
    p.fill = fill
    p.fill_a = alpha
    p.stroke = stroke
    p.lw = lw
    p.clip = clip
    sc.prims.append(p)

def __sc_circle(sc: var Scene, x: float, y: float, r: float, fill: int, alpha: float, clip: int):
    """A filled circle.

    sc: the scene.
    x, y: the center.
    r: the radius.
    fill: the color.
    alpha: the opacity.
    clip: the clip index (-1: none).
    """
    var p = Prim(1)
    p.pts = [x, y, r]
    p.fill = fill
    p.fill_a = alpha
    p.clip = clip
    sc.prims.append(p)

def __sc_text(
    sc: var Scene,
    x: float,
    y: float,
    s: str,
    size: float,
    anchor: int,
    color: int,
    bold: bool,
    rot: float,
):
    """A text at its baseline anchor.

    sc: the scene.
    x, y: the anchor (on the baseline).
    s: the text.
    size: the font size.
    anchor: 0 start, 1 middle, 2 end.
    color: the color.
    bold: the bold weight.
    rot: the rotation in degrees (clockwise on screen).
    """
    if s == "":
        return
    var p = Prim(2)
    p.pts = [x, y]
    p.text = s
    p.size = size
    p.anchor = anchor
    p.fill = color
    p.bold = bold
    p.rot = rot
    sc.prims.append(p)

def __sc_clip(sc: var Scene, x: float, y: float, w: float, h: float) -> int:
    """Register a clip rectangle.

    sc: the scene.
    x, y, w, h: the rectangle.
    returns: its index.
    """
    sc.clips.append(x)
    sc.clips.append(y)
    sc.clips.append(w)
    sc.clips.append(h)
    return sc.clips.len() / 4 - 1

# ---------------------------------------------------------------- scales

def __tx(ax: Axes, v: float) -> float:
    """A data x to a figure pixel x.

    ax: the axes.
    v: the data value.
    returns: the pixel.
    """
    var t = v
    if ax.xscale == "log":
        t = __tlog(t)
    return ax.gx + (t - ax.xmin) / (ax.xmax - ax.xmin) * ax.gw

def __ty(ax: Axes, v: float) -> float:
    """A data y to a figure pixel y (up is positive).

    ax: the axes.
    v: the data value.
    returns: the pixel.
    """
    var t = v
    if ax.yscale == "log":
        t = __tlog(t)
    return ax.gy + ax.gh - (t - ax.ymin) / (ax.ymax - ax.ymin) * ax.gh

def __nice_step(range: float, maxn: int) -> float:
    """A nice tick step (1/2/2.5/5 x 10^k), the nearest to range / maxn.

    range: the range.
    maxn: the wanted tick count.
    returns: the step.
    """
    var raw = range / float(maxn)
    var mag = 10.0 ** floor(log10(raw))
    var n = raw / mag
    var step = 10.0
    if n < 1.5:
        step = 1.0
    elif n < 2.25:
        step = 2.0
    elif n < 3.5:
        step = 2.5
    elif n < 7.5:
        step = 5.0
    return step * mag

def __ticks(lo: float, hi: float, log: bool, n: int) -> list[float]:
    """The major ticks inside a range, in the transformed space (log10
    for a log axis: decades, or 1-2-5 within a short range).

    lo, hi: the range (transformed).
    log: a log axis.
    n: the wanted tick count (linear).
    returns: the ticks, ascending.
    """
    var out: list[float] = []
    var eps = (hi - lo) * 1e-9
    if log:
        var e = floor(lo)
        while e <= hi + eps:
            if e >= lo - eps:
                out.append(e)
            e = e + 1.0
        if out.len() < 3:
            out = []
            var e2 = floor(lo)
            while e2 <= hi + eps:
                for m in [1.0, 2.0, 5.0]:
                    var t = e2 + log10(m)
                    if t >= lo - eps and t <= hi + eps:
                        out.append(t)
                e2 = e2 + 1.0
        return out
    var step = __nice_step(hi - lo, n)
    var t = ceil((lo - eps) / step) * step
    while t <= hi + eps:
        if __absf(t) < step * 1e-9:
            t = 0.0
        out.append(t)
        t = t + step
    return out

def __minor(major: list[float], lo: float, hi: float) -> list[float]:
    """The minor grid positions: midway between majors, and one step out
    at both ends, inside the range.

    major: the major ticks (transformed).
    lo, hi: the range.
    returns: the minor positions.
    """
    var out: list[float] = []
    if major.len() < 2:
        return out
    var step = major[1] - major[0]
    var m = major[0] - step * 0.5
    while m <= hi:
        if m >= lo:
            out.append(m)
        m = m + step
    return out

def __step_decimals(step: float) -> int:
    """The decimals a tick step needs (2.5 -> 1, 0.25 -> 2).

    step: the step.
    returns: the decimals.
    """
    var dec = 0
    var sc = step
    while dec < 8 and __absf(sc - floor(sc + 0.5)) > 1e-6 * __maxf(1.0, sc):
        sc = sc * 10.0
        dec = dec + 1
    return dec

def __num(v: float, dec: int) -> str:
    """A number as a tick label: fixed decimals, a true minus sign.

    v: the value.
    dec: the decimals.
    returns: the label.
    """
    var s = __fmtf(v, dec)
    if s.starts_with("-"):
        var z = true
        for ch in s:
            if ch != '-' and ch != '0' and ch != '.':
                z = false
        if z:
            return s.slice(1, s.len())
        return "−" + s.slice(1, s.len())
    return s

def __sup(e: int) -> str:
    """An integer in superscript digits.

    e: the integer.
    returns: the superscript text.
    """
    var digits = ["⁰", "¹", "²", "³", "⁴", "⁵", "⁶", "⁷", "⁸", "⁹"]
    var s = ""
    var a = e
    if a < 0:
        a = -a
    if a == 0:
        s = digits[0]
    while a > 0:
        s = digits[a % 10] + s
        a = a / 10
    if e < 0:
        s = "⁻" + s
    return s

def __tick_labels(ticks: list[float], log: bool) -> list[str]:
    """The tick labels: plain numbers with the step's decimals; on a log
    axis plain from 0.001 to 100000, 10 with a superscript beyond.

    ticks: the ticks (transformed).
    log: a log axis.
    returns: the labels.
    """
    var out: list[str] = []
    if log:
        for t in ticks:
            var e = int(floor(t + 0.5))
            var v = 10.0 ** t
            if __absf(t - float(e)) < 1e-9 and (e < -3 or e > 5):
                out.append("10" + __sup(e))
            elif v < 1.0 - 1e-9:
                out.append(__num(v, int(ceil(-log10(v) - 1e-9))))
            else:
                out.append(__num(v, 0))
        return out
    var dec = 0
    if ticks.len() >= 2:
        dec = __step_decimals(ticks[1] - ticks[0])
    for t in ticks:
        out.append(__num(t, dec))
    return out

class Ticks:
    """An axes' ticks, in the transformed space, and their labels.

    xt, xl: the x axis's.
    yt, yl: the y axis's.
    xcustom, ycustom: a category or a heatmap cell each, or set by the
        program (no minor grid).
    xuser, yuser: set by the program (each one is labeled).
    """
    xt: list[float] = []
    xl: list[str] = []
    yt: list[float] = []
    yl: list[str] = []
    xcustom: bool = false
    ycustom: bool = false
    xuser: bool = false
    yuser: bool = false

def __user_ticks(
    at: list[float],
    names: list[str],
    log: bool,
    end0: float,
    end1: float,
    t: var list[float],
    lab: var list[str],
):
    """The ticks set by the program, the ones inside the range.

    at: their positions, in data units.
    names: their labels (empty: the positions as numbers).
    log: a log axis.
    end0, end1: the range (transformed), in either order.
    t: the ticks (transformed; extended).
    lab: their labels (extended).
    """
    var lo = __minf(end0, end1)
    var hi = __maxf(end0, end1)
    var eps = (hi - lo) * 1e-9
    # numbers take the decimals the finest position needs; on a log axis
    # each its own
    var dec = 0
    for v in __finite(at):
        dec = __maxi(dec, __step_decimals(__absf(v)))
    for i in range(at.len()):
        var v = at[i]
        if isnan(v) or isinf(v) or (log and v <= 0.0):
            continue
        var p = v
        if log:
            p = log10(v)
        if p < lo - eps or p > hi + eps:
            continue
        t.append(p)
        if names.len() > 0:
            lab.append(names[i])
        elif log:
            var e = floor(p + 0.5)
            if __absf(p - e) < 1e-9 and (e < -3.0 or e > 5.0):
                lab.append("10" + __sup(int(e)))
            else:
                lab.append(__num(v, __step_decimals(v)))
        else:
            lab.append(__num(v, dec))

def __fit_ticks(fnt: PFont, tk: var Ticks, lo: float, hi: float, log: bool, ts: float, w: float):
    """The x ticks of a facet panel: fewer when their labels do not fit
    side by side.

    fnt: the font.
    tk: the ticks (mutated: xt, xl).
    lo, hi: the x range (transformed).
    log: a log axis.
    ts: the labels' font size.
    w: the panel's width.
    """
    for n in [5, 4, 3, 2]:
        tk.xt = __ticks(lo, hi, log, n)
        tk.xl = __tick_labels(tk.xt, log)
        if __widest(fnt, tk.xl, ts) * 1.3 * float(tk.xl.len()) <= w:
            return
    while tk.xl.len() > 2 and __widest(fnt, tk.xl, ts) * 1.3 * float(tk.xl.len()) > w:
        var t: list[float] = []
        var l: list[str] = []
        for i in range(tk.xt.len()):
            if i % 2 == 0:
                t.append(tk.xt[i])
                l.append(tk.xl[i])
        tk.xt = t
        tk.xl = l

def __widest(fnt: PFont, labels: list[str], ts: float) -> float:
    """The widest label's width.

    fnt: the font.
    labels: the labels.
    ts: their font size.
    returns: the width in pixels.
    """
    var w = 0.0
    for s in labels:
        w = __maxf(w, __text_w(fnt, s, ts, false))
    return w

def __axis_ticks(ax: Axes, heat: int) -> Ticks throws ValueError:
    """The axes' ticks and labels: the ones set, the categories' and
    heatmap cells', or round numbers.

    ax: the axes, its ranges set.
    heat: its heatmap layer's index (-1: none).
    returns: the ticks.
    throws ValueError: ticks whose labels are not one per position.
    """
    var xlog = ax.xscale == "log"
    var ylog = ax.yscale == "log"
    var tk = Ticks()
    tk.xcustom = ax.xtpos.len() > 0 or heat >= 0 or ax.xtset
    tk.ycustom = ax.ytpos.len() > 0 or heat >= 0 or ax.ytset
    tk.xuser = ax.xtset
    tk.yuser = ax.ytset
    if ax.xtset:
        __ticks_check("set_xticks", ax.xtat, ax.xtnames)
        var log = xlog and heat < 0
        __user_ticks(ax.xtat, ax.xtnames, log, ax.xmin, ax.xmax, tk.xt, tk.xl)
    elif heat >= 0:
        tk.xl = ax.layers[heat].hcn.clone()
    elif ax.xtpos.len() > 0:
        tk.xt = ax.xtpos.clone()
        tk.xl = ax.xtlab.clone()
    else:
        tk.xt = __ticks(ax.xmin, ax.xmax, xlog, 5)
        tk.xl = __tick_labels(tk.xt, xlog)
    if ax.ytset:
        __ticks_check("set_yticks", ax.ytat, ax.ytnames)
        var log = ylog and heat < 0
        __user_ticks(ax.ytat, ax.ytnames, log, ax.ymin, ax.ymax, tk.yt, tk.yl)
        if ax.ypct and ax.ytnames.len() == 0:
            tk.yl = __pct_labels(tk.yt)
    elif heat >= 0:
        tk.yl = ax.layers[heat].hrn.clone()
    elif ax.ytpos.len() > 0:
        tk.yt = ax.ytpos.clone()
        tk.yl = ax.ytlab.clone()
    else:
        tk.yt = __ticks(ax.ymin, ax.ymax, ylog, 5)
        tk.yl = __tick_labels(tk.yt, ylog)
        if ax.ypct:
            tk.yl = __pct_labels(tk.yt)
    if ax.xhide:
        tk.xt = []
        tk.xl = []
    if ax.yhide:
        tk.yt = []
        tk.yl = []
    return tk

def __ticks_check(what: str, at: list[float], names: list[str]) throws ValueError:
    """Check that set ticks have one label per position, or none.

    what: the method that set them.
    at: the positions.
    names: the labels.
    throws ValueError: the counts differ.
    """
    if names.len() > 0 and names.len() != at.len():
        raise ValueError(f"std.plot: {what} has {at.len()} positions and {names.len()} labels")

def __xlab_layout(
    fnt: PFont,
    ax: Axes,
    tk: Ticks,
    heat: int,
    w: float,
    ts: float,
) -> list[float] throws ValueError:
    """How the x tick labels are laid out: 0 level, 1 vertical (dense
    heatmaps), 2 diagonal (categories too long to fit side by side), or
    3 at the angle set.

    fnt: the font.
    ax: the axes.
    tk: its ticks.
    heat: its heatmap layer's index (-1: none).
    w: the panel's width.
    ts: the labels' font size.
    returns: [the layout, the labels' height].
    throws ValueError: an angle out of -90..90.
    """
    if ax.xtilt and not (ax.xangle >= -90.0 and ax.xangle <= 90.0):
        raise ValueError(
            "std.plot: set_xtick_angle wants -90 to 90 degrees, got " + __fmtf(ax.xangle, 1),
        )
    if tk.xl.len() == 0:
        return [0.0, 0.0]
    var xw = __widest(fnt, tk.xl, ts)
    if ax.xtilt:
        if ax.xangle == 0.0:
            return [0.0, ts]
        var a = __absf(ax.xangle) * pi / 180.0
        return [3.0, xw * sin(a) + ts * cos(a)]
    if tk.xcustom:
        var cwid = w / float(tk.xl.len())
        if tk.xuser:
            cwid = w
            for i in range(1, tk.xt.len()):
                var d = __absf(tk.xt[i] - tk.xt[i - 1])
                cwid = __minf(cwid, w * d / (ax.xmax - ax.xmin))
        elif heat < 0 and tk.xt.len() > 1:
            cwid = w * (tk.xt[1] - tk.xt[0]) / (ax.xmax - ax.xmin)
        if xw > cwid * 0.9:
            if heat >= 0 or tk.xl.len() > 40:
                return [1.0, xw]
            return [2.0, 0.72 * xw + 0.5 * ts]
    return [0.0, ts]

def __xlab_room(
    fnt: PFont,
    ax: Axes,
    tk: Ticks,
    mode: int,
    ts: float,
    w: float,
    left: float,
    right: float,
    m: float,
) -> list[float]:
    """The side margins that keep every x tick label inside the cell.

    fnt: the font.
    ax: the axes.
    tk: its ticks.
    mode: the labels' layout (__xlab_layout).
    ts: the labels' font size.
    w: the cell's width.
    left, right: the margins so far.
    m: the free room kept at the cell's sides.
    returns: [left, right], widened as needed.
    """
    var lm = left
    var rm = right
    var a = ax.xangle * pi / 180.0
    for i in range(tk.xt.len()):
        var tw = __text_w(fnt, tk.xl[i], ts, false)
        # how far the label reaches on each side of its tick
        var el = 0.5 * tw
        var er = 0.5 * tw
        if mode == 1:
            el = 0.5 * ts
            er = 0.5 * ts
        elif mode == 2:
            el = 0.72 * tw
            er = 0.5 * ts
        elif mode == 3 and a > 0.0:
            el = tw * cos(a)
            er = 0.5 * ts
        elif mode == 3:
            el = 0.5 * ts
            er = tw * cos(a)
        var f = (tk.xt[i] - ax.xmin) / (ax.xmax - ax.xmin)
        if f < 0.999:
            lm = __maxf(lm, (m + el - f * (w - rm)) / (1.0 - f))
        if f > 0.001:
            rm = __maxf(rm, (m + er - (1.0 - f) * (w - lm)) / f)
    # labels wider than the figure leave the panel half of it
    return [__minf(lm, __maxf(left, 0.4 * w)), __minf(rm, __maxf(right, 0.4 * w))]

# ---------------------------------------------------------------- legend

@clone
class LegBlock:
    """One legend block: a title and keyed entries, or a colorbar.

    title: the block's title (empty: none).
    labels: the entries' texts.
    colors: the entries' colors.
    keys: the entries' key shapes: "point", "line", "fill" or a
        scatter's marker.
    alpha: the keys' opacity.
    bar: a colorbar (cmap, vmin, vmax) instead of entries.
    cmap: the colorbar's colormap.
    vmin, vmax: the colorbar's range.
    sizes: the "size" keys' values (a dot plot's fractions).
    shape: the entries name shapes, not colors.
    """
    title: str = ""
    labels: list[str] = []
    colors: list[int] = []
    keys: list[str] = []
    alpha: float = 1.0
    bar: bool = false
    cmap: str = ""
    vmin: float = 0.0
    vmax: float = 1.0
    sizes: list[float] = []
    shape: bool = false

def __legend_row(b: LegBlock, base: float) -> float:
    """A legend block's row height (taller for size keys).

    b: the block.
    base: the base font size.
    returns: the height.
    """
    if b.sizes.len() > 0:
        return __maxf(1.2 * base, 2.0 * __dot_rmax(base) + 0.3 * base)
    return 1.2 * base

def __legend_blocks(ax: Axes) -> list[LegBlock]:
    """The axes' legend blocks: the labeled ungrouped layers first, then
    one block per grouped layer (its label the title), then colorbars.

    ax: the axes.
    returns: the blocks.
    """
    var out: list[LegBlock] = []
    var plain = LegBlock()
    for l in ax.layers:
        if (
            l.gnames.len() == 0
            and l.snames.len() == 0
            and l.label != ""
            and __auto_kind(l.kind)
            and l.kind != "forest"
        ):
            if l.kind == "roc" and l.num.len() > 0:
                plain.labels.append(l.label + " (AUC " + __fmtf(l.num[0], 2) + ")")
            else:
                plain.labels.append(l.label)
            plain.colors.append(l.color)
            match l.kind:
                case "scatter":
                    plain.keys.append(l.marker)
                case "qq":
                    plain.keys.append("point")
                case "errbar":
                    plain.keys.append("point")
                case "bars":
                    plain.keys.append("fill")
                case "bar":
                    plain.keys.append("fill")
                case "density":
                    plain.keys.append("fill")
                case "ribbon":
                    plain.keys.append("fill")
                case _:
                    plain.keys.append("line")
    if plain.labels.len() > 0:
        out.append(plain)
    for l in ax.layers:
        if (
            l.gnames.len() > 0
            and (l.kind == "scatter" or l.kind == "km" or l.kind == "radar" or l.kind == "bar" or l.kind == "alluvial" or l.kind == "tree" or l.kind == "swimmer")
        ):
            if l.kind == "radar" and l.names.len() == 0:
                continue
            var b = LegBlock()
            b.title = l.label
            b.labels = l.gnames.clone()
            b.colors = l.gcolors.clone()
            for g in l.gnames:
                if l.kind == "scatter" and l.shapes == l.groups:
                    b.keys.append(__shape_of(l, g))
                elif l.kind == "scatter":
                    # (the shapes have their own block)
                    b.keys.append("circle" if l.snames.len() > 0 else l.marker.clone())
                elif l.kind == "tree":
                    b.keys.append("point")
                elif l.kind == "km":
                    b.keys.append("line")
                else:
                    b.keys.append("fill")
            if l.kind == "scatter":
                b.alpha = __minf(1.0, l.alpha + 0.25)
            out.append(b)
        if l.snames.len() > 0 and l.shapes != l.groups:
            var b = LegBlock()
            b.shape = true
            b.title = l.slabel
            b.labels = l.snames.clone()
            b.alpha = __minf(1.0, l.alpha + 0.25)
            var col = 0x4D4D4D
            if l.groups.len() == 0:
                col = l.color
                if l.slabel == "":
                    b.title = l.label
            for g in l.snames:
                b.colors.append(col)
                b.keys.append(__shape_of(l, g))
            out.append(b)
    for l in ax.layers:
        if l.kind == "swimmer" and l.cnames.len() > 0:
            var b = LegBlock()
            b.title = "event"
            for k in range(l.cnames.len()):
                b.labels.append(l.cnames[k])
                b.colors.append(__swim_color(l, k))
                b.keys.append("m" + str(k))
            out.append(b)
        if l.kind == "dot":
            var b = LegBlock()
            b.title = l.slabel
            for f in [0.25, 0.5, 0.75, 1.0]:
                b.labels.append(str(int(f * 100.0)) + "%")
                b.colors.append(0x4D4D4D)
                b.keys.append("size")
                b.sizes.append(f)
            out.append(b)
        if l.kind == "heat" or l.kind == "hex" or l.kind == "dot":
            var b = LegBlock()
            b.title = l.label
            b.bar = true
            b.cmap = l.cmap
            b.vmin = l.vmin
            b.vmax = l.vmax
            out.append(b)
    return out

def __legend_wanted(where: str, grouped: bool, blocks: list[LegBlock]) -> bool:
    """Whether a legend is drawn: asked for, or "auto" with a mapping to
    name (groups, survival strata, a colorbar, two labeled layers).

    where: the legend's position, as the axes has it.
    grouped: a layer maps groups to colors.
    blocks: the legend's blocks.
    returns: draw it.
    """
    if blocks.len() == 0 or where == "none":
        return false
    if where != "auto":
        return true
    if blocks.len() > 1:
        return true
    return blocks[0].bar or blocks[0].title != "" or blocks[0].labels.len() > 1 or grouped

def __grouped(ax: Axes) -> bool:
    """Whether a layer of the axes maps groups to colors.

    ax: the axes.
    returns: it does.
    """
    for l in ax.layers:
        if l.gnames.len() > 0 and l.kind != "heat":
            return true
    return false

def __bar_ticks(b: LegBlock) -> list[float]:
    """A colorbar's ticks.

    b: the block.
    returns: the ticks inside its range.
    """
    return __ticks(b.vmin, b.vmax, false, 4)

def __legend_size(fnt: PFont, blocks: list[LegBlock], base: float) -> list[float]:
    """The legend's width and height.

    fnt: the font.
    blocks: the blocks.
    base: the base font size.
    returns: [width, height].
    """
    var k = 1.2 * base
    var ls = 0.8 * base
    var w = 0.0
    var h = 0.0
    for bi in range(blocks.len()):
        var b = blocks[bi]
        if bi > 0:
            h = h + base
        if b.title != "":
            w = __maxf(w, __text_w(fnt, b.title, 0.85 * base, false))
            h = h + 1.35 * base
        if b.bar:
            var lw = 0.0
            for s in __tick_labels(__bar_ticks(b), false):
                lw = __maxf(lw, __text_w(fnt, s, ls, false))
            w = __maxf(w, 0.9 * k + 0.35 * base + lw)
            h = h + 6.0 * k
        else:
            var kw = __maxf(k, __legend_row(b, base))
            for s in b.labels:
                w = __maxf(w, kw + 0.4 * base + __text_w(fnt, s, ls, false))
            h = h + float(b.labels.len()) * __legend_row(b, base)
    return [w, h]

def __draw_legend(
    sc: var Scene,
    fnt: PFont,
    th: Theme,
    blocks: list[LegBlock],
    base: float,
    x: float,
    y: float,
) throws ValueError:
    """Draw the legend with its top-left corner at (x, y).

    sc: the scene.
    fnt: the font.
    th: the theme.
    blocks: the blocks.
    base: the base font size.
    x, y: the top-left corner.
    throws ValueError: a colorbar's unknown colormap.
    """
    var k = 1.2 * base
    var ls = 0.8 * base
    var yy = y
    for bi in range(blocks.len()):
        var b = blocks[bi]
        if bi > 0:
            yy = yy + base
        if b.title != "":
            __sc_text(sc, x, yy + 0.716 * 0.85 * base, b.title, 0.85 * base, 0, th.text, false, 0.0)
            yy = yy + 1.35 * base
        if b.bar:
            var bw = 0.9 * k
            var bh = 6.0 * k
            var lut = colormap(b.cmap)
            var n = 96
            for i in range(n):
                var t0 = float(i) / float(n)
                var y0 = yy + bh * (1.0 - float(i + 1) / float(n))
                __sc_cell(sc, x, y0, bw, bh / float(n), __cmap_color(lut, t0 + 0.5 / float(n)))
            var tks = __bar_ticks(b)
            var labs = __tick_labels(tks, false)
            for ti in range(tks.len()):
                var ty = yy + bh * (1.0 - (tks[ti] - b.vmin) / (b.vmax - b.vmin))
                __sc_line(sc, x, ty, x + 0.2 * bw, ty, 0xFFFFFF, 0.8, 0.0, -1)
                __sc_line(sc, x + 0.8 * bw, ty, x + bw, ty, 0xFFFFFF, 0.8, 0.0, -1)
                __sc_text(
                    sc,
                    x + bw + 0.35 * base,
                    ty + 0.358 * ls,
                    labs[ti],
                    ls,
                    0,
                    th.tick_text,
                    false,
                    0.0,
                )
            yy = yy + bh
            continue
        var rh = __legend_row(b, base)
        var kw = __maxf(k, rh)
        for i in range(b.labels.len()):
            var cy = yy + 0.5 * rh
            var col = b.colors[i]
            match b.keys[i]:
                case "size":
                    __sc_circle(
                        sc,
                        x + 0.5 * kw,
                        cy,
                        __dot_rmax(base) * sqrt(b.sizes[i]),
                        col,
                        1.0,
                        -1,
                    )
                case "m0":
                    __marker(sc, x + 0.5 * kw, cy, 0.3 * k, 0, col, -1)
                case "m1":
                    __marker(sc, x + 0.5 * kw, cy, 0.3 * k, 1, col, -1)
                case "m2":
                    __marker(sc, x + 0.5 * kw, cy, 0.3 * k, 2, col, -1)
                case "m3":
                    __marker(sc, x + 0.5 * kw, cy, 0.3 * k, 3, col, -1)
                case "m4":
                    __marker(sc, x + 0.5 * kw, cy, 0.3 * k, 4, col, -1)
                case "point":
                    __sc_circle(sc, x + 0.5 * k, cy, 0.22 * k, col, b.alpha, -1)
                case "line":
                    __sc_line(sc, x + 0.1 * k, cy, x + 0.9 * k, cy, col, 1.8, 0.0, -1)
                case "fill":
                    __sc_rect(
                        sc,
                        x + 0.12 * k,
                        yy + 0.12 * k,
                        0.76 * k,
                        0.76 * k,
                        col,
                        0.9,
                        -1,
                        0.0,
                        -1,
                    )
                case _:
                    __point(sc, x + 0.5 * k, cy, 0.22 * k, b.keys[i], col, b.alpha, -1)
            __sc_text(
                sc,
                x + kw + 0.4 * base,
                cy + 0.358 * ls,
                b.labels[i],
                ls,
                0,
                th.text,
                false,
                0.0,
            )
            yy = yy + rh

# ---------------------------------------------------------------- layers

def __decimate(xs: list[float], ys: list[float], colw: float) -> list[float]:
    """A polyline thinned to at most four points per pixel column (the
    first, the lowest, the highest and the last, in order): it draws the
    same as the full line.

    xs, ys: the points in pixels.
    colw: the column width in pixels.
    returns: the kept points (x, y pairs).
    """
    var out: list[float] = []
    var n = xs.len()
    if n == 0:
        return out
    var i = 0
    while i < n:
        var col = floor(xs[i] / colw)
        var j = i
        var imin = i
        var imax = i
        while j + 1 < n and floor(xs[j + 1] / colw) == col:
            j = j + 1
            if ys[j] < ys[imin]:
                imin = j
            if ys[j] > ys[imax]:
                imax = j
        var keep = [i, imin, imax, j]
        if imax < imin:
            keep = [i, imax, imin, j]
        var last = -1
        for k in keep:
            if k != last:
                out.append(xs[k])
                out.append(ys[k])
                last = k
        i = j + 1
    return out

def __draw_line_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """A line layer: one stroked polyline, decimated past 4 points per
    pixel.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var n = l.xs.len()
    if n == 0:
        return
    var pxs: list[float] = []
    var pys: list[float] = []
    for i in range(n):
        pxs.append(__tx(ax, l.xs[i]))
        pys.append(__ty(ax, l.ys[i]))
    var pts: list[float] = []
    if n > 4 * int(ax.gw):
        pts = __decimate(pxs, pys, 0.5)
    else:
        for i in range(n):
            pts.append(pxs[i])
            pts.append(pys[i])
    __sc_path(sc, pts, false, -1, 1.0, l.color, l.size, clip)

def __draw_scatter_layer(sc: var Scene, ax: Axes, l: Layer, clip: int) throws ValueError:
    """A scatter layer: circles, or grid-binned cells above 20k ungrouped
    points.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    throws ValueError: bad cmap.
    """
    var n = l.xs.len()
    if n == 0:
        return
    for gi in range(l.polys.len()):
        var col = l.color
        if gi < l.gcolors.len() and l.groups.len() > 0:
            col = l.gcolors[gi]
        var pts: list[float] = []
        for k in range(l.polys[gi].len() / 2):
            pts.append(__tx(ax, l.polys[gi][2 * k]))
            pts.append(__ty(ax, l.polys[gi][2 * k + 1]))
        if pts.len() >= 6:
            __sc_path(sc, pts, true, col, 0.12, col, 1.2, clip)
    if l.groups.len() == 0 and l.shapes.len() == 0 and n > 20000:
        var cell = 2.0
        var gw = int(ax.gw / cell) + 1
        var gh = int(ax.gh / cell) + 1
        var counts: list[int] = []
        for i in range(gw * gh):
            counts.append(0)
        var maxc = 0
        for i in range(n):
            var fx = (__tx(ax, l.xs[i]) - ax.gx) / cell
            var fy = (__ty(ax, l.ys[i]) - ax.gy) / cell
            # (a NaN position fails the test too)
            if not (fx > -1.0 and fy > -1.0 and fx < float(gw) and fy < float(gh)):
                continue
            var cx = int(fx)
            var cy = int(fy)
            counts[cy * gw + cx] = counts[cy * gw + cx] + 1
            if counts[cy * gw + cx] > maxc:
                maxc = counts[cy * gw + cx]
        var lut = colormap(l.cmap)
        for cy in range(gh):
            for cx in range(gw):
                var c = counts[cy * gw + cx]
                if c == 0:
                    continue
                var t = log(1.0 + float(c)) / log(1.0 + float(maxc))
                __sc_cell(
                    sc,
                    ax.gx + float(cx) * cell,
                    ax.gy + float(cy) * cell,
                    cell,
                    cell,
                    __cmap_color(lut, t),
                )
        return
    var gi: dict[str, int] = {}
    for j in range(l.gnames.len()):
        gi[l.gnames[j]] = j
    var mark_of: dict[str, str] = {}
    for g in l.snames:
        mark_of[g] = __shape_of(l, g)
    for i in range(n):
        var col = l.color
        if l.groups.len() > 0:
            col = l.gcolors[gi[l.groups[i]]]
        var px = __tx(ax, l.xs[i])
        var py = __ty(ax, l.ys[i])
        if (
            px < ax.gx - l.size
            or px > ax.gx + ax.gw + l.size
            or py < ax.gy - l.size
            or py > ax.gy + ax.gh + l.size
        ):
            continue
        if l.shapes.len() > 0:
            __point(sc, px, py, l.size, mark_of[l.shapes[i]], col, l.alpha, clip)
        else:
            __point(sc, px, py, l.size, l.marker, col, l.alpha, clip)

def __point(
    sc: var Scene,
    x: float,
    y: float,
    r: float,
    marker: str,
    col: int,
    alpha: float,
    clip: int,
):
    """One scatter point. A filled marker has the area of the circle of
    radius r; an open one is the inside rim of the filled one.

    sc: the scene.
    x, y: the center (a triangle's centroid).
    r: the radius.
    marker: the shape's name.
    col: the color.
    alpha: the opacity.
    clip: the clip index (-1: none).
    """
    if marker == "circle":
        __sc_circle(sc, x, y, r, col, alpha, clip)
        return
    var rim = 0.4 * r
    if marker == "open_circle":
        var c = Prim(1)
        c.pts = [x, y, r - 0.5 * rim]
        c.stroke = col
        c.stroke_a = alpha
        c.lw = rim
        c.clip = clip
        sc.prims.append(c)
        return
    var shape = marker
    var open_ = marker.starts_with("open_")
    if open_:
        shape = marker.slice(5, marker.len())
    # the unit shape's corners, its area pi, and its inscribed radius
    var u: list[float] = []
    var inner = 1.0
    match shape:
        case "square":
            inner = 0.886227
            u = [-inner, -inner, inner, -inner, inner, inner, -inner, inner]
        case "diamond":
            var d = 1.253314
            inner = 0.886227
            u = [0.0, -d, d, 0.0, 0.0, d, -d, 0.0]
        case "plus":
            u = __plus_pts(1.0, 0.0)
        case "cross":
            u = __plus_pts(0.7071068, 0.7071068)
        case _:
            # equilateral, its centroid at the center
            var t = 1.555120
            inner = 0.5 * t
            u = [0.0, -t, 0.8660254 * t, inner, -0.8660254 * t, inner]
            if shape == "triangle_down":
                u = [0.0, t, -0.8660254 * t, -inner, 0.8660254 * t, -inner]
    var p = Prim(0)
    p.starts = [0]
    p.fill = col
    p.fill_a = alpha
    p.clip = clip
    var n = u.len() / 2
    for k in range(n):
        p.pts.append(x + r * u[2 * k])
        p.pts.append(y + r * u[2 * k + 1])
    if open_:
        # the hole, wound the other way
        var f = r * (inner - 0.4) / inner
        p.starts.append(n)
        for k in range(n):
            p.pts.append(x + f * u[2 * (n - 1 - k)])
            p.pts.append(y + f * u[2 * (n - 1 - k) + 1])
    sc.prims.append(p)

def __plus_pts(c: float, s: float) -> list[float]:
    """The unit plus sign's corners, turned: arms 1.241 long and 0.745
    wide, an area of pi.

    c, s: the turn's cosine and sine.
    returns: the points.
    """
    var a = 1.240963
    var b = 0.372289
    var p = [-b, -a, b, -a, b, -b, a, -b, a, b, b, b, b, a, -b, a, -b, b, -a, b, -a, -b, -b, -b]
    var out: list[float] = []
    for k in range(12):
        out.append(p[2 * k] * c - p[2 * k + 1] * s)
        out.append(p[2 * k] * s + p[2 * k + 1] * c)
    return out

def __draw_bars_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """A histogram: one bar per bin, a thin gap of the panel's color
    between bars.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var nb = l.bcounts.len()
    if nb == 0:
        return
    var w = (l.vmax - l.vmin) / float(nb)
    var y0 = __ty(ax, 0.0)
    for i in range(nb):
        var c = l.bcounts[i]
        if c == 0:
            continue
        var x0 = __tx(ax, l.vmin + float(i) * w)
        var x1 = __tx(ax, l.vmin + float(i + 1) * w)
        var y1 = __ty(ax, float(c))
        var gap = __minf(0.6, (x1 - x0) * 0.15)
        __sc_rect(sc, x0 + gap * 0.5, y1, x1 - x0 - gap, y0 - y1, l.color, l.alpha, -1, 0.0, clip)

def __draw_heat_layer(sc: var Scene, th: Theme, ax: Axes, l: Layer, base: float) throws ValueError:
    """A heatmap: block-averaged cells (at most 240 x 200), row 0 on top;
    with annot each cell's value printed when the cells are big enough.

    sc: the scene.
    th: the theme.
    ax: the axes.
    l: the layer.
    base: the base font size.
    throws ValueError: bad cmap.
    """
    var rows = l.hm.len()
    if rows == 0:
        return
    var cols = l.hm[0].len()
    var cw = cols
    if cw > 240:
        cw = 240
    var chh = rows
    if chh > 200:
        chh = 200
    if cw < 1 or chh < 1:
        return
    var lut = colormap(l.cmap)
    var cwpx = ax.gw / float(cw)
    var chpx = ax.gh / float(chh)
    for gy in range(chh):
        for gx in range(cw):
            var r0 = gy * rows / chh
            var r1 = (gy + 1) * rows / chh
            if r1 <= r0:
                r1 = r0 + 1
            var c0 = gx * cols / cw
            var c1 = (gx + 1) * cols / cw
            if c1 <= c0:
                c1 = c0 + 1
            var sum = 0.0
            var cnt = 0
            var rr = r0
            while rr < r1 and rr < rows:
                var cc = c0
                while cc < c1 and cc < l.hm[rr].len():
                    if not (isnan(l.hm[rr][cc]) or isinf(l.hm[rr][cc])):
                        sum = sum + l.hm[rr][cc]
                        cnt = cnt + 1
                    cc = cc + 1
                rr = rr + 1
            if cnt == 0:
                # no value: grey, as ggplot2's
                __sc_cell(
                    sc,
                    ax.gx + float(gx) * cwpx,
                    ax.gy + float(gy) * chpx,
                    cwpx,
                    chpx,
                    0x7F7F7F,
                )
                continue
            var v = sum / float(cnt)
            var t = (v - l.vmin) / (l.vmax - l.vmin)
            __sc_cell(
                sc,
                ax.gx + float(gx) * cwpx,
                ax.gy + float(gy) * chpx,
                cwpx,
                chpx,
                __cmap_color(lut, t),
            )
    var ts = 0.7 * base
    if l.annot and cw == cols and chh == rows and cwpx > 2.6 * ts and chpx > 1.3 * ts:
        for r in range(rows):
            for c in range(cols):
                var v = l.hm[r][c]
                if isnan(v) or isinf(v):
                    continue
                var col = __cmap_color(lut, (v - l.vmin) / (l.vmax - l.vmin))
                var lum = (
                    0.299 * float((col >> 16) & 0xFF)
                    + 0.587 * float((col >> 8) & 0xFF)
                    + 0.114 * float(col & 0xFF)
                )
                var tc = th.text
                if lum < 120.0:
                    tc = 0xFFFFFF
                __sc_text(
                    sc,
                    ax.gx + (float(c) + 0.5) * cwpx,
                    ax.gy + (float(r) + 0.5) * chpx + 0.358 * ts,
                    __num(v, 2),
                    ts,
                    1,
                    tc,
                    false,
                    0.0,
                )

def __radar_r(fnt: PFont, ax: Axes, l: Layer, base: float) -> float:
    """A radar's radius: the panel's half-size less room for the axis
    labels.

    fnt: the font.
    ax: the axes.
    l: the layer.
    base: the base font size.
    returns: the radius.
    """
    var lw = 0.0
    for s in l.raxes:
        lw = __maxf(lw, __text_w(fnt, s, 0.85 * base, false))
    var r = __minf(ax.gw / 2.0 - lw - 0.8 * base, ax.gh / 2.0 - 1.6 * base)
    return __maxf(r, 10.0)

def __draw_radar_layer(sc: var Scene, fnt: PFont, th: Theme, ax: Axes, l: Layer, base: float):
    """A radar: ring grid, spokes, axis labels, one polygon per row (each
    axis scaled to the rows' range).

    sc: the scene.
    fnt: the font.
    th: the theme.
    ax: the axes.
    l: the layer.
    base: the base font size.
    """
    var k = l.raxes.len()
    if k < 3 or l.rrows.len() == 0:
        return
    var cx = ax.gx + ax.gw / 2.0
    var cy = ax.gy + ax.gh / 2.0
    var R = __radar_r(fnt, ax, l, base)
    var amin: list[float] = []
    var amax: list[float] = []
    for j in range(k):
        var lo = inf
        var hi = -inf
        for row in l.rrows:
            if j < row.len():
                lo = __minf(lo, row[j])
                hi = __maxf(hi, row[j])
        if lo == inf:
            lo = 0.0
            hi = 1.0
        if hi == lo:
            hi = lo + 1.0
        # a little room under the smallest value: no polygon point sits on
        # the center
        amin.append(lo - (hi - lo) * 0.25)
        amax.append(hi)
    var ang = -pi / 2.0
    var dang = 2.0 * pi / float(k)
    var gridc = th.grid
    if gridc < 0 or gridc == 0xFFFFFF:
        gridc = 0xDEDEDE
    for ri in range(1, 5):
        var ring = float(ri) * 0.25
        var pts: list[float] = []
        for j in range(k):
            var a = ang + float(j) * dang
            pts.append(cx + R * ring * cos(a))
            pts.append(cy + R * ring * sin(a))
        var col = gridc
        if ri == 4:
            col = 0xBDBDBD
        __sc_path(sc, pts, true, -1, 1.0, col, 0.9, -1)
    for j in range(k):
        var a = ang + float(j) * dang
        __sc_line(sc, cx, cy, cx + R * cos(a), cy + R * sin(a), gridc, 0.9, 0.0, -1)
        var lx = cx + (R + 0.6 * base) * cos(a)
        var ly = cy + (R + 0.6 * base) * sin(a)
        var anchor = 1
        if cos(a) > 0.3:
            anchor = 0
        elif cos(a) < -0.3:
            anchor = 2
        var ls = 0.85 * base
        var by = ly + 0.358 * ls
        if sin(a) < -0.7:
            by = ly
        elif sin(a) > 0.7:
            by = ly + 0.716 * ls
        __sc_text(sc, lx, by, l.raxes[j], ls, anchor, th.text, false, 0.0)
    for ri in range(l.rrows.len()):
        var row = l.rrows[ri]
        var col = l.gcolors[ri % l.gcolors.len()]
        var pts: list[float] = []
        for j in range(k):
            var v = 0.0
            if j < row.len():
                v = row[j]
            var t = (v - amin[j]) / (amax[j] - amin[j])
            var a = ang + float(j) * dang
            pts.append(cx + R * t * cos(a))
            pts.append(cy + R * t * sin(a))
        __sc_path(sc, pts, true, col, 0.15, col, 1.8, -1)
        for j in range(k):
            __sc_circle(sc, pts[2 * j], pts[2 * j + 1], 2.6, col, 1.0, -1)

def __km_at(kr: KMResult, t: float) -> float:
    """A curve's survival at a time.

    kr: the curve.
    t: the time.
    returns: S(t).
    """
    var sv = 1.0
    for i in range(kr.ts.len()):
        if kr.ts[i] <= t:
            sv = kr.ss[i]
    return sv

def __km_end(kr: KMResult) -> float:
    """A curve's last follow-up time (its last event or censoring).

    kr: the curve.
    returns: the time.
    """
    var t = 0.0
    if kr.ts.len() > 0:
        t = kr.ts[kr.ts.len() - 1]
    for c in kr.cens:
        t = __maxf(t, c)
    return t

def __p_text(p: float) -> str:
    """A p-value as text, two significant digits.

    p: the p-value.
    returns: "p = 0.0042", or "p < 0.0001".
    """
    if p < 0.0001:
        return "p < 0.0001"
    var dec = 2
    if p < 0.1:
        dec = -int(floor(log10(p))) + 1
    return "p = " + __fmtf(p, dec)

def __km_p_label(l: Layer) -> str:
    """A km layer's p-value annotation: its label, then the p-value.

    l: the km layer.
    returns: "Log-rank p = 0.0042" (by default).
    """
    if l.kpval_label == "":
        return __p_text(l.kpval)
    return l.kpval_label + " " + __p_text(l.kpval)

def __km_first_count_half(fnt: PFont, l: Layer, xt: list[float], ts: float) -> float:
    """Half the widest count in the risk table's first column (the
    first tick at or after 0), which reaches left of its tick.

    fnt: the font.
    l: the km layer.
    xt: the x ticks.
    ts: the text size.
    returns: the half width (0 with no such tick).
    """
    for tv in xt:
        if tv < -1e-9:
            continue
        var w = 0.0
        for g in range(l.kgnames.len()):
            w = __maxf(w, __text_w(fnt, str(__at_risk(l, g, tv)), ts, false))
        return w / 2.0
    return 0.0

def __draw_km_layer(sc: var Scene, th: Theme, ax: Axes, l: Layer, base: float, clip: int):
    """A Kaplan-Meier layer: CI ribbons, step curves to the last
    follow-up, censor marks, the log-rank p-value.

    sc: the scene.
    th: the theme.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    """
    for g in range(l.kres.len()):
        var kr = l.kres[g]
        var col = l.gcolors[g]
        var tend = __km_end(kr)
        if l.conf_int and kr.lo.len() == kr.ts.len() and kr.ts.len() > 0:
            var pts: list[float] = []
            var n = kr.ts.len()
            for i in range(n):
                var t1 = tend
                if i + 1 < n:
                    t1 = kr.ts[i + 1]
                var hv = __clampf(kr.hi[i], 0.0, 1.0)
                pts.append(__tx(ax, kr.ts[i]))
                pts.append(__ty(ax, hv))
                pts.append(__tx(ax, t1))
                pts.append(__ty(ax, hv))
            var i = n - 1
            while i >= 0:
                var t1 = tend
                if i + 1 < n:
                    t1 = kr.ts[i + 1]
                var lv = __clampf(kr.lo[i], 0.0, 1.0)
                pts.append(__tx(ax, t1))
                pts.append(__ty(ax, lv))
                pts.append(__tx(ax, kr.ts[i]))
                pts.append(__ty(ax, lv))
                i = i - 1
            __sc_path(sc, pts, true, col, 0.18, -1, 0.0, clip)
        var pts: list[float] = []
        if kr.ts.len() > 0:
            pts.append(__tx(ax, kr.ts[0]))
            pts.append(__ty(ax, kr.ss[0]))
            for i in range(1, kr.ts.len()):
                pts.append(__tx(ax, kr.ts[i]))
                pts.append(__ty(ax, kr.ss[i - 1]))
                pts.append(__tx(ax, kr.ts[i]))
                pts.append(__ty(ax, kr.ss[i]))
            pts.append(__tx(ax, tend))
            pts.append(__ty(ax, kr.ss[kr.ss.len() - 1]))
        __sc_path(sc, pts, false, -1, 1.0, col, l.size, clip)
        for t in kr.cens:
            var px = __tx(ax, t)
            var py = __ty(ax, __km_at(kr, t))
            var m = 0.3 * base
            __sc_line(sc, px, py - m, px, py + m, col, 1.2, 0.0, clip)
    if l.pval and l.kpval >= 0.0:
        var ps = 0.85 * base
        __sc_text(
            sc,
            ax.gx + 0.7 * base,
            ax.gy + ax.gh - 0.7 * base,
            __km_p_label(l),
            ps,
            0,
            th.text,
            false,
            0.0,
        )

def __draw_ref_line(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """An hline/vline layer.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var dash = 0.0
    if l.dashed:
        dash = 4.0
    if l.kind == "hline":
        var py = __ty(ax, l.v)
        __sc_line(sc, ax.gx, py, ax.gx + ax.gw, py, l.color, l.size, dash, clip)
    else:
        var px = __tx(ax, l.v)
        __sc_line(sc, px, ax.gy, px, ax.gy + ax.gh, l.color, l.size, dash, clip)

def __draw_span(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """A shaded band layer, cut at the panel's edges.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var ends = l.xs.clone()
    var log = ax.xscale == "log"
    if l.kind == "hspan":
        ends = l.ys.clone()
        log = ax.yscale == "log"
    var px: list[float] = []
    for v in ends:
        if isnan(v):
            return
        var t = v
        if log and v <= 0.0:
            t = -inf
        elif log:
            t = log10(v)
        # an infinite end is the panel's edge
        if l.kind == "hspan":
            px.append(ax.gy + ax.gh - __clampf(__unit(t, ax.ymin, ax.ymax), 0.0, 1.0) * ax.gh)
        else:
            px.append(ax.gx + __clampf(__unit(t, ax.xmin, ax.xmax), 0.0, 1.0) * ax.gw)
    var lo = __minf(px[0], px[1])
    var hi = __maxf(px[0], px[1])
    if hi <= lo:
        return
    if l.kind == "hspan":
        __sc_rect(sc, ax.gx, lo, ax.gw, hi - lo, l.color, l.alpha, -1, 0.0, clip)
    else:
        __sc_rect(sc, lo, ax.gy, hi - lo, ax.gh, l.color, l.alpha, -1, 0.0, clip)

def __unit(t: float, lo: float, hi: float) -> float:
    """A position in a range as a fraction of it.

    t: the position.
    lo, hi: the range (transformed).
    returns: 0 at lo, 1 at hi.
    """
    return (t - lo) / (hi - lo)

def __cut(x0: float, y0: float, x1: float, y1: float, box: list[float]) -> list[float]:
    """The part of a segment inside a rectangle (Liang-Barsky).

    x0, y0, x1, y1: the segment.
    box: the rectangle: x, y, width, height.
    returns: the part's ends [x0, y0, x1, y1], empty when none is inside.
    """
    var dx = x1 - x0
    var dy = y1 - y0
    var t0 = 0.0
    var t1 = 1.0
    var p = [-dx, dx, -dy, dy]
    var q = [x0 - box[0], box[0] + box[2] - x0, y0 - box[1], box[1] + box[3] - y0]
    for k in range(4):
        if p[k] == 0.0:
            if q[k] < 0.0:
                return []
            continue
        var r = q[k] / p[k]
        if p[k] < 0.0:
            t0 = __maxf(t0, r)
        else:
            t1 = __minf(t1, r)
    if t0 > t1:
        return []
    var out = [x0, y0, x1, y1]
    if t0 > 0.0:
        out[0] = x0 + dx * t0
        out[1] = y0 + dy * t0
    if t1 < 1.0:
        out[2] = x0 + dx * t1
        out[3] = y0 + dy * t1
    return out

def __arrow_line(
    sc: var Scene,
    x0: float,
    y0: float,
    x1: float,
    y1: float,
    color: int,
    lw: float,
    head: float,
    clip: int,
):
    """A line ending in a filled triangle whose point is at its end.

    sc: the scene.
    x0, y0, x1, y1: the line.
    color: the color.
    lw: the line width.
    head: the triangle's length.
    clip: the clip index (-1: none).
    """
    var dx = x1 - x0
    var dy = y1 - y0
    var len = sqrt(dx * dx + dy * dy)
    if len < 1e-6:
        return
    var h = __minf(head, len)
    var ux = dx / len
    var uy = dy / len
    var bx = x1 - ux * h
    var by = y1 - uy * h
    if len > h:
        # the line stops inside the triangle
        var ex = x1 - ux * h * 0.8
        var ey = y1 - uy * h * 0.8
        __sc_line(sc, x0, y0, ex, ey, color, lw, 0.0, clip)
    var w = 0.36 * h
    var tri = [x1, y1, bx - uy * w, by + ux * w, bx + uy * w, by - ux * w]
    __sc_path(sc, tri, true, color, 1.0, -1, 0.0, clip)

def __draw_segment(sc: var Scene, ax: Axes, l: Layer, base: float, clip: int):
    """A segment or arrow layer, cut at the panel's edges.

    sc: the scene.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    """
    if not __placed(l, ax.xscale == "log", ax.yscale == "log"):
        return
    var x1 = __tx(ax, l.xs[1])
    var y1 = __ty(ax, l.ys[1])
    var c = __cut(__tx(ax, l.xs[0]), __ty(ax, l.ys[0]), x1, y1, [ax.gx, ax.gy, ax.gw, ax.gh])
    if c.len() == 0:
        return
    if l.opt and c[2] == x1 and c[3] == y1:
        var head = 0.5 * base + 1.5 * l.size
        __arrow_line(sc, c[0], c[1], x1, y1, l.color, l.size, head, clip)
        return
    var dash = 0.0
    if l.dashed:
        dash = 4.0
    __sc_line(sc, c[0], c[1], c[2], c[3], l.color, l.size, dash, clip)

def __draw_note(sc: var Scene, fnt: PFont, ax: Axes, l: Layer, base: float, clip: int):
    """A text layer, with an arrow from the text's box to its second
    point when it has one.

    sc: the scene.
    fnt: the font.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    """
    if not __placed(l, ax.xscale == "log", ax.yscale == "log"):
        return
    # the point it is about: the text's own, or the arrow's end
    var at = l.xs.len() - 1
    var px = __tx(ax, l.xs[at])
    var py = __ty(ax, l.ys[at])
    if (
        px < ax.gx - 1e-6
        or px > ax.gx + ax.gw + 1e-6
        or py < ax.gy - 1e-6
        or py > ax.gy + ax.gh + 1e-6
    ):
        return
    var size = l.size
    if size <= 0.0:
        size = 0.8 * base
    var x = __tx(ax, l.xs[0])
    var y = __ty(ax, l.ys[0])
    var w = __text_w(fnt, l.names[0], size, l.opt)
    # the box of the level text: x from bx, the baseline at y + dy
    var anchor = 1
    var bx = x - 0.5 * w
    if l.names[1] == "left":
        anchor = 0
        bx = x
    elif l.names[1] == "right":
        anchor = 2
        bx = x - w
    var dy = 0.358 * size
    if l.names[2] == "bottom":
        dy = 0.0
    elif l.names[2] == "top":
        dy = 0.716 * size
    if at > 0 and l.names[0] == "":
        __arrow_line(sc, x, y, px, py, l.color, 1.0, 0.5 * base, clip)
        return
    if at > 0:
        # from the edge of the text's box, on the line between the box's
        # middle and the point
        var pad = 0.25 * size
        var top = y + dy - 0.716 * size - pad
        var box = [bx - pad, top, w + 2.0 * pad, 0.716 * size + 2.0 * pad]
        var mx = bx + 0.5 * w
        var my = top + 0.5 * box[3]
        var c = __cut(mx, my, px, py, box)
        # a point under the text has no arrow
        if c.len() == 4 and (c[2] != px or c[3] != py):
            __arrow_line(sc, c[2], c[3], px, py, l.color, 1.0, 0.5 * base, -1)
    var a = l.angle * pi / 180.0
    __sc_text(
        sc,
        x + dy * sin(a),
        y + dy * cos(a),
        l.names[0],
        size,
        anchor,
        l.color,
        l.opt,
        -l.angle,
    )

def __at_risk(l: Layer, g: int, t: float) -> int:
    """The number at risk in a group at a time.

    l: the km layer.
    g: the group's index.
    t: the time.
    returns: the count with time >= t.
    """
    var at = 0
    for i in range(l.vals.len()):
        if l.kgroups[i] == l.kgnames[g] and l.vals[i] >= t:
            at = at + 1
    return at

# ---------------------------------------------------------------- axes

# ---------------------------------------------------------------- layers, second generation

def __darker(c: int, f: float) -> int:
    """A color darkened toward black.

    c: the color.
    f: the remaining fraction of each channel.
    returns: the darker color.
    """
    var r = int(float((c >> 16) & 0xFF) * f)
    var g = int(float((c >> 8) & 0xFF) * f)
    var b = int(float(c & 0xFF) * f)
    return (r << 16) | (g << 8) | b

def __gcolor(l: Layer, g: str) -> int:
    """A grouped layer's color for a group.

    l: the layer.
    g: the group.
    returns: its color (the layer's color when ungrouped).
    """
    for k in range(l.gnames.len()):
        if l.gnames[k] == g and k < l.gcolors.len():
            return l.gcolors[k]
    return l.color

def __draw_bar_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """A bar layer: dodged bars with optional error bars, or stacks
    separated by thin panel-colored gaps.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var xi: dict[str, int] = {}
    for i in range(ax.xcats.len()):
        xi[ax.xcats[i]] = i
    var bt = __bar_tops(l, xi, ax.xcats.len())
    var ng = l.gnames.len()
    if ng == 0:
        ng = 1
    var gi: dict[str, int] = {}
    for k in range(l.gnames.len()):
        gi[l.gnames[k]] = k
    var width = 0.9
    # dodge: each category splits its width among the groups it has
    var present: list[list[int]] = []
    for c in range(ax.xcats.len()):
        present.append([])
    for i in range(l.vals.len()):
        var g = 0
        if l.groups.len() > 0:
            g = gi[l.groups[i]]
        var c = xi[l.cats[i]]
        var has = false
        for h in present[c]:
            if h == g:
                has = true
        if not has:
            present[c].append(g)
    for c in range(present.len()):
        present[c].sort()
    for i in range(l.vals.len()):
        var c = float(xi[l.cats[i]])
        var g = 0
        var col = l.color
        if l.groups.len() > 0:
            g = gi[l.groups[i]]
            col = __gcolor(l, l.groups[i])
        var x0 = c - width / 2.0
        var x1 = c + width / 2.0
        if l.position == "dodge":
            var slots = present[xi[l.cats[i]]]
            var k = 0
            for j in range(slots.len()):
                if slots[j] == g:
                    k = j
            x0 = c - width / 2.0 + width * float(k) / float(slots.len())
            x1 = x0 + width / float(slots.len())
        var px0 = __tx(ax, x0)
        var px1 = __tx(ax, x1)
        var pb = __ty(ax, bt[2 * i])
        var pt = __ty(ax, bt[2 * i + 1])
        var top = __minf(pb, pt)
        var h = __absf(pb - pt)
        if l.position == "dodge":
            __sc_rect(sc, px0 + 0.4, top, px1 - px0 - 0.8, h, col, 1.0, -1, 0.0, clip)
            if l.err.len() > i and l.err[i] > 0.0:
                var cx = (px0 + px1) / 2.0
                var ylo = __ty(ax, bt[2 * i + 1] - l.err[i])
                var yhi = __ty(ax, bt[2 * i + 1] + l.err[i])
                var cw = (px1 - px0) * 0.18
                __sc_line(sc, cx, ylo, cx, yhi, 0x333333, 1.0, 0.0, clip)
                __sc_line(sc, cx - cw, yhi, cx + cw, yhi, 0x333333, 1.0, 0.0, clip)
                __sc_line(sc, cx - cw, ylo, cx + cw, ylo, 0x333333, 1.0, 0.0, clip)
        else:
            __sc_rect(sc, px0, top + 0.3, px1 - px0, __maxf(h - 0.6, 0.0), col, 1.0, -1, 0.0, clip)

def __draw_box_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """Box plots: a translucent box with its outline, a heavier median,
    whiskers; the jittered values over it, or the outliers.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var xi: dict[str, int] = {}
    for i in range(ax.xcats.len()):
        xi[ax.xcats[i]] = i
    for k in range(l.gnames.len()):
        var g = l.gnames[k]
        var c = float(xi[g])
        var col = __gcolor(l, g)
        var dk = __darker(col, 0.7)
        var q1 = l.stats[7 * k]
        var md = l.stats[7 * k + 1]
        var q3 = l.stats[7 * k + 2]
        var wlo = l.stats[7 * k + 3]
        var whi = l.stats[7 * k + 4]
        var x0 = __tx(ax, c - 0.32)
        var x1 = __tx(ax, c + 0.32)
        var xm = __tx(ax, c)
        __sc_line(sc, xm, __ty(ax, q3), xm, __ty(ax, whi), dk, 1.0, 0.0, clip)
        __sc_line(sc, xm, __ty(ax, q1), xm, __ty(ax, wlo), dk, 1.0, 0.0, clip)
        __sc_rect(
            sc,
            x0,
            __ty(ax, q3),
            x1 - x0,
            __ty(ax, q1) - __ty(ax, q3),
            col,
            0.3,
            dk,
            1.0,
            clip,
        )
        __sc_line(sc, x0, __ty(ax, md), x1, __ty(ax, md), dk, 2.2, 0.0, clip)
    for i in range(l.vals.len()):
        var g = l.cats[i]
        var c = float(xi[g])
        var col = __gcolor(l, g)
        var k = 0
        for kk in range(l.gnames.len()):
            if l.gnames[kk] == g:
                k = kk
        var v = l.vals[i]
        var outlier = v < l.stats[7 * k + 3] or v > l.stats[7 * k + 4]
        if l.opt:
            __sc_circle(
                sc,
                __tx(ax, c + 0.22 * __jitter(i, 1)),
                __ty(ax, v),
                1.9,
                __darker(col, 0.8),
                0.6,
                clip,
            )
        elif outlier:
            __sc_circle(sc, __tx(ax, c), __ty(ax, v), 2.0, __darker(col, 0.7), 1.0, clip)

def __draw_violin_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """Violins: the mirrored density, each as wide as the others; the
    quartile bar and a white median dot inside.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var xi: dict[str, int] = {}
    for i in range(ax.xcats.len()):
        xi[ax.xcats[i]] = i
    for k in range(l.gnames.len()):
        var g = l.gnames[k]
        var c = float(xi[g])
        var col = __gcolor(l, g)
        var gx = l.kx[k]
        var gy = l.ky[k]
        var dmax = 0.0
        for d in gy:
            dmax = __maxf(dmax, d)
        if dmax <= 0.0:
            dmax = 1.0
        var pts: list[float] = []
        for j in range(gx.len()):
            pts.append(__tx(ax, c + 0.42 * gy[j] / dmax))
            pts.append(__ty(ax, gx[j]))
        var j = gx.len() - 1
        while j >= 0:
            pts.append(__tx(ax, c - 0.42 * gy[j] / dmax))
            pts.append(__ty(ax, gx[j]))
            j = j - 1
        __sc_path(sc, pts, true, col, 0.55, __darker(col, 0.7), 1.0, clip)
        if l.opt:
            var xm = __tx(ax, c)
            var q1 = l.stats[7 * k]
            var md = l.stats[7 * k + 1]
            var q3 = l.stats[7 * k + 2]
            __sc_line(
                sc,
                xm,
                __ty(ax, l.stats[7 * k + 3]),
                xm,
                __ty(ax, l.stats[7 * k + 4]),
                0x333333,
                1.2,
                0.0,
                clip,
            )
            __sc_line(sc, xm, __ty(ax, q1), xm, __ty(ax, q3), 0x333333, 5.0, 0.0, clip)
            __sc_circle(sc, xm, __ty(ax, md), 2.6, 0xFFFFFF, 1.0, clip)

def __draw_bracket(sc: var Scene, th: Theme, ax: Axes, l: Layer, base: float):
    """A significance bracket with its p-value.

    sc: the scene.
    th: the theme.
    ax: the axes.
    l: the bracket layer.
    base: the base font size.
    """
    var a = -1
    var b = -1
    for i in range(ax.xcats.len()):
        if ax.xcats[i] == l.names[0]:
            a = i
        if ax.xcats[i] == l.names[1]:
            b = i
    if a < 0 or b < 0:
        return
    var x0 = __tx(ax, float(a))
    var x1 = __tx(ax, float(b))
    var y = __ty(ax, l.v)
    var tick = 0.35 * base
    var pts = [x0, y + tick, x0, y, x1, y, x1, y + tick]
    __sc_path(sc, pts, false, -1, 1.0, 0x333333, 0.9, -1)
    var p = 1.0
    if l.num.len() > 0:
        p = l.num[0]
    __sc_text(sc, (x0 + x1) / 2.0, y - 0.3 * base, __p_text(p), 0.75 * base, 1, th.text, false, 0.0)

def __draw_density_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """A density curve, filled translucent below when asked.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    if l.kx.len() == 0:
        return
    var gx = l.kx[0]
    var gy = l.ky[0]
    var pts: list[float] = []
    for j in range(gx.len()):
        pts.append(__tx(ax, gx[j]))
        pts.append(__ty(ax, gy[j]))
    if l.opt:
        var poly = pts.clone()
        poly.append(__tx(ax, gx[gx.len() - 1]))
        poly.append(__ty(ax, 0.0))
        poly.append(__tx(ax, gx[0]))
        poly.append(__ty(ax, 0.0))
        __sc_path(sc, poly, true, l.color, 0.25, -1, 0.0, clip)
    __sc_path(sc, pts, false, -1, 1.0, l.color, 1.5, clip)

def __draw_ridges_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """Ridgelines: each category's density on its baseline, the tallest
    `refv` steps high, drawn from the top so lower ridges overlap.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    var yi: dict[str, int] = {}
    for i in range(ax.ycats.len()):
        yi[ax.ycats[i]] = i
    var dmax = 0.0
    for gy in l.ky:
        for d in gy:
            dmax = __maxf(dmax, d)
    if dmax <= 0.0:
        dmax = 1.0
    var k = l.gnames.len() - 1
    while k >= 0:
        var g = l.gnames[k]
        var base = float(yi[g])
        var col = __gcolor(l, g)
        var gx = l.kx[k]
        var gy = l.ky[k]
        var pts: list[float] = []
        for j in range(gx.len()):
            pts.append(__tx(ax, gx[j]))
            pts.append(__ty(ax, base + l.refv * gy[j] / dmax))
        var poly = pts.clone()
        poly.append(__tx(ax, gx[gx.len() - 1]))
        poly.append(__ty(ax, base))
        poly.append(__tx(ax, gx[0]))
        poly.append(__ty(ax, base))
        __sc_path(sc, poly, true, col, 0.8, -1, 0.0, clip)
        __sc_path(sc, pts, false, -1, 1.0, 0x262626, 0.8, clip)
        k = k - 1

def __draw_errbar_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """Points with capped error bars, joined by a line when asked.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    if l.opt and l.xs.len() > 1:
        var pts: list[float] = []
        for i in range(l.xs.len()):
            pts.append(__tx(ax, l.xs[i]))
            pts.append(__ty(ax, l.ys[i]))
        __sc_path(sc, pts, false, -1, 1.0, l.color, 1.5, clip)
    for i in range(l.xs.len()):
        var px = __tx(ax, l.xs[i])
        var er = 0.0
        if i < l.err.len():
            er = l.err[i]
        var y0 = __ty(ax, l.ys[i] - er)
        var y1 = __ty(ax, l.ys[i] + er)
        __sc_line(sc, px, y0, px, y1, l.color, 1.2, 0.0, clip)
        __sc_line(sc, px - 4.0, y0, px + 4.0, y0, l.color, 1.2, 0.0, clip)
        __sc_line(sc, px - 4.0, y1, px + 4.0, y1, l.color, 1.2, 0.0, clip)
        __sc_circle(sc, px, __ty(ax, l.ys[i]), 3.2, l.color, 1.0, clip)

def __band_pts(ax: Axes, xs: list[float], lo: list[float], hi: list[float]) -> list[float]:
    """A band's polygon: along the top, back along the bottom.

    ax: the axes.
    xs: the abscissas.
    lo, hi: the band's edges.
    returns: the polygon in pixels.
    """
    var pts: list[float] = []
    for i in range(xs.len()):
        pts.append(__tx(ax, xs[i]))
        pts.append(__ty(ax, hi[i]))
    var i = xs.len() - 1
    while i >= 0:
        pts.append(__tx(ax, xs[i]))
        pts.append(__ty(ax, lo[i]))
        i = i - 1
    return pts

def __draw_reg_layer(sc: var Scene, th: Theme, ax: Axes, l: Layer, base: float, clip: int):
    """A regression: points, the 95% band, the line, and r with its p in
    the top-left corner.

    sc: the scene.
    th: the theme.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    """
    for i in range(l.xs.len()):
        __sc_circle(sc, __tx(ax, l.xs[i]), __ty(ax, l.ys[i]), 2.6, l.color, 0.55, clip)
    if l.ky.len() != 3:
        return
    __sc_path(sc, __band_pts(ax, l.kx[0], l.ky[1], l.ky[2]), true, l.color, 0.2, -1, 0.0, clip)
    var pts: list[float] = []
    for j in range(l.kx[0].len()):
        pts.append(__tx(ax, l.kx[0][j]))
        pts.append(__ty(ax, l.ky[0][j]))
    __sc_path(sc, pts, false, -1, 1.0, __darker(l.color, 0.8), 1.8, clip)
    if l.opt:
        var txt = "R = " + __num(l.num[0], 2) + ", " + __p_text(l.num[1])
        __sc_text(
            sc,
            ax.gx + 0.7 * base,
            ax.gy + 1.4 * base,
            txt,
            0.85 * base,
            0,
            th.text,
            false,
            0.0,
        )

def __draw_roc_layer(sc: var Scene, ax: Axes, l: Layer, first: bool, clip: int):
    """A ROC curve (steps), the chance diagonal once, and the Youden
    point.

    sc: the scene.
    ax: the axes.
    l: the layer.
    first: the axes' first ROC layer (draws the diagonal).
    clip: the panel's clip.
    """
    if first:
        __sc_line(
            sc,
            __tx(ax, 0.0),
            __ty(ax, 0.0),
            __tx(ax, 1.0),
            __ty(ax, 1.0),
            0x9E9E9E,
            0.9,
            4.0,
            clip,
        )
    var pts: list[float] = []
    for i in range(l.xs.len()):
        pts.append(__tx(ax, l.xs[i]))
        pts.append(__ty(ax, l.ys[i]))
    __sc_path(sc, pts, false, -1, 1.0, l.color, 1.8, clip)
    if l.num.len() == 4:
        __sc_circle(sc, __tx(ax, l.num[1]), __ty(ax, l.num[2]), 4.0, 0xFFFFFF, 1.0, clip)
        __sc_circle(sc, __tx(ax, l.num[1]), __ty(ax, l.num[2]), 2.8, l.color, 1.0, clip)

def __forest_text(l: Layer, i: int) -> str:
    """A forest row's printed estimate and interval.

    l: the forest layer.
    i: the row.
    returns: "1.23 [0.98, 1.54]".
    """
    return __num(l.vals[i], 2) + " [" + __num(l.lo[i], 2) + ", " + __num(l.hi[i], 2) + "]"

def __draw_forest_layer(
    sc: var Scene,
    fnt: PFont,
    th: Theme,
    ax: Axes,
    l: Layer,
    base: float,
    clip: int,
):
    """A forest plot: the reference line, each study's interval and
    weighted square, the pooled diamond, the numbers on the right.

    sc: the scene.
    fnt: the font.
    th: the theme.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    """
    var n = l.names.len()
    var rx = __tx(ax, l.refv)
    __sc_line(sc, rx, ax.gy, rx, ax.gy + ax.gh, 0x7F7F7F, 0.9, 4.0, clip)
    var wmax = 0.0
    for i in range(l.wts.len()):
        if not (l.opt and i == n - 1):
            wmax = __maxf(wmax, l.wts[i])
    var step = ax.gh / (ax.ymax - ax.ymin)
    var tx = ax.gx + ax.gw + 0.9 * base
    var ts = 0.8 * base
    __sc_text(sc, tx, ax.gy - 0.35 * base, l.label, ts, 0, th.text, true, 0.0)
    for i in range(n):
        var y = __ty(ax, float(n - 1 - i))
        var pooled = l.opt and i == n - 1
        var x0 = __tx(ax, l.lo[i])
        var x1 = __tx(ax, l.hi[i])
        var xm = __tx(ax, l.vals[i])
        var col = l.color
        if pooled:
            var h = __minf(0.3 * step, 0.7 * base)
            __sc_path(
                sc,
                [x0, y, xm, y - h, x1, y, xm, y + h],
                true,
                __darker(col, 0.8),
                1.0,
                -1,
                0.0,
                clip,
            )
            __sc_line(
                sc,
                ax.gx,
                y - 0.5 * step,
                ax.gx + ax.gw,
                y - 0.5 * step,
                0xBDBDBD,
                0.8,
                0.0,
                -1,
            )
        else:
            __sc_line(sc, x0, y, x1, y, 0x333333, 1.2, 0.0, clip)
            var s = 0.35 * __minf(step, 1.6 * base)
            if wmax > 0.0 and i < l.wts.len():
                s = s * sqrt(l.wts[i] / wmax)
            s = __maxf(s, 2.5)
            __sc_rect(sc, xm - s, y - s, 2.0 * s, 2.0 * s, col, 1.0, -1, 0.0, clip)
        __sc_text(sc, tx, y + 0.358 * ts, __forest_text(l, i), ts, 0, th.text, pooled, 0.0)

def __draw_manhattan_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """A Manhattan plot's points, alternating colors by chromosome.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    """
    if l.kx.len() == 0:
        return
    for i in range(l.ys.len()):
        var col = l.pal[l.ci[i] % l.pal.len()]
        __sc_circle(sc, __tx(ax, l.kx[0][i]), __ty(ax, l.ys[i]), l.size, col, 1.0, clip)

def __draw_qq_layer(sc: var Scene, th: Theme, ax: Axes, l: Layer, base: float, clip: int):
    """A QQ plot: the null's 95% band, the identity line, the points,
    lambda in the corner.

    sc: the scene.
    th: the theme.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    """
    if l.ky.len() == 2 and l.kx[0].len() > 1:
        __sc_path(
            sc,
            __band_pts(ax, l.kx[0], l.ky[0], l.ky[1]),
            true,
            0x9E9E9E,
            0.25,
            -1,
            0.0,
            clip,
        )
    var top = 0.0
    if l.xs.len() > 0:
        top = l.xs[0]
    __sc_line(
        sc,
        __tx(ax, 0.0),
        __ty(ax, 0.0),
        __tx(ax, top),
        __ty(ax, top),
        0xC0392B,
        1.2,
        0.0,
        clip,
    )
    for i in range(l.xs.len()):
        __sc_circle(sc, __tx(ax, l.xs[i]), __ty(ax, l.ys[i]), l.size, l.color, 1.0, clip)
    if l.num.len() > 0:
        __sc_text(
            sc,
            ax.gx + 0.7 * base,
            ax.gy + 1.4 * base,
            "λ = " + __fmtf(l.num[0], 3),
            0.85 * base,
            0,
            th.text,
            false,
            0.0,
        )

def __dot_rmax(base: float) -> float:
    """A dot plot's largest radius (a size of 1), shared with its legend.

    base: the base font size.
    returns: the radius in pixels.
    """
    return 0.75 * base

def __draw_dot_layer(sc: var Scene, ax: Axes, l: Layer, base: float, clip: int) throws ValueError:
    """A dot plot: per cell a dot, area by size, color by value.

    sc: the scene.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    throws ValueError: bad cmap.
    """
    var lut = colormap(l.cmap)
    var rmax = __dot_rmax(base)
    var nr = l.names.len()
    for r in range(nr):
        for c in range(l.cnames.len()):
            var sz = __clampf(l.matrix[r][c], 0.0, 1.0)
            if sz <= 0.0:
                continue
            var t = (l.cmat[r][c] - l.vmin) / (l.vmax - l.vmin)
            __sc_circle(
                sc,
                __tx(ax, float(c)),
                __ty(ax, float(nr - 1 - r)),
                rmax * sqrt(sz),
                __cmap_color(lut, t),
                1.0,
                clip,
            )

def __alluvial_height(l: Layer) -> float:
    """An alluvial diagram's tallest stage: its strata plus gaps.

    l: the layer.
    returns: the height in frequency units.
    """
    var total = 0.0
    for f in l.vals:
        total = total + f
    var gap = total * 0.035
    var best = 0
    for s in range(l.cnames.len()):
        var seen: set[str] = set()
        var k = 0
        for r in l.strs:
            if s < r.len() and not seen.contains(r[s]):
                seen.add(r[s])
                k = k + 1
        if k > best:
            best = k
    return total + gap * float(best - 1)

def __draw_alluvial_layer(sc: var Scene, th: Theme, ax: Axes, l: Layer, base: float, clip: int):
    """An alluvial diagram: per stage its strata stacked top down in
    first-seen order (centered on the tallest stage), each alluvium a
    slice of its stratum ordered by its next stratum, ribbons as cubic
    curves between stages, boxes labeled.

    sc: the scene.
    th: the theme.
    ax: the axes.
    l: the layer.
    base: the base font size.
    clip: the panel's clip.
    """
    var ns = l.cnames.len()
    var na = l.strs.len()
    if ns == 0 or na == 0:
        return
    var total = 0.0
    for f in l.vals:
        total = total + f
    var gap = total * 0.035
    var height = __alluvial_height(l)
    # strata per stage, their tops
    var snames: list[list[str]] = []
    var stop: list[list[float]] = []
    var ssize: list[list[float]] = []
    for s in range(ns):
        var names: list[str] = []
        var sizes: list[float] = []
        var idx: dict[str, int] = {}
        for a in range(na):
            var v = l.strs[a][s]
            if not idx.contains(v):
                idx[v] = names.len()
                names.append(v)
                sizes.append(0.0)
            sizes[idx[v]] = sizes[idx[v]] + l.vals[a]
        var h = gap * float(names.len() - 1)
        for z in sizes:
            h = h + z
        var y = height - (height - h) / 2.0
        var tops: list[float] = []
        for k in range(names.len()):
            tops.append(y)
            y = y - sizes[k] - gap
        snames.append(names)
        stop.append(tops)
        ssize.append(sizes)
    # each alluvium's slice top at each stage
    var slice: list[list[float]] = []
    for a in range(na):
        var row: list[float] = []
        for s in range(ns):
            row.append(0.0)
        slice.append(row)
    for s in range(ns):
        var nxt = s + 1
        if nxt >= ns:
            nxt = s - 1
        if nxt < 0:
            nxt = s
        var key: list[float] = []
        for a in range(na):
            var ks = 0
            var kn = 0
            var k0 = 0
            for k in range(snames[s].len()):
                if snames[s][k] == l.strs[a][s]:
                    ks = k
            for k in range(snames[nxt].len()):
                if snames[nxt][k] == l.strs[a][nxt]:
                    kn = k
            for k in range(snames[0].len()):
                if snames[0][k] == l.strs[a][0]:
                    k0 = k
            key.append(float(ks) * 1e8 + float(kn) * 1e5 + float(k0) * 1e2 + float(a) * 1e-3)
        var order = __argsort(key)
        var fill: list[float] = []
        for k in range(snames[s].len()):
            fill.append(stop[s][k])
        for a in order:
            for k in range(snames[s].len()):
                if snames[s][k] == l.strs[a][s]:
                    slice[a][s] = fill[k]
                    fill[k] = fill[k] - l.vals[a]
    var w = 1.0 / 6.0
    # ribbons
    for s in range(ns - 1):
        for a in range(na):
            var col = __gcolor(l, l.strs[a][0])
            var x0 = __tx(ax, float(s) + w)
            var x1 = __tx(ax, float(s + 1) - w)
            var t0 = __ty(ax, slice[a][s])
            var b0 = __ty(ax, slice[a][s] - l.vals[a])
            var t1 = __ty(ax, slice[a][s + 1])
            var b1 = __ty(ax, slice[a][s + 1] - l.vals[a])
            var pts: list[float] = []
            var m = 32
            for j in range(m + 1):
                var u = float(j) / float(m)
                var e = u * u * (3.0 - 2.0 * u)
                pts.append(x0 + (x1 - x0) * u)
                pts.append(t0 + (t1 - t0) * e)
            for j in range(m + 1):
                var u = 1.0 - float(j) / float(m)
                var e = u * u * (3.0 - 2.0 * u)
                pts.append(x0 + (x1 - x0) * u)
                pts.append(b0 + (b1 - b0) * e)
            __sc_path(sc, pts, true, col, 0.55, -1, 0.0, clip)
    # strata boxes and labels
    var ts = 0.75 * base
    for s in range(ns):
        for k in range(snames[s].len()):
            var x0 = __tx(ax, float(s) - w)
            var x1 = __tx(ax, float(s) + w)
            var y0 = __ty(ax, stop[s][k])
            var y1 = __ty(ax, stop[s][k] - ssize[s][k])
            __sc_rect(sc, x0, y0, x1 - x0, y1 - y0, 0xFAFAFA, 1.0, 0x4D4D4D, 0.9, clip)
            if y1 - y0 >= 1.2 * ts:
                __sc_text(
                    sc,
                    (x0 + x1) / 2.0,
                    (y0 + y1) / 2.0 + 0.358 * ts,
                    snames[s][k],
                    ts,
                    1,
                    th.text,
                    false,
                    0.0,
                )

def __draw_hex_layer(sc: var Scene, ax: Axes, l: Layer, clip: int) throws ValueError:
    """A hexbin: each occupied hexagon filled by its count's color.

    sc: the scene.
    ax: the axes.
    l: the layer.
    clip: the panel's clip.
    throws ValueError: bad cmap.
    """
    if l.num.len() < 3:
        return
    var lut = colormap(l.cmap)
    var r = l.num[1]
    for h in range(l.hx.len() / 3):
        var u = l.hx[3 * h]
        var v = l.hx[3 * h + 1]
        var t = l.hx[3 * h + 2] / l.vmax
        var cx = ax.gx + u * ax.gw
        var cy = ax.gy + ax.gh - v * ax.gh
        var rp = r * ax.gw * 1.01
        var pts: list[float] = []
        for k in range(6):
            var a = pi / 6.0 + pi / 3.0 * float(k)
            pts.append(cx + rp * cos(a))
            pts.append(cy + rp * sin(a))
        __sc_path(sc, pts, true, __cmap_color(lut, t), 1.0, -1, 0.0, clip)

def __draw_dendro(
    sc: var Scene,
    seg: list[float],
    n: int,
    x0: float,
    y0: float,
    w: float,
    h: float,
    rows: bool,
):
    """A dendrogram in a box: leaves along one side at the cells'
    centers, the root at the far side.

    sc: the scene.
    seg: the segments from __dendro.
    n: the leaf count.
    x0, y0, w, h: the box.
    rows: leaves on the box's right edge, one per row (else on its
        bottom edge, one per column).
    """
    for k in range(seg.len() / 5):
        var pa = seg[5 * k]
        var ha = seg[5 * k + 1]
        var pb = seg[5 * k + 2]
        var hb = seg[5 * k + 3]
        var hm = seg[5 * k + 4]
        var pts: list[float] = []
        if rows:
            var ya = y0 + (pa + 0.5) * h / float(n)
            var yb = y0 + (pb + 0.5) * h / float(n)
            pts = [
                x0 + w * (1.0 - ha),
                ya,
                x0 + w * (1.0 - hm),
                ya,
                x0 + w * (1.0 - hm),
                yb,
                x0 + w * (1.0 - hb),
                yb,
            ]
        else:
            var xa = x0 + (pa + 0.5) * w / float(n)
            var xb = x0 + (pb + 0.5) * w / float(n)
            pts = [
                xa,
                y0 + h * (1.0 - ha),
                xa,
                y0 + h * (1.0 - hm),
                xb,
                y0 + h * (1.0 - hm),
                xb,
                y0 + h * (1.0 - hb),
            ]
        __sc_path(sc, pts, false, -1, 1.0, 0x595959, 0.8, -1)

def __draw_tree_layer(sc: var Scene, fnt: PFont, th: Theme, ax: Axes, l: Layer, base: float):
    """A tree: circular (ggtree layout = "circular": tips around the
    circle, arcs at the inner nodes' radii, labels along the radius) or
    rectangular (tips down the panel); tip points colored by group and
    sized by value.

    sc: the scene.
    fnt: the font.
    th: the theme.
    ax: the axes.
    l: the tree layer.
    base: the base font size.
    """
    var t = l.trees[0]
    var lay = __tree_layout(t)
    var pos = lay[0]
    var dep = lay[1]
    var tips = __tree_tips(t)
    var nt = tips.len()
    if nt == 0:
        return
    var dmax = 0.0
    for d in dep:
        dmax = __maxf(dmax, d)
    if dmax <= 0.0:
        dmax = 1.0
    var ls = 0.7 * base
    var lw = 0.0
    for v in tips:
        lw = __maxf(lw, __text_w(fnt, t.names[v], ls, false))
    var col_of: dict[str, int] = {}
    for k in range(l.gnames.len()):
        col_of[l.gnames[k]] = l.gcolors[k]
    var smax = 0.0
    for z in l.vals:
        smax = __maxf(smax, z)
    var edge = 0x4D4D4D
    if l.position == "circular":
        var cx = ax.gx + ax.gw / 2.0
        var cy = ax.gy + ax.gh / 2.0
        var R = __minf(ax.gw, ax.gh) / 2.0 - lw - 1.2 * base
        R = __maxf(R, 20.0)
        var span = 2.0 * pi * float(nt) / float(nt + 1)
        for v in range(t.names.len()):
            var a = -pi / 2.0 + span * pos[v] / float(__maxi(nt - 1, 1))
            var r = R * dep[v] / dmax
            if v != t.root:
                var pr = R * dep[t.parent[v]] / dmax
                __sc_line(
                    sc,
                    cx + pr * cos(a),
                    cy + pr * sin(a),
                    cx + r * cos(a),
                    cy + r * sin(a),
                    edge,
                    0.9,
                    0.0,
                    -1,
                )
            if t.kids[v].len() > 1:
                var a0 = -pi / 2.0 + span * pos[t.kids[v][0]] / float(__maxi(nt - 1, 1))
                var a1 = (
                    -pi / 2.0
                    + span * pos[t.kids[v][t.kids[v].len() - 1]] / float(__maxi(nt - 1, 1))
                )
                var m = int(ceil((a1 - a0) * r / 2.0)) + 2
                var pts: list[float] = []
                for k in range(m + 1):
                    var aa = a0 + (a1 - a0) * float(k) / float(m)
                    pts.append(cx + r * cos(aa))
                    pts.append(cy + r * sin(aa))
                __sc_path(sc, pts, false, -1, 1.0, edge, 0.9, -1)
        for k in range(nt):
            var v = tips[k]
            var a = -pi / 2.0 + span * pos[v] / float(__maxi(nt - 1, 1))
            var r = R * dep[v] / dmax
            if k < l.groups.len():
                var rad = 2.6
                if k < l.vals.len() and smax > 0.0:
                    rad = 1.5 + 4.5 * sqrt(l.vals[k] / smax)
                __sc_circle(sc, cx + r * cos(a), cy + r * sin(a), rad, col_of[l.groups[k]], 0.9, -1)
            if r < R - 1.0:
                __sc_line(
                    sc,
                    cx + r * cos(a),
                    cy + r * sin(a),
                    cx + R * cos(a),
                    cy + R * sin(a),
                    0xBDBDBD,
                    0.6,
                    2.0,
                    -1,
                )
            var deg = a * 180.0 / pi
            var lr = R + 0.6 * base
            var lx = cx + lr * cos(a)
            var ly = cy + lr * sin(a)
            if cos(a) >= 0.0:
                __sc_text(
                    sc,
                    lx + 0.3 * ls * sin(a),
                    ly - 0.3 * ls * cos(a),
                    t.names[v],
                    ls,
                    0,
                    th.text,
                    false,
                    deg,
                )
            else:
                __sc_text(
                    sc,
                    lx - 0.3 * ls * sin(a),
                    ly + 0.3 * ls * cos(a),
                    t.names[v],
                    ls,
                    2,
                    th.text,
                    false,
                    deg + 180.0,
                )
        return
    # rectangular: depth across, tips down
    var x0 = ax.gx + 0.5 * base
    var W = ax.gw - lw - 1.5 * base
    var step = ax.gh / float(nt)
    for v in range(t.names.len()):
        var y = ax.gy + (pos[v] + 0.5) * step
        var x = x0 + W * dep[v] / dmax
        if v != t.root:
            var px = x0 + W * dep[t.parent[v]] / dmax
            __sc_line(sc, px, y, x, y, edge, 0.9, 0.0, -1)
        if t.kids[v].len() > 1:
            var y0 = ax.gy + (pos[t.kids[v][0]] + 0.5) * step
            var y1 = ax.gy + (pos[t.kids[v][t.kids[v].len() - 1]] + 0.5) * step
            __sc_line(sc, x, y0, x, y1, edge, 0.9, 0.0, -1)
    for k in range(nt):
        var v = tips[k]
        var y = ax.gy + (pos[v] + 0.5) * step
        var x = x0 + W * dep[v] / dmax
        if k < l.groups.len():
            var rad = 2.6
            if k < l.vals.len() and smax > 0.0:
                rad = 1.5 + 4.5 * sqrt(l.vals[k] / smax)
            __sc_circle(sc, x, y, rad, col_of[l.groups[k]], 0.9, -1)
        __sc_text(sc, x + 0.6 * base, y + 0.358 * ls, t.names[v], ls, 0, th.text, false, 0.0)

def __maxi(a: int, b: int) -> int:
    """The larger of two ints.

    a, b: the ints.
    returns: the larger.
    """
    if a > b:
        return a
    return b

# ---------------------------------------------------------------- UpSet

def __upset_data(l: Layer) -> list[list[float]]:
    """An UpSet plot's intersections: each element's set membership as a
    bit mask, the masks counted and sorted by size (ties by mask),
    largest first, at most l.bins of them; the set sizes.

    l: the upset layer (strs: the sets' elements).
    returns: [masks, counts, set sizes].
    """
    var member: dict[str, int] = {}
    var elems: list[str] = []
    for k in range(l.strs.len()):
        for e in l.strs[k]:
            if member.contains(e):
                member[e] = member[e] | (1 << k)
            else:
                member[e] = 1 << k
                elems.append(e)
    var counts: dict[int, int] = {}
    var masks: list[int] = []
    for e in elems:
        var m = member[e]
        if counts.contains(m):
            counts[m] = counts[m] + 1
        else:
            counts[m] = 1
            masks.append(m)
    var key: list[float] = []
    for m in masks:
        key.append(-float(counts[m]) * 1e6 + float(m))
    var o = __argsort(key)
    var om: list[float] = []
    var oc: list[float] = []
    for k in range(o.len()):
        if k >= l.bins:
            break
        om.append(float(masks[o[k]]))
        oc.append(float(counts[masks[o[k]]]))
    var ss: list[float] = []
    for s in l.strs:
        var seen: set[str] = set()
        for e in s:
            seen.add(e)
        ss.append(float(seen.len()))
    return [om, oc, ss]

def __draw_upset_layer(sc: var Scene, fnt: PFont, th: Theme, ax: Axes, l: Layer, base: float):
    """An UpSet plot (UpSetR): intersection sizes as bars on top, the
    membership matrix below (filled dots joined by a line), the set sizes
    as bars on the left.

    sc: the scene.
    fnt: the font.
    th: the theme.
    ax: the axes.
    l: the upset layer.
    base: the base font size.
    """
    var d = __upset_data(l)
    var masks = d[0]
    var counts = d[1]
    var sizes = d[2]
    var ni = masks.len()
    var ns = l.names.len()
    if ni == 0 or ns == 0:
        return
    var ts = 0.8 * base
    var nw = 0.0
    for s in l.names:
        nw = __maxf(nw, __text_w(fnt, s, ts, false))
    var row = __minf(1.6 * base, ax.gh * 0.4 / float(ns))
    var mat_h = row * float(ns)
    var left_w = __minf(ax.gw * 0.25, 9.0 * base)
    var mx0 = ax.gx + left_w + nw + 0.8 * base
    var mw = ax.gx + ax.gw - mx0
    var colw = mw / float(ni)
    var my0 = ax.gy + ax.gh - mat_h - 1.8 * base
    var bar_top = ax.gy + 0.5 * base
    var bar_h = my0 - 1.5 * base - bar_top
    var dark = 0x333333
    # intersection bars with their axis
    var cmax = 0.0
    for c in counts:
        cmax = __maxf(cmax, c)
    var tk = __ticks(0.0, cmax * 1.08, false, 4)
    for t in tk:
        var y = my0 - 1.5 * base - bar_h * t / (cmax * 1.08)
        if th.grid >= 0:
            __sc_line(sc, mx0, y, mx0 + mw, y, th.grid, 1.0, 0.0, -1)
        __sc_text(
            sc,
            mx0 - 0.3 * base,
            y + 0.358 * ts,
            __num(t, 0),
            ts,
            2,
            th.tick_text,
            false,
            0.0,
        )
    __sc_text(
        sc,
        mx0 - 2.6 * base,
        bar_top + bar_h / 2.0,
        "intersection size",
        base * 0.9,
        1,
        th.text,
        false,
        -90.0,
    )
    for i in range(ni):
        var x = mx0 + (float(i) + 0.5) * colw
        var h = bar_h * counts[i] / (cmax * 1.08)
        var y = my0 - 1.5 * base
        __sc_rect(sc, x - 0.35 * colw, y - h, 0.7 * colw, h, dark, 1.0, -1, 0.0, -1)
        __sc_text(
            sc,
            x,
            y - h - 0.25 * base,
            __num(counts[i], 0),
            0.65 * base,
            1,
            th.tick_text,
            false,
            0.0,
        )
    # matrix: stripes, dots, connectors
    for k in range(ns):
        var y = my0 + (float(k) + 0.5) * row
        if k % 2 == 0:
            __sc_rect(sc, ax.gx, y - row / 2.0, ax.gw, row, 0xF2F2F2, 1.0, -1, 0.0, -1)
        __sc_text(sc, mx0 - 0.4 * base, y + 0.358 * ts, l.names[k], ts, 2, th.text, false, 0.0)
    var r = __minf(0.32 * row, 0.4 * colw)
    for i in range(ni):
        var x = mx0 + (float(i) + 0.5) * colw
        var m = int(masks[i])
        var lo = -1
        var hi = -1
        for k in range(ns):
            var y = my0 + (float(k) + 0.5) * row
            if (m >> k) & 1 == 1:
                if lo < 0:
                    lo = k
                hi = k
                __sc_circle(sc, x, y, r, dark, 1.0, -1)
            else:
                __sc_circle(sc, x, y, r, 0xD9D9D9, 1.0, -1)
        if hi > lo:
            __sc_line(
                sc,
                x,
                my0 + (float(lo) + 0.5) * row,
                x,
                my0 + (float(hi) + 0.5) * row,
                dark,
                2.0,
                0.0,
                -1,
            )
    # set sizes, bars growing leftward
    var smax = 0.0
    for z in sizes:
        smax = __maxf(smax, z)
    var sx1 = ax.gx + left_w
    for k in range(ns):
        var y = my0 + (float(k) + 0.5) * row
        var w = (left_w - 2.5 * base) * sizes[k] / smax
        var col = l.gcolors[k % l.gcolors.len()]
        __sc_rect(sc, sx1 - w, y - 0.32 * row, w, 0.64 * row, col, 1.0, -1, 0.0, -1)
        __sc_text(
            sc,
            sx1 - w - 0.25 * base,
            y + 0.358 * 0.65 * base,
            __num(sizes[k], 0),
            0.65 * base,
            2,
            th.tick_text,
            false,
            0.0,
        )
    __sc_text(
        sc,
        sx1 - (left_w - 2.5 * base) / 2.0,
        my0 + mat_h + 1.3 * base,
        "set size",
        0.9 * base,
        1,
        th.text,
        false,
        0.0,
    )

# ---------------------------------------------------------------- Venn

def __lens_area(r1: float, r2: float, d: float) -> float:
    """The area shared by two circles.

    r1, r2: the radii.
    d: the centers' distance.
    returns: the overlap's area.
    """
    if d >= r1 + r2:
        return 0.0
    if d <= __absf(r1 - r2):
        var r = __minf(r1, r2)
        return pi * r * r
    var a = r1 * r1 * acos((d * d + r1 * r1 - r2 * r2) / (2.0 * d * r1))
    var b = r2 * r2 * acos((d * d + r2 * r2 - r1 * r1) / (2.0 * d * r2))
    var c = 0.5 * sqrt((-d + r1 + r2) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2))
    return a + b - c

def __lens_dist(r1: float, r2: float, area: float) -> float:
    """The centers' distance giving two circles an overlap (bisection).

    r1, r2: the radii.
    area: the wanted overlap's area.
    returns: the distance.
    """
    var lo = __absf(r1 - r2)
    var hi = r1 + r2
    if area <= 0.0:
        return hi * 1.05
    for i in range(100):
        var mid = 0.5 * (lo + hi)
        if __lens_area(r1, r2, mid) > area:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)

def __draw_venn_layer(sc: var Scene, fnt: PFont, th: Theme, ax: Axes, l: Layer, base: float):
    """A Venn diagram of two or three sets (VennDiagram, eulerr):
    circles with areas proportional to the set sizes and pairwise
    overlaps proportional to the shared counts (exact for two sets; for
    three, the third circle placed from its two pairwise distances), each
    region's count printed at its centroid.

    sc: the scene.
    fnt: the font.
    th: the theme.
    ax: the axes.
    l: the venn layer.
    base: the base font size.
    """
    var ns = l.strs.len()
    if ns < 2 or ns > 3:
        return
    var sets: list[set[str]] = []
    var all: list[str] = []
    var seen: set[str] = set()
    for k in range(ns):
        var s: set[str] = set()
        for e in l.strs[k]:
            s.add(e)
            if not seen.contains(e):
                seen.add(e)
                all.append(e)
        sets.append(s)
    # region counts by membership mask
    var reg: list[int] = []
    for m in range(8):
        reg.append(0)
    for e in all:
        var m = 0
        for k in range(ns):
            if sets[k].contains(e):
                m = m | (1 << k)
        reg[m] = reg[m] + 1
    var size: list[float] = []
    for k in range(ns):
        size.append(float(sets[k].len()))
    var rad: list[float] = []
    for k in range(ns):
        rad.append(sqrt(__maxf(size[k], 1e-9) / pi))
    var inter = [0.0, 0.0, 0.0]
    for m in range(8):
        if m & 3 == 3:
            inter[0] = inter[0] + float(reg[m])
        if m & 5 == 5:
            inter[1] = inter[1] + float(reg[m])
        if m & 6 == 6:
            inter[2] = inter[2] + float(reg[m])
    var cx: list[float] = [0.0, __lens_dist(rad[0], rad[1], inter[0])]
    var cy: list[float] = [0.0, 0.0]
    if ns == 3:
        var dab = cx[1]
        var dac = __lens_dist(rad[0], rad[2], inter[1])
        var dbc = __lens_dist(rad[1], rad[2], inter[2])
        var x = (dac * dac - dbc * dbc + dab * dab) / (2.0 * dab)
        var y2 = dac * dac - x * x
        cx.append(x)
        cy.append(-sqrt(__maxf(y2, 0.0)))
    # fit into the panel
    var xlo = inf
    var xhi = -inf
    var ylo = inf
    var yhi = -inf
    for k in range(ns):
        xlo = __minf(xlo, cx[k] - rad[k])
        xhi = __maxf(xhi, cx[k] + rad[k])
        ylo = __minf(ylo, cy[k] - rad[k])
        yhi = __maxf(yhi, cy[k] + rad[k])
    var pad = 2.2 * base
    var sc_ = __minf((ax.gw - 2.0 * pad) / (xhi - xlo), (ax.gh - 2.0 * pad) / (yhi - ylo))
    var ox = ax.gx + (ax.gw - (xhi - xlo) * sc_) / 2.0 - xlo * sc_
    var oy = ax.gy + (ax.gh - (yhi - ylo) * sc_) / 2.0 - ylo * sc_
    for k in range(ns):
        var col = l.gcolors[k % l.gcolors.len()]
        var pts = __circle_pts(ox + cx[k] * sc_, oy + cy[k] * sc_, rad[k] * sc_, false)
        __sc_path(sc, pts, true, col, 0.35, __darker(col, 0.75), 1.4, -1)
    # region centroids by sampling a grid
    var sx: list[float] = []
    var sy: list[float] = []
    var sn: list[float] = []
    for m in range(8):
        sx.append(0.0)
        sy.append(0.0)
        sn.append(0.0)
    var g = 120
    for i in range(g):
        for j in range(g):
            var x = xlo + (xhi - xlo) * (float(i) + 0.5) / float(g)
            var y = ylo + (yhi - ylo) * (float(j) + 0.5) / float(g)
            var m = 0
            for k in range(ns):
                if (x - cx[k]) * (x - cx[k]) + (y - cy[k]) * (y - cy[k]) <= rad[k] * rad[k]:
                    m = m | (1 << k)
            if m > 0:
                sx[m] = sx[m] + x
                sy[m] = sy[m] + y
                sn[m] = sn[m] + 1.0
    for m in range(1, 8):
        if reg[m] == 0 or sn[m] == 0.0:
            continue
        var px = ox + sx[m] / sn[m] * sc_
        var py = oy + sy[m] / sn[m] * sc_
        __sc_text(sc, px, py + 0.358 * base, str(reg[m]), base, 1, th.text, true, 0.0)
    for k in range(ns):
        var ang = atan2(cy[k] - (cy[0] + cy[1]) / 2.0, cx[k] - (cx[0] + cx[ns - 1]) / 2.0)
        if ns == 2:
            ang = pi
            if k == 1:
                ang = 0.0
        var lx = ox + (cx[k] + (rad[k] + 0.0) * cos(ang)) * sc_
        var ly = oy + (cy[k] + rad[k] * sin(ang)) * sc_
        var anchor = 1
        var dx = 0.0
        var dy = 0.0
        if cos(ang) > 0.3:
            anchor = 0
            dx = 0.4 * base
        elif cos(ang) < -0.3:
            anchor = 2
            dx = -0.4 * base
        if sin(ang) < -0.5:
            dy = -0.5 * base
        elif sin(ang) > 0.5:
            dy = 1.2 * base
        __sc_text(
            sc,
            lx + dx,
            ly + dy,
            l.names[k] + " (" + str(int(size[k])) + ")",
            base,
            anchor,
            __darker(l.gcolors[k % l.gcolors.len()], 0.7),
            true,
            0.0,
        )

# ---------------------------------------------------------------- swimmer

def __draw_swimmer_layer(sc: var Scene, ax: Axes, l: Layer, clip: int):
    """A swimmer plot: one lane per patient (longest on top), colored by
    arm, an arrow when ongoing, event markers on the lanes.

    sc: the scene.
    ax: the axes.
    l: the swimmer layer.
    clip: the panel's clip.
    """
    var yi: dict[str, int] = {}
    for i in range(ax.ycats.len()):
        yi[ax.ycats[i]] = i
    var step = ax.gh / (ax.ymax - ax.ymin)
    var hh = __minf(0.32 * step, 9.0)
    for i in range(l.cats.len()):
        var y = __ty(ax, float(yi[l.cats[i]]))
        var x0 = __tx(ax, 0.0)
        var x1 = __tx(ax, l.xs[i])
        var col = l.color
        if l.groups.len() > i:
            col = __gcolor(l, l.groups[i])
        __sc_rect(sc, x0, y - hh, x1 - x0, 2.0 * hh, col, 0.85, -1, 0.0, clip)
        if l.err.len() > i and l.err[i] > 0.0:
            var a = 1.6 * hh
            __sc_path(
                sc,
                [x1 + 2.0, y - a, x1 + 2.0 + 1.4 * a, y, x1 + 2.0, y + a],
                true,
                0x333333,
                1.0,
                -1,
                0.0,
                clip,
            )
    for e in range(l.lo.len()):
        var id = l.names[e]
        if not yi.contains(id):
            continue
        var y = __ty(ax, float(yi[id]))
        var x = __tx(ax, l.lo[e])
        var kind = l.strs[0][e]
        var k = 0
        for j in range(l.cnames.len()):
            if l.cnames[j] == kind:
                k = j
        __marker(sc, x, y, 0.9 * hh + 1.5, k, __swim_color(l, k), clip)

def __swim_color(l: Layer, k: int) -> int:
    """A swimmer event kind's color.

    l: the swimmer layer.
    k: the kind's index.
    returns: its color (a dark qualitative set by default).
    """
    if l.ecol.len() > 0:
        return l.ecol[k % l.ecol.len()]
    var dflt = [0x1B9E77, 0x2E5A88, 0xC0392B, 0x7570B3, 0xE6AB02]
    return dflt[k % dflt.len()]

def __marker(sc: var Scene, x: float, y: float, r: float, shape: int, col: int, clip: int):
    """A filled marker shape with a white rim.

    sc: the scene.
    x, y: the center.
    r: the size.
    shape: 0 circle, 1 triangle, 2 square, 3 diamond, 4 inverted
        triangle (cycling).
    col: the color.
    clip: the clip (-1: none).
    """
    var s = shape % 5
    var pts: list[float] = []
    if s == 0:
        __sc_circle(sc, x, y, r + 1.0, 0xFFFFFF, 1.0, clip)
        __sc_circle(sc, x, y, r, col, 1.0, clip)
        return
    if s == 1:
        pts = [x, y - r * 1.15, x + r, y + r * 0.75, x - r, y + r * 0.75]
    elif s == 2:
        pts = [
            x - r * 0.85,
            y - r * 0.85,
            x + r * 0.85,
            y - r * 0.85,
            x + r * 0.85,
            y + r * 0.85,
            x - r * 0.85,
            y + r * 0.85,
        ]
    elif s == 3:
        pts = [x, y - r * 1.2, x + r, y, x, y + r * 1.2, x - r, y]
    else:
        pts = [x, y + r * 1.15, x + r, y - r * 0.75, x - r, y - r * 0.75]
    __sc_path(sc, pts, true, col, 1.0, 0xFFFFFF, 1.0, clip)

def __pct_labels(ticks: list[float]) -> list[str]:
    """Tick labels in percent (a fill-stacked bar chart's y axis).

    ticks: the ticks (fractions).
    returns: "0%", "25%", ...
    """
    var out: list[str] = []
    for t in ticks:
        out.append(__fmtf(t * 100.0, 0) + "%")
    return out

class Cell:
    """Where an axes is drawn.

    x, y, w, h: its grid cell; for a facet panel, the panel itself.
    facet: a facet panel: no margins, the figure draws its titles, axis
        labels and legend.
    xlab, ylab: label the x / y axis (false: neither ticks nor labels).
    """
    x: float
    y: float
    w: float
    h: float
    facet: bool = false
    xlab: bool = true
    ylab: bool = true

class Kinds:
    """The layers that shape their axes' layout, by index (-1: none).

    heat: a heatmap.
    radar: a layer drawn without axes (radar, tree, UpSet, Venn).
    km: a survival plot.
    forest: a forest plot.
    """
    heat: int = (-1)
    radar: int = (-1)
    km: int = (-1)
    forest: int = (-1)

def __kinds(ax: Axes) -> Kinds:
    """The layers that shape an axes' layout.

    ax: the axes.
    returns: their indices.
    """
    var k = Kinds()
    for li in range(ax.layers.len()):
        match ax.layers[li].kind:
            case "heat":
                k.heat = li
            case "radar":
                k.radar = li
            case "tree":
                k.radar = li
            case "upset":
                k.radar = li
            case "venn":
                k.radar = li
            case "km":
                k.km = li
            case "forest":
                k.forest = li
            case _:
                pass
    return k

def __side_room(fnt: PFont, ax: Axes, k: Kinds, base: float) -> list[float]:
    """The room an axes needs around its panel for a heatmap's
    dendrograms and a forest plot's numbers.

    fnt: the font.
    ax: the axes.
    k: its layout's layers.
    base: the base font size.
    returns: [left, top, right].
    """
    var out = [0.0, 0.0, 0.0]
    if k.heat >= 0:
        if ax.layers[k.heat].tree_r and ax.layers[k.heat].dend_r.len() > 0:
            out[0] = 3.5 * base
        if ax.layers[k.heat].tree_c and ax.layers[k.heat].dend_c.len() > 0:
            out[1] = 3.0 * base
    if k.forest >= 0:
        var ts = 0.8 * base
        var fl = ax.layers[k.forest]
        var fw = __text_w(fnt, fl.label, ts, true)
        for i in range(fl.names.len()):
            fw = __maxf(fw, __text_w(fnt, __forest_text(fl, i), ts, true))
        out[2] = fw + 0.9 * base
    return out

def __axes_slow(
    sc: var Scene,
    fnt: PFont,
    th: Theme,
    base: float,
    ax: var Axes,
    cell: Cell,
) throws ValueError:
    """Lay out and draw one axes in its grid cell: margins from the
    measured texts, then the panel, grid, layers, frame, ticks, labels,
    titles, legend and risk table.

    sc: the scene.
    fnt: the font.
    th: the theme.
    base: the base font size.
    ax: the axes (its panel rectangle is set).
    cell: where it goes.
    throws ValueError: bad colormap, or bad ticks.
    """
    var cx = cell.x
    var cy = cell.y
    var cw = cell.w
    var ch = cell.h
    var ts = 0.8 * base
    var tl = 0.3 * base
    if th.ticks < 0:
        tl = 0.0
    var gap = 0.25 * base
    var m = 0.7 * base
    var kd = __kinds(ax)
    var heat = kd.heat
    var radar = kd.radar
    var km = kd.km
    var forest = kd.forest
    var tk = __axis_ticks(ax, heat)
    var xlog = ax.xscale == "log"
    if cell.facet and not tk.xcustom and tk.xt.len() > 0:
        __fit_ticks(fnt, tk, ax.xmin, ax.xmax, xlog, ts, cw)
    var xcustom = tk.xcustom
    var ycustom = tk.ycustom
    var xt = tk.xt.clone()
    var xl = tk.xl.clone()
    var yt = tk.yt.clone()
    var yl = tk.yl.clone()
    var axes_on = radar < 0
    var blocks = __legend_blocks(ax)
    var leg = __legend_wanted(ax.legend, __grouped(ax), blocks)
    var lsz = __legend_size(fnt, blocks, base)
    var side = __side_room(fnt, ax, kd, base)
    var dend_w = side[0]
    var dend_h = side[1]
    var top = m + dend_h
    if ax.title != "":
        top = top + 1.25 * base
    if ax.subtitle != "":
        top = top + 1.05 * base
    if ax.title != "" or ax.subtitle != "":
        top = top + 0.6 * base
    if forest >= 0 and ax.title == "" and ax.subtitle == "":
        top = top + 1.2 * base
    var right = m
    var inside = ax.legend != "right" and ax.legend != "auto"
    if leg and not inside:
        right = right + lsz[0] + 0.9 * base
    if forest >= 0:
        right = right + side[2]
    var left = m
    var bottom = m
    # x labels: 0 level, 1 vertical (dense heatmaps), 2 diagonal, 3 at
    # the angle set
    var rot_x = 0
    var xh = 0.0
    var risk_rows = 0
    if km >= 0 and ax.layers[km].risk_table and not cell.facet:
        risk_rows = ax.layers[km].kgnames.len()
    var yw = 0.0
    if cell.facet:
        left = 0.0
        top = 0.0
        right = 0.0
        bottom = 0.0
        if axes_on and cell.ylab:
            yw = __widest(fnt, yl, ts)
        var xlay = __xlab_layout(fnt, ax, tk, heat, cw, ts)
        rot_x = int(xlay[0])
        xh = xlay[1]
    elif axes_on:
        yw = __widest(fnt, yl, ts)
        left = left + yw + gap + tl + dend_w
        if ax.ylabel != "":
            left = left + base + 0.45 * base
        var xlay = __xlab_layout(fnt, ax, tk, heat, cw - left - right, ts)
        rot_x = int(xlay[0])
        xh = xlay[1]
        bottom = bottom + xh + gap + tl
        if ax.xlabel != "":
            bottom = bottom + base + 0.35 * base
        if risk_rows > 0:
            bottom = bottom + 1.2 * base + 0.95 * base + float(risk_rows) * 1.45 * ts
            var nw = 0.0
            for s in ax.layers[km].kgnames:
                nw = __maxf(nw, __text_w(fnt, s, ts, true))
            var kw = __km_first_count_half(fnt, ax.layers[km], xt, ts)
            left = __maxf(left, m + nw + gap + tl + kw)
        if rot_x == 2 and not tk.xuser:
            left = __maxf(left, m + 0.72 * __text_w(fnt, xl[0], ts, false))
        if (tk.xuser or rot_x == 3) and xt.len() > 0:
            var room = __xlab_room(fnt, ax, tk, rot_x, ts, cw, left, right, 0.5 * m)
            left = room[0]
            right = room[1]
        if (not leg or inside) and forest < 0:
            if xl.len() > 0 and not xcustom:
                right = __maxf(right, m + 0.5 * __text_w(fnt, xl[xl.len() - 1], ts, false))
    ax.gx = cx + left
    ax.gy = cy + top
    ax.gw = __maxf(cw - left - right, 20.0)
    ax.gh = __maxf(ch - top - bottom, 20.0)
    var gx = ax.gx
    var gy = ax.gy
    var gw = ax.gw
    var gh = ax.gh
    var clip = __sc_clip(sc, gx, gy, gw, gh)
    # titles, left-aligned on the panel
    var ty = cy + m
    if ax.title != "":
        __sc_text(sc, gx, ty + 0.716 * 1.2 * base, ax.title, 1.2 * base, 0, th.text, true, 0.0)
        ty = ty + 1.25 * base
    if ax.subtitle != "":
        __sc_text(
            sc,
            gx,
            ty + 0.716 * 0.95 * base,
            ax.subtitle,
            0.95 * base,
            0,
            0x595959,
            false,
            0.0,
        )
    # panel and grid
    var xgrid = ax.xgrid and not ax.xhide
    var ygrid = ax.ygrid and not ax.yhide
    if axes_on and heat < 0:
        if th.panel_bg != th.bg:
            __sc_rect(sc, gx, gy, gw, gh, th.panel_bg, 1.0, -1, 0.0, -1)
        if th.grid_minor >= 0:
            if xgrid and not xcustom:
                for t in __minor(xt, ax.xmin, ax.xmax):
                    var px = gx + (t - ax.xmin) / (ax.xmax - ax.xmin) * gw
                    __sc_line(sc, px, gy, px, gy + gh, th.grid_minor, 0.5, 0.0, -1)
            if ygrid and not ycustom:
                for t in __minor(yt, ax.ymin, ax.ymax):
                    var py = gy + gh - (t - ax.ymin) / (ax.ymax - ax.ymin) * gh
                    __sc_line(sc, gx, py, gx + gw, py, th.grid_minor, 0.5, 0.0, -1)
        if th.grid >= 0:
            if xgrid:
                for t in xt:
                    var px = gx + (t - ax.xmin) / (ax.xmax - ax.xmin) * gw
                    __sc_line(sc, px, gy, px, gy + gh, th.grid, 1.0, 0.0, -1)
            if ygrid:
                for t in yt:
                    var py = gy + gh - (t - ax.ymin) / (ax.ymax - ax.ymin) * gh
                    __sc_line(sc, gx, py, gx + gw, py, th.grid, 1.0, 0.0, -1)
    # layers
    var first_roc = true
    for l in ax.layers:
        match l.kind:
            case "line":
                __draw_line_layer(sc, ax, l, clip)
            case "scatter":
                __draw_scatter_layer(sc, ax, l, clip)
            case "bars":
                __draw_bars_layer(sc, ax, l, clip)
            case "heat":
                __draw_heat_layer(sc, th, ax, l, base)
            case "radar":
                __draw_radar_layer(sc, fnt, th, ax, l, base)
            case "km":
                __draw_km_layer(sc, th, ax, l, base, clip)
            case "hline":
                __draw_ref_line(sc, ax, l, clip)
            case "vline":
                __draw_ref_line(sc, ax, l, clip)
            case "hspan":
                __draw_span(sc, ax, l, clip)
            case "vspan":
                __draw_span(sc, ax, l, clip)
            case "note":
                __draw_note(sc, fnt, ax, l, base, clip)
            case "segment":
                __draw_segment(sc, ax, l, base, clip)
            case "bar":
                __draw_bar_layer(sc, ax, l, clip)
            case "box":
                __draw_box_layer(sc, ax, l, clip)
            case "violin":
                __draw_violin_layer(sc, ax, l, clip)
            case "bracket":
                __draw_bracket(sc, th, ax, l, base)
            case "density":
                __draw_density_layer(sc, ax, l, clip)
            case "ridges":
                __draw_ridges_layer(sc, ax, l, clip)
            case "errbar":
                __draw_errbar_layer(sc, ax, l, clip)
            case "ribbon":
                __sc_path(
                    sc,
                    __band_pts(ax, l.xs, l.lo, l.hi),
                    true,
                    l.color,
                    l.alpha,
                    -1,
                    0.0,
                    clip,
                )
            case "reg":
                __draw_reg_layer(sc, th, ax, l, base, clip)
            case "roc":
                __draw_roc_layer(sc, ax, l, first_roc, clip)
                first_roc = false
            case "forest":
                __draw_forest_layer(sc, fnt, th, ax, l, base, clip)
            case "manhattan":
                __draw_manhattan_layer(sc, ax, l, clip)
            case "qq":
                __draw_qq_layer(sc, th, ax, l, base, clip)
            case "dot":
                __draw_dot_layer(sc, ax, l, base, clip)
            case "alluvial":
                __draw_alluvial_layer(sc, th, ax, l, base, clip)
            case "hex":
                __draw_hex_layer(sc, ax, l, clip)
            case "tree":
                __draw_tree_layer(sc, fnt, th, ax, l, base)
            case "upset":
                __draw_upset_layer(sc, fnt, th, ax, l, base)
            case "venn":
                __draw_venn_layer(sc, fnt, th, ax, l, base)
            case "swimmer":
                __draw_swimmer_layer(sc, ax, l, clip)
            case _:
                pass
    if heat >= 0:
        var hl = ax.layers[heat]
        if dend_w > 0.0:
            __draw_dendro(
                sc,
                hl.dend_r,
                hl.hm.len(),
                gx - tl - gap - yw - gap - dend_w,
                gy,
                dend_w - gap,
                gh,
                true,
            )
        if dend_h > 0.0 and hl.hm.len() > 0:
            __draw_dendro(sc, hl.dend_c, hl.hm[0].len(), gx, gy - dend_h, gw, dend_h - gap, false)
    if axes_on:
        # frame and axis lines
        if th.border >= 0 and heat < 0:
            __sc_rect(sc, gx, gy, gw, gh, -1, 1.0, th.border, 1.0, -1)
        if th.axis_line >= 0:
            __sc_line(sc, gx, gy + gh, gx + gw, gy + gh, th.axis_line, 1.0, 0.0, -1)
            __sc_line(sc, gx, gy, gx, gy + gh, th.axis_line, 1.0, 0.0, -1)
        # tick positions (a heatmap's at its cell centers)
        var xp: list[float] = []
        var yp: list[float] = []
        if heat >= 0 and not tk.xuser:
            for i in range(xl.len()):
                xp.append(gx + (float(i) + 0.5) * gw / float(xl.len()))
        else:
            for t in xt:
                xp.append(gx + (t - ax.xmin) / (ax.xmax - ax.xmin) * gw)
        if heat >= 0 and not tk.yuser:
            for i in range(yl.len()):
                yp.append(gy + (float(i) + 0.5) * gh / float(yl.len()))
        else:
            for t in yt:
                yp.append(gy + gh - (t - ax.ymin) / (ax.ymax - ax.ymin) * gh)
        # thin crowded labels to every k-th (the ones set are all drawn)
        var xk = 1
        var yk = 1
        if ycustom and not tk.yuser and yp.len() > 1:
            var sp = __absf(yp[1] - yp[0])
            while sp * float(yk) < 1.15 * ts:
                yk = yk + 1
        if xcustom and not tk.xuser and xp.len() > 1 and rot_x > 0:
            var sp = __absf(xp[1] - xp[0])
            while sp * float(xk) < 1.15 * ts:
                xk = xk + 1
        for i in range(xp.len()):
            if i % xk != 0 or not cell.xlab:
                continue
            if th.ticks >= 0:
                __sc_line(sc, xp[i], gy + gh, xp[i], gy + gh + tl, th.ticks, 0.8, 0.0, -1)
            if rot_x == 1:
                __sc_text(
                    sc,
                    xp[i] + 0.358 * ts,
                    gy + gh + tl + gap,
                    xl[i],
                    ts,
                    2,
                    th.tick_text,
                    false,
                    -90.0,
                )
            elif rot_x == 2:
                __sc_text(
                    sc,
                    xp[i] + 0.3 * ts,
                    gy + gh + tl + gap + 0.45 * ts,
                    xl[i],
                    ts,
                    2,
                    th.tick_text,
                    false,
                    -45.0,
                )
            elif rot_x == 3:
                # the end next to the tick is centred under it
                var a = __absf(ax.xangle) * pi / 180.0
                var ly = gy + gh + tl + gap + 0.716 * ts * cos(a)
                if ax.xangle > 0.0:
                    var lx = xp[i] + 0.358 * ts * sin(a)
                    __sc_text(sc, lx, ly, xl[i], ts, 2, th.tick_text, false, -ax.xangle)
                else:
                    var lx = xp[i] - 0.358 * ts * sin(a)
                    __sc_text(sc, lx, ly, xl[i], ts, 0, th.tick_text, false, -ax.xangle)
            else:
                __sc_text(
                    sc,
                    xp[i],
                    gy + gh + tl + gap + 0.716 * ts,
                    xl[i],
                    ts,
                    1,
                    th.tick_text,
                    false,
                    0.0,
                )
        for i in range(yp.len()):
            if i % yk != 0 or not cell.ylab:
                continue
            if th.ticks >= 0:
                __sc_line(sc, gx - tl, yp[i], gx, yp[i], th.ticks, 0.8, 0.0, -1)
            __sc_text(sc, gx - tl - gap, yp[i] + 0.358 * ts, yl[i], ts, 2, th.tick_text, false, 0.0)
        # axis titles
        var xty = gy + gh + tl + gap + xh + 0.35 * base
        if ax.xlabel != "":
            __sc_text(
                sc,
                gx + gw / 2.0,
                xty + 0.716 * base,
                ax.xlabel,
                base,
                1,
                th.text,
                false,
                0.0,
            )
            xty = xty + base
        if ax.ylabel != "":
            __sc_text(
                sc,
                cx + m + 0.716 * base,
                gy + gh / 2.0,
                ax.ylabel,
                base,
                1,
                th.text,
                false,
                -90.0,
            )
        # the number-at-risk table
        if risk_rows > 0:
            var l = ax.layers[km]
            var ry = xty + 1.2 * base
            __sc_text(
                sc,
                cx + m,
                ry + 0.716 * 0.9 * base,
                l.krisk_label,
                0.9 * base,
                0,
                th.text,
                true,
                0.0,
            )
            ry = ry + 0.95 * base
            # the names end left of the first column's counts, which
            # are centred on their tick
            var name_x = gx - tl - gap
            var kw = __km_first_count_half(fnt, l, xt, ts)
            for ti in range(xt.len()):
                if xt[ti] >= -1e-9:
                    name_x = __minf(name_x, xp[ti] - kw - gap)
                    break
            for g in range(l.kgnames.len()):
                var rowy = ry + (float(g) + 0.5) * 1.45 * ts
                var col = l.gcolors[g]
                __sc_text(sc, name_x, rowy + 0.358 * ts, l.kgnames[g], ts, 2, col, true, 0.0)
                for ti in range(xt.len()):
                    var tv = xt[ti]
                    if tv < -1e-9:
                        continue
                    __sc_text(
                        sc,
                        xp[ti],
                        rowy + 0.358 * ts,
                        str(__at_risk(l, g, tv)),
                        ts,
                        1,
                        col,
                        false,
                        0.0,
                    )
    # legend
    if leg:
        if inside:
            var pad = 0.4 * base
            var lx = gx + gw - lsz[0] - pad - 0.5 * base
            var ly = gy + pad + 0.5 * base
            if ax.legend.ends_with("left"):
                lx = gx + pad + 0.5 * base
            if ax.legend.starts_with("bottom"):
                ly = gy + gh - lsz[1] - pad - 0.5 * base
            __sc_rect(
                sc,
                lx - pad,
                ly - pad,
                lsz[0] + 2.0 * pad,
                lsz[1] + 2.0 * pad,
                0xFFFFFF,
                0.85,
                -1,
                0.0,
                -1,
            )
            __draw_legend(sc, fnt, th, blocks, base, lx, ly)
        else:
            var lx = gx + gw + 0.9 * base
            var ly = gy + (gh - lsz[1]) / 2.0
            __draw_legend(sc, fnt, th, blocks, base, lx, ly)

def __scene_slow(fig: var Figure) -> Scene throws ValueError:
    """Lay out and draw a figure into a scene: each axes in its grid
    cell, row-major, or as the panels of a facet grid.

    fig: the figure (its axes get their ranges and panels).
    returns: the scene.
    throws ValueError: no axes attached, more axes than grid cells, a
        layer or a setting that is wrong, or an unknown theme, palette
        or colormap.
    """
    var gr = fig.rows if fig.rows > 0 else 1
    var gc = fig.cols if fig.cols > 0 else 1
    if fig.axes.len() == 0:
        raise ValueError(
            "std.plot: the figure has no axes; move each one in with fig.attach(ax) before savefig",
        )
    if fig.axes.len() > gr * gc:
        raise ValueError(
            f"std.plot: {fig.axes.len()} axes attached to a {gr} x {gc} grid; use subplots(rows, cols)",
        )
    var th = __theme(fig.theme)
    var fnt = __font_load()
    var sc = Scene(fig.width, fig.height)
    sc.bg = th.bg
    if fig.faceted:
        __facet_slow(sc, fnt, th, fig)
    else:
        var cw = float(fig.width) / float(gc)
        var chh = float(fig.height) / float(gr)
        var pal = fig.palette.clone()
        for i in range(fig.axes.len()):
            __prep_layers_slow(fig.axes[i])
            var xc = __cats_of(fig.axes[i], true)
            var yc = __cats_of(fig.axes[i], false)
            var e = __prep_extent_slow(fig.axes[i], xc, yc)
            # the panel's expected shape: the cell less typical margins
            __prep_range_slow(fig.axes[i], e, (chh * 0.8) / (cw * 0.72))
            __colors_slow(fig.axes[i], pal)
            var cell = Cell(float(i % gc) * cw, float(i / gc) * chh, cw, chh)
            __axes_slow(sc, fnt, th, fig.base, fig.axes[i], cell)
    sc.fnt = fnt
    __scene_finite(sc)
    return sc

def __scene_finite(sc: var Scene):
    """Keep only finite coordinates in a scene, so that every writer's
    file is valid whatever the data: a line breaks at a point that has
    none, a closed shape skips it, a circle, a text or a cell without a
    place is left out.

    sc: the scene (its primitives are filtered).
    """
    var clean = true
    for p in sc.prims:
        for v in p.pts:
            if not (v > -1e12 and v < 1e12):
                clean = false
    if clean:
        return
    var out: list[Prim] = []
    for p in sc.prims:
        var pts: list[float] = []
        var bad = false
        for v in p.pts:
            if isnan(v) or isinf(v):
                bad = true
                pts.append(v)
            else:
                pts.append(__clampf(v, -1e12, 1e12))
        var q = p.clone()
        if not bad:
            q.pts = pts
            out.append(q)
            continue
        if p.kind != 0:
            continue
        var run: list[float] = []
        for i in range(pts.len() / 2):
            var x = pts[2 * i]
            var y = pts[2 * i + 1]
            if not (isnan(x) or isinf(x) or isnan(y) or isinf(y)):
                run.append(x)
                run.append(y)
            elif not p.closed:
                if run.len() >= 4:
                    var part = p.clone()
                    part.pts = run
                    out.append(part)
                run = []
        # (a path of several contours, an open marker, is small: it is
        # inside the canvas or has no point left)
        if run.len() >= 6 or (run.len() >= 4 and not p.closed):
            q.pts = run
            out.append(q)
    sc.prims = out

# ---------------------------------------------------------------- facets

def __facet_share(axes: var list[Axes], xshared: bool, yshared: bool):
    """Give every panel of a facet grid the shared axes' settings: the
    limits, the ticks and the x labels' angle of the first panel that
    sets them, and a log scale when one panel has it.

    axes: the panels (mutated).
    xshared, yshared: whether the panels share the axis.
    """
    var lim = -1
    var tick = -1
    var tilt = -1
    var ylim = -1
    var ytick = -1
    var xlog = false
    var ylog = false
    for i in range(axes.len()):
        if axes[i].xset and lim < 0:
            lim = i
        if axes[i].xtset and tick < 0:
            tick = i
        if axes[i].xtilt and tilt < 0:
            tilt = i
        if axes[i].yset and ylim < 0:
            ylim = i
        if axes[i].ytset and ytick < 0:
            ytick = i
        xlog = xlog or axes[i].xscale == "log"
        ylog = ylog or axes[i].yscale == "log"
    for i in range(axes.len()):
        if tilt >= 0:
            axes[i].xangle = axes[tilt].xangle
            axes[i].xtilt = true
        if xshared and lim >= 0:
            axes[i].xl0 = axes[lim].xl0
            axes[i].xl1 = axes[lim].xl1
            axes[i].xset = true
        if xshared and tick >= 0:
            axes[i].xtat = axes[tick].xtat.clone()
            axes[i].xtnames = axes[tick].xtnames.clone()
            axes[i].xtset = true
        if xshared and xlog:
            axes[i].xscale = "log"
        if yshared and ylim >= 0:
            axes[i].yl0 = axes[ylim].yl0
            axes[i].yl1 = axes[ylim].yl1
            axes[i].yset = true
        if yshared and ytick >= 0:
            axes[i].ytat = axes[ytick].ytat.clone()
            axes[i].ytnames = axes[ytick].ytnames.clone()
            axes[i].ytset = true
        if yshared and ylog:
            axes[i].yscale = "log"

def __facet_levels(axes: list[Axes]) -> list[list[str]]:
    """The groups of each layer over all the panels, so that a group has
    one color and one legend entry whatever panels it is in.

    axes: the panels, prepared.
    returns: per layer, its groups: sorted when every panel's are, else
        in first-seen order.
    """
    var out: list[list[str]] = []
    var most = 0
    for a in axes:
        most = __maxi(most, a.layers.len())
    for li in range(most):
        var all: list[str] = []
        var seen: set[str] = set()
        var ordered = true
        for a in axes:
            if li >= a.layers.len():
                continue
            for k in range(a.layers[li].gnames.len()):
                var g = a.layers[li].gnames[k]
                if k > 0 and g < a.layers[li].gnames[k - 1]:
                    ordered = false
                if not seen.contains(g):
                    seen.add(g)
                    all.append(g)
        if ordered:
            all.sort()
        out.append(all)
    return out

def __facet_prep_slow(axes: var list[Axes], fig: Figure, aspect: float) throws ValueError:
    """Compute the panels' data, ranges and colors: over all of them for
    a shared axis, and always one color scale.

    axes: the panels (mutated).
    fig: the figure (its scales and palette).
    aspect: a panel's expected height / width.
    throws ValueError: a layer failed, or an unknown palette.
    """
    var xshared = fig.scales == "fixed" or fig.scales == "free_y"
    var yshared = fig.scales == "fixed" or fig.scales == "free_x"
    __facet_share(axes, xshared, yshared)
    var xall: list[str] = []
    var yall: list[str] = []
    for i in range(axes.len()):
        __prep_layers_slow(axes[i])
        for c in __cats_of(axes[i], true):
            if not xall.contains(c):
                xall.append(c)
        for c in __cats_of(axes[i], false):
            if not yall.contains(c):
                yall.append(c)
        for li in range(axes[i].layers.len()):
            if axes[i].layers[li].shapes.len() > 0:
                # the shape groups of all the panels
                var all: list[str] = []
                for a in fig.axes:
                    if li < a.layers.len():
                        for g in a.layers[li].shapes:
                            all.append(g)
                axes[i].layers[li].snames = __distinct_sorted(all)
                __check_markers(axes[i].layers[li])
    var exts: list[Ext] = []
    var u = Ext()
    for i in range(axes.len()):
        var xc = xall.clone()
        var yc = yall.clone()
        if not xshared:
            xc = __cats_of(axes[i], true)
        if not yshared:
            yc = __cats_of(axes[i], false)
        var e = __prep_extent_slow(axes[i], xc, yc)
        u.xlo = __minf(u.xlo, e.xlo)
        u.xhi = __maxf(u.xhi, e.xhi)
        u.ylo = __minf(u.ylo, e.ylo)
        u.yhi = __maxf(u.yhi, e.yhi)
        u.xfloor = u.xfloor or e.xfloor
        u.yfloor = u.yfloor or e.yfloor
        u.xfix = u.xfix or e.xfix
        u.yfix = u.yfix or e.yfix
        exts.append(e)
    for i in range(axes.len()):
        var e = exts[i].clone()
        if xshared:
            e.xlo = u.xlo
            e.xhi = u.xhi
            e.xfloor = u.xfloor
            e.xfix = u.xfix
        if yshared:
            e.ylo = u.ylo
            e.yhi = u.yhi
            e.yfloor = u.yfloor
            e.yfix = u.yfix
        __prep_range_slow(axes[i], e, aspect)
    # one color scale: the groups' colors, and a colorbar's range
    var levels = __facet_levels(axes)
    var keys: list[str] = []
    var seen: set[str] = set()
    for i in range(axes.len()):
        for li in range(axes[i].layers.len()):
            if axes[i].layers[li].pal.len() == 0 and axes[i].layers[li].kind != "heat":
                for g in levels[li]:
                    if not seen.contains(g):
                        seen.add(g)
                        keys.append(g)
        __color_keys(axes[i], keys, seen)
    var pal = __palette(fig.palette, keys.len())
    for li in range(levels.len()):
        var lo = inf
        var hi = -inf
        for a in axes:
            if li < a.layers.len() and __has_bar(a.layers[li].kind):
                lo = __minf(lo, a.layers[li].vmin)
                hi = __maxf(hi, a.layers[li].vmax)
        for i in range(axes.len()):
            if li < axes[i].layers.len() and __has_bar(axes[i].layers[li].kind):
                axes[i].layers[li].vmin = lo
                axes[i].layers[li].vmax = hi
    for i in range(axes.len()):
        __color_apply(axes[i], keys, pal, levels)

def __has_bar(kind: str) -> bool:
    """Whether a layer kind has a colorbar.

    kind: the layer's kind.
    returns: it does.
    """
    return kind == "heat" or kind == "hex" or kind == "dot"

def __facet_legend(axes: list[Axes]) -> list[LegBlock]:
    """The panels' legends as one: the blocks of the same title joined,
    their entries in the color scale's order.

    axes: the panels, prepared.
    returns: the blocks.
    """
    var order: list[str] = []
    for l in __facet_levels(axes):
        for g in l:
            if not order.contains(g):
                order.append(g)
    var out: list[LegBlock] = []
    for a in axes:
        for b in __legend_blocks(a):
            var at = -1
            for k in range(out.len()):
                if (
                    out[k].title == b.title
                    and out[k].bar == b.bar
                    and out[k].cmap == b.cmap
                    and out[k].shape == b.shape
                ):
                    at = k
            if at < 0:
                out.append(b.clone())
                continue
            for k in range(b.labels.len()):
                if not out[at].labels.contains(b.labels[k]):
                    out[at].labels.append(b.labels[k])
                    out[at].colors.append(b.colors[k])
                    out[at].keys.append(b.keys[k])
                    if k < b.sizes.len():
                        out[at].sizes.append(b.sizes[k])
    for k in range(out.len()):
        var idx: list[int] = []
        for g in order:
            for i in range(out[k].labels.len()):
                if out[k].labels[i] == g:
                    idx.append(i)
        # (a block of layer labels keeps its order)
        if idx.len() == out[k].labels.len() and out[k].sizes.len() == 0:
            var b = out[k].clone()
            out[k].labels = [b.labels[i] for i in idx]
            out[k].colors = [b.colors[i] for i in idx]
            out[k].keys = [b.keys[i] for i in idx]
    return out

def __fit_text(fnt: PFont, s: str, size: float, w: float) -> str:
    """A text cut with an ellipsis to fit a width.

    fnt: the font.
    s: the text.
    size: its font size.
    w: the width.
    returns: the text, or its beginning and "…".
    """
    if __text_w(fnt, s, size, false) <= w:
        return s
    var out = ""
    for c in s:
        if __text_w(fnt, out + str(c) + "…", size, false) > w:
            break
        out = out + str(c)
    return out + "…"

def __facet_slow(sc: var Scene, fnt: PFont, th: Theme, fig: Figure) throws ValueError:
    """Lay out and draw a facet grid (ggplot2's facet_wrap): equal panels
    under their strips, the ticks labeled on the outer ones (on every
    one for a free axis), one title, legend and pair of axis labels.

    sc: the scene.
    fnt: the font.
    th: the theme.
    fig: the figure (left as it is: the panels are drawn from a copy).
    throws ValueError: unknown scales, or a layer failed.
    """
    var sca = fig.scales.clone()
    if sca != "fixed" and sca != "free" and sca != "free_x" and sca != "free_y":
        raise ValueError(
            "std.plot: unknown facet scales " + sca + " (fixed, free, free_x or free_y)",
        )
    var xshared = sca == "fixed" or sca == "free_y"
    var yshared = sca == "fixed" or sca == "free_x"
    var axes = fig.axes.clone()
    var n = axes.len()
    var nc = __maxi(fig.cols, 1)
    var nr = (n + nc - 1) / nc
    var fw = float(fig.width)
    var fh = float(fig.height)
    var base = fig.base
    __facet_prep_slow(axes, fig, (fh * 0.7 / float(nr)) / (fw * 0.8 / float(nc)))
    # heatmaps whose rows or columns are not the same, or not in the same
    # order (each is clustered on its own), are labeled one by one
    for a in axes:
        var h = __kinds(a).heat
        var h0 = __kinds(axes[0]).heat
        if h >= 0 and h0 >= 0:
            if a.layers[h].hcn != axes[0].layers[h0].hcn:
                xshared = false
            if a.layers[h].hrn != axes[0].layers[h0].hrn:
                yshared = false
    # the figure's texts: the first panel that sets one gives it
    var title = ""
    var subtitle = ""
    var xlabel = ""
    var ylabel = ""
    var where = "auto"
    var grouped = false
    for a in axes:
        if title == "":
            title = a.title
        if subtitle == "":
            subtitle = a.subtitle
        if xlabel == "":
            xlabel = a.xlabel
        if ylabel == "":
            ylabel = a.ylabel
        if where == "auto":
            where = a.legend
        grouped = grouped or __grouped(a)
    var blocks = __facet_legend(axes)
    var leg = __legend_wanted(where, grouped, blocks)
    var ts = 0.8 * base
    var tl = 0.3 * base
    if th.ticks < 0:
        tl = 0.0
    var gap = 0.25 * base
    var m = 0.7 * base
    var strip = ts + 0.7 * base
    var top = m
    if title != "":
        top = top + 1.25 * base
    if subtitle != "":
        top = top + 1.05 * base
    if title != "" or subtitle != "":
        top = top + 0.6 * base
    var lsz = __legend_size(fnt, blocks, base)
    var right = m
    if leg:
        right = right + lsz[0] + 0.9 * base
    var left = m
    if ylabel != "":
        left = left + 1.45 * base
    # the widest y labels, and the room of dendrograms and the like
    var yw = 0.0
    var side = [0.0, 0.0, 0.0]
    for i in range(n):
        var k = __kinds(axes[i])
        var r = __side_room(fnt, axes[i], k, base)
        for j in range(3):
            side[j] = __maxf(side[j], r[j])
        if k.radar < 0 and (not yshared or i % nc == 0):
            yw = __maxf(yw, __widest(fnt, __axis_ticks(axes[i], k.heat).yl, ts))
    var yroom = side[0]
    if yw > 0.0:
        yroom = yroom + yw + gap + tl
    if side[0] > 0.0:
        yroom = yroom + gap
    left = left + yroom
    right = right + side[2]
    var hgap = 0.6 * base + side[2]
    if not yshared:
        hgap = hgap + yroom
    elif side[0] > 0.0:
        hgap = hgap + side[0] + gap + tl
    var pw = 20.0
    var xh = 0.0
    # twice: the x labels' reach past the outer panels depends on the
    # panels' width
    for pass_ in range(2):
        pw = __maxf((fw - left - right - float(nc - 1) * hgap) / float(nc), 20.0)
        xh = 0.0
        for i in range(n):
            var k = __kinds(axes[i])
            if k.radar >= 0 or (xshared and i + nc < n):
                continue
            var tk = __axis_ticks(axes[i], k.heat)
            if not tk.xcustom and tk.xt.len() > 0:
                __fit_ticks(fnt, tk, axes[i].xmin, axes[i].xmax, axes[i].xscale == "log", ts, pw)
            var lay = __xlab_layout(fnt, axes[i], tk, k.heat, pw, ts)
            xh = __maxf(xh, lay[1])
            if pass_ == 0 and tk.xt.len() > 0:
                var mode = int(lay[0])
                if i % nc == 0:
                    var r = __xlab_room(fnt, axes[i], tk, mode, ts, left + pw, left, 0.0, 0.5 * m)
                    left = __maxf(left, r[0])
                if i % nc == nc - 1 or i == n - 1:
                    var r = __xlab_room(fnt, axes[i], tk, mode, ts, pw + right, 0.0, right, 0.5 * m)
                    right = __maxf(right, r[1])
    var xroom = 0.0
    if xh > 0.0:
        xroom = xh + gap + tl
    var bottom = m + xroom
    if xlabel != "":
        bottom = bottom + 1.35 * base
    var head = strip + side[1]
    var vgap = 0.6 * base
    if not xshared:
        vgap = vgap + xroom
    var ph = (fh - top - bottom - float(nr - 1) * vgap) / float(nr) - head
    ph = __maxf(ph, 20.0)
    for i in range(n):
        var x = left + float(i % nc) * (pw + hgap)
        var y = top + float(i / nc) * (head + ph + vgap)
        if axes[i].strip != "":
            if th.strip >= 0 or th.strip_border >= 0:
                __sc_rect(sc, x, y, pw, strip, th.strip, 1.0, th.strip_border, 1.0, -1)
            __sc_text(
                sc,
                x + pw / 2.0,
                y + strip / 2.0 + 0.358 * ts,
                __fit_text(fnt, axes[i].strip, ts, pw - 0.4 * base),
                ts,
                1,
                th.text,
                false,
                0.0,
            )
        axes[i].title = ""
        axes[i].subtitle = ""
        axes[i].xlabel = ""
        axes[i].ylabel = ""
        axes[i].legend = "none"
        var cell = Cell(x, y + head, pw, ph)
        cell.facet = true
        cell.xlab = not xshared or i + nc >= n
        cell.ylab = not yshared or i % nc == 0
        __axes_slow(sc, fnt, th, base, axes[i], cell)
    # the figure's texts, on the grid
    var gw = float(nc) * pw + float(nc - 1) * hgap
    var gh = float(nr) * (head + ph) + float(nr - 1) * vgap
    var ty = m
    if title != "":
        __sc_text(sc, left, ty + 0.716 * 1.2 * base, title, 1.2 * base, 0, th.text, true, 0.0)
        ty = ty + 1.25 * base
    if subtitle != "":
        var sz = 0.95 * base
        __sc_text(sc, left, ty + 0.716 * sz, subtitle, sz, 0, 0x595959, false, 0.0)
    if xlabel != "":
        var xy = top + gh + xroom + 0.35 * base + 0.716 * base
        __sc_text(sc, left + gw / 2.0, xy, xlabel, base, 1, th.text, false, 0.0)
    if ylabel != "":
        __sc_text(sc, m + 0.716 * base, top + gh / 2.0, ylabel, base, 1, th.text, false, -90.0)
    if leg:
        var lx = left + gw + side[2] + 0.9 * base
        __draw_legend(sc, fnt, th, blocks, base, lx, top + (gh - lsz[1]) / 2.0)

# ---------------------------------------------------------------- SVG

def __sb_putp(b: var list[str], x: float, y: float):
    """Append a point as "x,y" with two decimals.

    b: the buffer.
    x, y: the point.
    """
    __sb_puts(b, __fmtf(x, 2))
    __sb_puts(b, ",")
    __sb_puts(b, __fmtf(y, 2))

def __xml_bars(c: int) -> bool:
    """Whether XML 1.0 excludes a character from documents.

    c: its code point.
    returns: it does.
    """
    return (c < 32 and c != 9 and c != 10 and c != 13) or c == 0xFFFE or c == 0xFFFF

def __xml(t: str) -> str:
    """XML-escape a text; a control character, which XML has no way to
    hold, becomes the replacement character.

    t: the text.
    returns: the escaped text.
    """
    var out = ""
    for c in t:
        if c == '&':
            out = out + "&amp;"
        elif c == '<':
            out = out + "&lt;"
        elif c == '>':
            out = out + "&gt;"
        elif c == '"':
            out = out + "&quot;"
        elif __xml_bars(int(c)):
            out = out + "�"
        else:
            out = out + str(c)
    return out

def __svg_paint(b: var list[str], p: Prim):
    """A path or circle's fill and stroke attributes.

    b: the buffer.
    p: the primitive.
    """
    if p.fill >= 0:
        __sb_puts(b, " fill=\"")
        __sb_puts(b, __rgb_hex(p.fill))
        __sb_puts(b, "\"")
        if p.fill_a < 1.0:
            __sb_puts(b, " fill-opacity=\"")
            __sb_puts(b, __fmtf(p.fill_a, 3))
            __sb_puts(b, "\"")
    else:
        __sb_puts(b, " fill=\"none\"")
    if p.stroke >= 0:
        __sb_puts(b, " stroke=\"")
        __sb_puts(b, __rgb_hex(p.stroke))
        __sb_puts(b, "\" stroke-width=\"")
        __sb_puts(b, __fmtf(p.lw, 2))
        __sb_puts(b, "\" stroke-linejoin=\"round\"")
        if p.stroke_a < 1.0:
            __sb_puts(b, " stroke-opacity=\"")
            __sb_puts(b, __fmtf(p.stroke_a, 3))
            __sb_puts(b, "\"")
        if p.dash > 0.0:
            __sb_puts(b, " stroke-dasharray=\"")
            __sb_puts(b, __fmtf(p.dash, 2))
            __sb_puts(b, ",")
            __sb_puts(b, __fmtf(p.dash * 0.75, 2))
            __sb_puts(b, "\"")

def __svg_prim(b: var list[str], p: Prim):
    """One primitive as an SVG element.

    b: the buffer.
    p: the primitive.
    """
    match p.kind:
        case 0:
            __sb_puts(b, "<path d=\"")
            var np = p.pts.len() / 2
            for ci in range(p.starts.len()):
                var s = p.starts[ci]
                var e = np
                if ci + 1 < p.starts.len():
                    e = p.starts[ci + 1]
                for i in range(s, e):
                    if i == s:
                        __sb_puts(b, "M")
                    else:
                        __sb_puts(b, "L")
                    __sb_putp(b, p.pts[2 * i], p.pts[2 * i + 1])
                if p.closed:
                    __sb_puts(b, "Z")
            __sb_puts(b, "\"")
            __svg_paint(b, p)
            __sb_puts(b, "/>")
        case 1:
            __sb_puts(b, "<circle cx=\"")
            __sb_puts(b, __fmtf(p.pts[0], 2))
            __sb_puts(b, "\" cy=\"")
            __sb_puts(b, __fmtf(p.pts[1], 2))
            __sb_puts(b, "\" r=\"")
            __sb_puts(b, __fmtf(p.pts[2], 2))
            __sb_puts(b, "\"")
            __svg_paint(b, p)
            __sb_puts(b, "/>")
        case 2:
            __sb_puts(b, "<text x=\"")
            __sb_puts(b, __fmtf(p.pts[0], 2))
            __sb_puts(b, "\" y=\"")
            __sb_puts(b, __fmtf(p.pts[1], 2))
            __sb_puts(b, "\" font-size=\"")
            __sb_puts(b, __fmtf(p.size, 2))
            __sb_puts(b, "\"")
            if p.anchor == 1:
                __sb_puts(b, " text-anchor=\"middle\"")
            elif p.anchor == 2:
                __sb_puts(b, " text-anchor=\"end\"")
            if p.bold:
                __sb_puts(b, " font-weight=\"bold\"")
            __sb_puts(b, " fill=\"")
            __sb_puts(b, __rgb_hex(p.fill))
            __sb_puts(b, "\"")
            if p.rot != 0.0:
                __sb_puts(b, " transform=\"rotate(")
                __sb_puts(b, __fmtf(p.rot, 1))
                __sb_puts(b, " ")
                __sb_putp(b, p.pts[0], p.pts[1])
                __sb_puts(b, ")\"")
            __sb_puts(b, ">")
            __sb_puts(b, __xml(p.text))
            __sb_puts(b, "</text>")
        case _:
            __sb_puts(b, "<rect x=\"")
            __sb_puts(b, __fmtf(p.pts[0], 2))
            __sb_puts(b, "\" y=\"")
            __sb_puts(b, __fmtf(p.pts[1], 2))
            __sb_puts(b, "\" width=\"")
            __sb_puts(b, __fmtf(p.pts[2] + 0.02, 2))
            __sb_puts(b, "\" height=\"")
            __sb_puts(b, __fmtf(p.pts[3] + 0.02, 2))
            __sb_puts(b, "\" fill=\"")
            __sb_puts(b, __rgb_hex(p.fill))
            __sb_puts(b, "\" shape-rendering=\"crispEdges\"/>")

def __svg_scene_slow(sc: Scene) -> str:
    """A scene as an SVG document (texts in Helvetica / Arial / Arimo,
    the metrics the layout measured).

    sc: the scene.
    returns: the SVG text.
    """
    var b = __sb_new()
    __sb_puts(b, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"")
    __sb_puti(b, sc.width)
    __sb_puts(b, "\" height=\"")
    __sb_puti(b, sc.height)
    __sb_puts(b, "\" viewBox=\"0 0 ")
    __sb_puti(b, sc.width)
    __sb_puts(b, " ")
    __sb_puti(b, sc.height)
    __sb_puts(b, "\" font-family=\"Helvetica, Arial, Arimo, 'Liberation Sans', sans-serif\">\n")
    if sc.clips.len() > 0:
        __sb_puts(b, "<defs>")
        for i in range(sc.clips.len() / 4):
            __sb_puts(b, "<clipPath id=\"c")
            __sb_puti(b, i)
            __sb_puts(b, "\"><rect x=\"")
            __sb_puts(b, __fmtf(sc.clips[4 * i], 2))
            __sb_puts(b, "\" y=\"")
            __sb_puts(b, __fmtf(sc.clips[4 * i + 1], 2))
            __sb_puts(b, "\" width=\"")
            __sb_puts(b, __fmtf(sc.clips[4 * i + 2], 2))
            __sb_puts(b, "\" height=\"")
            __sb_puts(b, __fmtf(sc.clips[4 * i + 3], 2))
            __sb_puts(b, "\"/></clipPath>")
        __sb_puts(b, "</defs>\n")
    __sb_puts(b, "<rect width=\"100%\" height=\"100%\" fill=\"")
    __sb_puts(b, __rgb_hex(sc.bg))
    __sb_puts(b, "\"/>\n")
    var cur = -1
    for p in sc.prims:
        if p.clip != cur:
            if cur >= 0:
                __sb_puts(b, "</g>\n")
            if p.clip >= 0:
                __sb_puts(b, "<g clip-path=\"url(#c")
                __sb_puti(b, p.clip)
                __sb_puts(b, ")\">\n")
            cur = p.clip
        __svg_prim(b, p)
        __sb_puts(b, "\n")
    if cur >= 0:
        __sb_puts(b, "</g>\n")
    __sb_puts(b, "</svg>\n")
    return __sb_str(b)

# ---------------------------------------------------------------- PNG raster
#
# Anti-aliased by exact area coverage: each path's edges accumulate
# signed areas into a float buffer (one cell per pixel), a running sum
# along each row gives the pixel's coverage, and the color blends in by
# coverage times opacity. Overlapping contours of one path union (the
# coverage clamps at 1), so a stroke built from overlapping quads draws
# once, at its opacity.

class Raster:
    """The PNG canvas.

    w, h: the size in device pixels.
    s: device pixels per figure pixel.
    aw: the accumulation buffer's row stride (w + 3).
    px: the RGB pixels (address).
    acc: the coverage accumulation buffer, w + 3 by h + 1 floats
        (address; zero between paths).
    rows: per row, the first and last touched cell of the current path
        (address).
    """
    w: int
    h: int
    s: float
    aw: int
    px: int
    acc: int
    rows: int

def __r_edge(
    r: Raster,
    x0c: float,
    x1c: float,
    y0c: float,
    y1c: float,
    ax: float,
    ay: float,
    bx: float,
    by: float,
):
    """Accumulate one edge's signed area (rows clipped to [y0c, y1c), x
    clamped to [x0c, x1c]: area left of the clip lands in its first
    column, area right of it past the last).

    r: the canvas.
    x0c, x1c, y0c, y1c: the clip, in device pixels.
    ax, ay, bx, by: the edge.
    """
    if ay == by:
        return
    var dir = 1.0
    var sx = ax
    var sy = ay
    var ex = bx
    var ey = by
    if ay > by:
        dir = -1.0
        sx = bx
        sy = by
        ex = ax
        ey = ay
    var dxdy = (ex - sx) / (ey - sy)
    var ys = __maxf(sy, y0c)
    var ye = __minf(ey, y1c)
    if ys >= ye:
        return
    var x = sx + (ys - sy) * dxdy
    var y = int(floor(ys))
    unsafe:
        var acc: ptr[float] = ptr_at(r.acc)
        var rows: ptr[int] = ptr_at(r.rows)
        var fy = float(y)
        while fy < ye:
            var top = fy
            if top < ys:
                top = ys
            var bot = fy + 1.0
            if bot > ye:
                bot = ye
            var dy = bot - top
            var xn = x + dxdy * dy
            var d = dy * dir
            var xa = x
            if xa < x0c:
                xa = x0c
            elif xa > x1c:
                xa = x1c
            var xb = xn
            if xb < x0c:
                xb = x0c
            elif xb > x1c:
                xb = x1c
            var lo = xa
            var hi = xb
            if xb < xa:
                lo = xb
                hi = xa
            var lof = floor(lo)
            var loi = int(lof)
            var hic = ceil(hi)
            var hii = int(hic)
            var base = y * r.aw
            var last = loi + 1
            if hii <= loi + 1:
                var xmf = 0.5 * (xa + xb) - lof
                acc[base + loi] = acc[base + loi] + d - d * xmf
                acc[base + loi + 1] = acc[base + loi + 1] + d * xmf
            else:
                var s = 1.0 / (hi - lo)
                var x0f = lo - lof
                var a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f)
                var x1f = hi - hic + 1.0
                var am = 0.5 * s * x1f * x1f
                acc[base + loi] = acc[base + loi] + d * a0
                if hii == loi + 2:
                    acc[base + loi + 1] = acc[base + loi + 1] + d * (1.0 - a0 - am)
                else:
                    var a1 = s * (1.5 - x0f)
                    acc[base + loi + 1] = acc[base + loi + 1] + d * (a1 - a0)
                    var xi = loi + 2
                    while xi < hii - 1:
                        acc[base + xi] = acc[base + xi] + d * s
                        xi = xi + 1
                    var a2 = a1 + float(hii - loi - 3) * s
                    acc[base + hii - 1] = acc[base + hii - 1] + d * (1.0 - a2 - am)
                acc[base + hii] = acc[base + hii] + d * am
                last = hii
            if loi < rows[2 * y]:
                rows[2 * y] = loi
            if last > rows[2 * y + 1]:
                rows[2 * y + 1] = last
            x = xn
            y = y + 1
            fy = fy + 1.0

def __r_fill_slow(
    r: Raster,
    pts: list[float],
    starts: list[int],
    clip: list[float],
    col: int,
    alpha: float,
):
    """Fill a path's contours (device pixels, implicitly closed) inside a
    clip rectangle.

    r: the canvas.
    pts: the points (x, y pairs).
    starts: the contours' first points.
    clip: the clip [x0, y0, x1, y1] in device pixels.
    col: the color.
    alpha: the opacity.
    """
    var np = pts.len() / 2
    if np < 3 or alpha <= 0.0:
        return
    var mnx = inf
    var mny = inf
    var mxx = -inf
    var mxy = -inf
    for i in range(np):
        mnx = __minf(mnx, pts[2 * i])
        mxx = __maxf(mxx, pts[2 * i])
        mny = __minf(mny, pts[2 * i + 1])
        mxy = __maxf(mxy, pts[2 * i + 1])
    var ix0 = int(floor(__maxf(__maxf(mnx, clip[0]), 0.0)))
    var ix1 = int(ceil(__minf(__minf(mxx, clip[2]), float(r.w))))
    var iy0 = int(floor(__maxf(__maxf(mny, clip[1]), 0.0)))
    var iy1 = int(ceil(__minf(__minf(mxy, clip[3]), float(r.h))))
    if ix1 <= ix0 or iy1 <= iy0:
        return
    var x0c = __maxf(clip[0], float(ix0))
    var x1c = __minf(clip[2], float(ix1))
    var y0c = __maxf(clip[1], float(iy0))
    var y1c = __minf(clip[3], float(iy1))
    unsafe:
        var rows: ptr[int] = ptr_at(r.rows)
        for y in range(iy0, iy1):
            rows[2 * y] = r.aw
            rows[2 * y + 1] = -1
    for ci in range(starts.len()):
        var s = starts[ci]
        var e = np
        if ci + 1 < starts.len():
            e = starts[ci + 1]
        if e - s < 2:
            continue
        for i in range(s, e):
            var j = i + 1
            if j == e:
                j = s
            __r_edge(r, x0c, x1c, y0c, y1c, pts[2 * i], pts[2 * i + 1], pts[2 * j], pts[2 * j + 1])
    var cr = float((col >> 16) & 0xFF)
    var cg = float((col >> 8) & 0xFF)
    var cb = float(col & 0xFF)
    unsafe:
        var acc: ptr[float] = ptr_at(r.acc)
        var rows: ptr[int] = ptr_at(r.rows)
        var px: ptr[uint8] = ptr_at(r.px)
        for y in range(iy0, iy1):
            var lo = rows[2 * y]
            var hi = rows[2 * y + 1]
            if hi < lo:
                continue
            var base = y * r.aw
            var sum = 0.0
            var x = lo
            while x < ix1:
                sum = sum + acc[base + x]
                acc[base + x] = 0.0
                var cov = sum
                if cov < 0.0:
                    cov = -cov
                if x > hi and cov < 1e-6:
                    break
                if cov > 1.0:
                    cov = 1.0
                var a = cov * alpha
                if a > 0.001 and x >= ix0:
                    var i = (y * r.w + x) * 3
                    var o0 = float(px[i])
                    var o1 = float(px[i + 1])
                    var o2 = float(px[i + 2])
                    px[i] = uint8(int(o0 + (cr - o0) * a + 0.5))
                    px[i + 1] = uint8(int(o1 + (cg - o1) * a + 0.5))
                    px[i + 2] = uint8(int(o2 + (cb - o2) * a + 0.5))
                x = x + 1
            # cells past the scan (the clamped right edges)
            while x <= hi + 1:
                acc[base + x] = 0.0
                x = x + 1

def __circle_pts(cx: float, cy: float, r: float, rev: bool) -> list[float]:
    """A circle as a polygon (enough sides to look round at its size).

    cx, cy: the center.
    r: the radius.
    rev: wind it the other way.
    returns: the points.
    """
    var n = int(ceil(r * 2.2))
    if n < 10:
        n = 10
    if n > 96:
        n = 96
    var out: list[float] = []
    for i in range(n):
        var a = 2.0 * pi * float(i) / float(n)
        if rev:
            a = -a
        out.append(cx + r * cos(a))
        out.append(cy + r * sin(a))
    return out

def __dash_split(pts: list[float], closed: bool, dash: float) -> list[list[float]]:
    """A polyline cut into dashes (dash on, 0.75 dash off).

    pts: the polyline (x, y pairs).
    closed: the polyline closes back to its start.
    dash: the dash length.
    returns: the dashes, each a polyline.
    """
    var out: list[list[float]] = []
    var gap = dash * 0.75
    var on = true
    var left = dash
    var cur: list[float] = []
    var np = pts.len() / 2
    var nseg = np - 1
    if closed:
        nseg = np
    if np > 0:
        cur.append(pts[0])
        cur.append(pts[1])
    for k in range(nseg):
        var j = (k + 1) % np
        var ax = pts[2 * k]
        var ay = pts[2 * k + 1]
        var bx = pts[2 * j]
        var by = pts[2 * j + 1]
        var len = sqrt((bx - ax) * (bx - ax) + (by - ay) * (by - ay))
        var pos = 0.0
        while len - pos > left:
            pos = pos + left
            var x = ax + (bx - ax) * pos / len
            var y = ay + (by - ay) * pos / len
            if on:
                cur.append(x)
                cur.append(y)
                out.append(cur)
                cur = []
                left = gap
            else:
                cur = [x, y]
                left = dash
            on = not on
        left = left - (len - pos)
        if on:
            cur.append(bx)
            cur.append(by)
    if on and cur.len() >= 4:
        out.append(cur)
    return out

def __stroke_poly(pts: list[float], closed: bool, w: float) -> list[float]:
    """A polyline's stroke as quads, one per segment, all wound alike so
    they union.

    pts: the polyline (device pixels).
    closed: the polyline closes back to its start.
    w: the width.
    returns: the quads' points, four per quad.
    """
    var out: list[float] = []
    var np = pts.len() / 2
    var nseg = np - 1
    if closed:
        nseg = np
    var h = w * 0.5
    for k in range(nseg):
        var j = (k + 1) % np
        var ax = pts[2 * k]
        var ay = pts[2 * k + 1]
        var bx = pts[2 * j]
        var by = pts[2 * j + 1]
        var dx = bx - ax
        var dy = by - ay
        var len = sqrt(dx * dx + dy * dy)
        if len < 1e-9:
            continue
        var nx = -dy / len * h
        var ny = dx / len * h
        out.append(ax + nx)
        out.append(ay + ny)
        out.append(bx + nx)
        out.append(by + ny)
        out.append(bx - nx)
        out.append(by - ny)
        out.append(ax - nx)
        out.append(ay - ny)
    return out

def __r_stroke_slow(
    r: Raster,
    pts: list[float],
    closed: bool,
    lw: float,
    dash: float,
    clip: list[float],
    col: int,
    alpha: float,
):
    """Stroke a polyline (device pixels): quads per segment, round joins
    on thick lines, dashes when asked; a line thinner than a device pixel
    draws one pixel wide at proportionally less opacity.

    r: the canvas.
    pts: the polyline.
    closed: it closes back to its start.
    lw: the width in device pixels.
    dash: the dash length in device pixels (0: solid).
    clip: the clip in device pixels.
    col: the color.
    alpha: the opacity.
    """
    var w = lw
    var a = alpha
    if w < 1.0:
        a = a * w
        w = 1.0
    var parts: list[list[float]] = []
    if dash > 0.0:
        parts = __dash_split(pts, closed, dash)
    else:
        parts.append(pts.clone())
    # an opaque stroke fills piece by piece (each a small box to scan); a
    # translucent one fills as one union, so overlaps do not darken
    var each = a >= 1.0
    var all: list[float] = []
    var starts: list[int] = []
    for part in parts:
        var c = closed and dash <= 0.0
        var q = __stroke_poly(part, c, w)
        var np = part.len() / 2
        for i in range(q.len() / 8):
            starts.append(all.len() / 2)
            for k in range(8):
                all.append(q[8 * i + k])
            if each:
                __r_fill_slow(r, all, starts, clip, col, a)
                all = []
                starts = []
        if w > 4.0:
            var jfirst = 1
            var jlast = np - 1
            if c:
                jfirst = 0
                jlast = np
            for v in range(jfirst, jlast):
                starts.append(all.len() / 2)
                for z in __circle_pts(part[2 * v], part[2 * v + 1], w * 0.5, true):
                    all.append(z)
                if each:
                    __r_fill_slow(r, all, starts, clip, col, a)
                    all = []
                    starts = []
    if all.len() > 0:
        __r_fill_slow(r, all, starts, clip, col, a)

def __r_text_slow(r: Raster, fnt: PFont, p: Prim):
    """Fill a text's glyph outlines (quadratic curves flattened to the
    size), anchored and rotated.

    r: the canvas.
    fnt: the font.
    p: the text primitive.
    """
    var s = r.s
    var size = p.size * s
    var w = __text_w(fnt, p.text, p.size, p.bold) * s
    var ox = 0.0
    if p.anchor == 1:
        ox = -w / 2.0
    elif p.anchor == 2:
        ox = -w
    var ca = cos(p.rot * pi / 180.0)
    var sa = sin(p.rot * pi / 180.0)
    var ax = p.pts[0] * s
    var ay = p.pts[1] * s
    var nsub = int(size / 6.0) + 2
    if nsub > 8:
        nsub = 8
    var pts: list[float] = []
    var starts: list[int] = []
    var pen = ox
    for ch in p.text:
        var g = __glyph_of(fnt, ch, p.bold)
        var o = fnt.outl[g]
        var k = 0
        while k < o.len():
            var n = int(o[k])
            k = k + 1
            starts.append(pts.len() / 2)
            # local points: x right, y down
            var lx: list[float] = []
            var ly: list[float] = []
            var fl: list[float] = []
            for j in range(n):
                fl.append(o[k + 3 * j])
                lx.append(pen + o[k + 3 * j + 1] * size)
                ly.append(-o[k + 3 * j + 2] * size)
            k = k + 3 * n
            var j = 0
            while j < n:
                if fl[j] > 0.5:
                    pts.append(ax + lx[j] * ca - ly[j] * sa)
                    pts.append(ay + lx[j] * sa + ly[j] * ca)
                    j = j + 1
                else:
                    # quadratic from the previous on-curve point through
                    # this control to the next on-curve point
                    var j0 = j - 1
                    var j2 = (j + 1) % n
                    for t in range(1, nsub):
                        var u = float(t) / float(nsub)
                        var v = 1.0 - u
                        var qx = v * v * lx[j0] + 2.0 * v * u * lx[j] + u * u * lx[j2]
                        var qy = v * v * ly[j0] + 2.0 * v * u * ly[j] + u * u * ly[j2]
                        pts.append(ax + qx * ca - qy * sa)
                        pts.append(ay + qx * sa + qy * ca)
                    j = j + 1
        pen = pen + fnt.adv[g] * size
    __r_fill_slow(r, pts, starts, [0.0, 0.0, float(r.w), float(r.h)], p.fill, 1.0)

def __r_cell(r: Raster, p: Prim):
    """Fill a pixel-snapped rectangle.

    r: the canvas.
    p: the rectangle primitive.
    """
    var x0 = int(floor(p.pts[0] * r.s + 0.5))
    var y0 = int(floor(p.pts[1] * r.s + 0.5))
    var x1 = int(floor((p.pts[0] + p.pts[2]) * r.s + 0.5))
    var y1 = int(floor((p.pts[1] + p.pts[3]) * r.s + 0.5))
    if x0 < 0:
        x0 = 0
    if y0 < 0:
        y0 = 0
    if x1 > r.w:
        x1 = r.w
    if y1 > r.h:
        y1 = r.h
    var cr = uint8((p.fill >> 16) & 0xFF)
    var cg = uint8((p.fill >> 8) & 0xFF)
    var cb = uint8(p.fill & 0xFF)
    if x1 <= x0 or y1 <= y0:
        return
    unsafe:
        var px: ptr[uint8] = ptr_at(r.px)
        var i = (y0 * r.w + x0) * 3
        for x in range(x0, x1):
            px[i] = cr
            px[i + 1] = cg
            px[i + 2] = cb
            i = i + 3
        var first = px.offset((y0 * r.w + x0) * 3)
        for y in range(y0 + 1, y1):
            __c_memcpy(px.offset((y * r.w + x0) * 3), first, (x1 - x0) * 3)

def __r_blend(r: Raster, x: int, y: int, col: int, a: float):
    """Blend one pixel toward a color.

    r: the canvas.
    x, y: the pixel (inside the canvas).
    col: the color.
    a: the weight (coverage times opacity).
    """
    unsafe:
        var px: ptr[uint8] = ptr_at(r.px)
        var i = (y * r.w + x) * 3
        var o0 = float(px[i])
        var o1 = float(px[i + 1])
        var o2 = float(px[i + 2])
        px[i] = uint8(int(o0 + (float((col >> 16) & 0xFF) - o0) * a + 0.5))
        px[i + 1] = uint8(int(o1 + (float((col >> 8) & 0xFF) - o1) * a + 0.5))
        px[i + 2] = uint8(int(o2 + (float(col & 0xFF) - o2) * a + 0.5))

def __r_rect_slow(
    r: Raster,
    x0: float,
    y0: float,
    x1: float,
    y1: float,
    clip: list[float],
    col: int,
    a: float,
):
    """Fill an axis-aligned rectangle (device pixels) with exact edge
    coverage; an opaque one copies its full rows.

    r: the canvas.
    x0, y0, x1, y1: the corners (x0 < x1, y0 < y1).
    clip: the clip in device pixels.
    col: the color.
    a: the opacity.
    """
    var ax0 = __maxf(__maxf(x0, clip[0]), 0.0)
    var ay0 = __maxf(__maxf(y0, clip[1]), 0.0)
    var ax1 = __minf(__minf(x1, clip[2]), float(r.w))
    var ay1 = __minf(__minf(y1, clip[3]), float(r.h))
    if ax1 <= ax0 or ay1 <= ay0 or a <= 0.0:
        return
    var ix0 = int(floor(ax0))
    var iy0 = int(floor(ay0))
    var ix1 = int(ceil(ax1))
    var iy1 = int(ceil(ay1))
    var full = -1
    for y in range(iy0, iy1):
        var cy = __minf(float(y + 1), ay1) - __maxf(float(y), ay0)
        if cy >= 1.0 and a >= 1.0 and full >= 0:
            # an interior row of an opaque rectangle: copy the first one
            unsafe:
                var px: ptr[uint8] = ptr_at(r.px)
                __c_memcpy(
                    px.offset((y * r.w + ix0) * 3),
                    px.offset((full * r.w + ix0) * 3),
                    (ix1 - ix0) * 3,
                )
            continue
        for x in range(ix0, ix1):
            var cx = __minf(float(x + 1), ax1) - __maxf(float(x), ax0)
            __r_blend(r, x, y, col, cx * cy * a)
        if cy >= 1.0 and full < 0:
            full = y

def __r_prim_slow(r: Raster, sc: Scene, p: Prim):
    """Draw one primitive.

    r: the canvas.
    sc: the scene (clips, font).
    p: the primitive.
    """
    var s = r.s
    var clip = [0.0, 0.0, float(r.w), float(r.h)]
    if p.clip >= 0:
        var c = p.clip * 4
        clip = [
            sc.clips[c] * s,
            sc.clips[c + 1] * s,
            (sc.clips[c] + sc.clips[c + 2]) * s,
            (sc.clips[c + 1] + sc.clips[c + 3]) * s,
        ]
    match p.kind:
        case 0:
            var pts: list[float] = []
            for v in p.pts:
                pts.append(v * s)
            var rect = (
                p.pts.len() == 8
                and pts[1] == pts[3]
                and pts[2] == pts[4]
                and pts[5] == pts[7]
                and pts[6] == pts[0]
            )
            if p.fill >= 0 and p.closed and rect and pts[0] < pts[2] and pts[1] < pts[5]:
                __r_rect_slow(r, pts[0], pts[1], pts[2], pts[5], clip, p.fill, p.fill_a)
            elif p.fill >= 0 and p.closed:
                __r_fill_slow(r, pts, p.starts, clip, p.fill, p.fill_a)
            if p.stroke >= 0:
                __r_stroke_slow(r, pts, p.closed, p.lw * s, p.dash * s, clip, p.stroke, p.stroke_a)
        case 1:
            if p.fill >= 0:
                var c = __circle_pts(p.pts[0] * s, p.pts[1] * s, p.pts[2] * s, false)
                __r_fill_slow(r, c, [0], clip, p.fill, p.fill_a)
            if p.stroke >= 0:
                # the ring between two circles
                var h = 0.5 * p.lw
                var c = __circle_pts(p.pts[0] * s, p.pts[1] * s, (p.pts[2] + h) * s, false)
                var n = c.len() / 2
                for v in __circle_pts(p.pts[0] * s, p.pts[1] * s, (p.pts[2] - h) * s, true):
                    c.append(v)
                __r_fill_slow(r, c, [0, n], clip, p.stroke, p.stroke_a)
        case 2:
            __r_text_slow(r, sc.fnt, p)
        case _:
            __r_cell(r, p)

def __png_scene_slow(sc: Scene, path: str, scale: float) throws IoError:
    """Rasterize a scene and write it as a PNG.

    sc: the scene.
    path: the file.
    scale: device pixels per figure pixel.
    throws IoError: the file cannot be written.
    """
    var w = int(floor(float(sc.width) * scale + 0.5))
    var h = int(floor(float(sc.height) * scale + 0.5))
    unsafe:
        var px: ptr[uint8] = alloc(w * h * 3)
        var accb: ptr[float] = alloc((w + 3) * (h + 1))
        var rows: ptr[int] = alloc(2 * h + 2)
        var accu: ptr[uint8] = ptr_at(accb.addr())
        __c_memset(accu, int32(0), (w + 3) * (h + 1) * 8)
        var br = uint8((sc.bg >> 16) & 0xFF)
        var bgg = uint8((sc.bg >> 8) & 0xFF)
        var bb = uint8(sc.bg & 0xFF)
        var i = 0
        while i < w * 3:
            px[i] = br
            px[i + 1] = bgg
            px[i + 2] = bb
            i = i + 3
        var y = 1
        while y < h:
            __c_memcpy(px.offset(y * w * 3), px, w * 3)
            y = y + 1
        var r = Raster(w, h, scale, w + 3, px.addr(), accb.addr(), rows.addr())
        for p in sc.prims:
            __r_prim_slow(r, sc, p)
        var png = __png_encode_slow(px, w, h)
        px.free()
        accb.free()
        rows.free()
        __pbuf_save(png, path)

# ---------------------------------------------------------------- PNG encoding

def __png_encode_slow(px: ptr[uint8], w: int, h: int) -> ptr[int]:
    """Encode an RGB buffer as a PNG file's bytes (buffer: address, length,
    capacity).

    px: the RGB buffer (w*h*3 bytes).
    w, h: the size.
    returns: the PNG bytes buffer.
    """
    var raw_n = h * (1 + w * 3)
    unsafe:
        var raw: ptr[uint8] = alloc(raw_n)
        var y = 0
        while y < h:
            var base = y * (1 + w * 3)
            raw[base] = 0  # filter: none
            __c_memcpy(raw.offset(base + 1), px.offset(y * w * 3), w * 3)
            y = y + 1
        var z: ptr[uint8] = alloc(__compressed_room(raw_n))
        var zlen = __compressed(z, raw, raw_n)
        var out = __pbuf_new()
        # signature
        var sig = [137, 80, 78, 71, 13, 10, 26, 10]
        var i = 0
        while i < 8:
            __pbuf_byte(out, sig[i])
            i = i + 1
        # IHDR
        var ihdr = __pbuf_new()
        __pbuf_be32(ihdr, w)
        __pbuf_be32(ihdr, h)
        __pbuf_byte(ihdr, 8)  # bit depth
        __pbuf_byte(ihdr, 2)  # color type: RGB
        __pbuf_byte(ihdr, 0)
        __pbuf_byte(ihdr, 0)
        __pbuf_byte(ihdr, 0)
        __png_chunk_slow(out, "IHDR", ihdr)
        # IDAT
        __png_chunk_data_slow(out, "IDAT", z, zlen)
        # IEND
        __png_chunk_slow(out, "IEND", __pbuf_new())
        raw.free()
        z.free()
        return out

def __pbuf_byte(b: ptr[int], x: int):
    """Append one byte.

    b: the buffer.
    x: the byte.
    """
    unsafe:
        var at = __pbuf_room(b, 1)
        at[0] = uint8(x)
        b[1] = b[1] + 1

def __pbuf_be32(b: ptr[int], x: int):
    """Append a big-endian 32-bit int.

    b: the buffer.
    x: the int.
    """
    __pbuf_byte(b, (x >> 24) & 0xFF)
    __pbuf_byte(b, (x >> 16) & 0xFF)
    __pbuf_byte(b, (x >> 8) & 0xFF)
    __pbuf_byte(b, x & 0xFF)

def __png_chunk_slow(out: ptr[int], typ: str, data: ptr[int]):
    """Append a PNG chunk from a data buffer (freed).

    out: the output buffer.
    typ: the 4-letter type.
    data: the data buffer.
    """
    unsafe:
        var n = data[1]
        var t: ptr[uint8] = ptr_at(data[0])
        __pbuf_be32(out, n)
        var crcbuf = __pbuf_new()
        __pbuf_tag(crcbuf, typ)
        __pbuf_putb(crcbuf, t, n)
        __pbuf_tag(out, typ)
        __pbuf_putb(out, t, n)
        var crc = __c_crc32(0, ptr_at(crcbuf[0]), uint32(crcbuf[1]))
        __pbuf_be32(out, crc)
        t.free()
        data.free()

def __png_chunk_data_slow(out: ptr[int], typ: str, z: ptr[uint8], n: int):
    """Append a PNG chunk from raw bytes.

    out: the output buffer.
    typ: the 4-letter type.
    z: the bytes.
    n: the count.
    """
    unsafe:
        __pbuf_be32(out, n)
        var crcbuf = __pbuf_new()
        __pbuf_tag(crcbuf, typ)
        __pbuf_putb(crcbuf, z, n)
        __pbuf_tag(out, typ)
        __pbuf_putb(out, z, n)
        var crc = __c_crc32(0, ptr_at(crcbuf[0]), uint32(crcbuf[1]))
        __pbuf_be32(out, crc)

# ---------------------------------------------------------------- PDF
#
# One page holding the scene's primitives as vector operators, in figure
# pixels: the page's matrix scales them to points (96 pixels per inch,
# as CSS and the SVG) and turns y down. The texts are drawn with the
# glyphs the PNG draws, embedded as a TrueType font holding the figure's
# characters, each a glyph id of its own with its Unicode value in the
# ToUnicode map: the text is selected and searched as it was written,
# a character the font lacks (drawn as '?') too. The bytes depend on
# the scene alone.

class PdfFont:
    """One weight's characters in a PDF, by glyph id from 1.

    bold: the bold weight.
    chars: their code points, in order of use.
    ids: a code point to its glyph id.
    """
    bold: bool
    chars: list[int] = []
    ids: dict[int, int] = {}

def __hex4(x: int) -> str:
    """A 16-bit value as 4 hexadecimal digits.

    x: the value.
    returns: the digits.
    """
    var h = "0123456789ABCDEF"
    var out = ""
    for k in [12, 8, 4, 0]:
        var d = (x >> k) & 15
        out = out + h.slice(d, d + 1)
    return out

def __pdf_glyphs(f: var PdfFont, s: str) -> str:
    """A text as a PDF string of glyph ids; its new characters join the
    font.

    f: the font (mutated).
    s: the text.
    returns: the hexadecimal string.
    """
    var out = __sb_new()
    __sb_puts(out, "<")
    for ch in s:
        var c = int(ch)
        if not f.ids.contains(c):
            f.chars.append(c)
            f.ids[c] = f.chars.len()
        __sb_puts(out, __hex4(f.ids[c]))
    __sb_puts(out, ">")
    return __sb_str(out)

def __pdf_rgb(c: int) -> str:
    """A color's three components, as PDF operands.

    c: the packed color.
    returns: "r g b", each in 0..1.
    """
    var r = __fmtf(float((c >> 16) & 0xFF) / 255.0, 3)
    var g = __fmtf(float((c >> 8) & 0xFF) / 255.0, 3)
    var b = __fmtf(float(c & 0xFF) / 255.0, 3)
    return r + " " + g + " " + b

def __pdf_pt(b: var list[str], x: float, y: float, op: str):
    """Append a point and its operator.

    b: the buffer.
    x, y: the point.
    op: the operator, with its separators.
    """
    __sb_puts(b, __fmtf(x, 2))
    __sb_puts(b, " ")
    __sb_puts(b, __fmtf(y, 2))
    __sb_puts(b, op)

def __pdf_path(b: var list[str], p: Prim):
    """A path's construction operators.

    b: the buffer.
    p: the path or circle primitive.
    """
    if p.kind == 1:
        # four Bezier quarters
        var x = p.pts[0]
        var y = p.pts[1]
        var r = p.pts[2]
        var k = r * 0.5522847498
        __pdf_pt(b, x + r, y, " m ")
        __pdf_pt(b, x + r, y + k, " ")
        __pdf_pt(b, x + k, y + r, " ")
        __pdf_pt(b, x, y + r, " c ")
        __pdf_pt(b, x - k, y + r, " ")
        __pdf_pt(b, x - r, y + k, " ")
        __pdf_pt(b, x - r, y, " c ")
        __pdf_pt(b, x - r, y - k, " ")
        __pdf_pt(b, x - k, y - r, " ")
        __pdf_pt(b, x, y - r, " c ")
        __pdf_pt(b, x + k, y - r, " ")
        __pdf_pt(b, x + r, y - k, " ")
        __pdf_pt(b, x + r, y, " c h\n")
        return
    var np = p.pts.len() / 2
    for ci in range(p.starts.len()):
        var s = p.starts[ci]
        var e = np
        if ci + 1 < p.starts.len():
            e = p.starts[ci + 1]
        for i in range(s, e):
            if i == s:
                __pdf_pt(b, p.pts[2 * i], p.pts[2 * i + 1], " m\n")
            else:
                __pdf_pt(b, p.pts[2 * i], p.pts[2 * i + 1], " l\n")
        if p.closed:
            __sb_puts(b, "h\n")

def __pdf_alpha(b: var list[str], states: var list[str], a: float):
    """Set the opacity of the next fill and stroke.

    b: the buffer.
    states: the page's opacities, by graphics state (extended).
    a: the opacity.
    """
    var t = __fmtf(__clampf(a, 0.0, 1.0), 3)
    var at = -1
    for i in range(states.len()):
        if states[i] == t:
            at = i
    if at < 0:
        at = states.len()
        states.append(t)
    __sb_puts(b, "/G")
    __sb_puti(b, at)
    __sb_puts(b, " gs\n")

def __cell_key(x: float, y: float) -> str:
    """A cell corner as a lookup key.

    x, y: the corner.
    returns: the key.
    """
    return __fmtf(x, 1) + " " + __fmtf(y, 1)

def __pdf_cells(b: var list[str], prims: list[Prim], from_: int, to: int):
    """A run of cells. A viewer anti-aliases each cell's edges on its
    own, which would leave hairlines between neighbors: a cell reaches
    under the neighbors drawn after it (right, down, or up).

    b: the buffer.
    prims: the scene's primitives.
    from_, to: the run, prims[from_] to prims[to - 1].
    """
    var at: dict[str, int] = {}
    for i in range(from_, to):
        at[__cell_key(prims[i].pts[0], prims[i].pts[1])] = i
    var last = -1
    for i in range(from_, to):
        var x = prims[i].pts[0]
        var y = prims[i].pts[1]
        var w = prims[i].pts[2]
        var h = prims[i].pts[3]
        if prims[i].fill != last:
            last = prims[i].fill
            __sb_puts(b, __pdf_rgb(last))
            __sb_puts(b, " rg\n")
        var right = at.get(__cell_key(x + w, y)).unwrap_or(-1) > i
        var down = at.get(__cell_key(x, y + h)).unwrap_or(-1) > i
        var corner = at.get(__cell_key(x + w, y + h)).unwrap_or(-1) > i
        if at.get(__cell_key(x, y - h)).unwrap_or(-1) > i:
            y = y - 0.5 * h
            h = 1.5 * h
        if right and down and not corner:
            # (the missing corner stays clear)
            __pdf_box(b, x, y, w * 1.5, h, "f\n")
            __pdf_box(b, x, y, w, h * 1.5, "f\n")
            continue
        if right:
            w = w * 1.5
        if down:
            h = h * 1.5
        __pdf_box(b, x, y, w, h, "f\n")

def __pdf_box(b: var list[str], x: float, y: float, w: float, h: float, op: str):
    """A rectangle and its painting operator.

    b: the buffer.
    x, y, w, h: the rectangle.
    op: the operator.
    """
    __pdf_pt(b, x, y, " ")
    __pdf_pt(b, w, h, " re ")
    __sb_puts(b, op)

def __pdf_prim(
    b: var list[str],
    fnt: PFont,
    p: Prim,
    regular: var PdfFont,
    bold: var PdfFont,
    states: var list[str],
):
    """One path, circle or text as page operators.

    b: the buffer.
    fnt: the font the texts were measured with.
    p: the primitive.
    regular, bold: the page's fonts (mutated).
    states: the page's opacities (mutated).
    """
    if p.kind == 2:
        var a = p.rot * pi / 180.0
        var ca = cos(a)
        var sa = sin(a)
        var back = 0.0
        if p.anchor == 1:
            back = 0.5 * __text_w(fnt, p.text, p.size, p.bold)
        elif p.anchor == 2:
            back = __text_w(fnt, p.text, p.size, p.bold)
        __pdf_alpha(b, states, 1.0)
        __sb_puts(b, __pdf_rgb(p.fill))
        __sb_puts(b, " rg BT ")
        if p.bold:
            __sb_puts(b, "/B ")
        else:
            __sb_puts(b, "/R ")
        __sb_puts(b, __fmtf(p.size, 2))
        __sb_puts(b, " Tf ")
        # the glyphs' y goes up, the page's down
        __sb_puts(b, __fmtf(ca, 5) + " " + __fmtf(sa, 5) + " ")
        __sb_puts(b, __fmtf(sa, 5) + " " + __fmtf(-ca, 5) + " ")
        __pdf_pt(b, p.pts[0] - back * ca, p.pts[1] - back * sa, " Tm ")
        if p.bold:
            __sb_puts(b, __pdf_glyphs(bold, p.text))
        else:
            __sb_puts(b, __pdf_glyphs(regular, p.text))
        __sb_puts(b, " Tj ET\n")
        return
    if p.fill >= 0 and (p.closed or p.kind == 1):
        __pdf_alpha(b, states, p.fill_a)
        __sb_puts(b, __pdf_rgb(p.fill))
        __sb_puts(b, " rg\n")
        __pdf_path(b, p)
        __sb_puts(b, "f\n")
    if p.stroke >= 0:
        __pdf_alpha(b, states, p.stroke_a)
        __sb_puts(b, __pdf_rgb(p.stroke))
        __sb_puts(b, " RG ")
        __sb_puts(b, __fmtf(p.lw, 2))
        if p.dash > 0.0:
            __sb_puts(b, " w [")
            __sb_puts(b, __fmtf(p.dash, 2) + " " + __fmtf(p.dash * 0.75, 2))
            __sb_puts(b, "] 0 d\n")
        else:
            __sb_puts(b, " w [] 0 d\n")
        __pdf_path(b, p)
        __sb_puts(b, "S\n")

def __pbuf_be16(b: ptr[int], x: int):
    """Append a big-endian 16-bit int (a negative one in two's
    complement).

    b: the buffer.
    x: the int.
    """
    __pbuf_byte(b, (x >> 8) & 0xFF)
    __pbuf_byte(b, x & 0xFF)

def __ttf_sum(b: ptr[int], from_: int, n: int) -> int:
    """A TrueType checksum: the sum of the big-endian 32-bit words.

    b: the buffer.
    from_: the first byte.
    n: the byte count (a multiple of 4).
    returns: the sum modulo 2**32.
    """
    var sum = 0
    unsafe:
        var t: ptr[uint8] = ptr_at(b[0])
        var i = from_
        while i < from_ + n:
            var hi = (int(t[i]) << 24) | (int(t[i + 1]) << 16)
            sum = sum + (hi | (int(t[i + 2]) << 8) | int(t[i + 3]))
            i = i + 4
    return sum & 0xFFFFFFFF

def __em(x: float) -> int:
    """An em length in the embedded font's units, 1024 to the em (the
    outlines' own grid: exact).

    x: the length in em.
    returns: the units.
    """
    return int(floor(x * 1024.0 + 0.5))

def __ttf_slow(fnt: PFont, f: PdfFont) -> ptr[int]:
    """The TrueType file of a PDF font: the outlines of its characters
    and the tables a PDF reader needs (glyf, head, hhea, hmtx, loca,
    maxp). Glyph 0 is the '?' of a missing character.

    fnt: the decoded font.
    f: the characters.
    returns: the file's bytes.
    """
    var glyphs = [__glyph_of(fnt, '?', f.bold)]
    for c in f.chars:
        glyphs.append(__pdf_glyph(fnt, c, f.bold))
    var n = glyphs.len()
    var glyf = __pbuf_new()
    var loca = __pbuf_new()
    var hmtx = __pbuf_new()
    var box = [0, 0, 0, 0]
    var most_pts = 0
    var most_contours = 0
    var widest = 0
    var most_left = 0
    unsafe:
        for g in glyphs:
            __pbuf_be32(loca, glyf[1])
            # the contours: ends, flags, points
            var ends: list[int] = []
            var on: list[bool] = []
            var xs: list[int] = []
            var ys: list[int] = []
            var k = 0
            while k < fnt.outl[g].len():
                var np = int(fnt.outl[g][k])
                for j in range(np):
                    on.append(fnt.outl[g][k + 1 + 3 * j] > 0.5)
                    xs.append(__em(fnt.outl[g][k + 2 + 3 * j]))
                    ys.append(__em(fnt.outl[g][k + 3 + 3 * j]))
                k = k + 1 + 3 * np
                ends.append(xs.len() - 1)
            var x0 = 0
            var y0 = 0
            var x1 = 0
            var y1 = 0
            for i in range(xs.len()):
                if i == 0 or xs[i] < x0:
                    x0 = xs[i]
                if i == 0 or ys[i] < y0:
                    y0 = ys[i]
                if i == 0 or xs[i] > x1:
                    x1 = xs[i]
                if i == 0 or ys[i] > y1:
                    y1 = ys[i]
            var adv = __em(fnt.adv[g])
            __pbuf_be16(hmtx, adv)
            __pbuf_be16(hmtx, x0)
            widest = __maxi(widest, adv)
            most_left = -__maxi(-most_left, -x0)
            box[0] = -__maxi(-box[0], -x0)
            box[1] = -__maxi(-box[1], -y0)
            box[2] = __maxi(box[2], x1)
            box[3] = __maxi(box[3], y1)
            most_pts = __maxi(most_pts, xs.len())
            most_contours = __maxi(most_contours, ends.len())
            if xs.len() == 0:
                continue
            __pbuf_be16(glyf, ends.len())
            for v in [x0, y0, x1, y1]:
                __pbuf_be16(glyf, v)
            for v in ends:
                __pbuf_be16(glyf, v)
            __pbuf_be16(glyf, 0)
            for v in on:
                __pbuf_byte(glyf, 1 if v else 0)
            var last = 0
            for v in xs:
                __pbuf_be16(glyf, v - last)
                last = v
            last = 0
            for v in ys:
                __pbuf_be16(glyf, v - last)
                last = v
            while glyf[1] % 4 != 0:
                __pbuf_byte(glyf, 0)
        __pbuf_be32(loca, glyf[1])
    var head = __pbuf_new()
    # version, revision, checksum (set below), magic; flags: the baseline
    # at 0, the left side bearing at x = 0; units per em; no dates
    for v in [0x10000, 0x10000, 0, 0x5F0F3CF5]:
        __pbuf_be32(head, v)
    __pbuf_be16(head, 3)
    __pbuf_be16(head, 1024)
    for v in [0, 0, 0, 0]:
        __pbuf_be32(head, v)
    for v in box:
        __pbuf_be16(head, v)
    # style, smallest size, direction, 32-bit loca, glyph format, padding
    for v in [1 if f.bold else 0, 8, 2, 1, 0, 0]:
        __pbuf_be16(head, v)
    var hhea = __pbuf_new()
    __pbuf_be32(hhea, 0x10000)
    var reach = [927, -217, 34, widest, most_left, 0, box[2], 1, 0, 0, 0, 0, 0, 0, 0, n]
    for v in reach:
        __pbuf_be16(hhea, v)
    var maxp = __pbuf_new()
    __pbuf_be32(maxp, 0x10000)
    for v in [n, most_pts, most_contours, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]:
        __pbuf_be16(maxp, v)
    # the table directory, then the tables, aligned
    var out = __pbuf_new()
    var tags = ["glyf", "head", "hhea", "hmtx", "loca", "maxp"]
    # (the buffers' addresses)
    var tables: list[int] = []
    unsafe:
        tables = [glyf.addr(), head.addr(), hhea.addr(), hmtx.addr(), loca.addr(), maxp.addr()]
    __pbuf_be32(out, 0x10000)
    for v in [6, 64, 2, 32]:
        __pbuf_be16(out, v)
    var at = 12 + 16 * 6
    var head_at = 0
    unsafe:
        for i in range(6):
            var b: ptr[int] = ptr_at(tables[i])
            var len = b[1]
            while b[1] % 4 != 0:
                __pbuf_byte(b, 0)
            if i == 1:
                head_at = at
            __pbuf_tag(out, tags[i])
            __pbuf_be32(out, __ttf_sum(b, 0, b[1]))
            __pbuf_be32(out, at)
            __pbuf_be32(out, len)
            at = at + b[1]
        for v in tables:
            var b: ptr[int] = ptr_at(v)
            __pbuf_putb(out, ptr_at(b[0]), b[1])
            __pbuf_free(b)
        var adjust = (0xB1B0AFBA - __ttf_sum(out, 0, out[1])) & 0xFFFFFFFF
        var t: ptr[uint8] = ptr_at(out[0])
        for k in range(4):
            t[head_at + 8 + k] = uint8((adjust >> (24 - 8 * k)) & 0xFF)
    return out

def __pdf_glyph(fnt: PFont, c: int, bold: bool) -> int:
    """A code point's glyph in the decoded font.

    fnt: the font.
    c: the code point.
    bold: the bold weight.
    returns: the glyph index (a missing character's is '?').
    """
    var g = 31
    if fnt.index.contains(c):
        g = fnt.index[c]
    if bold:
        g = g + fnt.nchars
    return g

class PdfOut:
    """A PDF file being written.

    buf: the bytes.
    offs: each object's offset, from object 1.
    """
    buf: ptr[int]
    offs: list[int] = []

def __pdf_obj(o: var PdfOut, body: str):
    """Append the next object.

    o: the file.
    body: the object.
    """
    unsafe:
        o.offs.append(o.buf[1])
    __pbuf_text(o.buf, str(o.offs.len()) + " 0 obj\n" + body + "\nendobj\n")

def __pdf_stream(o: var PdfOut, entries: str, data: ptr[int]):
    """Append a compressed stream as the next object.

    o: the file.
    entries: its dictionary's other entries.
    data: the bytes (freed).
    """
    var z = __pbuf_deflate(data)
    unsafe:
        o.offs.append(o.buf[1])
        var dict_ = "<< " + entries + "/Filter /FlateDecode /Length " + str(z[1]) + " >>"
        __pbuf_text(o.buf, str(o.offs.len()) + " 0 obj\n" + dict_ + "\nstream\n")
        __pbuf_putb(o.buf, ptr_at(z[0]), z[1])
    __pbuf_text(o.buf, "\nendstream\nendobj\n")
    __pbuf_free(z)

def __utf16(c: int) -> str:
    """A code point in UTF-16, hexadecimal; a control character is the
    replacement character.

    c: the code point.
    returns: 4 or 8 digits.
    """
    if c < 32 or (c >= 127 and c < 160):
        return "FFFD"
    if c < 0x10000:
        return __hex4(c)
    var v = c - 0x10000
    return __hex4(0xD800 | (v >> 10)) + __hex4(0xDC00 | (v & 0x3FF))

def __pdf_font_slow(o: var PdfOut, fnt: PFont, f: PdfFont):
    """Append a font: five objects, the composite font first.

    o: the file.
    fnt: the decoded font.
    f: the characters.
    """
    var ttf = __ttf_slow(fnt, f)
    # the subset's tag: six letters from its bytes' checksum
    var name = ""
    unsafe:
        var crc = __c_crc32(0, ptr_at(ttf[0]), uint32(ttf[1]))
        for k in range(6):
            var d = crc % 26
            name = name + "ABCDEFGHIJKLMNOPQRSTUVWXYZ".slice(d, d + 1)
            crc = crc / 26
    name = name + ("+Arimo-Bold" if f.bold else "+Arimo-Regular")
    var at = o.offs.len()
    var refs: list[str] = []
    for k in range(1, 6):
        refs.append(str(at + k) + " 0 R")
    __pdf_obj(
        o,
        "<< /Type /Font /Subtype /Type0 /BaseFont /" + name + " /Encoding /Identity-H /DescendantFonts [" + refs[1] + "] /ToUnicode " + refs[4] + " >>",
    )
    var w = __sb_new()
    __sb_puts(w, __fmtf(fnt.adv[__glyph_of(fnt, '?', f.bold)] * 1000.0, 2))
    for c in f.chars:
        __sb_puts(w, " " + __fmtf(fnt.adv[__pdf_glyph(fnt, c, f.bold)] * 1000.0, 2))
    __pdf_obj(
        o,
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /" + name + " /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor " + refs[2] + " /CIDToGIDMap /Identity /W [0 [" + __sb_str(w) + "]] >>",
    )
    var stem = "140" if f.bold else "80"
    __pdf_obj(
        o,
        "<< /Type /FontDescriptor /FontName /" + name + " /Flags 4 /FontBBox [-500 -300 2000 1100] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 716 /StemV " + stem + " /FontFile2 " + refs[3] + " >>",
    )
    unsafe:
        var entries = "/Length1 " + str(ttf[1]) + " "
        __pdf_stream(o, entries, ttf)
    var m = __sb_new()
    __sb_puts(m, "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n")
    __sb_puts(m, "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n")
    __sb_puts(m, "/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n")
    __sb_puts(m, "1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n")
    var i = 0
    while i < f.chars.len():
        # at most 100 entries a block
        var k = f.chars.len() - i
        if k > 100:
            k = 100
        __sb_puti(m, k)
        __sb_puts(m, " beginbfchar\n")
        for j in range(i, i + k):
            __sb_puts(m, "<" + __hex4(j + 1) + "> <" + __utf16(f.chars[j]) + ">\n")
        __sb_puts(m, "endbfchar\n")
        i = i + k
    __sb_puts(m, "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n")
    var cmap = __pbuf_new()
    __pbuf_text(cmap, __sb_str(m))
    __pdf_stream(o, "", cmap)

def __pdf_page_slow(
    sc: Scene,
    regular: var PdfFont,
    bold: var PdfFont,
    states: var list[str],
) -> ptr[int]:
    """A scene as a PDF page's content.

    sc: the scene.
    regular, bold: the page's fonts (mutated: the characters used).
    states: the page's opacities (mutated).
    returns: the operators.
    """
    var b = __sb_new()
    __sb_puts(b, "0.75 0 0 -0.75 0 ")
    __sb_puts(b, __fmtf(float(sc.height) * 0.75, 2))
    __sb_puts(b, " cm 1 j\n")
    __sb_puts(b, __pdf_rgb(sc.bg))
    __sb_puts(b, " rg ")
    __pdf_box(b, 0.0, 0.0, float(sc.width), float(sc.height), "f\n")
    var cur = -1
    var i = 0
    while i < sc.prims.len():
        var clip = sc.prims[i].clip
        if clip != cur:
            if cur >= 0:
                __sb_puts(b, "Q\n")
            if clip >= 0:
                __sb_puts(b, "q ")
                var c = clip * 4
                __pdf_box(
                    b,
                    sc.clips[c],
                    sc.clips[c + 1],
                    sc.clips[c + 2],
                    sc.clips[c + 3],
                    "W n\n",
                )
            cur = clip
        if sc.prims[i].kind != 3:
            __pdf_prim(b, sc.fnt, sc.prims[i], regular, bold, states)
            i = i + 1
            continue
        var j = i
        while j < sc.prims.len() and sc.prims[j].kind == 3:
            j = j + 1
        __pdf_alpha(b, states, 1.0)
        __pdf_cells(b, sc.prims, i, j)
        i = j
    if cur >= 0:
        __sb_puts(b, "Q\n")
    var out = __pbuf_new()
    __pbuf_text(out, __sb_str(b))
    return out

def __pdf_scene_slow(sc: Scene, path: str) throws IoError:
    """Write a scene as a one-page PDF.

    sc: the scene.
    path: the file.
    throws IoError: the file cannot be written.
    """
    var regular = PdfFont(false)
    var bold = PdfFont(true)
    var states: list[str] = []
    var page = __pdf_page_slow(sc, regular, bold, states)
    var o = PdfOut(__pbuf_new())
    __pbuf_text(o.buf, "%PDF-1.4\n%")
    # bytes over 127: the file is binary
    for c in [0xE2, 0xE3, 0xCF, 0xD3]:
        __pbuf_byte(o.buf, c)
    __pbuf_text(o.buf, "\n")
    __pdf_obj(o, "<< /Type /Catalog /Pages 2 0 R >>")
    __pdf_obj(o, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    var fonts = ""
    var next = 5
    if regular.chars.len() > 0:
        fonts = fonts + "/R " + str(next) + " 0 R "
        next = next + 5
    if bold.chars.len() > 0:
        fonts = fonts + "/B " + str(next) + " 0 R "
    var gs = ""
    for i in range(states.len()):
        gs = gs + "/G" + str(i) + " << /ca " + states[i] + " /CA " + states[i] + " >> "
    var size = __fmtf(float(sc.width) * 0.75, 2) + " " + __fmtf(float(sc.height) * 0.75, 2)
    __pdf_obj(
        o,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 " + size + "] /Contents 4 0 R /Group << /S /Transparency /CS /DeviceRGB >> /Resources << /Font << " + fonts + ">> /ExtGState << " + gs + ">> >> >>",
    )
    __pdf_stream(o, "", page)
    if regular.chars.len() > 0:
        __pdf_font_slow(o, sc.fnt, regular)
    if bold.chars.len() > 0:
        __pdf_font_slow(o, sc.fnt, bold)
    var at = 0
    unsafe:
        at = o.buf[1]
    var n = o.offs.len() + 1
    var x = __sb_new()
    __sb_puts(x, "xref\n0 " + str(n) + "\n0000000000 65535 f \n")
    for v in o.offs:
        var d = str(v)
        while d.len() < 10:
            d = "0" + d
        __sb_puts(x, d + " 00000 n \n")
    __sb_puts(
        x,
        "trailer\n<< /Size " + str(n) + " /Root 1 0 R >>\nstartxref\n" + str(at) + "\n%%EOF\n",
    )
    __pbuf_text(o.buf, __sb_str(x))
    __pbuf_save(o.buf, path)
