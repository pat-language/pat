//! The std.gpu shim: the same `pat_gpu_*` C interface as runtime/c/gpu.c,
//! implemented over the `wgpu` Rust crate so experimental features
//! (cooperative matrices / tensor cores) are reachable. Built as a
//! staticlib and linked into programs that use std.gpu.

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::Mutex;

static LAST_ERROR: Mutex<Option<CString>> = Mutex::new(None);
/// Errors wgpu reports outside any error scope (e.g. Metal pipeline
/// compilation on a worker thread) — the default handler panics; this
/// one records them so the caller gets a GpuError instead.
static UNCAPTURED: Mutex<Option<CString>> = Mutex::new(None);

fn set_err(msg: String) {
    *LAST_ERROR.lock().unwrap() = Some(CString::new(msg).unwrap_or_default());
}

fn take_uncaptured() -> Option<String> {
    UNCAPTURED.lock().unwrap().take().and_then(|c| c.into_string().ok())
}

struct GpuDevice {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter: wgpu::Adapter,
}

type Handle = *mut c_void;

fn dev(h: Handle) -> Option<&'static mut GpuDevice> {
    unsafe { (h as *mut GpuDevice).as_mut() }
}

#[no_mangle]
pub extern "C" fn pat_gpu_device_new() -> i64 {
    *LAST_ERROR.lock().unwrap() = None;
    let result = std::panic::catch_unwind(|| {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }));
        let adapter = match adapter {
            Ok(a) => a,
            Err(e) => {
                set_err(format!("no GPU adapter available: {}", e));
                return 0;
            }
        };
        // tensor cores: cooperative matrices (experimental in wgpu 29),
        // requested when the adapter has them (Apple8+/M3+, RDNA3+, ...);
        // f16 in WGSL (coopmat AB types are f16 on NVIDIA) needs SHADER_F16
        let mut required = wgpu::Features::empty();
        if adapter.features().contains(wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX) {
            required |= wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX;
        }
        if adapter.features().contains(wgpu::Features::SHADER_F16) {
            required |= wgpu::Features::SHADER_F16;
        }
        // a pat kernel's subgroup functions (subgroup_add, subgroup_ballot,
        // subgroup_barrier, the shuffles, subgroup_size) and its uint64
        // (WGSL u64): each requested when the adapter has it; a kernel
        // that needs one the device lacks is refused at `kernel(...)` with
        // naga's message (a GpuError)
        for f in [wgpu::Features::SUBGROUP, wgpu::Features::SUBGROUP_BARRIER, wgpu::Features::SHADER_INT64] {
            if adapter.features().contains(f) {
                required |= f;
            }
        }
        // PAT_GPU_WITHHOLD=SUBGROUP,SHADER_INT64: the features named are
        // not requested, as on a device without them (a check of the
        // refusal on a device that has them)
        if let Ok(names) = std::env::var("PAT_GPU_WITHHOLD") {
            for name in names.split(',').map(|n| n.trim()).filter(|n| !n.is_empty()) {
                if let Some(f) = wgpu::Features::from_name(name) {
                    required.remove(f);
                }
            }
        }
        let (device, queue) = match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: required,
            // the adapter's own limits (a buffer binding of more than
            // wgpu's portable 128 MiB default: a dataset kept on the GPU)
            required_limits: adapter.limits(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
            experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
        })) {
            Ok(dq) => dq,
            Err(e) => {
                set_err(format!("device request failed: {}", e));
                return 0;
            }
        };
        device.on_uncaptured_error(std::sync::Arc::new(|e| {
            *UNCAPTURED.lock().unwrap() = Some(CString::new(format!("{}", e)).unwrap_or_default());
        }));
        let d = Box::new(GpuDevice { device, queue, adapter });
        Box::into_raw(d) as i64
    });
    match result {
        Ok(h) => h,
        Err(_) => {
            set_err("device creation panicked".to_string());
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn pat_gpu_device_free(h: i64) {
    if h != 0 {
        unsafe { drop(Box::from_raw(h as *mut GpuDevice)) };
    }
}

#[no_mangle]
pub extern "C" fn pat_gpu_device_info(h: i64, out: *mut c_char) -> i64 {
    let Some(d) = dev(h as Handle) else { return 0 };
    let info = d.adapter.get_info();
    let s = format!("{} ({:?})", info.name, info.backend);
    if !out.is_null() {
        let bytes = s.as_bytes();
        let n = bytes.len().min(1023);
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), out as *mut u8, n);
            *out.add(n) = 0;
        }
        n as i64
    } else {
        s.len() as i64
    }
}

