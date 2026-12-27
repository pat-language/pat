/* The floating-point environment, for a target without a C library: every
 * result is rounded to nearest and no exception flag is read, as
 * CORE-MATH's files are compiled for wasm (src/codegen/wasm.rs). */
#pragma once
typedef unsigned fenv_t;
typedef unsigned fexcept_t;

#define FE_INVALID 0
#define FE_DIVBYZERO 0
#define FE_OVERFLOW 0
#define FE_UNDERFLOW 0
#define FE_INEXACT 0
#define FE_ALL_EXCEPT 0
#define FE_TONEAREST 0
#define FE_DOWNWARD 0x400
#define FE_UPWARD 0x800
#define FE_TOWARDZERO 0xc00

static inline int fegetround(void) { return FE_TONEAREST; }
static inline int feraiseexcept(int e) { (void)e; return 0; }
static inline int feclearexcept(int e) { (void)e; return 0; }
static inline int fetestexcept(int e) { (void)e; return 0; }
static inline int fegetexceptflag(fexcept_t *f, int e) { (void)e; *f = 0; return 0; }
static inline int fesetexceptflag(const fexcept_t *f, int e) { (void)f; (void)e; return 0; }
static inline int feholdexcept(fenv_t *e) { *e = 0; return 0; }
static inline int fesetenv(const fenv_t *e) { (void)e; return 0; }
static inline int feupdateenv(const fenv_t *e) { (void)e; return 0; }
