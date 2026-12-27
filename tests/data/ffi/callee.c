#include <stdint.h>
#include <stdio.h>
/* the C functions values.pat calls: a narrow argument is taken as 32 bits,
 * the extension its caller makes included */
int32_t c_int8(int32_t a, int32_t b) { return a; }
int32_t c_int16(int32_t a, int32_t b) { return a; }
int32_t c_int32(int32_t a, int32_t b) { return a; }
uint32_t c_uint8(uint32_t a, uint32_t b) { return a; }
uint32_t c_uint16(uint32_t a, uint32_t b) { return a; }
uint32_t c_uint32(uint32_t a, uint32_t b) { return a; }
uint64_t c_uint64(uint64_t a, uint64_t b) { return a; }
int64_t c_int(int64_t a, int64_t b) { return a; }
float c_float32(float a, float b) { return a; }
double c_float(double a, double b) { return a; }
uint32_t c_bool(uint32_t a, uint32_t b) { return a; }
uint16_t *c_ptr(uint16_t *p) { return p; }
