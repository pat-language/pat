TRE, the POSIX regular expressions of musl 1.2.5
(<https://musl.libc.org/releases/musl-1.2.5.tar.gz>, sha256
a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4),
unmodified: `src/regex/regcomp.c`, `regexec.c`, `regerror.c`, `tre-mem.c`
and `tre.h` in `src/`, `include/regex.h` in `include/`. License: TRE is
Copyright © 2001-2009 Ville Laurikari, under the 2-clause BSD license at
the head of its files; musl's changes are under the MIT license
(COPYRIGHT).

Compiled into pat on Windows, whose C library has no `regex.h`, for the
interpreter's std.re (build.rs, src/interp/sci.rs); macOS and Linux use
their C library's. `runtime/c/tre/` holds what the files take from musl's
own headers, and gives them characters of 32 bits read as UTF-8.
