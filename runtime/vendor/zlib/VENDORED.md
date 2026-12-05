zlib 1.3.1 (https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz,
sha256 9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23):
the library sources only, unmodified. Compiled for the wasm target, where no
system zlib exists (src/codegen/wasm.rs, zlib_archive); native builds link the
system one. License: LICENSE (the zlib license).