#[no_mangle]
pub extern "C" fn pat_gpu_last_error() -> *const c_char {
    let guard = LAST_ERROR.lock().unwrap();
    match guard.as_ref() {
        Some(c) => c.as_ptr(),
        None => b"\0".as_ptr() as *const c_char,
    }
}

#[no_mangle]
pub extern "C" fn pat_gpu_buffer_new(h: i64, size: i64) -> i64 {
    let Some(d) = dev(h as Handle) else {
        set_err("bad device".to_string());
        return 0;
    };
    if size <= 0 {
        set_err("buffer size must be positive".to_string());
        return 0;
    }
    // a whole number of 4-byte words (a copy's offsets and sizes are), and
    // INDIRECT so that a kernel may write the workgroup counts of a later
    // dispatch into any buffer (GpuBatch.run_indirect)
    let buf = d.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (size as u64 + 3) / 4 * 4,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::INDIRECT,
        mapped_at_creation: false,
    });
    Box::into_raw(Box::new(buf)) as i64
}

#[no_mangle]
pub extern "C" fn pat_gpu_buffer_free(h: i64) {
    if h != 0 {
        FREED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        unsafe { drop(Box::from_raw(h as *mut wgpu::Buffer)) };
    }
}

#[no_mangle]
pub extern "C" fn pat_gpu_buffer_write(h: i64, buf: i64, data: *const c_void, size: i64) {
    let (Some(d), Some(b)) = (dev(h as Handle), unsafe { (buf as *mut wgpu::Buffer).as_ref() }) else { return };
    if data.is_null() || size <= 0 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) };
    d.queue.write_buffer(b, 0, bytes);
}

/// Read `size` bytes of a buffer from byte `offset` into `data`. The copy
/// to the readback buffer covers the whole 4-byte words holding them (a
/// copy's offset and size are multiples of 4), and the bytes asked for
/// are taken from it.
#[no_mangle]
pub extern "C" fn pat_gpu_buffer_read(h: i64, buf: i64, data: *mut c_void, offset: i64, size: i64) -> i64 {
    let (Some(d), Some(b)) = (dev(h as Handle), unsafe { (buf as *mut wgpu::Buffer).as_ref() }) else {
        set_err("bad buffer read arguments".to_string());
        return 0;
    };
    if data.is_null() || size <= 0 || offset < 0 || (offset + size) as u64 > b.size() {
        set_err("bad buffer read arguments (a range inside the buffer)".to_string());
        return 0;
    }
    let start = offset as u64 / 4 * 4;
    let end = ((offset + size) as u64 + 3) / 4 * 4;
    let skip = (offset as u64 - start) as usize;
    // a storage buffer cannot be mapped: copy to a readback buffer
    let readback = d.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: end - start,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = d.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_buffer_to_buffer(b, start, &readback, 0, end - start);
    d.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = d.device.poll(wgpu::PollType::wait_indefinitely());
    match rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            set_err(format!("buffer map failed: {}", e));
            return 0;
        }
        Err(_) => {
            set_err("buffer map callback lost".to_string());
            return 0;
        }
    }
    {
        let mapped = slice.get_mapped_range();
        unsafe {
            std::ptr::copy_nonoverlapping(mapped.as_ptr().add(skip), data as *mut u8, size as usize);
        }
    }
    readback.unmap();
    1
}

