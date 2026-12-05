# names: gpu Device GpuBuffer Kernel dispatch GpuError gpu_buffer GpuBatch GpuArg f32_bits f32_from_bits Workgroup WorkgroupSize workgroup_barrier __gpu_word_int __gpu_word_int32 __gpu_word_float __gpu_word_float32 __gpu_word_bool
# names: AtomicBuffer __gpu_word_uint64_low __gpu_word_uint64_high subgroup_size subgroup_invocation subgroup_add subgroup_mul subgroup_min subgroup_max
# names: subgroup_and subgroup_or subgroup_xor subgroup_all subgroup_any subgroup_exclusive_add subgroup_inclusive_add subgroup_exclusive_mul subgroup_inclusive_mul
# names: subgroup_ballot subgroup_broadcast_first subgroup_broadcast subgroup_shuffle subgroup_shuffle_xor subgroup_shuffle_up subgroup_shuffle_down subgroup_barrier
# names: GpuSorter gpu_sorter f64_sort_key f64_from_sort_key kernel_f64_sort_key kernel_f64_from_sort_key
# calls: array
"""GPU compute through wgpu (Phase 10, level 1): `Device`, `GpuBuffer[T]`,
`Kernel` (WGSL source) and `dispatch`, over the `wgpu` Rust crate via
the shim in runtime/gpu-shim (a staticlib exposing the `pat_gpu_*` C
interface; patc builds it on demand and caches it in target/). Unlike
wgpu-native's C API it enables wgpu's experimental features, so
cooperative matrices (tensor cores) work where the adapter has them.
Compiled with a program that names any of these. The interpreter runs
the functions written in plain pat; one that reaches the shim (a `__`
name) raises `GpuError` there, or panics when it declares no
`GpuError` (src/codegen/mod.rs, with_interp_std_modules).

The shim is the unsafe core; this shell is the safe one: a buffer is
owned and freed on drop, a kernel's WGSL is validated when the `Kernel`
is built, and every failure is a declared `throws GpuError`, never a
panic. A `dispatch` that writes takes its buffers as a `var` borrow: no
CPU read of a buffer while a kernel may write it. Reading back maps a
temporary readback buffer (a storage buffer cannot be mapped), so the
GPU buffer itself is never mapped.

T of `GpuBuffer[T]` is a fixed-width numeric; `float64` is absent from
WGSL, so it is not allowed. Annotate the buffer so T is concrete at the
`gpu_buffer` call — the element width is computed from T there:
`var b: GpuBuffer[float32] = gpu_buffer(dev, n)`.
"""

extern "C":
    fn __c_pat_gpu_device_new() -> int
    fn __c_pat_gpu_device_free(dev: int)
    fn __c_pat_gpu_device_info(dev: int, out: ptr[uint8]) -> int
    fn __c_pat_gpu_last_error() -> str
    fn __c_pat_gpu_buffer_new(dev: int, size: int) -> int
    fn __c_pat_gpu_buffer_free(buf: int)
    fn __c_pat_gpu_buffer_write(dev: int, buf: int, data: ptr[uint8], size: int)
    fn __c_pat_gpu_buffer_read(dev: int, buf: int, data: ptr[uint8], offset: int, size: int) -> int
    fn __c_pat_gpu_shader_new(dev: int, wgsl: str) -> int
    fn __c_pat_gpu_shader_free(module: int)
    fn __c_pat_gpu_pipeline_new(dev: int, module: int, entry: str) -> int
    fn __c_pat_gpu_pipeline_free(pipe: int)
    fn __c_pat_gpu_dispatch(dev: int, pipe: int, nbufs: int, bufs: ptr[int], x: int, y: int, z: int) -> int
    fn __c_pat_gpu_width(kind: int) -> int
    fn __c_pat_gpu_batch_new(dev: int) -> int
    fn __c_pat_gpu_batch_free(b: int)
    fn __c_pat_gpu_batch_dispatch(dev: int, b: int, pipe: int, nbufs: int, bufs: ptr[int], params: ptr[uint32], nparams: int, x: int, y: int, z: int) -> int
    fn __c_pat_gpu_batch_copy(b: int, src: int, src_off: int, dst: int, dst_off: int, size: int) -> int
    fn __c_pat_gpu_batch_submit(dev: int, b: int) -> int
    fn __c_pat_gpu_batch_commit(dev: int, b: int) -> int
    fn __c_pat_gpu_buffer_write_at(dev: int, buf: int, offset: int, data: ptr[uint8], size: int) -> int
    fn __c_pat_gpu_batch_dispatch_indirect(dev: int, b: int, pipe: int, nbufs: int, bufs: ptr[int], params: ptr[uint32], nparams: int, args: int, offset: int) -> int

def gpu() -> Device throws GpuError:
    """The default GPU device (the high-performance adapter).

    returns: the device.
    throws GpuError: no adapter or device is available.
    """
    unsafe:
        var d = __c_pat_gpu_device_new()
        if d == 0:
            raise GpuError(__c_pat_gpu_last_error())
        return Device(d)

class Device:
    """A GPU device.

    __d: the handle.
    """
    __d: int

    def info(self) -> str:
        """The adapter's description.

        returns: it.
        """
        unsafe:
            var buf: ptr[uint8] = alloc(1024)
            var n = __c_pat_gpu_device_info(self.__d, buf)
            var s = buf.to_str(n)
            buf.free()
            return s

    def batch(self) -> GpuBatch throws GpuError:
        """A command batch on the device (see GpuBatch).

        returns: an empty batch.
        throws GpuError: the device is gone.
        """
        unsafe:
            var b = __c_pat_gpu_batch_new(self.__d)
            if b == 0:
                raise GpuError(__c_pat_gpu_last_error())
            return GpuBatch(self.__d, b)

    def drop(own self):
        """Release the device."""
        unsafe:
            __c_pat_gpu_device_free(self.__d)

