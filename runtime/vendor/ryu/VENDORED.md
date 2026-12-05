Ryu (Ulf Adams, https://github.com/ulfjack/ryu, commit
4c0618b0e44f7ef027ebae05d2cc7812048f7c8f of 2026-02-09), under the Apache
License 2.0 or the Boost Software License 1.0 at the user's choice
(LICENSE-Apache2, LICENSE-Boost): the shortest decimal that reads back as a
double or a float32. The files of its ryu/ directory that d2s.c and f2s.c
need, flat in this directory: d2s.c, f2s.c, ryu.h, common.h,
d2s_intrinsics.h, f2s_intrinsics.h, d2s_full_table.h, d2s_small_table.h,
f2s_full_table.h, digit_table.h.

runtime/c/runtime.c includes d2s.c and f2s.c (one translation unit, every
build of the runtime: a compiled program's, the JIT's in build.rs, wasm32)
and calls their d2d and f2d for the digits of a float and a float32
(pat_fmt_float); their own text forms are renamed out of the way there and
unused, and they are compiled with NDEBUG (no assertion in the runtime).
tools/fmt_float_check.sh compares the text with a search by Python's
repr's rule.

One local patch: each `#include "ryu/<name>"` reads `#include "<name>"`
(the files sit beside each other here). sha256 of the files as they are at
that commit, before the patch (`shasum -a 256`):

    d24323c7eb77d63f1e52c415212b50060b776f0883525d907d04954fcd48cf64  d2s.c
    0a98f4fce6be4c599f9602b8059e95bae6bffbb622dcde52deb4a8f8b51f5e0e  f2s.c
    0bbd71d26da6193e678d0776cf418f43f287c73d6fd6725353df0aadf70f2a19  common.h
    2618f6e5fae6c4443899b184efe3d08295dd267dc9f1a994c983c7caca59ebe6  d2s_full_table.h
    1d05702f2edacce428223d4b43dd3095c1bd1f3ad30128ce1761d84356dddc7d  d2s_intrinsics.h
    54fec51f1c5eed786a8ce6de881b81582dd71f0812dcd4324b37396617bb0fa9  d2s_small_table.h
    8b782573abc0b8554d74163ae6c02f0beb5c30d1e63eaebdb0ddf2c98d817e01  digit_table.h
    ec08e3a1993d29ed5cabd54c97f2bd7dcf9e5f7b61cf854502613d6634855fb3  f2s_full_table.h
    662d2903454b8f6c44f18d0567e6d3f8f73f360d0d50a46e91fd245fdfa8fdc0  f2s_intrinsics.h
    b7feab0ba1df5e9ef3d602f386592ad152491405e49b408fb21c0e0e9e6bfb16  ryu.h