/// The cooperative-matrix types a WGSL source names, in naga's spelling
/// `coop_matRxC<elem, Role>`: rows, columns, element type, role.
fn coop_types(code: &str) -> Vec<(u32, u32, String, char)> {
    let mut out = Vec::new();
    let mut rest = code;
    while let Some(i) = rest.find("coop_mat") {
        rest = &rest[i + "coop_mat".len()..];
        let rows: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let after = &rest[rows.len()..];
        let Some(after) = after.strip_prefix('x') else { continue };
        let cols: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        let after = after[cols.len()..].trim_start();
        let Some(after) = after.strip_prefix('<') else { continue };
        let Some(end) = after.find('>') else { continue };
        let mut parts = after[..end].split(',').map(|p| p.trim());
        let (Some(elem), Some(role)) = (parts.next(), parts.next()) else { continue };
        let (Ok(r), Ok(c), Some(role)) = (rows.parse::<u32>(), cols.parse::<u32>(), role.chars().next()) else { continue };
        let t = (r, c, elem.to_string(), role);
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Why this device cannot run a kernel's cooperative matrices, when it
/// cannot: a matrix A is M x K and a matrix B K x N of the operands'
/// type, the accumulator C M x N of the result's, for one of the
/// (M, N, K, operands, result) the adapter reports.
fn coop_refusal(code: &str, adapter: &wgpu::Adapter) -> Option<String> {
    let types = coop_types(code);
    if types.is_empty() {
        return None;
    }
    let props = adapter.cooperative_matrix_properties();
    for (r, c, elem, role) in &types {
        let t = match elem.as_str() {
            "f32" => wgpu::CooperativeScalarType::F32,
            "f16" => wgpu::CooperativeScalarType::F16,
            "i32" => wgpu::CooperativeScalarType::I32,
            "u32" => wgpu::CooperativeScalarType::U32,
            // another spelling (an alias): wgpu's to judge
            _ => continue,
        };
        let has = props.iter().any(|p| match role {
            'A' => p.m_size == *r && p.k_size == *c && p.ab_type == t,
            'B' => p.k_size == *r && p.n_size == *c && p.ab_type == t,
            'C' => p.m_size == *r && p.n_size == *c && p.cr_type == t,
            _ => true,
        });
        if !has {
            let mut have: Vec<String> = props
                .iter()
                .map(|p| format!("{} x {} by {} x {} of {:?} into {:?}", p.m_size, p.k_size, p.k_size, p.n_size, p.ab_type, p.cr_type))
                .collect();
            have.dedup();
            return Some(format!(
                "this device has no cooperative matrix coop_mat{}x{}<{}, {}>: it multiplies {}",
                r,
                c,
                elem,
                role,
                if have.is_empty() { "none".to_string() } else { have.join(", ") }
            ));
        }
    }
    None
}

#[no_mangle]
pub extern "C" fn pat_gpu_shader_new(h: i64, wgsl: *const c_char) -> i64 {
    let (Some(d), Some(src)) = (dev(h as Handle), unsafe { wgsl.as_ref() }) else {
        set_err("bad shader arguments".to_string());
        return 0;
    };
    let code = unsafe { CStr::from_ptr(src) }.to_string_lossy().into_owned();
    // a cooperative matrix the device does not have is refused here: wgpu
    // checks that the device has cooperative matrices, not which ones, and
    // through Vulkan a kernel of another device's shape (Apple's 8 x 8
    // float32 on an NVIDIA card, which has 16 x 16 float16) compiles and
    // computes zeros
    if let Some(e) = coop_refusal(&code, &d.adapter) {
        set_err(e);
        return 0;
    }
    take_uncaptured();
    let scope = d.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = d.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(code.into()),
    });
    let _ = d.device.poll(wgpu::PollType::wait_indefinitely());
    let err = pollster::block_on(scope.pop()).map(|e| format!("WGSL validation error: {}", e)).or_else(take_uncaptured);
    if let Some(e) = err {
        set_err(e);
        return 0;
    }
    Box::into_raw(Box::new(module)) as i64
}

#[no_mangle]
pub extern "C" fn pat_gpu_shader_free(h: i64) {
    if h != 0 {
        unsafe { drop(Box::from_raw(h as *mut wgpu::ShaderModule)) };
    }
}

