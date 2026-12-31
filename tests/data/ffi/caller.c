/* calls values.pat's exported functions, with garbage in the bits of an
 * argument's register above its type; a narrow result is taken as 32 bits,
 * but on Windows, whose C has the caller extend it */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
static int bad;
#define EQ(e, w) do { long long g_ = (long long)(e), w_ = (long long)(w); if (g_ != w_) { bad = 1; printf("%s: %lld, not %lld\n", #e, g_, w_); } } while (0)
#ifdef _WIN32
typedef int8_t of_int8;
typedef int16_t of_int16;
typedef uint8_t of_uint8;
typedef uint16_t of_uint16;
#else
typedef int32_t of_int8, of_int16;
typedef uint32_t of_uint8, of_uint16;
#endif
of_int8 x_int8(uint64_t, uint64_t);
of_int16 x_int16(uint64_t, uint64_t);
int32_t x_int32(uint64_t, uint64_t);
of_uint8 x_uint8(uint64_t, uint64_t);
of_uint16 x_uint16(uint64_t, uint64_t);
uint32_t x_uint32(uint64_t, uint64_t);
uint64_t x_uint64(uint64_t, uint64_t);
int64_t x_int(int64_t, int64_t);
float x_float32(float, float);
double x_float(double, double);
uint32_t x_bool(uint64_t, uint64_t);
uint16_t *x_ptr(uint16_t *);
const char *x_same(uint64_t);
int main(void) {
    const uint64_t g = 0xdeadbeefa5a5a5a5u;
    EQ(x_int8(g << 8, (g << 8) | 0u), 0);
    EQ(x_int8(g << 8, (g << 8) | 1u), 1);
    EQ(x_int8(g << 8, (g << 8) | 127u), 127);
    EQ(x_int8(g << 8, (g << 8) | 128u), -128);
    EQ(x_int8(g << 8, (g << 8) | 255u), -1);
    EQ(x_int16(g << 16, (g << 16) | 0u), 0);
    EQ(x_int16(g << 16, (g << 16) | 1u), 1);
    EQ(x_int16(g << 16, (g << 16) | 32767u), 32767);
    EQ(x_int16(g << 16, (g << 16) | 32768u), -32768);
    EQ(x_int16(g << 16, (g << 16) | 65535u), -1);
    EQ(x_int32(g << 32, (g << 32) | 0u), 0);
    EQ(x_int32(g << 32, (g << 32) | 1u), 1);
    EQ(x_int32(g << 32, (g << 32) | 2147483647u), 2147483647);
    EQ(x_int32(g << 32, (g << 32) | 2147483648u), (-2147483647 - 1));
    EQ(x_int32(g << 32, (g << 32) | 4294967295u), -1);
    EQ(x_uint8(g << 8, (g << 8) | 0u), 0u);
    EQ(x_uint8(g << 8, (g << 8) | 1u), 1u);
    EQ(x_uint8(g << 8, (g << 8) | 127u), 127u);
    EQ(x_uint8(g << 8, (g << 8) | 128u), 128u);
    EQ(x_uint8(g << 8, (g << 8) | 255u), 255u);
    EQ(x_uint16(g << 16, (g << 16) | 0u), 0u);
    EQ(x_uint16(g << 16, (g << 16) | 1u), 1u);
    EQ(x_uint16(g << 16, (g << 16) | 32767u), 32767u);
    EQ(x_uint16(g << 16, (g << 16) | 32768u), 32768u);
    EQ(x_uint16(g << 16, (g << 16) | 65535u), 65535u);
    EQ(x_uint32(g << 32, (g << 32) | 0u), 0u);
    EQ(x_uint32(g << 32, (g << 32) | 1u), 1u);
    EQ(x_uint32(g << 32, (g << 32) | 2147483647u), 2147483647u);
    EQ(x_uint32(g << 32, (g << 32) | 2147483648u), 2147483648u);
    EQ(x_uint32(g << 32, (g << 32) | 4294967295u), 4294967295u);
    EQ(x_uint64(0, UINT64_MAX), UINT64_MAX);
    EQ(x_uint64(0, 1ull << 63), 1ull << 63);
    EQ(x_int(0, INT64_MIN), INT64_MIN);
    EQ(x_bool(g << 8, 1), 1);
    EQ(x_bool(g << 8 | 1, 0), 0);
    float f = x_float32(0, 0.1f), h = 0.1f;
    EQ(memcmp(&f, &h, 4), 0);
    double d = x_float(0, -0.0);
    uint64_t u;
    memcpy(&u, &d, 8);
    EQ(u, 1ull << 63);
    uint16_t a[2] = {5, 65534};
    EQ(x_ptr(a) - a, 1);
    EQ(a[0], 65535);
    EQ(strcmp(x_same(g << 8 | 255), "255 256"), 0);
    puts(bad ? "bad" : "good");
    return bad;
}