class GpuBuffer[T]:
    """A GPU buffer of n elements of T.

    __d: the device's handle.
    __b: the buffer's handle.
    __n: the element count.
    __w: the element's byte width.
    """
    __d: int
    __b: int
    __n: int
    __w: int

    def len(self) -> int:
        """The element count.

        returns: it.
        """
        return self.__n

    @trait(Index)
    operator [](self, i: int) -> T:
        """The element at i — only inside a @kernel body (the checker
        rejects it elsewhere; the kernel is emitted to WGSL, not run on
        the CPU). The kernel writes an element of a buffer it declares
        `var` (`out: var GpuBuffer[float32]`); one without `var` is
        read-only.

        i: the index.
        returns: the element.
        """
        panic("GpuBuffer indexing is only inside a @kernel")

    def write(self, xs: list[T]) throws GpuError:
        """Write the list's elements into the buffer.

        xs: the values; its length must be the buffer's.
        throws GpuError: the write failed.
        """
        unsafe:
            var d = __list_data(xs)
            var n = d[1]
            if n != self.__n:
                raise GpuError("GpuBuffer.write: the list's length differs from the buffer's")
            var items: ptr[uint8] = ptr_at(d[0])
            var bytes = n * self.__w
            if d[3] & 255 == __kind(items):
                # a raw list: its items are the values, packed
                __c_pat_gpu_buffer_write(self.__d, self.__b, items, bytes)
            else:
                # a boxed list: pack the values into a temporary
                var tmp: ptr[T] = alloc(n)
                for i in range(n):
                    tmp[i] = __list_get(xs, i)
                __c_pat_gpu_buffer_write(self.__d, self.__b, ptr_at(tmp.addr()), bytes)
                tmp.free()

    def read(self) -> list[T] throws GpuError:
        """Read the buffer's elements back.

        returns: them, as a list.
        throws GpuError: the read failed.
        """
        unsafe:
            var n = self.__n
            var tmp: ptr[T] = alloc(n)
            var bytes = n * self.__w
            if __c_pat_gpu_buffer_read(self.__d, self.__b, ptr_at(tmp.addr()), 0, bytes) == 0:
                tmp.free()
                raise GpuError(__c_pat_gpu_last_error())
            var out: list[T] = __list_new()
            for i in range(n):
                __list_append(out, tmp[i])
            tmp.free()
            return out

    def arg(self) -> GpuArg:
        """The buffer as a batch argument (any element type: one dispatch
        binds buffers of several).

        returns: the handle.
        """
        return GpuArg(self.__b, self.__n * self.__w)

    def write_at(self, offset: int, xs: list[T]) throws GpuError:
        """Write the list's elements from element `offset` on.

        offset: the first element written.
        xs: the values (they must fit).
        throws GpuError: out of bounds, or the write failed.
        """
        if offset < 0 or offset + xs.len() > self.__n:
            raise GpuError("GpuBuffer.write_at: out of bounds")
        unsafe:
            var n = xs.len()
            var tmp: ptr[T] = alloc(n + 1)
            for i in range(n):
                tmp[i] = __list_get(xs, i)
            var ok = __c_pat_gpu_buffer_write_at(
                self.__d,
                self.__b,
                offset * self.__w,
                ptr_at(tmp.addr()),
                n * self.__w,
            )
            tmp.free()
            if ok == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def write_array(self, a: ndarray[T, 1]) throws GpuError:
        """Write a vector's elements (its length must be the buffer's), in
        one copy from the array's memory.

        a: the values.
        throws GpuError: the length differs, or the write failed.
        """
        if len(a) != self.__n:
            raise GpuError("GpuBuffer.write_array: the array's length differs from the buffer's")
        unsafe:
            var d = __array_words(a)
            if d[10] == 0:
                var c = a.clone()
                self.write_array(c)
                return
            var items: ptr[T] = ptr_at(d[6])
            items = items.offset(d[5])
            var ok = __c_pat_gpu_buffer_write_at(
                self.__d,
                self.__b,
                0,
                ptr_at(items.addr()),
                self.__n * self.__w,
            )
            if ok == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def read_array(self) -> ndarray[T, 1] throws GpuError:
        """Read the buffer into a new vector, in one copy into its memory.

        returns: the elements.
        throws GpuError: the read failed.
        """
        unsafe:
            var p: ptr[T] = null()
            var sh: ptr[int] = alloc(1)
            sh[0] = self.__n
            var out: ndarray[T, 1] = __array_alloc(__kind(p), 1, sh)
            sh.free()
            var d = __array_words(out)
            if (
                __c_pat_gpu_buffer_read(self.__d, self.__b, ptr_at(d[6]), 0, self.__n * self.__w)
                == 0
            ):
                raise GpuError(__c_pat_gpu_last_error())
            return out

    def read_into(self, p: ptr[T]) throws GpuError:
        """Read the buffer's elements into memory the program owns.

        One copy: `len()` elements at p, each at T's width (std.ptr).
        Called inside `unsafe`: p must have room for them.

        p: where the elements go.
        throws GpuError: p is null, or the read failed.
        """
        if p.is_null():
            raise GpuError("GpuBuffer.read_into: a null pointer")
        unsafe:
            if (
                __c_pat_gpu_buffer_read(self.__d, self.__b, ptr_at(p.addr()), 0, self.__n * self.__w)
                == 0
            ):
                raise GpuError(__c_pat_gpu_last_error())

    def write_from(self, p: ptr[T]) throws GpuError:
        """Write the buffer's elements from memory the program owns.

        One copy: `len()` elements at p, each at T's width (std.ptr).
        Called inside `unsafe`.

        p: the elements.
        throws GpuError: p is null, or the write failed.
        """
        if p.is_null():
            raise GpuError("GpuBuffer.write_from: a null pointer")
        unsafe:
            var ok = __c_pat_gpu_buffer_write_at(
                self.__d,
                self.__b,
                0,
                ptr_at(p.addr()),
                self.__n * self.__w,
            )
            if ok == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def read_range(self, offset: int, n: int) -> list[T] throws GpuError:
        """Read `n` elements from element `offset` on: one copy of those
        elements only.

        offset: the first element read.
        n: the element count (0 gives an empty list).
        returns: them, as a list.
        throws GpuError: the range is not inside the buffer, or the read
            failed.
        """
        if offset < 0 or n < 0 or offset + n > self.__n:
            raise GpuError("GpuBuffer.read_range: the range is not inside the buffer")
        var out: list[T] = []
        if n == 0:
            return out
        unsafe:
            var tmp: ptr[T] = alloc(n)
            if (
                __c_pat_gpu_buffer_read(self.__d, self.__b, ptr_at(tmp.addr()), offset * self.__w, n * self.__w)
                == 0
            ):
                tmp.free()
                raise GpuError(__c_pat_gpu_last_error())
            for i in range(n):
                __list_append(out, tmp[i])
            tmp.free()
        return out

    def read_range_into(self, p: ptr[T], offset: int, n: int) throws GpuError:
        """Read `n` elements from element `offset` on into memory the
        program owns: one copy of those elements only, at p, each at T's
        width (std.ptr). Called inside `unsafe`: p must have room for them.

        p: where the elements go.
        offset: the first element read.
        n: the element count (0 reads nothing).
        throws GpuError: p is null, the range is not inside the buffer, or
            the read failed.
        """
        if p.is_null():
            raise GpuError("GpuBuffer.read_range_into: a null pointer")
        if offset < 0 or n < 0 or offset + n > self.__n:
            raise GpuError("GpuBuffer.read_range_into: the range is not inside the buffer")
        if n == 0:
            return
        unsafe:
            if (
                __c_pat_gpu_buffer_read(self.__d, self.__b, ptr_at(p.addr()), offset * self.__w, n * self.__w)
                == 0
            ):
                raise GpuError(__c_pat_gpu_last_error())

    def write_range_from(self, p: ptr[T], offset: int, n: int) throws GpuError:
        """Write `n` elements at p into the buffer from element `offset`
        on: one copy, each at T's width (std.ptr). Called inside `unsafe`.
        The bytes written start and end on 4-byte words: a 2-byte T writes
        from an even offset an even count.

        p: the elements.
        offset: the first element written.
        n: the element count (0 writes nothing).
        throws GpuError: p is null, the range is not inside the buffer or
            not on 4-byte words, or the write failed.
        """
        if p.is_null():
            raise GpuError("GpuBuffer.write_range_from: a null pointer")
        if offset < 0 or n < 0 or offset + n > self.__n:
            raise GpuError("GpuBuffer.write_range_from: the range is not inside the buffer")
        if n == 0:
            return
        unsafe:
            var ok = __c_pat_gpu_buffer_write_at(
                self.__d,
                self.__b,
                offset * self.__w,
                ptr_at(p.addr()),
                n * self.__w,
            )
            if ok == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def drop(own self):
        """Free the buffer."""
        unsafe:
            __c_pat_gpu_buffer_free(self.__b)

def gpu_buffer[T](dev: Device, n: int) -> GpuBuffer[T] throws GpuError:
    """A buffer of n elements of T on the device.

    dev: the device.
    n: the element count.
    returns: the buffer.
    throws GpuError: the allocation failed.
    """
    unsafe:
        var p: ptr[T] = null()
        var w = __c_pat_gpu_width(__kind(p))
        var b = __c_pat_gpu_buffer_new(dev.__d, n * w)
        if b == 0:
            raise GpuError(__c_pat_gpu_last_error())
        return GpuBuffer(dev.__d, b, n, w)

class Kernel:
    """A compiled WGSL compute kernel: the shader module and the compute
    pipeline for its entry point.

    __d: the device's handle.
    __pipe: the pipeline's handle.
    __shader: the shader module's handle.
    """
    __d: int
    __pipe: int
    __shader: int

    def drop(own self):
        """Release the pipeline and the shader module."""
        unsafe:
            __c_pat_gpu_pipeline_free(self.__pipe)
            __c_pat_gpu_shader_free(self.__shader)

def kernel(dev: Device, wgsl: str, entry: str) -> Kernel throws GpuError:
    """Compile a WGSL compute shader and its pipeline.

    dev: the device.
    wgsl: the WGSL source.
    entry: the @compute entry point's name.
    returns: the kernel.
    throws GpuError: the WGSL does not compile or the pipeline fails.
    """
    unsafe:
        var sh = __c_pat_gpu_shader_new(dev.__d, wgsl)
        if sh == 0:
            raise GpuError(__c_pat_gpu_last_error())
        var pipe = __c_pat_gpu_pipeline_new(dev.__d, sh, entry)
        if pipe == 0:
            __c_pat_gpu_shader_free(sh)
            raise GpuError(__c_pat_gpu_last_error())
        return Kernel(dev.__d, pipe, sh)

