zlib 1.3.1 (https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz,
sha256 9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23):
the library sources only, unmodified. Compiled where no system zlib exists:
the wasm target (src/codegen/wasm.rs, zlib_object), Windows (build.rs) and
`aarch64-edios` (src/codegen/freestanding.rs, zlib_sources); the other builds
link the system one. License: LICENSE (the zlib license).