#[no_mangle]
pub extern "C" fn pat_gpu_pipeline_new(h: i64, module: i64, entry: *const c_char) -> i64 {
    let (Some(d), Some(m)) = (dev(h as Handle), unsafe { (module as *mut wgpu::ShaderModule).as_ref() }) else {
        set_err("bad pipeline arguments".to_string());
        return 0;
    };
    let entry = unsafe { CStr::from_ptr(entry) }.to_string_lossy().into_owned();
    take_uncaptured();
    let scope = d.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipe = d.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: m,
        entry_point: Some(entry.as_str()),
        // the kernels zero their workgroup memory themselves, every
        // invocation a share (pat's WGSL emitter); wgpu's zeroing runs on
        // one invocation per workgroup
        compilation_options: wgpu::PipelineCompilationOptions {
            zero_initialize_workgroup_memory: false,
            ..Default::default()
        },
        cache: None,
    });
    let _ = d.device.poll(wgpu::PollType::wait_indefinitely());
    let err = pollster::block_on(scope.pop()).map(|e| format!("pipeline error: {}", e)).or_else(take_uncaptured);
    if let Some(e) = err {
        set_err(e);
        return 0;
    }
    Box::into_raw(Box::new(pipe)) as i64
}

#[no_mangle]
pub extern "C" fn pat_gpu_pipeline_free(h: i64) {
    if h != 0 {
        FREED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        unsafe { drop(Box::from_raw(h as *mut wgpu::ComputePipeline)) };
    }
}

#[no_mangle]
pub extern "C" fn pat_gpu_dispatch(
    h: i64,
    pipe: i64,
    nbufs: i64,
    bufs: *const i64,
    x: i64,
    y: i64,
    z: i64,
) -> i64 {
    let (Some(d), Some(p)) = (dev(h as Handle), unsafe { (pipe as *mut wgpu::ComputePipeline).as_ref() }) else {
        set_err("bad dispatch arguments".to_string());
        return 0;
    };
    if nbufs <= 0 || bufs.is_null() || x <= 0 || y <= 0 || z <= 0 {
        set_err("bad dispatch arguments".to_string());
        return 0;
    }
    let handles = unsafe { std::slice::from_raw_parts(bufs, nbufs as usize) };
    let buffers: Vec<&wgpu::Buffer> = handles
        .iter()
        .map(|&b| unsafe { &*(b as *mut wgpu::Buffer) })
        .collect();
    let layout = p.get_bind_group_layout(0);
    let entries: Vec<wgpu::BindGroupEntry> = buffers
        .iter()
        .enumerate()
        .map(|(i, b)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: b.as_entire_binding(),
        })
        .collect();
    let bindgroup = d.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &entries,
    });
    let scope = d.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut encoder = d.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: None });
        pass.set_pipeline(p);
        pass.set_bind_group(0, &bindgroup, &[]);
        pass.dispatch_workgroups(x as u32, y as u32, z as u32);
    }
    d.queue.submit([encoder.finish()]);
    let _ = d.device.poll(wgpu::PollType::wait_indefinitely());
    let err = pollster::block_on(scope.pop()).map(|e| format!("dispatch failed: {}", e)).or_else(take_uncaptured);
    if let Some(e) = err {
        set_err(e);
        return 0;
    }
    1
}

#[no_mangle]
pub extern "C" fn pat_gpu_width(kind: i64) -> i64 {
    match (kind as u8) as char {
        '1' | 'B' => 1,
        '2' | 'H' | 'e' | 'g' => 2,
        '4' | 'I' | 'F' => 4,
        _ => 8,
    }
}

// ----- batches: dispatches and copies recorded, submitted once -----

/// A count of the buffers and pipelines freed: a batch's cached bind
/// groups name buffers and pipelines by address, and an address freed may
/// come back for another (the cache is dropped when the count moves).
static FREED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A recorded command.
enum Op {
    Dispatch { pipe: wgpu::ComputePipeline, group: wgpu::BindGroup, x: u32, y: u32, z: u32 },
    /// the workgroup counts read from a buffer at a byte offset (three
    /// u32: x, y, z) when the dispatch runs
    DispatchIndirect { pipe: wgpu::ComputePipeline, group: wgpu::BindGroup, args: wgpu::Buffer, offset: u64 },
    Copy { src: wgpu::Buffer, src_off: u64, dst: wgpu::Buffer, dst_off: u64, size: u64 },
}