def dispatch[T](
    k: Kernel,
    bufs: var list[GpuBuffer[T]],
    x: int,
    y: int,
    z: int,
    params: list[uint32] = [],
) throws GpuError:
    """Run the kernel over the buffers (bound 0..n-1 as storage), with
    (x, y, z) workgroups, and wait for it.

    k: the kernel.
    bufs: the buffers; a `var` borrow — no CPU read of them while the
        kernel may write.
    x: the workgroups in x.
    y: the workgroups in y.
    z: the workgroups in z.
    params: the parameter words (a kernel's scalars: `k__params(...)`),
        bound after the buffers when there are any.
    throws GpuError: the dispatch failed.
    """
    if len(params) > 0:
        # the words travel as GpuBatch.run binds them
        var args: list[GpuArg] = []
        for b in bufs:
            args.append(b.arg())
        var handle = 0
        unsafe:
            handle = __c_pat_gpu_batch_new(k.__d)
            if handle == 0:
                raise GpuError(__c_pat_gpu_last_error())
        var batch = GpuBatch(k.__d, handle)
        batch.run(k, args, params, x, y, z)
        batch.submit()
        return
    unsafe:
        var n = len(bufs)
        var handles: ptr[int] = alloc(n)
        for i in range(n):
            handles[i] = bufs[i].__b
        var ok = __c_pat_gpu_dispatch(k.__d, k.__pipe, n, handles, x, y, z)
        handles.free()
        if ok == 0:
            raise GpuError(__c_pat_gpu_last_error())

@copy
class GpuArg:
    """A buffer as a batch argument: its handle and byte size. The
    buffer must outlive the batch's submit.

    __b: the buffer's handle.
    __bytes: its size in bytes.
    """
    __b: int
    __bytes: int

class GpuBatch:
    """Dispatches and copies recorded on the device, submitted together:
    one submission and one wait for a whole step of kernels, where
    `dispatch` submits and waits for each. The buffers a batch names
    must outlive its submit; read them after it.

    __d: the device's handle.
    __b: the batch's handle.
    """
    __d: int
    __b: int

    def run(
        var self,
        k: Kernel,
        args: list[GpuArg],
        params: list[uint32],
        x: int,
        y: int,
        z: int,
    ) throws GpuError:
        """Record a dispatch: the buffers bound 0..n-1 as storage, then
        (when there are any) the parameter words as one more storage
        buffer of u32 at binding n; (x, y, z) workgroups.

        k: the kernel.
        args: the buffers.
        params: the parameter words (shapes, strides, flags).
        x: the workgroups in x.
        y: the workgroups in y.
        z: the workgroups in z.
        throws GpuError: the bindings do not match the kernel.
        """
        unsafe:
            var n = args.len()
            var handles: ptr[int] = alloc(n + 1)
            for i in range(n):
                handles[i] = args[i].__b
            var m = params.len()
            var words: ptr[uint32] = alloc(m + 1)
            for i in range(m):
                words[i] = params[i]
            var ok = __c_pat_gpu_batch_dispatch(
                self.__d,
                self.__b,
                k.__pipe,
                n,
                handles,
                words,
                m,
                x,
                y,
                z,
            )
            handles.free()
            words.free()
            if ok == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def run_indirect(
        var self,
        k: Kernel,
        args: list[GpuArg],
        params: list[uint32],
        counts: GpuArg,
        offset: int,
    ) throws GpuError:
        """Record a dispatch whose workgroup counts are read from a buffer
        when it runs: three uint32 words (x, y, z) of `counts` from byte
        `offset` on, which a kernel recorded before it (in this batch or an
        earlier one) may have written. The bindings are `run`'s. A count
        of 0 runs no workgroup.

        k: the kernel.
        args: the buffers.
        params: the parameter words.
        counts: the buffer holding the workgroup counts.
        offset: their byte offset in it (a multiple of 4).
        throws GpuError: the counts are not inside the buffer, or the
            bindings do not match the kernel.
        """
        if offset < 0 or offset % 4 != 0 or offset + 12 > counts.__bytes:
            raise GpuError(
                "GpuBatch.run_indirect: the counts are three uint32 inside the buffer, at an offset that is a multiple of 4",
            )
        unsafe:
            var n = args.len()
            var handles: ptr[int] = alloc(n + 1)
            for i in range(n):
                handles[i] = args[i].__b
            var m = params.len()
            var words: ptr[uint32] = alloc(m + 1)
            for i in range(m):
                words[i] = params[i]
            var ok = __c_pat_gpu_batch_dispatch_indirect(
                self.__d,
                self.__b,
                k.__pipe,
                n,
                handles,
                words,
                m,
                counts.__b,
                offset,
            )
            handles.free()
            words.free()
            if ok == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def copy(
        var self,
        src: GpuArg,
        src_off: int,
        dst: GpuArg,
        dst_off: int,
        nbytes: int,
    ) throws GpuError:
        """Record a copy between buffers (offsets and size in bytes,
        multiples of 4).

        src: the source.
        src_off: the source offset.
        dst: the destination.
        dst_off: the destination offset.
        nbytes: the bytes copied.
        throws GpuError: out of bounds or misaligned.
        """
        if src_off + nbytes > src.__bytes or dst_off + nbytes > dst.__bytes:
            raise GpuError("GpuBatch.copy: out of bounds")
        unsafe:
            if __c_pat_gpu_batch_copy(self.__b, src.__b, src_off, dst.__b, dst_off, nbytes) == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def submit(var self) throws GpuError:
        """Run what was recorded and wait for it; the batch then records
        anew.

        throws GpuError: a command failed.
        """
        unsafe:
            if __c_pat_gpu_batch_submit(self.__d, self.__b) == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def commit(var self) throws GpuError:
        """Run what was recorded without waiting for it; the batch then
        records anew. The GPU runs batches in order, so the next batch
        sees this one's results; a read of a buffer (`read`,
        `read_array`) or a `submit` waits for everything committed.

        throws GpuError: the batch could not be queued.
        """
        unsafe:
            if __c_pat_gpu_batch_commit(self.__d, self.__b) == 0:
                raise GpuError(__c_pat_gpu_last_error())

    def drop(own self):
        """Free the batch (what was recorded and not submitted is
        dropped)."""
        unsafe:
            __c_pat_gpu_batch_free(self.__b)

def f32_bits(x: float) -> uint32:
    """The bits of x rounded to float32, as a u32 parameter word (WGSL
    reads it back with bitcast<f32>).

    x: the value.
    returns: its float32 bit pattern.
    """
    unsafe:
        var f: ptr[float32] = alloc(1)
        f[0] = float32(x)
        var u: ptr[uint32] = ptr_at(f.addr())
        var bits = u[0]
        f.free()
        return bits

def __gpu_word_int(x: int, kernel: str, param: str) -> uint32:
    """An `int` scalar parameter's word (`<kernel>__params`): its
    two's-complement 32 bits (a kernel's int is int32).

    x: the value.
    kernel: the kernel's name.
    param: the parameter's name.
    returns: the word.
    """
    if x < -2147483648 or x > 2147483647:
        var where = (
            kernel
            + "__params: the parameter `"
            + param
            + "` of the @kernel `"
            + kernel
            + "`"
        )
        panic(where + " is an int32 in the kernel: " + str(x) + " is outside -2147483648 to 2147483647")
    return uint32(x & 4294967295)

def __gpu_word_int32(x: int32) -> uint32:
    """An `int32` scalar parameter's word: its two's-complement bits.

    x: the value.
    returns: the word.
    """
    return uint32(int(x) & 4294967295)

def __gpu_word_float(x: float) -> uint32:
    """A `float` scalar parameter's word: its float32 bits (rounded).

    x: the value.
    returns: the word.
    """
    return f32_bits(x)

def __gpu_word_float32(x: float32) -> uint32:
    """A `float32` scalar parameter's word: its bits.

    x: the value.
    returns: the word.
    """
    return f32_bits(float(x))

def __gpu_word_bool(b: bool) -> uint32:
    """A `bool` scalar parameter's word: 1 or 0.

    b: the value.
    returns: the word.
    """
    return uint32(1) if b else uint32(0)

def f32_from_bits(u: uint32) -> float32:
    """The float32 whose bits are u (f32_bits' inverse; in a @kernel,
    WGSL's bitcast<f32>: a float parameter word read back).

    u: the bit pattern.
    returns: the float32.
    """
    unsafe:
        var w: ptr[uint32] = alloc(1)
        w[0] = u
        var f: ptr[float32] = ptr_at(w.addr())
        var x = f[0]
        w.free()
        return x

class Workgroup[T, N: int]:
    """Workgroup memory in a @kernel: a kernel parameter of this type is
    an array of N elements of T shared by the invocations of one
    workgroup (WGSL `var<workgroup>`), not a buffer binding; indexed and
    written only inside the kernel, between workgroup_barrier() calls,
    declared without `var` (the workgroup's own memory).

    __unused: no CPU state.
    """
    __unused: int = 0

    @trait(Index)
    operator [](self, i: int) -> T:
        """The element at i, only inside a @kernel body.

        i: the index.
        returns: the element.
        """
        panic("Workgroup memory exists only inside a @kernel")

class WorkgroupSize[X: int, Y: int, Z: int]:
    """A @kernel's workgroup size, as its decorator's argument:
    `@kernel(WorkgroupSize[16, 16, 1])` (default 64 x 1 x 1).

    __unused: no state.
    """
    __unused: int = 0

