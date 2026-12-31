/* What the C library of a program compiled for Windows has not as pat needs
 * it: fma and fmaf rounded once on every processor, and C23's roundeven.
 * `__builtin_fma` and `__builtin_roundeven` (CORE-MATH's), LLVM's and
 * Cranelift's calls come here. */
#include "fma.h"

__attribute__((target("fma"))) static double by_instruction(double x, double y, double z) { return __builtin_fma(x, y, z); }
__attribute__((target("fma"))) static float by_instruction_f(float x, float y, float z) { return __builtin_fmaf(x, y, z); }

double fma(double x, double y, double z) { return __builtin_cpu_supports("fma") ? by_instruction(x, y, z) : fma_once(x, y, z); }
float fmaf(float x, float y, float z) { return __builtin_cpu_supports("fma") ? by_instruction_f(x, y, z) : fmaf_once(x, y, z); }

/* to the nearest integer, a tie to the even one: x - trunc(x) and x / 2 are
 * exact */
double roundeven(double x) { return fabs(x - trunc(x)) == 0.5 ? 2.0 * round(x / 2.0) : round(x); }