/// A command batch: the commands recorded since the last submit, encoded
/// at submit (consecutive dispatches in one compute pass); the parameter
/// words of its dispatches in ring buffers reused batch after batch (a
/// dispatch's words written at its slot, ahead of the commands); and the
/// bind groups made so far, by pipeline, buffers and parameter slot (a
/// training step binds the same pooled buffers in the same order every
/// time).
struct Batch {
    ops: Vec<Op>,
    rings: Vec<wgpu::Buffer>,
    ring: usize,
    off: u64,
    align: u64,
    groups: std::collections::HashMap<Vec<u64>, wgpu::BindGroup>,
    freed: u64,
    // the rings' parameter words of this batch, uploaded once per ring
    // when the batch is queued (a write per dispatch would make a staging
    // buffer each)
    staged: Vec<Vec<u8>>,
}

/// The size of a parameter ring buffer.
const RING: u64 = 1 << 20;

#[no_mangle]
pub extern "C" fn pat_gpu_batch_new(h: i64) -> i64 {
    let Some(d) = dev(h as Handle) else {
        set_err("bad device".to_string());
        return 0;
    };
    let align = (d.device.limits().min_storage_buffer_offset_alignment as u64).max(16);
    Box::into_raw(Box::new(Batch {
        ops: Vec::new(),
        rings: Vec::new(),
        ring: 0,
        off: 0,
        align,
        groups: std::collections::HashMap::new(),
        freed: FREED.load(std::sync::atomic::Ordering::Relaxed),
        staged: Vec::new(),
    })) as i64
}

#[no_mangle]
pub extern "C" fn pat_gpu_batch_free(b: i64) {
    if b != 0 {
        unsafe { drop(Box::from_raw(b as *mut Batch)) };
    }
}

/// Record a dispatch: the buffers bound 0..n-1, then (when nparams > 0)
/// the parameter words as one more storage buffer at binding n. A bad
/// binding is reported at the batch's submit.
#[no_mangle]
pub extern "C" fn pat_gpu_batch_dispatch(
    h: i64,
    b: i64,
    pipe: i64,
    nbufs: i64,
    bufs: *const i64,
    params: *const u32,
    nparams: i64,
    x: i64,
    y: i64,
    z: i64,
) -> i64 {
    if x <= 0 || y <= 0 || z <= 0 {
        set_err("bad batch dispatch arguments".to_string());
        return 0;
    }
    record_dispatch(h, b, pipe, nbufs, bufs, params, nparams, Grid::Direct(x as u32, y as u32, z as u32))
}

/// Record a dispatch whose workgroup counts are three u32 (x, y, z) of
/// buffer `args` at byte `offset` (a multiple of 4), read when the
/// dispatch runs: a kernel earlier in the batch, or in an earlier one,
/// may have written them. Counts of 0 run no workgroup.
#[no_mangle]
pub extern "C" fn pat_gpu_batch_dispatch_indirect(
    h: i64,
    b: i64,
    pipe: i64,
    nbufs: i64,
    bufs: *const i64,
    params: *const u32,
    nparams: i64,
    args: i64,
    offset: i64,
) -> i64 {
    let Some(a) = (unsafe { (args as *mut wgpu::Buffer).as_ref() }) else {
        set_err("bad indirect dispatch arguments".to_string());
        return 0;
    };
    if offset < 0 || offset % 4 != 0 || offset as u64 + 12 > a.size() {
        set_err("bad indirect dispatch arguments (three u32 inside the buffer, at an offset that is a multiple of 4)".to_string());
        return 0;
    }
    record_dispatch(h, b, pipe, nbufs, bufs, params, nparams, Grid::Indirect(a.clone(), offset as u64))
}

/// A dispatch's workgroup counts: given, or read from a buffer.
enum Grid {
    Direct(u32, u32, u32),
    Indirect(wgpu::Buffer, u64),
}