def workgroup_barrier():
    """Inside a @kernel: wait until every invocation of the workgroup
    reaches this point, their workgroup-memory writes then visible (WGSL
    workgroupBarrier()). On the CPU it is a panic."""
    panic("workgroup_barrier() exists only inside a @kernel")

def __gpu_word_uint64_low(x: uint64) -> uint32:
    """A `uint64` scalar parameter's first word: its low 32 bits.

    x: the value.
    returns: the word.
    """
    return uint32(x & uint64(4294967295))

def __gpu_word_uint64_high(x: uint64) -> uint32:
    """A `uint64` scalar parameter's second word: its high 32 bits.

    x: the value.
    returns: the word.
    """
    return uint32(x >> 32)

class AtomicBuffer[T]:
    """Atomic words in a @kernel: a kernel parameter of this type is a
    storage buffer of T (`uint32` or `int32`), bound read-write as WGSL
    `array<atomic<T>>`, read and written only by its methods, each
    taking the element's index first; declared without `var`, as
    std.sync's `Atomic` changes through a shared borrow. The host binds
    a GpuBuffer of T (`buf.arg()`, or one of `dispatch`'s buffers). On
    the CPU each method is a panic.

    __unused: no CPU state.
    """
    __unused: int = 0

    def len(self) -> int:
        """The element count, only inside a @kernel body.

        returns: it.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def load(self, i: int) -> T:
        """The element at i, read atomically.

        i: the index.
        returns: its value.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def store(self, i: int, v: T):
        """Store v at i atomically.

        i: the index.
        v: the value.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def add(self, i: int, v: T) -> T:
        """Add v to the element at i (wrapping), atomically.

        i: the index.
        v: the addend.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def sub(self, i: int, v: T) -> T:
        """Subtract v from the element at i (wrapping), atomically.

        i: the index.
        v: the value subtracted.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def max(self, i: int, v: T) -> T:
        """Store the larger of the element at i and v, atomically.

        i: the index.
        v: the value.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def min(self, i: int, v: T) -> T:
        """Store the smaller of the element at i and v, atomically.

        i: the index.
        v: the value.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def bit_and(self, i: int, v: T) -> T:
        """Store the element at i `&` v, atomically.

        i: the index.
        v: the mask.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def bit_or(self, i: int, v: T) -> T:
        """Store the element at i `|` v, atomically.

        i: the index.
        v: the bits.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def bit_xor(self, i: int, v: T) -> T:
        """Store the element at i `^` v, atomically.

        i: the index.
        v: the bits.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def exchange(self, i: int, v: T) -> T:
        """Store v at i, atomically.

        i: the index.
        v: the value.
        returns: the value before.
        """
        panic("AtomicBuffer exists only inside a @kernel")

    def compare_exchange(self, i: int, expected: T, new: T) -> bool:
        """Store `new` at i when the element is `expected`, atomically
        (WGSL's weak form: it may give false although the element was
        `expected`; a kernel loops until it gives true).

        i: the index.
        expected: the value it must hold.
        new: the value stored.
        returns: true when it stored `new`.
        """
        panic("AtomicBuffer exists only inside a @kernel")

def subgroup_size() -> int:
    """Inside a @kernel entry point: the invocations of a subgroup on this
    device (WGSL `subgroup_size`). On the CPU it is a panic.

    returns: the size.
    """
    panic("subgroup_size() exists only inside a @kernel")

def subgroup_invocation() -> int:
    """Inside a @kernel entry point: the invocation's place in its
    subgroup, 0 to subgroup_size() - 1 (WGSL `subgroup_invocation_id`).
    On the CPU it is a panic.

    returns: the place.
    """
    panic("subgroup_invocation() exists only inside a @kernel")

def subgroup_add[T](x: T) -> T:
    """Inside a @kernel: the sum of x over the subgroup's active
    invocations (WGSL `subgroupAdd`). On the CPU it is a panic.

    x: a number.
    returns: the sum.
    """
    panic("subgroup_add() exists only inside a @kernel")

def subgroup_mul[T](x: T) -> T:
    """Inside a @kernel: the product of x over the subgroup's active
    invocations (WGSL `subgroupMul`). On the CPU it is a panic.

    x: a number.
    returns: the product.
    """
    panic("subgroup_mul() exists only inside a @kernel")

def subgroup_min[T](x: T) -> T:
    """Inside a @kernel: the least x of the subgroup's active invocations
    (WGSL `subgroupMin`). On the CPU it is a panic.

    x: a number.
    returns: the least.
    """
    panic("subgroup_min() exists only inside a @kernel")

def subgroup_max[T](x: T) -> T:
    """Inside a @kernel: the greatest x of the subgroup's active
    invocations (WGSL `subgroupMax`). On the CPU it is a panic.

    x: a number.
    returns: the greatest.
    """
    panic("subgroup_max() exists only inside a @kernel")

def subgroup_and[T](x: T) -> T:
    """Inside a @kernel: x `&` over the subgroup's active invocations
    (WGSL `subgroupAnd`). On the CPU it is a panic.

    x: an integer.
    returns: the bits.
    """
    panic("subgroup_and() exists only inside a @kernel")

def subgroup_or[T](x: T) -> T:
    """Inside a @kernel: x `|` over the subgroup's active invocations
    (WGSL `subgroupOr`). On the CPU it is a panic.

    x: an integer.
    returns: the bits.
    """
    panic("subgroup_or() exists only inside a @kernel")

def subgroup_xor[T](x: T) -> T:
    """Inside a @kernel: x `^` over the subgroup's active invocations
    (WGSL `subgroupXor`). On the CPU it is a panic.

    x: an integer.
    returns: the bits.
    """
    panic("subgroup_xor() exists only inside a @kernel")

def subgroup_all(c: bool) -> bool:
    """Inside a @kernel: whether c holds on every active invocation of
    the subgroup (WGSL `subgroupAll`). On the CPU it is a panic.

    c: the condition.
    returns: whether it holds on all.
    """
    panic("subgroup_all() exists only inside a @kernel")

def subgroup_any(c: bool) -> bool:
    """Inside a @kernel: whether c holds on an active invocation of the
    subgroup (WGSL `subgroupAny`). On the CPU it is a panic.

    c: the condition.
    returns: whether it holds on one.
    """
    panic("subgroup_any() exists only inside a @kernel")

def subgroup_exclusive_add[T](x: T) -> T:
    """Inside a @kernel: the sum of x over the subgroup's active
    invocations before this one (WGSL `subgroupExclusiveAdd`; 0 on the
    first). On the CPU it is a panic.

    x: a number.
    returns: the sum.
    """
    panic("subgroup_exclusive_add() exists only inside a @kernel")

def subgroup_inclusive_add[T](x: T) -> T:
    """Inside a @kernel: the sum of x over the subgroup's active
    invocations up to this one (WGSL `subgroupInclusiveAdd`). On the CPU
    it is a panic.

    x: a number.
    returns: the sum.
    """
    panic("subgroup_inclusive_add() exists only inside a @kernel")

def subgroup_exclusive_mul[T](x: T) -> T:
    """Inside a @kernel: the product of x over the subgroup's active
    invocations before this one (WGSL `subgroupExclusiveMul`; 1 on the
    first). On the CPU it is a panic.

    x: a number.
    returns: the product.
    """
    panic("subgroup_exclusive_mul() exists only inside a @kernel")

def subgroup_inclusive_mul[T](x: T) -> T:
    """Inside a @kernel: the product of x over the subgroup's active
    invocations up to this one (WGSL `subgroupInclusiveMul`). On the CPU
    it is a panic.

    x: a number.
    returns: the product.
    """
    panic("subgroup_inclusive_mul() exists only inside a @kernel")

def subgroup_ballot(c: bool) -> simd[uint32, 4]:
    """Inside a @kernel: the active invocations of the subgroup where c
    holds, a bit each by its place (WGSL `subgroupBallot`: place k is bit
    k % 32 of lane k // 32). On the CPU it is a panic.

    c: the condition.
    returns: the bits.
    """
    panic("subgroup_ballot() exists only inside a @kernel")

def subgroup_broadcast_first[T](x: T) -> T:
    """Inside a @kernel: x of the subgroup's active invocation of the
    least place (WGSL `subgroupBroadcastFirst`). On the CPU it is a
    panic.

    x: a number.
    returns: that invocation's x.
    """
    panic("subgroup_broadcast_first() exists only inside a @kernel")

def subgroup_broadcast[T](x: T, k: int) -> T:
    """Inside a @kernel: x of the subgroup's invocation at place k, a
    literal (WGSL `subgroupBroadcast`). On the CPU it is a panic.

    x: a number.
    k: the place.
    returns: that invocation's x.
    """
    panic("subgroup_broadcast() exists only inside a @kernel")

