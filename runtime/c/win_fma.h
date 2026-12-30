/* __builtin_fma on Windows: included before each C file of std.math
 * (build.rs). A processor without the instruction calls the C library's
 * `fma`, and MinGW-w64's rounds twice, so CORE-MATH's results would be off
 * by one unit in the last place there. These round once (src/num.rs). */
#ifndef PAT_WIN_FMA_H
#define PAT_WIN_FMA_H

double pat_win_fma(double x, double y, double z);
float pat_win_fmaf(float x, float y, float z);

#define __builtin_fma pat_win_fma
#define __builtin_fmaf pat_win_fmaf

#endif
