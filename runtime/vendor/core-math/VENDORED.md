CORE-MATH (https://core-math.gitlabpages.inria.fr/, git
https://gitlab.inria.fr/core-math/core-math, commit
4531625f19bbc37c122cb3a6d3084c00db98a70a of 2026-11-30), MIT license
(LICENSE): correctly rounded math functions. The files under src/, at
their paths in that repository: for each std.math function f,
src/binary64/f/f.c (`double cr_f(double)`, with the headers it includes:
log's and log10's dint.h, atan2's tint.h, pow's pow.h, dint.h and qint.h)
and src/binary32/f/ff.c (`float cr_ff(float)`), and pow's (float `**`).
They are unchanged but for two local patches (below): sha256 of each with
`shasum -a 256 $(find src -type f)` in this directory, checked against the
same files of that commit, all but src/binary64/atan2/tint.h and
src/binary64/pow/pow.c.

std.math's functions are these in every mode (spec/stdlib.md): each .c
file under src/ is one translation unit of the C runtime of a compiled
program (src/codegen/mod.rs, runtime_sources; src/codegen/wasm.rs) and of
the static library build.rs links into pat itself, which the interpreter
and the JIT call (src/num.rs, the table CORE_MATH). The binary32 ones are
an ndarray[float32]'s elements (runtime/c/math.c, pat_math1_f32, which
runtime/std/array.pat and src/interp/array.rs both call).

They need `__builtin_fma` (a call to the C library's `fma` where the CPU
has no FMA instruction: correct, slower) and a 128-bit integer type; on
wasm32 the compiler calls compiler-rt's `__multi3`, `__ashlti3` and
`__lshrti3`, which WASI's libc lacks: runtime/c/runtime.c defines them
there. WASI's fenv.h names no floating-point exception and no rounding
mode but round-to-nearest: on wasm32 they are compiled with the exceptions
defined as 0 and the other modes as values fegetround never returns
(src/codegen/wasm.rs, CORE_MATH_WASM_FLAGS; the flags set only status, no
result). CORE_MATH_SUPPORT_ERRNO is left undefined (pat reads no errno).

Two local patches, each marked `/* pat: ... */`, replace the two places
where CORE-MATH, at this commit, prints "Unexpected worst-case found ...
please report to core-math@inria.fr" and calls exit(1) because its accurate
path cannot decide a rounding. A std.math function must not end the
program:

- src/binary64/atan2/tint.h, tint_tod: for x > 0 and |y/x| <= 2^-46 it
  returns y/x rounded; elsewhere it rounds the accurate path's value as the
  code below does. Upstream is working on exactly this region: atan2.c's
  analysis of tiny y/x (commit 3c3a4974, 2026-11-21) brings a shortcut that
  returns y/x rounded for |y/x| <= 0x1.250bfe1b082f4p-52, still under
  `#if 0`, and the inputs that reach the exit were added to atan2.wc on
  2026-11-23 to 30 (26 of its 29,090 inputs reach it at this commit). This
  patch is a stopgap until upstream enables its shortcut: replace it then.
  Beyond 0x1.25p-52 it rests on checks, not on a proof: on the 588 inputs
  found to reach the exit (x > 0, |y/x| from 0x1.8p-51 to
  0x1.e000000000026p-47), y/x rounded equals MPFR's atan2
  (tests/math_correctly_rounded.rs marks them `p`).

      -      printf ("Unexpected worst-case found, please report to core-math@inria.fr:\n");
      -      printf ("Worst-case of atan2 found: y,x=%la,%la\n", y, x);
      -      exit (1);
      +      /* pat: ... */
      +      if (x > 0 && __builtin_fabs (y / x) <= 0x1p-46)
      +        return y / x;

- src/binary64/pow/pow.c, at the end of the accurate path: it returns the
  accurate path's value rounded, as the branch just above does.

      -  printf ("Unexpected worst-case found.\n");
      -  printf ("Please report to core-math@inria.fr:\n");
      -  printf ("Worst-case of pow found: x,y=%la,%la\n", x, y);
      -  exit (1);
      +  /* pat: ... */
      +  qZ.sgn = s == -1.0;
      +  qZ.ll = qZ.ll & (~0ull << 10);
      +  return qint_tod (&qZ);

erf and erfc (std.math's `erf`, `erfc`, and their binary32 functions)
come from the same commit, unchanged; sha256:

    a984176d6b175699c0da69827776f6dab98fad9cf17fd8c8af53558f2c85b39f  src/binary64/erf/erf.c
    53b96001983317d267b3d9867995a74fe21fffe44931d53cc51d0fd688fe9964  src/binary64/erfc/erfc.c
    9484d4cb785230e86652597b948c0ee82a9924eca93751915738dda9239c7c5b  src/binary32/erf/erff.c
    4e00764901bdedae0802d59486bb5b4f8eecbb8efd158d71a50fa11954aa49dc  src/binary32/erfc/erfcf.c

runtime/c/erfinv.c (std.math's erfinv, erfcinv, ndtr, ndtri; not
CORE-MATH's) includes src/binary64/erfc/erfc.c, unchanged, for its
double-double evaluations of erf, erfc and exp(-x^2) (cr_erf_fast,
cr_erf_accurate, cr_erfc_fast, exp_1, exp_accurate, the polynomials T and
Tacc); it renames that copy's cr_erfc so that the symbol stays this one's.

erfc.c reads and clears the underflow flag (fetestexcept,
feclearexcept): on wasm32 the flags are 0 (CORE_MATH_WASM_FLAGS), so
these touch nothing.

Test data from the same commit (MIT): tests/data/log/log.wc.gz is
src/binary64/log/log.wc, gzipped; tests/data/math/<f>.txt.gz hold, besides
specials and random inputs, the inputs of src/binary64/f/f.wc hardest to
round to nearest, with MPFR's correctly rounded results
(tests/math_correctly_rounded.rs). tools/math_refs/gen.c makes erf's and
erfc's (MPFR 4.2.2; its header says how to build and run it, and it
checks a binary32 function against MPFR on all 2^32 inputs).