def subgroup_shuffle[T](x: T, k: int) -> T:
    """Inside a @kernel: x of the subgroup's invocation at place k (WGSL
    `subgroupShuffle`). On the CPU it is a panic.

    x: a number.
    k: the place.
    returns: that invocation's x.
    """
    panic("subgroup_shuffle() exists only inside a @kernel")

def subgroup_shuffle_xor[T](x: T, mask: int) -> T:
    """Inside a @kernel: x of the subgroup's invocation at this one's
    place `^` mask (WGSL `subgroupShuffleXor`). On the CPU it is a panic.

    x: a number.
    mask: the bits flipped.
    returns: that invocation's x.
    """
    panic("subgroup_shuffle_xor() exists only inside a @kernel")

def subgroup_shuffle_up[T](x: T, delta: int) -> T:
    """Inside a @kernel: x of the subgroup's invocation delta places
    before this one (WGSL `subgroupShuffleUp`). On the CPU it is a panic.

    x: a number.
    delta: the distance.
    returns: that invocation's x.
    """
    panic("subgroup_shuffle_up() exists only inside a @kernel")

def subgroup_shuffle_down[T](x: T, delta: int) -> T:
    """Inside a @kernel: x of the subgroup's invocation delta places
    after this one (WGSL `subgroupShuffleDown`). On the CPU it is a
    panic.

    x: a number.
    delta: the distance.
    returns: that invocation's x.
    """
    panic("subgroup_shuffle_down() exists only inside a @kernel")

def subgroup_barrier():
    """Inside a @kernel: wait until every active invocation of the
    subgroup reaches this point, their memory writes then visible to one
    another (WGSL subgroupBarrier()). On the CPU it is a panic."""
    panic("subgroup_barrier() exists only inside a @kernel")

# ----- the radix sort (GpuSorter) -----
#
# Keys are read as 32-bit words: a uint32 key is one word, a uint64 key
# two (its low word first, as the buffer holds it), so one set of
# kernels sorts both; the scatter of uint64 keys alone moves them as
# uint64 (SHADER_INT64). A sort of segments of
# n <= 1024 keys is one dispatch: a workgroup sorts whole segments in
# its memory by a bitonic network on (key, place). A longer one is an
# LSD radix sort of 8-bit digits, a pass a digit, by tiles of 2048 keys
# that never straddle two segments: each tile ranks its keys by the
# digit (a stable local sort by 2-bit splits) and counts them; one
# exclusive scan of the counts, laid out segment by segment, digit by
# digit, tile by tile, gives every (segment, digit, tile) its place in
# the whole buffer (a segment's counts add up to n, so its first place
# is its own start); the scatter moves each key and its value there.

SORT_TILE = 2048
SORT_SMALL = 1024

@kernel
def gpusort_pad(q: int) -> int:
    """A tile's place in workgroup memory: a word left free every 16, so
    the 16 places an invocation owns fall in distinct banks.

    q: the place.
    returns: its index.
    """
    return q + (q >> 4)

@kernel
def gpusort_digit(x: uint32) -> uint32:
    """The digit of a ranked word (`digit << 16 | place`).

    x: the word.
    returns: the digit.
    """
    return (x >> uint32(16)) & uint32(255)

@kernel(WorkgroupSize[128, 1, 1])
def gpusort_rank(
    keys: GpuBuffer[uint32],
    ranked: var GpuBuffer[uint32],
    hist: var GpuBuffer[uint32],
    p: Workgroup[uint32, 2176],
    ca: Workgroup[uint32, 128],
    cb: Workgroup[uint32, 128],
    st: Workgroup[uint32, 256],
    en: Workgroup[uint32, 256],
    n: int,
    tiles: int,
    ntiles: int,
    nx: int,
    words: int,
    shift: int,
    dmask: int,
    local_id: simd[int, 4],
    group_id: simd[int, 4],
):
    """A radix pass's first step on one tile: its keys' digits sorted
    stably (four splits of 2 bits), written as `digit << 16 | place` in
    that order, and the tile's count of each digit.

    keys: the keys, as 32-bit words (`words` a key).
    ranked: the tiles' ranked words.
    hist: the counts, at `(segment * 256 + digit) * tiles + tile`.
    p: the tile's words.
    ca: the scan of the counts of splits 0 and 1 (16 bits each).
    cb: the scan of the counts of splits 2 and 3.
    st: the first place of each digit.
    en: past the last place of each digit.
    n: the segment's length.
    tiles: the tiles a segment.
    ntiles: the tiles.
    nx: the workgroups in x.
    words: 1 (uint32 keys) or 2 (uint64).
    shift: the digit's first bit.
    dmask: the digit's bits the order reads (255, or fewer in the last pass of a sort on fewer bits).
    local_id: the invocation in the workgroup.
    group_id: the workgroup.
    """
    var lid = local_id[0]
    var tile = group_id[1] * nx + group_id[0]
    var seg = 0
    var t = 0
    var cnt = 0
    if tile < ntiles:
        seg = tile // tiles
        t = tile - seg * tiles
        cnt = 2048 if n - t * 2048 > 2048 else n - t * 2048
    var base = seg * n + t * 2048
    var w = 0
    if words == 2 and shift >= 32:
        w = 1
    var sh = uint32(shift & 31)
    for i in range(16):
        var q = i * 128 + lid
        if q < cnt:
            var key = keys[(base + q) * words + w]
            p[gpusort_pad(q)] = (((key >> sh) & uint32(dmask)) << uint32(16)) | uint32(q)
    workgroup_barrier()
    var xs = [uint32(0)] * 16
    for r in range(4):
        var bit = uint32(16 + 2 * r)
        var a = uint32(0)
        var b = uint32(0)
        for i in range(16):
            var q = lid * 16 + i
            if q < cnt:
                var x = p[gpusort_pad(q)]
                xs[i] = x
                # 1 in the 16-bit field of the split's value: fields 0 and
                # 1 of a, 2 and 3 of b
                var d = (x >> bit) & uint32(3)
                var one = uint32(1) << ((d & uint32(1)) * uint32(16))
                if d < uint32(2):
                    a += one
                else:
                    b += one
        ca[lid] = a
        cb[lid] = b
        workgroup_barrier()
        var off = 1
        while off < 128:
            var va = ca[lid]
            var vb = cb[lid]
            if lid >= off:
                va += ca[lid - off]
                vb += cb[lid - off]
            workgroup_barrier()
            ca[lid] = va
            cb[lid] = vb
            workgroup_barrier()
            off = off * 2
        var ta = ca[127]
        var tb = cb[127]
        var ea = ca[lid] - a
        var eb = cb[lid] - b
        var t0 = ta & uint32(65535)
        var t1 = ta >> uint32(16)
        var t2 = tb & uint32(65535)
        var o0 = ea & uint32(65535)
        var o1 = t0 + (ea >> uint32(16))
        var o2 = t0 + t1 + (eb & uint32(65535))
        var o3 = t0 + t1 + t2 + (eb >> uint32(16))
        for i in range(16):
            var q = lid * 16 + i
            if q < cnt:
                var x = xs[i]
                var d = (x >> bit) & uint32(3)
                var pos = o0
                if d == uint32(0):
                    o0 += uint32(1)
                elif d == uint32(1):
                    pos = o1
                    o1 += uint32(1)
                elif d == uint32(2):
                    pos = o2
                    o2 += uint32(1)
                else:
                    pos = o3
                    o3 += uint32(1)
                p[gpusort_pad(int(pos))] = x
        workgroup_barrier()
    for i in range(16):
        var q = i * 128 + lid
        if q < cnt:
            var x = p[gpusort_pad(q)]
            ranked[base + q] = x
            var d = gpusort_digit(x)
            var before = q - 1 if q > 0 else 0
            var after = q + 1 if q + 1 < cnt else cnt - 1
            if q == 0 or gpusort_digit(p[gpusort_pad(before)]) != d:
                st[int(d)] = uint32(q)
            if q == cnt - 1 or gpusort_digit(p[gpusort_pad(after)]) != d:
                en[int(d)] = uint32(q + 1)
    workgroup_barrier()
    if tile < ntiles:
        hist[(seg * 256 + lid) * tiles + t] = en[lid] - st[lid]
        hist[(seg * 256 + lid + 128) * tiles + t] = en[lid + 128] - st[lid + 128]

