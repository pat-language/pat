//! The std.parquet shim: read a parquet file as an `ArrowArrayStream`
//! (the Arrow C Data Interface) of its record batches, so the C runtime
//! can drive get_schema/get_next/release without any arrow type crossing
//! the boundary. Errors come back as a nonzero return plus
//! `pat_parquet_last_error`.

use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::File;
use std::sync::{Arc, Mutex, OnceLock};

use arrow::array::{
    ArrayRef, BooleanArray, Float64Array, Int64Array, LargeStringArray, RecordBatch,
    RecordBatchReader,
};
use arrow::buffer::{Buffer, OffsetBuffer, ScalarBuffer};
use arrow::datatypes::{Field, Schema};
use arrow::ffi_stream::FFI_ArrowArrayStream;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::arrow_writer::ArrowWriter;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;

static LAST_ERROR: OnceLock<Mutex<Option<CString>>> = OnceLock::new();

fn err_slot() -> &'static Mutex<Option<CString>> {
    LAST_ERROR.get_or_init(|| Mutex::new(None))
}

fn set_err(e: impl std::fmt::Display) {
    let msg = format!("{}", e);
    *err_slot().lock().unwrap() = CString::new(msg).ok();
}

/// The last error's message (empty when none).
#[no_mangle]
pub extern "C" fn pat_parquet_last_error() -> *const c_char {
    match err_slot().lock().unwrap().as_ref() {
        Some(c) => c.as_ptr(),
        None => b"\0".as_ptr() as *const c_char,
    }
}

/// Open a parquet file as an ArrowArrayStream of its record batches
/// (batch size 64k). On success returns 0, writes the stream pointer to
/// `out` and the file's total row count to `rows_out` (NULL allowed);
/// the caller owns the stream and must call its release callback.
/// On failure returns -1 and sets the last error.
#[no_mangle]
pub extern "C" fn pat_parquet_open(
    path: *const c_char,
    out: *mut *mut c_void,
    rows_out: *mut i64,
) -> i64 {
    if path.is_null() || out.is_null() {
        set_err("pat_parquet_open: null argument");
        return -1;
    }
    let p = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    let file = match File::open(&p) {
        Ok(f) => f,
        Err(e) => {
            set_err(format!("{}: {}", p, e));
            return -1;
        }
    };
    let builder = match ParquetRecordBatchReaderBuilder::try_new(file) {
        Ok(b) => b.with_batch_size(1 << 20),
        Err(e) => {
            set_err(e);
            return -1;
        }
    };
    let meta = builder.metadata().clone();
    let rows = meta.file_metadata().num_rows();
    let schema = builder.schema().clone();
    let ngroups = meta.num_row_groups();
    // decode the row groups on worker threads (each with its own file
    // handle), then stream the batches in row-group order
    let workers = ngroups.min(12).max(1);
    let per = (ngroups + workers - 1) / workers;
    let mut handles = Vec::new();
    for w in 0..workers {
        let lo = w * per;
        if lo >= ngroups {
            break;
        }
        let hi = ((w + 1) * per).min(ngroups);
        let groups: Vec<usize> = (lo..hi).collect();
        let path2 = p.clone();
        handles.push(std::thread::spawn(move || -> Result<Vec<arrow::array::RecordBatch>, String> {
            let f = File::open(&path2).map_err(|e| format!("{}: {}", path2, e))?;
            let b = ParquetRecordBatchReaderBuilder::try_new(f)
                .map_err(|e| format!("{}", e))?
                .with_batch_size(1 << 20)
                .with_row_groups(groups);
            let r = b.build().map_err(|e| format!("{}", e))?;
            r.collect::<Result<Vec<_>, _>>().map_err(|e| format!("{}", e))
        }));
    }
    let mut batches: Vec<arrow::array::RecordBatch> = Vec::new();
    for h in handles {
        match h.join() {
            Ok(Ok(bs)) => batches.extend(bs),
            Ok(Err(e)) => {
                set_err(e);
                return -1;
            }
            Err(_) => {
                set_err("a parquet decode worker panicked");
                return -1;
            }
        }
    }
    let reader = arrow::array::RecordBatchIterator::new(
        batches.into_iter().map(Ok),
        schema,
    );
    let stream = FFI_ArrowArrayStream::new(Box::new(reader) as Box<dyn RecordBatchReader + Send>);
    unsafe {
        *out = Box::into_raw(Box::new(stream)) as *mut c_void;
        if !rows_out.is_null() {
            *rows_out = rows;
        }
    }
    0
}

