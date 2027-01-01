/* pat runtime: std.gzip's `gzip`, in memory (runtime/std/gzmem.pat), over
 * zlib. It asks nothing of an operating system; a file of its own, so that a
 * program that only compresses holds no other part of zlib. */
#include "internal.h"
#include <zlib.h>

/* Compress n bytes into one gzip member (no file name, modification
   time 0, OS byte 255: Python's gzip.compress) at a zlib level (0 to 9), into a malloc'd buffer whose address
   goes to out[0]. Returns its length. */
int64_t pat_gz_deflate(const uint8_t *src, int64_t n, int64_t level, int64_t *out) {
    z_stream z;
    memset(&z, 0, sizeof z);
    if (deflateInit2(&z, (int)level, Z_DEFLATED, 16 + 15, 8, Z_DEFAULT_STRATEGY) != Z_OK) pat_panic_msg("out of memory");
    size_t cap = (size_t)deflateBound(&z, (uLong)n) + 64;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) pat_panic_msg("out of memory");
    /* zlib counts in uInt: the input and the room are given 1 GiB at a
       time (pat_gz_inflate's chunks), so an input over 4 GiB is whole */
    z.next_in = (Bytef *)src;
    z.next_out = buf;
    size_t in_left = n > 0 ? (size_t)n : 0, out_left = cap;
    int r;
    for (;;) {
        if (z.avail_in == 0 && in_left > 0) {
            uInt k = in_left > 0x40000000u ? 0x40000000u : (uInt)in_left;
            z.avail_in = k;
            in_left -= k;
        }
        if (z.avail_out == 0 && out_left > 0) {
            uInt k = out_left > 0x40000000u ? 0x40000000u : (uInt)out_left;
            z.avail_out = k;
            out_left -= k;
        }
        r = deflate(&z, in_left == 0 ? Z_FINISH : Z_NO_FLUSH);
        if (r == Z_STREAM_END) break;
        if (r != Z_OK && r != Z_BUF_ERROR) break;
        /* no room left at all (deflateBound's promise broken), or no
           progress possible: a failure, not a loop */
        if (z.avail_out == 0 && out_left == 0) break;
        if (r == Z_BUF_ERROR && z.avail_in == 0 && in_left == 0) break;
    }
    size_t len = z.total_out;
    deflateEnd(&z);
    if (r != Z_STREAM_END) pat_panic_msg("gzip: deflate failed");
    /* the OS byte: 255 (unknown), as Python's gzip.compress writes it,
       not zlib's own system's: the same bytes on every system */
    buf[9] = 255;
    out[0] = (int64_t)(intptr_t)buf;
    return (int64_t)len;
}