@kernel(WorkgroupSize[256, 1, 1])
def gpusort_scatter(
    keys: GpuBuffer[uint32],
    vals: GpuBuffer[uint32],
    ranked: GpuBuffer[uint32],
    offs: GpuBuffer[uint32],
    keys_out: var GpuBuffer[uint32],
    vals_out: var GpuBuffer[uint32],
    bs: Workgroup[uint32, 256],
    n: int,
    tiles: int,
    ntiles: int,
    nx: int,
    local_id: simd[int, 4],
    group_id: simd[int, 4],
):
    """A radix pass's last step on one tile: each key and its value moved
    to its digit's place for the tile plus its rank among the tile's keys
    of that digit.

    keys: the keys.
    vals: the values.
    ranked: the tiles' ranked words.
    offs: the scanned counts (each a place in the whole buffer).
    keys_out: the keys after the pass.
    vals_out: the values after the pass.
    bs: each digit's place, less its first rank in the tile.
    n: the segment's length.
    tiles: the tiles a segment.
    ntiles: the tiles.
    nx: the workgroups in x.
    local_id: the invocation in the workgroup.
    group_id: the workgroup.
    """
    var lid = local_id[0]
    var tile = group_id[1] * nx + group_id[0]
    var seg = 0
    var t = 0
    var cnt = 0
    if tile < ntiles:
        seg = tile // tiles
        t = tile - seg * tiles
        cnt = 2048 if n - t * 2048 > 2048 else n - t * 2048
        bs[lid] = offs[(seg * 256 + lid) * tiles + t]
    var base = seg * n + t * 2048
    workgroup_barrier()
    for i in range(8):
        var q = i * 256 + lid
        if q < cnt:
            var d = gpusort_digit(ranked[base + q])
            var before = q - 1 if q > 0 else 0
            if q == 0 or gpusort_digit(ranked[base + before]) != d:
                bs[int(d)] = bs[int(d)] - uint32(q)
    workgroup_barrier()
    for i in range(8):
        var q = i * 256 + lid
        if q < cnt:
            var x = ranked[base + q]
            var src = base + int(x & uint32(65535))
            var dest = int(bs[int(gpusort_digit(x))] + uint32(q))
            keys_out[dest] = keys[src]
            vals_out[dest] = vals[src]

@kernel(WorkgroupSize[256, 1, 1])
def gpusort_scatter64(
    keys: GpuBuffer[uint64],
    vals: GpuBuffer[uint32],
    ranked: GpuBuffer[uint32],
    offs: GpuBuffer[uint32],
    keys_out: var GpuBuffer[uint64],
    vals_out: var GpuBuffer[uint32],
    bs: Workgroup[uint32, 256],
    n: int,
    tiles: int,
    ntiles: int,
    nx: int,
    local_id: simd[int, 4],
    group_id: simd[int, 4],
):
    """`gpusort_scatter` of uint64 keys, each moved by one 8-byte access
    (by two 4-byte ones the pass takes 1.15 to 1.3 times as long).

    keys: the keys.
    vals: the values.
    ranked: the tiles' ranked words.
    offs: the scanned counts (each a place in the whole buffer).
    keys_out: the keys after the pass.
    vals_out: the values after the pass.
    bs: each digit's place, less its first rank in the tile.
    n: the segment's length.
    tiles: the tiles a segment.
    ntiles: the tiles.
    nx: the workgroups in x.
    local_id: the invocation in the workgroup.
    group_id: the workgroup.
    """
    var lid = local_id[0]
    var tile = group_id[1] * nx + group_id[0]
    var seg = 0
    var t = 0
    var cnt = 0
    if tile < ntiles:
        seg = tile // tiles
        t = tile - seg * tiles
        cnt = 2048 if n - t * 2048 > 2048 else n - t * 2048
        bs[lid] = offs[(seg * 256 + lid) * tiles + t]
    var base = seg * n + t * 2048
    workgroup_barrier()
    for i in range(8):
        var q = i * 256 + lid
        if q < cnt:
            var d = gpusort_digit(ranked[base + q])
            var before = q - 1 if q > 0 else 0
            if q == 0 or gpusort_digit(ranked[base + before]) != d:
                bs[int(d)] = bs[int(d)] - uint32(q)
    workgroup_barrier()
    for i in range(8):
        var q = i * 256 + lid
        if q < cnt:
            var x = ranked[base + q]
            var src = base + int(x & uint32(65535))
            var dest = int(bs[int(gpusort_digit(x))] + uint32(q))
            keys_out[dest] = keys[src]
            vals_out[dest] = vals[src]

@kernel(WorkgroupSize[256, 1, 1])
def gpusort_reduce(
    data: GpuBuffer[uint32],
    sums: var GpuBuffer[uint32],
    s: Workgroup[uint32, 256],
    count: int,
    nblocks: int,
    nx: int,
    local_id: simd[int, 4],
    group_id: simd[int, 4],
):
    """The sum of each block of 4096 words (a scan's way up).

    data: the words.
    sums: a sum a block.
    s: the invocations' sums.
    count: the words.
    nblocks: the blocks.
    nx: the workgroups in x.
    local_id: the invocation in the workgroup.
    group_id: the workgroup.
    """
    var lid = local_id[0]
    var blk = group_id[1] * nx + group_id[0]
    var acc = uint32(0)
    if blk < nblocks:
        for i in range(16):
            var j = blk * 4096 + i * 256 + lid
            if j < count:
                acc += data[j]
    s[lid] = acc
    workgroup_barrier()
    var off = 128
    while off > 0:
        if lid < off:
            s[lid] = s[lid] + s[lid + off]
        workgroup_barrier()
        off = off // 2
    if lid == 0 and blk < nblocks:
        sums[blk] = s[0]

@kernel(WorkgroupSize[256, 1, 1])
def gpusort_scan(
    data: var GpuBuffer[uint32],
    offs: GpuBuffer[uint32],
    s: Workgroup[uint32, 4352],
    c: Workgroup[uint32, 256],
    count: int,
    nblocks: int,
    nx: int,
    with_offs: int,
    local_id: simd[int, 4],
    group_id: simd[int, 4],
):
    """The exclusive scan of each block of 4096 words in place, plus the
    block's offset (a scan's way down).

    data: the words.
    offs: a block's offset (read when with_offs is 1).
    s: the block's words.
    c: the scan of the invocations' sums.
    count: the words.
    nblocks: the blocks.
    nx: the workgroups in x.
    with_offs: 1 to add the offsets.
    local_id: the invocation in the workgroup.
    group_id: the workgroup.
    """
    var lid = local_id[0]
    var blk = group_id[1] * nx + group_id[0]
    for i in range(16):
        var q = i * 256 + lid
        var j = blk * 4096 + q
        var v = uint32(0)
        if blk < nblocks and j < count:
            v = data[j]
        s[gpusort_pad(q)] = v
    workgroup_barrier()
    var mine = uint32(0)
    for i in range(16):
        mine += s[gpusort_pad(lid * 16 + i)]
    c[lid] = mine
    workgroup_barrier()
    var off = 1
    while off < 256:
        var v = c[lid]
        if lid >= off:
            v += c[lid - off]
        workgroup_barrier()
        c[lid] = v
        workgroup_barrier()
        off = off * 2
    var run = c[lid] - mine
    if with_offs == 1 and blk < nblocks:
        run += offs[blk]
    for i in range(16):
        var q = gpusort_pad(lid * 16 + i)
        var v = s[q]
        s[q] = run
        run += v
    workgroup_barrier()
    for i in range(16):
        var q = i * 256 + lid
        var j = blk * 4096 + q
        if blk < nblocks and j < count:
            data[j] = s[gpusort_pad(q)]

