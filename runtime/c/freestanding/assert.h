/* assert, for a target without a C library: core.c compiles the vendored
 * Ryu with NDEBUG, where it is nothing. */
#pragma once
#define assert(x) ((void)0)