#[allow(clippy::too_many_arguments)]
fn record_dispatch(h: i64, b: i64, pipe: i64, nbufs: i64, bufs: *const i64, params: *const u32, nparams: i64, grid: Grid) -> i64 {
    let (Some(d), Some(p), Some(batch)) = (
        dev(h as Handle),
        unsafe { (pipe as *mut wgpu::ComputePipeline).as_ref() },
        unsafe { (b as *mut Batch).as_mut() },
    ) else {
        set_err("bad batch dispatch arguments".to_string());
        return 0;
    };
    if nbufs < 0 || (nbufs > 0 && bufs.is_null()) || nparams < 0 || nparams as u64 * 4 > RING {
        set_err("bad batch dispatch arguments".to_string());
        return 0;
    }
    let freed = FREED.load(std::sync::atomic::Ordering::Relaxed);
    if freed != batch.freed {
        batch.groups.clear();
        batch.freed = freed;
    }
    let handles = if nbufs > 0 { unsafe { std::slice::from_raw_parts(bufs, nbufs as usize) } } else { &[] };
    // the parameter words at the next slot of the ring
    let mut slot = (0usize, 0u64, 0u64);
    if nparams > 0 {
        let words = unsafe { std::slice::from_raw_parts(params, nparams as usize) };
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let size = bytes.len() as u64;
        if batch.off + size > RING {
            batch.ring += 1;
            batch.off = 0;
        }
        while batch.rings.len() <= batch.ring {
            batch.rings.push(d.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: RING,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        while batch.staged.len() <= batch.ring {
            batch.staged.push(Vec::new());
        }
        let st = &mut batch.staged[batch.ring];
        let at = batch.off as usize;
        if st.len() < at + bytes.len() {
            st.resize(at + bytes.len(), 0);
        }
        st[at..at + bytes.len()].copy_from_slice(&bytes);
        slot = (batch.ring, batch.off, size);
        batch.off = (batch.off + size + batch.align - 1) / batch.align * batch.align;
    }
    let mut key: Vec<u64> = vec![pipe as u64];
    key.extend(handles.iter().map(|&h| h as u64));
    key.extend([nparams as u64, slot.0 as u64, slot.1, slot.2]);
    if batch.groups.len() > 4096 {
        batch.groups.clear();
    }
    let group = match batch.groups.get(&key) {
        Some(g) => g.clone(),
        None => {
            let mut entries: Vec<wgpu::BindGroupEntry> = handles
                .iter()
                .enumerate()
                .map(|(i, &h)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: unsafe { &*(h as *mut wgpu::Buffer) }.as_entire_binding(),
                })
                .collect();
            if nparams > 0 {
                entries.push(wgpu::BindGroupEntry {
                    binding: nbufs as u32,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &batch.rings[slot.0],
                        offset: slot.1,
                        size: std::num::NonZeroU64::new(slot.2),
                    }),
                });
            }
            let layout = p.get_bind_group_layout(0);
            let g = d.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout, entries: &entries });
            batch.groups.insert(key, g.clone());
            g
        }
    };
    batch.ops.push(match grid {
        Grid::Direct(x, y, z) => Op::Dispatch { pipe: p.clone(), group, x, y, z },
        Grid::Indirect(args, offset) => Op::DispatchIndirect { pipe: p.clone(), group, args, offset },
    });
    1
}

/// Record a copy of size bytes between buffers (offsets in bytes,
/// multiples of 4).
#[no_mangle]
pub extern "C" fn pat_gpu_batch_copy(b: i64, src: i64, src_off: i64, dst: i64, dst_off: i64, size: i64) -> i64 {
    let (Some(batch), Some(s), Some(t)) = (
        unsafe { (b as *mut Batch).as_mut() },
        unsafe { (src as *mut wgpu::Buffer).as_ref() },
        unsafe { (dst as *mut wgpu::Buffer).as_ref() },
    ) else {
        set_err("bad batch copy arguments".to_string());
        return 0;
    };
    if size <= 0 || src_off < 0 || dst_off < 0 || size % 4 != 0 || src_off % 4 != 0 || dst_off % 4 != 0 {
        set_err("bad batch copy arguments (offsets and size: multiples of 4)".to_string());
        return 0;
    }
    batch.ops.push(Op::Copy { src: s.clone(), src_off: src_off as u64, dst: t.clone(), dst_off: dst_off as u64, size: size as u64 });
    1
}