@kernel(WorkgroupSize[256, 1, 1])
def gpusort_small(
    keys: var GpuBuffer[uint32],
    vals: var GpuBuffer[uint32],
    kh: Workgroup[uint32, 1024],
    kl: Workgroup[uint32, 1024],
    ki: Workgroup[uint32, 1024],
    kv: Workgroup[uint32, 1024],
    n: int,
    segs: int,
    lgp: int,
    ntiles: int,
    nx: int,
    words: int,
    mlo: uint32,
    mhi: uint32,
    local_id: simd[int, 4],
    group_id: simd[int, 4],
):
    """Whole segments of at most 1024 keys sorted in workgroup memory: a
    bitonic network on (key, place) over 2^lgp slots a segment, the slots
    past n holding the greatest key, so the order is the stable one.

    keys: the keys, as 32-bit words.
    vals: the values.
    kh: the keys' high words (0 for uint32 keys).
    kl: the keys' low words.
    ki: the keys' places in their segment.
    kv: the values.
    n: the segment's length.
    segs: the segments.
    lgp: log2 of the slots a segment (1 to 10).
    ntiles: the workgroups that hold segments.
    nx: the workgroups in x.
    words: 1 (uint32 keys) or 2 (uint64).
    mlo: the low word's bits the order reads (a mask).
    mhi: the high word's bits the order reads.
    local_id: the invocation in the workgroup.
    group_id: the workgroup.
    """
    var lid = local_id[0]
    var tile = group_id[1] * nx + group_id[0]
    var seg0 = tile << (10 - lgp)
    var mask = (1 << lgp) - 1
    for i in range(4):
        var q = i * 256 + lid
        var sg = seg0 + (q >> lgp)
        var l = q & mask
        var hi = uint32(4294967295)
        var lo = uint32(4294967295)
        var v = uint32(0)
        if tile < ntiles and sg < segs and l < n:
            var j = sg * n + l
            if words == 1:
                hi = uint32(0)
                lo = keys[j]
            else:
                lo = keys[2 * j]
                hi = keys[2 * j + 1]
            v = vals[j]
        kh[q] = hi
        kl[q] = lo
        ki[q] = uint32(l)
        kv[q] = v
    workgroup_barrier()
    var lgk = 1
    while lgk <= lgp:
        var lgj = lgk - 1
        while lgj >= 0:
            var j = 1 << lgj
            for e in range(2):
                var pr = e * 256 + lid
                var x = ((pr >> lgj) << (lgj + 1)) | (pr & (j - 1))
                var y = x + j
                var up = lgk == lgp or (x & (1 << lgk)) == 0
                var hx = kh[x]
                var hy = kh[y]
                var lx = kl[x]
                var ly = kl[y]
                var ix = ki[x]
                var iy = ki[y]
                # the order reads the masked bits; the keys move whole
                var ox = hx & mhi
                var oy = hy & mhi
                var px = lx & mlo
                var py = ly & mlo
                var greater = ox > oy or (ox == oy and (px > py or (px == py and ix > iy)))
                if greater == up:
                    kh[x] = hy
                    kh[y] = hx
                    kl[x] = ly
                    kl[y] = lx
                    ki[x] = iy
                    ki[y] = ix
                    var vx = kv[x]
                    kv[x] = kv[y]
                    kv[y] = vx
            workgroup_barrier()
            lgj -= 1
        lgk += 1
    for i in range(4):
        var q = i * 256 + lid
        var sg = seg0 + (q >> lgp)
        var l = q & mask
        if tile < ntiles and sg < segs and l < n:
            var j = sg * n + l
            if words == 1:
                keys[j] = kl[q]
            else:
                keys[2 * j] = kl[q]
                keys[2 * j + 1] = kh[q]
            vals[j] = kv[q]

@kernel(WorkgroupSize[256, 1, 1])
def gpusort_f64_keys(w: var GpuBuffer[uint32], count: int, nx: int, inverse: int, id: simd[int, 4]):
    """float64 bit patterns (uint64 words) to their sort keys in place, or
    back (inverse 1): `f64_sort_key` on the device.

    w: the words (two a value, the low one first).
    count: the values.
    nx: the workgroups in x.
    inverse: 1 for the keys back to bit patterns.
    id: the invocation.
    """
    var i = id[1] * nx * 256 + id[0]
    if i < count:
        var lo = w[2 * i]
        var hi = w[2 * i + 1]
        var neg = (hi & uint32(2147483648)) != uint32(0)
        if inverse == 1:
            neg = not neg
        if neg:
            w[2 * i] = lo ^ uint32(4294967295)
            w[2 * i + 1] = hi ^ uint32(4294967295)
        else:
            w[2 * i + 1] = hi ^ uint32(2147483648)

@kernel
def kernel_f64_sort_key(bits: uint64) -> uint64:
    """Inside a @kernel: `f64_sort_key` (a float64's bit pattern to a key
    whose unsigned order is the float's).

    bits: the float64's bits.
    returns: the key.
    """
    if (bits >> uint64(63)) != uint64(0):
        return bits ^ uint64(18446744073709551615)
    return bits ^ uint64(9223372036854775808)

@kernel
def kernel_f64_from_sort_key(key: uint64) -> uint64:
    """Inside a @kernel: `f64_from_sort_key` (a key back to the float64's
    bit pattern).

    key: the key.
    returns: the bits.
    """
    if (key >> uint64(63)) != uint64(0):
        return key ^ uint64(9223372036854775808)
    return key ^ uint64(18446744073709551615)

def f64_sort_key(bits: uint64) -> uint64:
    """A float64's bit pattern (`x.to_bits()`) as a key whose unsigned
    order is the float's: a negative float's bits all flipped, a positive
    one's sign bit set. -0.0 comes just before +0.0, the NaNs with the
    sign bit set before -inf, the others after +inf.

    bits: the float64's bits.
    returns: the key.
    """
    if (bits >> 63) != uint64(0):
        return bits ^ uint64(18446744073709551615)
    return bits ^ uint64(9223372036854775808)

def f64_from_sort_key(key: uint64) -> uint64:
    """`f64_sort_key`'s inverse: the float64's bit pattern of a key
    (`float_from_bits` makes it a float).

    key: the key.
    returns: the bits.
    """
    if (key >> 63) != uint64(0):
        return key ^ uint64(9223372036854775808)
    return key ^ uint64(18446744073709551615)

def __gpusort_buffer(d: int, n: int) -> GpuBuffer[uint32] throws GpuError:
    """A scratch buffer of n words (at least one).

    d: the device's handle.
    n: the words.
    returns: the buffer.
    throws GpuError: the allocation failed.
    """
    var m = n if n > 1 else 1
    unsafe:
        var b = __c_pat_gpu_buffer_new(d, m * 4)
        if b == 0:
            raise GpuError(__c_pat_gpu_last_error())
        return GpuBuffer(d, b, m, 4)

