/* pat runtime: std.gzip's `gunzip`, in memory (runtime/std/gzmem.pat), over
 * zlib. It asks nothing of an operating system; a file of its own, so that a
 * program that only decompresses holds no other part of zlib. */
#include "internal.h"
#include <zlib.h>

/* Inflate the gzip members of n bytes one after the other (zero bytes
   between and after them skipped, as Python's gzip.decompress), each
   one's CRC32 and length checked, into a malloc'd buffer whose address
   goes to out[0] (none for an empty result). Returns its length; -1 when
   the bytes do not start a gzip member, -2 when they end inside one, -3
   when a member is corrupt. */
int64_t pat_gz_inflate(const uint8_t *src, int64_t n, int64_t *out) {
    out[0] = 0;
    size_t cap = n > 0 ? (size_t)n * 3 + 64 : 64, len = 0, at = 0;
    uint8_t *buf = NULL;
    z_stream z;
    memset(&z, 0, sizeof z);
    if (inflateInit2(&z, 16 + 15) != Z_OK) pat_panic_msg("out of memory");
    int64_t rc = 0;
    while (at < (size_t)n) {
        if (src[at] == 0) {
            at++;
            continue;
        }
        if ((size_t)n - at < 2 || src[at] != 0x1f || src[at + 1] != 0x8b) {
            rc = -1;
            break;
        }
        inflateReset(&z);
        z.next_in = (Bytef *)(src + at);
        z.avail_in = 0;
        size_t left = (size_t)n - at;
        int r = Z_OK;
        while (r != Z_STREAM_END) {
            if (z.avail_in == 0) {
                if (left == 0) break;
                uInt k = left > 0x40000000u ? 0x40000000u : (uInt)left;
                z.avail_in = k;
                left -= k;
            }
            if (len == cap || !buf) {
                if (buf) cap *= 2;
                buf = (uint8_t *)realloc(buf, cap);
                if (!buf) pat_panic_msg("out of memory");
            }
            z.next_out = buf + len;
            z.avail_out = (uInt)(cap - len > 0x40000000u ? 0x40000000u : cap - len);
            uInt before = z.avail_out;
            r = inflate(&z, Z_NO_FLUSH);
            len += before - z.avail_out;
            if (r != Z_OK && r != Z_STREAM_END && r != Z_BUF_ERROR) break;
        }
        if (r != Z_STREAM_END) {
            rc = (r == Z_OK || r == Z_BUF_ERROR) ? -2 : -3;
            break;
        }
        at = (size_t)((const uint8_t *)z.next_in - src);
    }
    inflateEnd(&z);
    if (rc < 0) {
        free(buf);
        return rc;
    }
    out[0] = (int64_t)(intptr_t)buf;
    return (int64_t)len;
}