/// One column's descriptor for `pat_shim_parquet_write`, built by the C
/// runtime from a pat column (the buffers point into pat list memory or
/// into a temporary; they only need to live for the call).
#[repr(C)]
pub struct PatParquetCol {
    pub name: *const c_char,
    pub fmt: c_char,
    pub len: i64,
    pub values: *const c_void,  // 'l'/'g': the values; 'b': the bitmap; 'U': the string data
    pub offsets: *const c_void, // 'U': the i64 offsets (len + 1)
    pub data_len: i64,          // 'U': the string data's byte length
}

/// Write the columns as a parquet file (snappy, row groups of
/// `row_group` rows). Returns 0 on success, -1 on failure (the last
/// error says why). The values are copied into arrow buffers, so the
/// caller's memory only needs to live for the call.
#[no_mangle]
pub extern "C" fn pat_shim_parquet_write(
    path: *const c_char,
    descsp: i64,
    ncols: i64,
    row_group: i64,
) -> i64 {
    if path.is_null() || descsp == 0 || ncols <= 0 {
        set_err("pat_shim_parquet_write: bad argument");
        return -1;
    }
    let p = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    let cs = unsafe { std::slice::from_raw_parts(descsp as *const PatParquetCol, ncols as usize) };
    let mut fields: Vec<Field> = Vec::with_capacity(cs.len());
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(cs.len());
    for c in cs {
        if c.name.is_null() {
            set_err("pat_shim_parquet_write: null column name");
            return -1;
        }
        let name = unsafe { CStr::from_ptr(c.name) }.to_string_lossy().into_owned();
        let len = if c.len > 0 { c.len as usize } else { 0 };
        let arr: ArrayRef = match c.fmt as u8 as char {
            'l' => {
                let v: Vec<i64> = if len == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(c.values as *const i64, len) }.to_vec()
                };
                Arc::new(Int64Array::from(v))
            }
            'g' => {
                let v: Vec<f64> = if len == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(c.values as *const f64, len) }.to_vec()
                };
                Arc::new(Float64Array::from(v))
            }
            'U' => {
                let offs: Vec<i64> = if len == 0 {
                    vec![0]
                } else {
                    unsafe { std::slice::from_raw_parts(c.offsets as *const i64, len + 1) }.to_vec()
                };
                let data: Vec<u8> = if c.data_len <= 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(c.values as *const u8, c.data_len as usize) }.to_vec()
                };
                Arc::new(LargeStringArray::new(
                    OffsetBuffer::new(ScalarBuffer::from(offs)),
                    Buffer::from(data),
                    None,
                ))
            }
            'b' => {
                let nbytes = (len + 7) / 8;
                let bytes: Vec<u8> = if nbytes == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(c.values as *const u8, nbytes) }.to_vec()
                };
                let bits: Vec<bool> =
                    (0..len).map(|i| (bytes[i >> 3] >> (i & 7)) & 1 == 1).collect();
                Arc::new(BooleanArray::from(bits))
            }
            other => {
                set_err(format!("pat_shim_parquet_write: unsupported format '{}'", other));
                return -1;
            }
        };
        fields.push(Field::new(name, arr.data_type().clone(), false));
        arrays.push(arr);
    }
    let schema = Arc::new(Schema::new(fields));
    let batch = match RecordBatch::try_new(schema.clone(), arrays) {
        Ok(b) => b,
        Err(e) => {
            set_err(e);
            return -1;
        }
    };
    let file = match File::create(&p) {
        Ok(f) => f,
        Err(e) => {
            set_err(format!("{}: {}", p, e));
            return -1;
        }
    };
    let props = WriterProperties::builder()
        .set_compression(Compression::SNAPPY)
        .build();
    let mut writer = match ArrowWriter::try_new(file, schema, Some(props)) {
        Ok(w) => w,
        Err(e) => {
            set_err(e);
            return -1;
        }
    };
    let rg = if row_group > 0 {
        row_group as usize
    } else {
        batch.num_rows().max(1)
    };
    let mut lo = 0;
    while lo < batch.num_rows() {
        let hi = (lo + rg).min(batch.num_rows());
        if let Err(e) = writer.write(&batch.slice(lo, hi - lo)) {
            set_err(e);
            return -1;
        }
        lo = hi;
    }
    if let Err(e) = writer.close() {
        set_err(e);
        return -1;
    }
    0
}