def __gpusort_grid(groups: int) -> list[int]:
    """A dispatch of `groups` workgroups as (x, y): x at most 32768.

    groups: the workgroups (at least 1).
    returns: [x, y].
    """
    var g = groups if groups > 1 else 1
    if g <= 65535:
        return [g, 1]
    return [32768, (g + 32767) // 32768]

def __gpusort_mask(bits: int) -> uint32:
    """The mask of a 32-bit word's low `bits` bits (none below 1, all
    from 32).

    bits: the bits.
    returns: the mask.
    """
    if bits <= 0:
        return uint32(0)
    if bits >= 32:
        return uint32(4294967295)
    return uint32((1 << bits) - 1)

class GpuSorter:
    """A stable radix sort of key/value pairs on a device: its kernels,
    compiled once by `gpu_sorter`, and its scratch buffers, grown to the
    largest sort recorded. A sort is recorded into a batch; the sorter
    must outlive the batch's submit.

    __d: the device's handle.
    __int64: the device has SHADER_INT64 (sort_u64 needs it).
    __rank: the ranking kernel.
    __scatter: the scatter kernel (uint32 keys).
    __scatter64: the scatter kernel (uint64 keys).
    __reduce: the scan's way up.
    __scan: the scan's way down.
    __small: the segments of at most 1024 keys.
    __f64: the float64 key transform.
    __tkeys: the keys' other buffer (words).
    __tvals: the values' other buffer.
    __ranked: the ranked words.
    __levels: the counts, then a scan level each.
    __zero: one word, the offsets of a scan's top.
    """
    __d: int
    __int64: bool
    __rank: Kernel
    __scatter: Kernel
    __scatter64: Kernel
    __reduce: Kernel
    __scan: Kernel
    __small: Kernel
    __f64: Kernel
    __tkeys: GpuBuffer[uint32]
    __tvals: GpuBuffer[uint32]
    __ranked: GpuBuffer[uint32]
    __levels: list[GpuBuffer[uint32]]
    __zero: GpuBuffer[uint32]

    def sort_u32(
        var self,
        b: var GpuBatch,
        keys: GpuBuffer[uint32],
        values: GpuBuffer[uint32],
        segment: int = 0,
        bits: int = 32,
    ) throws GpuError:
        """Record a stable sort of the pairs (keys[i], values[i]) by key,
        in place, each segment of `segment` consecutive pairs on its own
        (0: the whole buffer one segment), on the keys' low `bits` bits
        (a radix pass each 8 of them: keys known to span fewer bits sort
        in fewer passes).

        b: the batch the dispatches are recorded into.
        keys: the keys.
        values: the values (as many).
        segment: the segments' length; it divides len(keys).
        bits: the low bits the order reads, 1 to 32.
        throws GpuError: the lengths do not match, bits is outside 1 to
            32, or a dispatch failed.
        """
        self.__record(b, keys.arg(), values.arg(), keys.len(), values.len(), segment, 1, bits)

    def sort_u64(
        var self,
        b: var GpuBatch,
        keys: GpuBuffer[uint64],
        values: GpuBuffer[uint32],
        segment: int = 0,
        bits: int = 64,
    ) throws GpuError:
        """`sort_u32` with uint64 keys (eight passes of 8 bits on the
        whole key, where uint32 keys take four); the device's SHADER_INT64.

        b: the batch the dispatches are recorded into.
        keys: the keys.
        values: the values (as many).
        segment: the segments' length; it divides len(keys).
        bits: the low bits the order reads, 1 to 64.
        throws GpuError: the device lacks SHADER_INT64, the lengths do not
            match, bits is outside 1 to 64, or a dispatch failed.
        """
        if not self.__int64:
            raise GpuError(
                "GpuSorter.sort_u64: the device has no SHADER_INT64 (uint64 in a kernel)",
            )
        self.__record(b, keys.arg(), values.arg(), keys.len(), values.len(), segment, 2, bits)

    def f64_keys(
        var self,
        b: var GpuBatch,
        words: GpuBuffer[uint64],
        inverse: bool = false,
    ) throws GpuError:
        """Record `f64_sort_key` (or with inverse, `f64_from_sort_key`) of
        each element of a buffer of float64 bit patterns, in place.

        b: the batch.
        words: the bit patterns (or the keys).
        inverse: the keys back to bit patterns.
        throws GpuError: the dispatch failed.
        """
        var n = words.len()
        if n == 0:
            return
        var g = __gpusort_grid((n + 255) // 256)
        b.run(
            self.__f64,
            [words.arg()],
            gpusort_f64_keys__params(n, g[0], 1 if inverse else 0),
            g[0],
            g[1],
            1,
        )

    def __grow(var self, n: int, nhist: int) throws GpuError:
        """The scratch buffers for n keys (two words each) and nhist counts.

        n: the keys.
        nhist: the counts.
        throws GpuError: an allocation failed.
        """
        if self.__tkeys.len() < 2 * n:
            self.__tkeys = __gpusort_buffer(self.__d, 2 * n)
            self.__tvals = __gpusort_buffer(self.__d, n)
            self.__ranked = __gpusort_buffer(self.__d, n)
        var m = nhist
        var i = 0
        while true:
            if i >= len(self.__levels):
                self.__levels.append(__gpusort_buffer(self.__d, m))
            elif self.__levels[i].len() < m:
                self.__levels[i] = __gpusort_buffer(self.__d, m)
            if m <= 4096:
                break
            m = (m + 4095) // 4096
            i += 1

    def __scan_counts(var self, b: var GpuBatch, nhist: int) throws GpuError:
        """Record the exclusive scan of the counts (level 0) in place.

        b: the batch.
        nhist: the counts.
        throws GpuError: a dispatch failed.
        """
        var lens: list[int] = [nhist]
        while lens[len(lens) - 1] > 4096:
            lens.append((lens[len(lens) - 1] + 4095) // 4096)
        var top = len(lens) - 1
        for i in range(top):
            var nb = lens[i + 1]
            var g = __gpusort_grid(nb)
            b.run(
                self.__reduce,
                [self.__levels[i].arg(), self.__levels[i + 1].arg()],
                gpusort_reduce__params(lens[i], nb, g[0]),
                g[0],
                g[1],
                1,
            )
        b.run(
            self.__scan,
            [self.__levels[top].arg(), self.__zero.arg()],
            gpusort_scan__params(lens[top], 1, 1, 0),
            1,
            1,
            1,
        )
        var i = top - 1
        while i >= 0:
            var nb = lens[i + 1]
            var g = __gpusort_grid(nb)
            b.run(
                self.__scan,
                [self.__levels[i].arg(), self.__levels[i + 1].arg()],
                gpusort_scan__params(lens[i], nb, g[0], 1),
                g[0],
                g[1],
                1,
            )
            i -= 1

    def __record(
        var self,
        b: var GpuBatch,
        keys: GpuArg,
        values: GpuArg,
        nk: int,
        nv: int,
        segment: int,
        words: int,
        bits: int,
    ) throws GpuError:
        """Record a sort on the keys' low `bits` bits: the small kernel
        for segments of at most 1024 keys, else a radix pass each 8 bits
        (4 for whole uint32 keys, 8 for uint64), which end in the
        caller's buffers (after an odd count, by a copy).

        b: the batch.
        keys: the keys.
        values: the values.
        nk: the keys' count.
        nv: the values' count.
        segment: the segments' length (0: the whole buffer).
        words: the words a key.
        bits: the low bits the order reads.
        throws GpuError: the lengths do not match, bits is outside 1 to
            32 * words, or a dispatch failed.
        """
        if bits < 1 or bits > 32 * words:
            raise GpuError(
                "GpuSorter: bits is " + str(bits) + ", where a key has 1 to " + str(32 * words),
            )
        if nv != nk:
            raise GpuError("GpuSorter: the keys and the values differ in length")
        var n = segment if segment > 0 else nk
        if segment < 0 or (n > 0 and nk % n != 0):
            raise GpuError("GpuSorter: the segment length does not divide the keys' count")
        if nk == 0 or n <= 1:
            return
        var segs = nk // n
        if n <= SORT_SMALL:
            var lgp = 1
            while (1 << lgp) < n:
                lgp += 1
            var per = 1 << (10 - lgp)
            var ntiles = (segs + per - 1) // per
            var g = __gpusort_grid(ntiles)
            b.run(
                self.__small,
                [keys, values],
                gpusort_small__params(
                    n,
                    segs,
                    lgp,
                    ntiles,
                    g[0],
                    words,
                    __gpusort_mask(bits),
                    __gpusort_mask(bits - 32),
                ),
                g[0],
                g[1],
                1,
            )
            return
        var tiles = (n + SORT_TILE - 1) // SORT_TILE
        var ntiles = segs * tiles
        var nhist = ntiles * 256
        self.__grow(nk, nhist)
        var g = __gpusort_grid(ntiles)
        var tk = self.__tkeys.arg()
        var tv = self.__tvals.arg()
        var ranked = self.__ranked.arg()
        var hist = self.__levels[0].arg()
        var passes = (bits + 7) // 8
        for pass_ in range(passes):
            var src_k = keys if pass_ % 2 == 0 else tk
            var src_v = values if pass_ % 2 == 0 else tv
            var dst_k = tk if pass_ % 2 == 0 else keys
            var dst_v = tv if pass_ % 2 == 0 else values
            # the digit's bits: 8, or the bits left in the last pass
            var left = bits - 8 * pass_
            var dbits = 8 if left > 8 else left
            b.run(
                self.__rank,
                [src_k, ranked, hist],
                gpusort_rank__params(n, tiles, ntiles, g[0], words, 8 * pass_, (1 << dbits) - 1),
                g[0],
                g[1],
                1,
            )
            self.__scan_counts(b, nhist)
            b.run(
                self.__scatter if words == 1 else self.__scatter64,
                [src_k, src_v, ranked, hist, dst_k, dst_v],
                gpusort_scatter__params(n, tiles, ntiles, g[0]),
                g[0],
                g[1],
                1,
            )
        # an odd count of passes ends in the scratch buffers
        if passes % 2 == 1:
            b.copy(tk, 0, keys, 0, nk * 4 * words)
            b.copy(tv, 0, values, 0, nk * 4)

def gpu_sorter(dev: Device) -> GpuSorter throws GpuError:
    """A radix sorter on the device: its kernels compiled, its scratch
    buffers empty until a sort needs them.

    dev: the device.
    returns: the sorter.
    throws GpuError: a kernel did not compile.
    """
    var levels: list[GpuBuffer[uint32]] = []
    # without SHADER_INT64 the uint32 scatter stands in, and sort_u64
    # raises
    var int64 = true
    var scatter64 = kernel(dev, gpusort_scatter__wgsl(), "gpusort_scatter")
    try:
        scatter64 = kernel(dev, gpusort_scatter64__wgsl(), "gpusort_scatter64")
    except GpuError:
        int64 = false
    return GpuSorter(
        dev.__d,
        int64,
        kernel(dev, gpusort_rank__wgsl(), "gpusort_rank"),
        kernel(dev, gpusort_scatter__wgsl(), "gpusort_scatter"),
        scatter64,
        kernel(dev, gpusort_reduce__wgsl(), "gpusort_reduce"),
        kernel(dev, gpusort_scan__wgsl(), "gpusort_scan"),
        kernel(dev, gpusort_small__wgsl(), "gpusort_small"),
        kernel(dev, gpusort_f64_keys__wgsl(), "gpusort_f64_keys"),
        __gpusort_buffer(dev.__d, 1),
        __gpusort_buffer(dev.__d, 1),
        __gpusort_buffer(dev.__d, 1),
        levels,
        __gpusort_buffer(dev.__d, 1),
    )