/// Encode a batch's commands (consecutive dispatches in one compute pass)
/// and queue them; the batch then records anew, its ring slots from the
/// start.
fn queue_batch(d: &GpuDevice, batch: &mut Batch) {
    for (r, st) in batch.staged.iter_mut().enumerate() {
        if !st.is_empty() {
            d.queue.write_buffer(&batch.rings[r], 0, st);
            st.clear();
        }
    }
    let mut encoder = d.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    let ops = std::mem::take(&mut batch.ops);
    let mut i = 0;
    while i < ops.len() {
        match &ops[i] {
            Op::Copy { src, src_off, dst, dst_off, size } => {
                encoder.copy_buffer_to_buffer(src, *src_off, dst, *dst_off, *size);
                i += 1;
            }
            Op::Dispatch { .. } | Op::DispatchIndirect { .. } => {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: None });
                loop {
                    match ops.get(i) {
                        Some(Op::Dispatch { pipe, group, x, y, z }) => {
                            pass.set_pipeline(pipe);
                            pass.set_bind_group(0, group, &[]);
                            pass.dispatch_workgroups(*x, *y, *z);
                        }
                        Some(Op::DispatchIndirect { pipe, group, args, offset }) => {
                            pass.set_pipeline(pipe);
                            pass.set_bind_group(0, group, &[]);
                            pass.dispatch_workgroups_indirect(args, *offset);
                        }
                        _ => break,
                    }
                    i += 1;
                }
            }
        }
    }
    d.queue.submit([encoder.finish()]);
    batch.ring = 0;
    batch.off = 0;
}

/// Submit the batch's commands and wait for them; the batch then
/// records anew.
#[no_mangle]
pub extern "C" fn pat_gpu_batch_submit(h: i64, b: i64) -> i64 {
    let (Some(d), Some(batch)) = (dev(h as Handle), unsafe { (b as *mut Batch).as_mut() }) else {
        set_err("bad batch submit arguments".to_string());
        return 0;
    };
    let scope = d.device.push_error_scope(wgpu::ErrorFilter::Validation);
    queue_batch(d, batch);
    let _ = d.device.poll(wgpu::PollType::wait_indefinitely());
    let err = pollster::block_on(scope.pop()).map(|e| format!("batch failed: {}", e)).or_else(take_uncaptured);
    if let Some(e) = err {
        set_err(e);
        return 0;
    }
    1
}

/// Queue the batch's commands without waiting for them (the queue runs
/// them in order: a later submit, or a buffer read, waits for them); the
/// batch then records anew. A command's error surfaces at the next
/// submit or read.
#[no_mangle]
pub extern "C" fn pat_gpu_batch_commit(h: i64, b: i64) -> i64 {
    let (Some(d), Some(batch)) = (dev(h as Handle), unsafe { (b as *mut Batch).as_mut() }) else {
        set_err("bad batch commit arguments".to_string());
        return 0;
    };
    queue_batch(d, batch);
    if let Some(e) = take_uncaptured() {
        set_err(e);
        return 0;
    }
    1
}

/// Write bytes into a buffer at a byte offset (a multiple of 4).
#[no_mangle]
pub extern "C" fn pat_gpu_buffer_write_at(h: i64, buf: i64, offset: i64, data: *const c_void, size: i64) -> i64 {
    let (Some(d), Some(b)) = (dev(h as Handle), unsafe { (buf as *mut wgpu::Buffer).as_ref() }) else {
        set_err("bad buffer write arguments".to_string());
        return 0;
    };
    if data.is_null() || size <= 0 || offset < 0 || offset % 4 != 0 || size % 4 != 0 || (offset + size) as u64 > b.size() {
        set_err("bad buffer write arguments (in bounds, multiples of 4)".to_string());
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) };
    d.queue.write_buffer(b, offset as u64, bytes);
    1
}
