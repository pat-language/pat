//! Expression evaluation, calls, and operators for the pat interpreter.

use super::builtins::*;
use super::*;

impl Interp {
    pub(crate) fn eval_attr(&mut self, v: Value, name: &str) -> InterpResult<Value> {
        // std.sync deref: an Arc/Rc box or a lock guard sees the inner
        // value's fields and methods
        if !is_sync_method(&v, name) {
            if let Some(inner) = sync_deref(&v) {
                return self.eval_attr(inner, name);
            }
        }
        match &v {
            Value::Class(s) => {
                if let Some(f) = s.fields.borrow().get(name) {
                    return Ok(f.clone());
                }
                // fall through to method resolution
            }
            Value::Module(m) => {
                return m
                    .get(name)
                    .cloned()
                    .ok_or_else(|| Signal::Panic(exception("AttributeError", &format!("module has no name `{}`", name))));
            }
            _ => {}
        }
        match self.resolve_method(&v, name) {
            Some(kind) => Ok(Value::BoundMethod(Rc::new(BoundMethodVal { receiver: v, kind }))),
            None => Err(Signal::Panic(exception(
                "AttributeError",
                &format!("`{}` has no attribute or method `{}`", type_name(&v), name),
            ))),
        }
    }

    /// The bound `next` of an iterator (a class's or an enum's `next`
    /// method, a file's): what `for` calls once a pass. None for any other
    /// iterable.
    pub(crate) fn iterator_next(&self, v: &Value) -> Option<Value> {
        if !matches!(v, Value::Class(_) | Value::Enum(_) | Value::Native(_)) {
            return None;
        }
        self.resolve_method(v, "next").map(|kind| Value::BoundMethod(Rc::new(BoundMethodVal { receiver: v.clone(), kind })))
    }

    pub(crate) fn resolve_method(&self, receiver: &Value, name: &str) -> Option<BoundKind> {
        // every Clone value has `clone`: a deep copy (a user `clone`
        // method is found first; an Arc's `clone` is a new handle)
        self.resolve_method_of(receiver, name).or_else(|| match name {
            "clone" => Some(BoundKind::Native(m_clone)),
            _ => None,
        })
    }

    pub(crate) fn resolve_method_of(&self, receiver: &Value, name: &str) -> Option<BoundKind> {
        let native = |m: NativeMethod| Some(BoundKind::Native(m));
        match receiver {
            Value::List(_) => match name {
                "append" => native(m_list_append),
                "extend" => native(m_list_extend),
                "get" => native(m_list_get),
                "pop" => native(m_list_pop),
                "insert" => native(m_list_insert),
                "reserve" => native(m_list_reserve),
                "clear" => native(m_list_clear),
                "swap" => native(m_list_swap),
                "sort" => native(m_list_sort),
                "__sort_desc" => native(m_list_sort_desc),
                "__order" => native(m_list_order),
                "__permute" => native(m_list_permute),
                "contains" => native(m_list_contains),
                "len" => native(m_list_len),
                "map" => native(m_list_map),
                "filter" => native(m_list_filter),
                "fold" => native(m_list_fold),
                _ => None,
            },
            Value::Dict(_) => match name {
                "set" => native(m_dict_set),
                "get" => native(m_dict_get),
                "contains" => native(m_dict_contains),
                "keys" => native(m_dict_keys),
                "values" => native(m_dict_values),
                "items" => native(m_dict_items),
                "len" => native(m_dict_len),
                "remove" => native(m_dict_remove),
                "clear" => native(m_dict_clear),
                _ => None,
            },
            Value::Set(_) => match name {
                "add" => native(m_set_add),
                "contains" => native(m_set_contains),
                "len" => native(m_set_len),
                "remove" => native(m_set_remove),
                "clear" => native(m_set_clear),
                _ => None,
            },
            Value::Str(_) => match name {
                "len" => native(m_str_len),
                "split" => native(m_str_split),
                "join" => native(m_str_join),
                "contains" => native(m_str_contains),
                "starts_with" => native(m_str_starts_with),
                "ends_with" => native(m_str_ends_with),
                "trim" => native(m_str_trim),
                "trim_start" => native(m_str_trim_start),
                "trim_end" => native(m_str_trim_end),
                "parse_float" => native(m_str_parse_float),
                "parse_int" => native(m_str_parse_int),
                "reversed" => native(m_str_reversed),
                "slice" => native(m_str_slice),
                "byte_len" => native(m_str_byte_len),
                "byte" => native(m_str_byte),
                "find" => native(m_str_find),
                "find_from" => native(m_str_find_from),
                "byte_slice" => native(m_str_byte_slice),
                "text_ptr" => native(m_str_text_ptr),
                "lower" => native(m_str_lower),
                "upper" => native(m_str_upper),
                "replace" => native(m_str_replace),
                "isdigit" | "isdecimal" | "isnumeric" => native(m_str_isdigit),
                "isalpha" => native(m_str_isalpha),
                "isalnum" => native(m_str_isalnum),
                "isspace" => native(m_str_isspace),
                "isupper" => native(m_str_isupper),
                "islower" => native(m_str_islower),
                _ => None,
            },
            Value::Char(_) => match name {
                "isdigit" | "isdecimal" | "isnumeric" => native(m_str_isdigit),
                "isalpha" => native(m_str_isalpha),
                "isalnum" => native(m_str_isalnum),
                "isspace" => native(m_str_isspace),
                "isupper" => native(m_str_isupper),
                "islower" => native(m_str_islower),
                _ => None,
            },
            Value::Enum(e) => match e.enum_name.as_str() {
                "Option" => match name {
                    "is_some" => native(m_option_is_some),
                    "is_none" => native(m_option_is_none),
                    "unwrap" => native(m_option_unwrap),
                    "expect" => native(m_option_expect),
                    "unwrap_or" => native(m_option_unwrap_or),
                    "map" => native(m_option_map),
                    "and_then" => native(m_option_and_then),
                    "or_else" => native(m_option_or_else),
                    _ => None,
                },
                "Result" => match name {
                    "is_ok" => native(m_result_is_ok),
                    "is_err" => native(m_result_is_err),
                    "unwrap" => native(m_result_unwrap),
                    "expect" => native(m_result_expect),
                    "unwrap_or" => native(m_result_unwrap_or),
                    "map" => native(m_result_map),
                    "map_err" => native(m_result_map_err),
                    "and_then" => native(m_result_and_then),
                    _ => None,
                },
                // user methods on enums (inherent, then trait impls)
                _ => {
                    let tn = e.enum_name.clone();
                    // methods of enums defined in lowered MIR
                    if let Some(f) = self.mir_inherent.get(&tn).and_then(|ms| ms.get(name)) {
                        return Some(BoundKind::MirFunc(f.clone()));
                    }
                    for ((_, t), ms) in &self.mir_trait_impls {
                        if *t == tn {
                            if let Some(f) = ms.get(name) {
                                return Some(BoundKind::MirFunc(f.clone()));
                            }
                        }
                    }
                    None
                }
            },
            Value::Exception(_) => {
                if name == "message" {
                    native(m_exception_message)
                } else {
                    None
                }
            }
            // explicit wrapping arithmetic (the operators panic on overflow)
            Value::Int(_) | Value::IntN(..) if name.starts_with("wrapping_") => match name {
                "wrapping_add" => native(m_wrapping_add),
                "wrapping_sub" => native(m_wrapping_sub),
                "wrapping_mul" => native(m_wrapping_mul),
                "wrapping_neg" => native(m_wrapping_neg),
                _ => None,
            },
            // the value channel: None where the operator would panic
            Value::Int(_) | Value::IntN(..) if name.starts_with("checked_") => match name {
                "checked_add" => native(m_checked_add),
                "checked_sub" => native(m_checked_sub),
                "checked_mul" => native(m_checked_mul),
                "checked_div" => native(m_checked_div),
                "checked_mod" => native(m_checked_mod),
                _ => None,
            },
            Value::Int(_) | Value::IntN(..) if name == "rem" => native(m_rem),
            Value::Int(_) | Value::IntN(..) if name == "count_ones" => native(m_count_ones),
            Value::Int(_) | Value::IntN(..) if name == "trailing_zeros" => native(m_trailing_zeros),
            Value::Int(_) | Value::IntN(..) if name == "leading_zeros" => native(m_leading_zeros),
            Value::Int(_) | Value::IntN(..) if name == "rotate_left" => native(m_rotate_left),
            Value::Int(_) | Value::IntN(..) if name == "rotate_right" => native(m_rotate_right),
            Value::Int(_) | Value::IntN(..) if name == "mul_high" => native(m_mul_high),
            Value::Float(_) | Value::FloatN(..) if name == "to_bits" => native(m_float_to_bits),
            Value::Array(_) => super::array::method(name).map(BoundKind::Native),
            Value::Simd(_) => match name {
                "sum" => native(m_simd_sum),
                "min" => native(m_simd_min),
                "max" => native(m_simd_max),
                "maximum" => native(m_simd_maximum),
                "minimum" => native(m_simd_minimum),
                "saturating_add" => native(m_simd_saturating_add),
                "saturating_sub" => native(m_simd_saturating_sub),
                "shift_lanes" => native(m_simd_shift_lanes),
                "rotate_left" => native(m_simd_rotate_left),
                "rotate_right" => native(m_simd_rotate_right),
                _ => None,
            },
            Value::MirFuture(_) if name == "detach" => native(m_task_detach),
            Value::Task(_) => match name {
                "join" => native(m_task_join),
                "detach" => native(m_task_detach),
                _ => None,
            },
            Value::Ptr(_) => match name {
                "is_null" => native(m_ptr_is_null),
                "resize" => native(m_ptr_resize),
                "free" => native(m_ptr_free),
                "offset" => native(m_ptr_offset),
                "prefetch" => native(m_ptr_prefetch),
                "addr" => native(m_ptr_addr),
                "take" => native(m_ptr_take),
                "meta" => native(m_ptr_meta),
                "data" => native(m_ptr_data),
                "set_data" => native(m_ptr_set_data),
                "to_str" => native(m_ptr_to_str),
                "to_bytes" => native(m_ptr_to_bytes),
                "parse_float" => native(m_ptr_parse_float),
                _ => None,
            },
            Value::Native(n) => match n.as_ref() {
                NativeVal::Gen(_) => match name {
                    "next" => native(super::gen::m_gen_next),
                    "throw" => native(super::gen::m_gen_throw),
                    "close" => native(super::gen::m_gen_close),
                    _ => None,
                },
                NativeVal::File(_) => match name {
                    "read_line" => native(m_file_read_line),
                    "next" => native(m_file_next),
                    "__next_raw" => native(m_file_next_raw),
                    "read" => native(m_file_read),
                    "lines" => native(m_file_lines),
                    "write" => native(m_file_write),
                    "close" => native(m_file_close),
                    "fileno" => native(m_file_fileno),
                    _ => None,
                },
                NativeVal::Arc(_) => match name {
                    "clone" => native(m_arc_clone),
                    _ => None,
                },
                NativeVal::Lock(_, false) => match name {
                    "lock" => native(m_lock_lock),
                    _ => None,
                },
                NativeVal::Lock(_, true) => match name {
                    "read" => native(m_lock_read),
                    "write" => native(m_lock_write),
                    _ => None,
                },
                NativeVal::Guard(..) => match name {
                    "get" => native(m_guard_get),
                    "set" => native(m_guard_set),
                    _ => None,
                },
                NativeVal::Chan(_) => match name {
                    "send" => native(super::sched::m_chan_send),
                    "recv" => native(super::sched::m_chan_recv),
                    "try_recv" => native(super::sched::m_chan_try_recv),
                    "close" => native(super::sched::m_chan_close),
                    "len" => native(super::sched::m_chan_len),
                    "clone" => native(super::sched::m_share),
                    _ => None,
                },
                NativeVal::Atomic(_) => match name {
                    "load" => native(super::sched::m_atomic_load),
                    "store" => native(super::sched::m_atomic_store),
                    "add" => native(super::sched::m_atomic_add),
                    "compare_exchange" => native(super::sched::m_atomic_compare_exchange),
                    "clone" => native(super::sched::m_share),
                    _ => None,
                },
                NativeVal::Future(_) if name == "detach" => native(m_task_detach),
                NativeVal::Future(_) => None,
                NativeVal::Regex(_) => super::sci::regex_method(name).map(BoundKind::Native),
                NativeVal::Gz(_) => super::sci::gz_method(name).map(BoundKind::Native),
                NativeVal::Socket(s, _) => {
                    // the methods of the socket's kind only
                    let ok = if s.borrow().is_listener() {
                        matches!(name, "accept" | "port" | "close")
                    } else {
                        matches!(name, "read" | "write" | "read_bytes" | "write_bytes" | "set_timeout" | "peer_uid" | "peer_addr" | "local_addr" | "close")
                    };
                    if ok { super::aio::m_sock(name).map(BoundKind::Native) } else { None }
                }
            },
            Value::Class(s) => {
                let tn = s.def.name.clone();
                // methods of classes defined in lowered MIR
                if let Some(f) = self.mir_inherent.get(&tn).and_then(|ms| ms.get(name)) {
                    return Some(BoundKind::MirFunc(f.clone()));
                }
                for ((_, t), ms) in &self.mir_trait_impls {
                    if *t == tn {
                        if let Some(f) = ms.get(name) {
                            return Some(BoundKind::MirFunc(f.clone()));
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn index_get(&mut self, v: Value, i: Value) -> InterpResult<Value> {
        // `T[args]` on a type is a generic instantiation (args ignored: dynamic)
        if matches!(v, Value::Type(_)) {
            return Ok(v);
        }
        // std.sync deref: index the inner value
        if let Some(inner) = sync_deref(&v) {
            return self.index_get(inner, i);
        }
        // a user `operator []` (the Index trait impl)
        if matches!(v, Value::Class(_)) {
            return self.index_via_impl(v, i);
        }
        if let Value::Array(a) = &v {
            return super::array::index_get(a, &i);
        }
        if let (Value::Simd(l), Value::Int(n)) = (&v, &i) {
            let idx = if *n < 0 { l.len() as i64 + n } else { *n };
            if idx < 0 || idx >= l.len() as i64 {
                return Err(Signal::Panic(exception("IndexError", "simd lane out of bounds")));
            }
            return Ok(l[idx as usize].clone());
        }
        match (&v, &i) {
            (Value::List(l), Value::Int(n)) => {
                let l = l.borrow();
                let idx = if *n < 0 { l.len() as i64 + n } else { *n };
                if idx < 0 || idx >= l.len() as i64 {
                    return Err(Signal::Panic(exception("IndexError", "list index out of bounds")));
                }
                Ok(l[idx as usize].clone())
            }
            (Value::Range(a, b, c), Value::Int(n)) => {
                // against the exact count (beyond an int's range for
                // `range(-2**63, 2**63 - 1)`)
                let len = super::range_count(*a, *b, *c);
                let idx = if *n < 0 { len + *n as i128 } else { *n as i128 };
                if idx < 0 || idx >= len {
                    return Err(Signal::Panic(exception("IndexError", "range index out of bounds")));
                }
                Ok(Value::Int(super::range_value(*a, *c, idx)))
            }
            (Value::Tuple(t), Value::Int(n)) => {
                let idx = if *n < 0 { t.len() as i64 + n } else { *n };
                if idx < 0 || idx >= t.len() as i64 {
                    return Err(Signal::Panic(exception("IndexError", "tuple index out of bounds")));
                }
                Ok(t[idx as usize].clone())
            }
            (Value::Str(s), Value::Int(n)) => {
                let chars: Vec<char> = s.chars().collect();
                let idx = if *n < 0 { chars.len() as i64 + n } else { *n };
                if idx < 0 || idx >= chars.len() as i64 {
                    return Err(Signal::Panic(exception("IndexError", "string index out of bounds")));
                }
                Ok(Value::Char(chars[idx as usize]))
            }
            (Value::Dict(d), key) => {
                let d = d.borrow();
                for (k, v) in d.iter() {
                    if value_eq(k, key) {
                        return Ok(v.clone());
                    }
                }
                Err(Signal::Panic(exception("KeyError", &format!("key not found: {}", to_display(key)))))
            }
            _ => Err(type_error(format!("{} is not indexable", type_name(&v)))),
        }
    }

    pub(crate) fn slice_get(&mut self, v: Value, lo: Option<Value>, hi: Option<Value>) -> InterpResult<Value> {
        let bound = |v: &Option<Value>| -> InterpResult<Option<i64>> {
            match v {
                Some(Value::Int(i)) => Ok(Some(*i)),
                None => Ok(None),
                Some(other) => Err(type_error(format!("slice bound must be int, got {}", type_name(other)))),
            }
        };
        let lo = bound(&lo)?;
        let hi = bound(&hi)?;
        match v {
            Value::List(l) => {
                let l = l.borrow();
                let n = l.len() as i64;
                let (start, end) = super::array::slice_bounds(lo.unwrap_or(0), hi.unwrap_or(n), n);
                Ok(Value::List(Rc::new(RefCell::new(l[start as usize..end as usize].iter().map(clone_value).collect()))))
            }
            Value::Str(s) => {
                let chars: Vec<char> = s.chars().collect();
                let n = chars.len() as i64;
                let (start, end) = super::array::slice_bounds(lo.unwrap_or(0), hi.unwrap_or(n), n);
                Ok(Value::Str(Rc::new(chars[start as usize..end as usize].iter().collect())))
            }
            Value::Array(a) => super::array::slice(&a, lo, hi),
            other => Err(type_error(format!("{} is not sliceable", type_name(&other)))),
        }
    }

    // ----- operators -----

    /// One lane of a simd operation: integer `+ - *` wrap (vector
    /// hardware's arithmetic), the rest as the scalars'.
    pub(crate) fn simd_lane_op(&mut self, op: BinOp, a: Value, b: Value) -> InterpResult<Value> {
        use crate::num::{wrapping, Num};
        if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) {
            match (&a, &b) {
                (Value::IntN(k, x), Value::IntN(_, y)) => return Ok(Value::IntN(*k, wrapping(*k, op, *x, *y))),
                (Value::Int(x), Value::Int(y)) => return Ok(Value::Int(wrapping(Num::U64, op, *x, *y))),
                _ => {}
            }
        }
        self.eval_binop(op, a, b)
    }

    pub(crate) fn eval_binop(&mut self, op: BinOp, l: Value, r: Value) -> InterpResult<Value> {
        use BinOp::*;
        // ndarray: element by element, a scalar operand in every element
        if matches!(l, Value::Array(_)) || matches!(r, Value::Array(_)) {
            return super::array::binop(self, op, l, r);
        }
        // simd: lane by lane, a scalar operand in every lane
        if matches!(l, Value::Simd(_)) || matches!(r, Value::Simd(_)) {
            let n = match (&l, &r) {
                (Value::Simd(a), Value::Simd(b)) if a.len() != b.len() => {
                    return Err(type_error(format!("simd operands of {} and {} lanes", a.len(), b.len())));
                }
                (Value::Simd(a), _) => a.len(),
                (_, Value::Simd(b)) => b.len(),
                _ => 0,
            };
            let lane = |v: &Value, i: usize| match v {
                Value::Simd(x) => x[i].clone(),
                s => s.clone(),
            };
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                out.push(self.simd_lane_op(op, lane(&l, i), lane(&r, i))?);
            }
            return Ok(Value::Simd(Rc::new(out)));
        }
        // the fixed-width types (src/num.rs): one kind on both sides; a
        // shift's count is any integer
        match (&l, &r) {
            (Value::IntN(k, a), Value::IntN(j, b)) if k == j => {
                return crate::num::int_op(*k, op, *a, *b).map(|v| Value::IntN(*k, v)).map_err(super::num_signal);
            }
            (Value::IntN(k, a), Value::IntN(..) | Value::Int(_)) if matches!(op, Shl | Shr) => {
                let n = match &r {
                    Value::IntN(j, b) => j.value(*b),
                    Value::Int(n) => *n as i128,
                    _ => 0,
                };
                return crate::num::shift(*k, op == Shl, *a, n).map(|v| Value::IntN(*k, v)).map_err(super::num_signal);
            }
            (Value::Int(_), Value::IntN(j, b)) if matches!(op, Shl | Shr) => {
                let n = j.value(*b);
                if !(0..64).contains(&n) {
                    return Err(Signal::Panic(exception("RuntimeError", "shift overflow")));
                }
                return self.eval_binop(op, l.clone(), Value::Int(n as i64));
            }
            (Value::FloatN(k, a), Value::FloatN(j, b)) if k == j => {
                return crate::num::float_op(*k, op, *a, *b)
                    .map(|v| Value::FloatN(*k, v))
                    .ok_or_else(|| type_error(format!("bad operand types for {}", k.name())));
            }
            _ => {}
        }
        match (&l, &r) {
            (Value::Int(a), Value::Int(b)) => {
                let v = match op {
                    Add => a.checked_add(*b).ok_or_else(|| Signal::Panic(exception("RuntimeError", "integer overflow")))?,
                    Sub => a.checked_sub(*b).ok_or_else(|| Signal::Panic(exception("RuntimeError", "integer overflow")))?,
                    Mul => a.checked_mul(*b).ok_or_else(|| Signal::Panic(exception("RuntimeError", "integer overflow")))?,
                    Div | FloorDiv | Mod => {
                        if *b == 0 {
                            return Err(Signal::Panic(exception("RuntimeError", "division by zero")));
                        }
                        let (x, y) = (*a as i128, *b as i128);
                        let r = match op {
                            Div => x / y,
                            FloorDiv => crate::num::floor_div(x, y),
                            _ => crate::num::floor_mod(x, y),
                        };
                        i64::try_from(r).map_err(|_| Signal::Panic(exception("RuntimeError", "integer overflow")))?
                    }
                    Pow => {
                        if *b < 0 {
                            return Err(type_error("negative exponent".to_string()));
                        }
                        // an exponent past u32 (taken whole: `as u32` made
                        // 2 ** 2**32 one): only 0, 1 and -1 stay in range
                        match u32::try_from(*b) {
                            Ok(e) => a.checked_pow(e),
                            Err(_) if *a == 0 || *a == 1 => Some(*a),
                            Err(_) if *a == -1 => Some(if b % 2 == 0 { 1 } else { -1 }),
                            Err(_) => None,
                        }
                        .ok_or_else(|| Signal::Panic(exception("RuntimeError", "integer overflow")))?
                    }
                    BitXor => a ^ b,
                    BitAnd => a & b,
                    BitOr => a | b,
                    // the count taken whole (`as u32` made 1 << 2**32 a
                    // shift by 0)
                    Shl => u32::try_from(*b).ok().and_then(|s| a.checked_shl(s)).ok_or_else(|| Signal::Panic(exception("RuntimeError", "shift overflow")))?,
                    Shr => u32::try_from(*b).ok().and_then(|s| a.checked_shr(s)).ok_or_else(|| Signal::Panic(exception("RuntimeError", "shift overflow")))?,
                };
                return Ok(Value::Int(v));
            }
            (Value::Float(a), Value::Float(b)) => {
                let v = match op {
                    Add => a + b,
                    Sub => a - b,
                    Mul => a * b,
                    Div => a / b,
                    FloorDiv => crate::num::float_floor_div(*a, *b),
                    Mod => crate::num::float_mod(*a, *b),
                    Pow => crate::num::float_pow(*a, *b),
                    _ => return self.binop_via_impl(op, l, r),
                };
                return Ok(Value::Float(v));
            }
            // mixed int/float: the prototype coerces (the static checker will
            // use expected-type propagation for literals instead)
            (Value::Float(a), Value::Int(b)) => {
                let b = *b as f64;
                let v = match op {
                    Add => a + b,
                    Sub => a - b,
                    Mul => a * b,
                    Div => a / b,
                    FloorDiv => crate::num::float_floor_div(*a, b),
                    Mod => crate::num::float_mod(*a, b),
                    Pow => crate::num::float_pow(*a, b),
                    _ => return self.binop_via_impl(op, l, r),
                };
                return Ok(Value::Float(v));
            }
            (Value::Int(a), Value::Float(b)) => {
                let a = *a as f64;
                let v = match op {
                    Add => a + *b,
                    Sub => a - *b,
                    Mul => a * *b,
                    Div => a / *b,
                    FloorDiv => crate::num::float_floor_div(a, *b),
                    Mod => crate::num::float_mod(a, *b),
                    Pow => crate::num::float_pow(a, *b),
                    _ => return self.binop_via_impl(op, l, r),
                };
                return Ok(Value::Float(v));
            }
            (Value::Str(a), Value::Str(b)) if op == Add => {
                let mut s = a.to_string();
                s.push_str(b);
                return Ok(Value::Str(Rc::new(s)));
            }
            (Value::Str(s), Value::Int(n)) | (Value::Int(n), Value::Str(s)) if op == Mul => {
                return Ok(Value::Str(Rc::new(s.repeat((*n).max(0) as usize))));
            }
            (Value::Char(a), Value::Char(b)) if op == Add => {
                return Ok(Value::Str(Rc::new(format!("{}{}", a, b))));
            }
            (Value::Str(a), Value::Char(b)) if op == Add => {
                return Ok(Value::Str(Rc::new(format!("{}{}", a, b))));
            }
            (Value::Char(a), Value::Str(b)) if op == Add => {
                return Ok(Value::Str(Rc::new(format!("{}{}", a, b))));
            }
            // `xs * n`, `n * xs`: copies of the elements, n times
            (Value::List(xs), Value::Int(n)) | (Value::Int(n), Value::List(xs)) if op == Mul => {
                let xs = xs.borrow();
                let n = (*n).max(0) as usize;
                let mut out = Vec::with_capacity(xs.len().saturating_mul(n));
                for _ in 0..n {
                    out.extend(xs.iter().map(super::builtins::clone_value));
                }
                return Ok(Value::List(Rc::new(RefCell::new(out))));
            }
            (Value::List(a), Value::List(b)) if op == Add => {
                let mut out = a.borrow().clone();
                out.extend(b.borrow().iter().cloned());
                return Ok(Value::List(Rc::new(RefCell::new(out))));
            }
            _ => {}
        }
        self.binop_via_impl(op, l, r)
    }

    /// `a[i]` on a class instance: the `Index` trait's `operator []`.
    pub(crate) fn index_via_impl(&mut self, l: Value, r: Value) -> InterpResult<Value> {
        let tn = type_name(&l);
        let key = ("Index".to_string(), tn.clone());
        if let Some(f) = self.mir_trait_impls.get(&key).and_then(|ms| ms.get("[]")).cloned() {
            return self.call_mir_function(&f, vec![l, r]);
        }
        Err(type_error(format!("no operator `[]` for {}", tn)))
    }

    pub(crate) fn binop_via_impl(&mut self, op: BinOp, l: Value, r: Value) -> InterpResult<Value> {
        let (trait_name, symbol) = binop_trait(op);
        let tn = type_name(&l);
        let key = (trait_name.to_string(), tn.clone());
        // trait impls registered from lowered MIR
        if let Some(f) = self.mir_trait_impls.get(&key).and_then(|ms| ms.get(symbol)).cloned() {
            return self.call_mir_function(&f, vec![l, r]);
        }
        Err(type_error(format!(
            "no operator `{}` for {} and {}",
            symbol,
            tn,
            type_name(&r)
        )))
    }

    pub(crate) fn eval_compare(&mut self, op: CompOp, l: Value, r: Value) -> InterpResult<Value> {
        // a class's or enum's own `==` (its `Eq` impl) decides `==`, and
        // `!=` (its own `!=`, or the negation of its `==`), as in the
        // compiled modes; a type without one compares structurally
        if matches!(op, CompOp::Eq | CompOp::NotEq) && matches!(l, Value::Class(_) | Value::Enum(_)) {
            let impls = self.mir_trait_impls.get(&("Eq".to_string(), type_name(&l)));
            let ne = if op == CompOp::NotEq { impls.and_then(|ms| ms.get("!=")).cloned() } else { None };
            let eq = impls.and_then(|ms| ms.get("==")).cloned();
            if let Some(f) = ne {
                return self.call_mir_function(&f, vec![l, r]);
            }
            if let Some(f) = eq {
                let v = self.call_mir_function(&f, vec![l, r])?;
                return Ok(if op == CompOp::Eq { v } else { Value::Bool(!truthy(&v)) });
            }
        }
        match op {
            CompOp::Eq => return Ok(Value::Bool(value_eq(&l, &r))),
            CompOp::NotEq => return Ok(Value::Bool(!value_eq(&l, &r))),
            CompOp::In | CompOp::NotIn => {
                // `x in c`: the container is the right operand (spec/types.md:
                // `x in c` desugars to `Contains::contains(c, x)`); an Arc or
                // a guard: the value behind it
                let r = super::sync_deref(&r).unwrap_or(r);
                let found = match &r {
                    Value::List(x) => x.borrow().iter().any(|v| value_eq(v, &l)),
                    Value::Set(x) => x.borrow().iter().any(|v| value_eq(v, &l)),
                    // a tuple a generic searches: its fields, as Python's
                    Value::Tuple(x) => x.iter().any(|v| value_eq(v, &l)),
                    Value::Dict(x) => x.borrow().iter().any(|(k, _)| value_eq(k, &l)),
                    Value::Range(a, b, c) => matches!(l, Value::Int(x) if super::range_contains(*a, *b, *c, x)),
                    Value::Str(s) => match &l {
                        Value::Str(sub) => s.contains(sub.as_str()),
                        Value::Char(c) => s.contains(*c),
                        _ => false,
                    },
                    // an iterator: its items taken up to the first equal one
                    _ => match self.iterator_next(&r) {
                        Some(next) => loop {
                            match self.call_value(next.clone(), vec![], vec![])? {
                                Value::Enum(e) if e.variant == "Some" => {
                                    if e.payload.first().is_some_and(|v| value_eq(v, &l)) {
                                        break true;
                                    }
                                }
                                _ => break false,
                            }
                        },
                        None => false,
                    },
                };
                return Ok(Value::Bool(if op == CompOp::In { found } else { !found }));
            }
            _ => {}
        }
        // ordering: builtins first
        let ord = value_ord(&l, &r);
        // a NaN is unordered: every ordering comparison with it is false
        let numbers = |v: &Value| matches!(v, Value::Int(_) | Value::Float(_) | Value::FloatN(..));
        if ord.is_none() && numbers(&l) && numbers(&r) && matches!(op, CompOp::Lt | CompOp::Gt | CompOp::LtEq | CompOp::GtEq) {
            return Ok(Value::Bool(false));
        }
        if let Some(ord) = ord {
            use std::cmp::Ordering;
            let result = match op {
                CompOp::Lt => ord == Ordering::Less,
                CompOp::Gt => ord == Ordering::Greater,
                CompOp::LtEq => ord != Ordering::Greater,
                CompOp::GtEq => ord != Ordering::Less,
                _ => unreachable!(),
            };
            return Ok(Value::Bool(result));
        }
        // then trait impls (Ord)
        let (trait_name, symbol) = compop_trait(op);
        let tn = type_name(&l);
        let key = (trait_name.to_string(), tn.clone());
        // trait impls registered from lowered MIR
        if let Some(f) = self.mir_trait_impls.get(&key).and_then(|ms| ms.get(symbol)).cloned() {
            return self.call_mir_function(&f, vec![l, r]);
        }
        Err(type_error(format!(
            "no operator `{}` for {} and {}",
            symbol,
            tn,
            type_name(&r)
        )))
    }

    // ----- calls -----

    pub(crate) fn call_value(&mut self, f: Value, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> InterpResult<Value> {
        // keywords reach a constructor only: a function's call had its
        // keywords placed by the MIR (by its definition's parameters),
        // and a function value's type names no parameter (as the
        // compiled modes' dynamic call, a TypeError, not a keyword
        // ignored)
        if let (Some((k, _)), false) = (kwargs.first(), matches!(f, Value::Type(_))) {
            return Err(type_error(format!("keyword argument `{}` in a call of a function value (its type names no parameter): pass it by position", k)));
        }
        match f {
            Value::Builtin(_, native) => native(self, args),
            Value::ExternFn(ef) => ffi::call(&ef, args),
            Value::MirFunction(func) => {
                if func.def.is_async {
                    // an async call returns a future (not executed)
                    Ok(Value::MirFuture(Rc::new(MirFutureVal { func, args })))
                } else {
                    self.call_mir_function(&func, args)
                }
            }
            Value::MirClosure(c) => {
                // the captured values (a snapshot taken at creation)
                // precede the call arguments
                let mut all = c.captures.clone();
                all.extend(args);
                self.call_mir_function(&c.func, all)
            }
            Value::BoundMethod(bm) => match &bm.kind {
                BoundKind::MirFunc(func) => {
                    let mut all = vec![bm.receiver.clone()];
                    all.extend(args);
                    self.call_mir_function(func, all)
                }
                BoundKind::Native(m) => m(self, bm.receiver.clone(), args),
            },
            Value::Type(t) => self.construct(&t, args, kwargs),
            other => Err(type_error(format!("{} is not callable", type_name(&other)))),
        }
    }

    /// Does a parameter own its value (dropped at scope end)? `own T` and
    /// `Copy` params own; shared non-`Copy`/`var T` params are
    /// borrows. Approximation: builtin `Copy` types are recognized by name.
    fn param_owned(ty: &Option<TypeExpr>) -> bool {
        match ty {
            Some(TypeExpr::Own(_)) => true,
            Some(TypeExpr::Ref(_)) | Some(TypeExpr::MutRef(_)) => false,
            Some(TypeExpr::Name(n)) => {
                matches!(n.as_str(), "int" | "float" | "str" | "bool" | "char")
            }
            _ => false,
        }
    }

    pub(crate) fn bind_params(
        &mut self,
        env: &Rc<Env>,
        params: &[Param],
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> InterpResult<()> {
        let mut positional = args.into_iter();
        for param in params {
            match &param.kind {
                ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn => {
                    let v = positional
                        .next()
                        .ok_or_else(|| type_error("missing `self` argument".to_string()))?;
                    // `var self` / `own self`: the receiver may be mutated
                    // in place; a shared `self` is immutable. Only `own
                    // self` owns the receiver (dropped at scope end).
                    let owned = matches!(param.kind, ParamKind::SelfOwn);
                    if matches!(param.kind, ParamKind::SelfMut) {
                        // the receiver's place: an assignment of `self`
                        // is written back to it (spec/ownership.md §4)
                        env.define_mut_borrow("self", v);
                    } else {
                        env.define_with("self", v, !matches!(param.kind, ParamKind::SelfRef), owned);
                    }
                }
                ParamKind::Normal { name, default, ty } => {
                    // ownership: `own T` and `Copy` params own their value
                    // (dropped at scope end); shared/`var T`
                    // non-`Copy` params are borrows (not dropped)
                    let owned = Self::param_owned(ty);
                    // a `var T` param is a mutable borrow (a `mut_borrow`
                    // slot: its assignment reaches the caller); any other
                    // param may be rebound, as a local (the checker keeps
                    // mutation through a shared one out)
                    let mut_borrow = matches!(ty, Some(crate::ast::TypeExpr::MutRef(_)));
                    if let Some(v) = positional.next() {
                        if mut_borrow {
                            env.define_mut_borrow(name, v);
                        } else {
                            env.define_with(name, v, true, owned);
                        }
                        continue;
                    }
                    if let Some((_, v)) = kwargs.iter().find(|(n, _)| n == name) {
                        if mut_borrow {
                            env.define_mut_borrow(name, v.clone());
                        } else {
                            env.define_with(name, v.clone(), true, owned);
                        }
                        continue;
                    }
                    if let Some(d) = default {
                        // the default, an AST expression, evaluated
                        // through its HIR lowering
                        let h = crate::hir::lower_standalone_expr(d)
                            .map_err(|e| type_error(format!("default of `{}`: {}", name, e.message)))?;
                        let v = self.eval_mir_expr(env, &crate::mir::MirExpr::from_hir(&h, None))?;
                        if mut_borrow {
                            env.define_mut_borrow(name, v);
                        } else {
                            env.define_with(name, v, true, owned);
                        }
                        continue;
                    }
                    return Err(type_error(format!("missing argument `{}`", name)));
                }
            }
        }
        if positional.next().is_some() {
            return Err(type_error("too many arguments".to_string()));
        }
        Ok(())
    }

    pub(crate) fn construct(&mut self, t: &Rc<TypeVal>, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> InterpResult<Value> {
        match &t.kind {
            TypeKind::Class(def) => {
                let mut fields = HashMap::new();
                let mut positional = args.into_iter();
                for f in &def.fields {
                    if let Some(v) = positional.next() {
                        fields.insert(f.name.clone(), v);
                        continue;
                    }
                    if let Some((_, v)) = kwargs.iter().find(|(n, _)| n == &f.name) {
                        fields.insert(f.name.clone(), v.clone());
                        continue;
                    }
                    return Err(type_error(format!("missing field `{}`", f.name)));
                }
                if positional.next().is_some() {
                    return Err(type_error("too many constructor arguments".to_string()));
                }
                Ok(Value::Class(Rc::new(ClassVal { def: def.clone(), fields: RefCell::new(fields) })))
            }
            TypeKind::Enum(_) => Err(type_error("construct an enum via its variants".to_string())),
            TypeKind::Named(name) => Err(type_error(format!("use the variants of {}", name))),
            TypeKind::Variant { enum_name, variant, arity } => {
                if args.len() != *arity {
                    return Err(type_error(format!("{}() takes {} arguments, got {}", variant, arity, args.len())));
                }
                Ok(enum_val(enum_name, variant, args))
            }
            TypeKind::Builtin(name) if crate::num::Num::from_name(name).is_some() => {
                let k = crate::num::Num::from_name(name).unwrap();
                let v = one_arg(args, name)?;
                super::num_convert(k, &v)
            }
            TypeKind::Builtin(name) => match *name {
                // `list(it)` / `set(it)`: the elements of one iterable (a
                // set keeps the first of equal elements, like `add`)
                "list" | "set" => {
                    let items = match args.into_iter().next() {
                        Some(it) => self.iterate(it)?,
                        None => Vec::new(),
                    };
                    if *name == "list" {
                        // a list of copies: the elements stay the iterable's
                        return Ok(Value::List(Rc::new(RefCell::new(items.iter().map(clone_value).collect()))));
                    }
                    let mut out: Vec<Value> = Vec::new();
                    for x in items {
                        if !out.iter().any(|y| value_eq(y, &x)) {
                            out.push(x);
                        }
                    }
                    Ok(Value::Set(Rc::new(RefCell::new(out))))
                }
                "dict" => {
                    let mut out = Vec::new();
                    for (k, v) in kwargs {
                        out.push((Value::Str(Rc::new(k)), v));
                    }
                    Ok(Value::Dict(Rc::new(RefCell::new(out))))
                }
                "int" | "float" | "str" | "bool" | "char" => {
                    let v = one_arg(args, name)?;
                    match *name {
                        "int" => self.to_int(v),
                        "float" => self.to_float(v),
                        "bool" => Ok(Value::Bool(truthy(&v))),
                        "char" => self.to_char(v),
                        _ => Ok(Value::Str(Rc::new(self.display_value(&v)?))),
                    }
                }
                "Arc" | "Rc" => Ok(Value::Native(Rc::new(NativeVal::Arc(one_arg(args, name)?)))),
                "Mutex" => Ok(Value::Native(Rc::new(NativeVal::Lock(RefCell::new(one_arg(args, name)?), false)))),
                "RwLock" => Ok(Value::Native(Rc::new(NativeVal::Lock(RefCell::new(one_arg(args, name)?), true)))),
                "Channel" => self.chan_new(one_arg(args, name)?),
                "Atomic" => super::sched::atomic_new(one_arg(args, name)?),
                "Option" | "Result" => Err(type_error(format!("use the variants of {}", name))),
                err => {
                    // error types: ValueError("msg") -> Exception value
                    let msg = if args.is_empty() {
                        String::new()
                    } else {
                        to_display(&args[0])
                    };
                    Ok(exception(err, &msg))
                }
            },
        }
    }

    pub(crate) fn to_int(&mut self, v: Value) -> InterpResult<Value> {
        match v {
            Value::Int(i) => Ok(Value::Int(i)),
            Value::IntN(k, b) => i64::try_from(k.value(b))
                .map(Value::Int)
                .map_err(|_| Signal::Panic(exception("RuntimeError", "integer overflow"))),
            Value::FloatN(_, f) | Value::Float(f) => {
                let t = f.trunc();
                if !(t >= -9223372036854775808.0 && t < 9223372036854775808.0) {
                    return Err(Signal::Panic(exception("RuntimeError", "integer overflow")));
                }
                Ok(Value::Int(t as i64))
            }
            Value::Bool(b) => Ok(Value::Int(b as i64)),
            // a char's code point (the inverse of `char(n)`)
            Value::Char(c) => Ok(Value::Int(c as i64)),
            Value::Str(s) => s
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| type_error(format!("cannot convert {:?} to int", s))),
            other => Err(type_error(format!("cannot convert {} to int", type_name(&other)))),
        }
    }

    /// `char(x)`: char → char, str of length 1 → char, int → char
    /// (code point).
    pub(crate) fn to_char(&mut self, v: Value) -> InterpResult<Value> {
        match v {
            Value::Char(c) => Ok(Value::Char(c)),
            Value::Str(s) => {
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => Ok(Value::Char(c)),
                    _ => Err(type_error(format!("cannot convert {:?} to char: not a single character", s))),
                }
            }
            Value::Int(i) => match char::from_u32(i as u32) {
                Some(c) => Ok(Value::Char(c)),
                None => Err(type_error(format!("{} is not a valid char code point", i))),
            },
            other => Err(type_error(format!("cannot convert {} to char", type_name(&other)))),
        }
    }

    pub(crate) fn to_float(&mut self, v: Value) -> InterpResult<Value> {
        match v {
            Value::Float(f) => Ok(Value::Float(f)),
            Value::FloatN(_, f) => Ok(Value::Float(f)),
            Value::IntN(k, b) => Ok(Value::Float(k.value(b) as f64)),
            Value::Int(i) => Ok(Value::Float(i as f64)),
            Value::Bool(b) => Ok(Value::Float(b as i64 as f64)),
            Value::Str(s) => s
                .parse::<f64>()
                .map(Value::Float)
                .map_err(|_| type_error(format!("cannot convert {:?} to float", s))),
            other => Err(type_error(format!("cannot convert {} to float", type_name(&other)))),
        }
    }

    /// Run a MIR future's function. The last holder of the future hands
    /// its arguments over (an `own` parameter is then the only holder
    /// of its value, dropped at the end of the call, as in the compiled
    /// modes); a future still held elsewhere lends copies.
    pub(crate) fn drive_mir_future(&mut self, f: Rc<MirFutureVal>) -> InterpResult<Value> {
        match Rc::try_unwrap(f) {
            Ok(fv) => self.call_mir_function(&fv.func, fv.args),
            Err(f) => self.call_mir_function(&f.func, f.args.clone()),
        }
    }

    /// `await` / `block_on`: a future runs inline inside an executor, as
    /// the root of a new one otherwise; a task gives its outcome.
    pub(crate) fn await_value(&mut self, v: Value) -> InterpResult<Value> {
        let is_future = match &v {
            Value::MirFuture(_) => true,
            Value::Native(n) => matches!(n.as_ref(), NativeVal::Future(_)),
            _ => false,
        };
        if is_future && !self.in_coroutine() {
            return self.exec_block_on(v);
        }
        match v {
            Value::MirFuture(f) => self.drive_mir_future(f),
            // the last holder of a gather hands its futures over (each
            // one's `own` arguments are then its call's)
            Value::Native(n) if matches!(n.as_ref(), NativeVal::Future(super::aio::AioFuture::Gather(_))) && Rc::strong_count(&n) == 1 => {
                let Ok(NativeVal::Future(super::aio::AioFuture::Gather(futs))) = Rc::try_unwrap(n) else { unreachable!() };
                self.aio_gather(futs)
            }
            Value::Native(n) if matches!(n.as_ref(), NativeVal::Future(_)) => {
                let NativeVal::Future(f) = n.as_ref() else { unreachable!() };
                self.await_aio(f)
            }
            // re-raises on the original channel (declared or panic)
            Value::Task(t) => self.join_task(&t.0),
            other => Err(type_error(format!("cannot await {}", type_name(&other)))),
        }
    }
}

/// The builtin ordering of two values: numbers of one kind (or `int`
/// with `float`), strings, chars, and tuples (lexicographic: the first
/// unequal items decide, then the lengths). None when the values have
/// no builtin ordering (a NaN among numbers, a class: its `Ord` impl).
pub(crate) fn value_ord(l: &Value, r: &Value) -> Option<std::cmp::Ordering> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => a.partial_cmp(b),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
        // each by its own kind's value (a uint64 past 2**63 is no
        // negative int), an int beside them by its value
        (Value::IntN(k, a), Value::IntN(j, b)) => Some(k.value(*a).cmp(&j.value(*b))),
        (Value::IntN(k, a), Value::Int(b)) => Some(k.value(*a).cmp(&(*b as i128))),
        (Value::Int(a), Value::IntN(j, b)) => Some((*a as i128).cmp(&j.value(*b))),
        (Value::FloatN(_, a), Value::FloatN(_, b)) => a.partial_cmp(b),
        (Value::Float(a), Value::Int(b)) => a.partial_cmp(&(*b as f64)),
        (Value::Int(a), Value::Float(b)) => (*a as f64).partial_cmp(b),
        (Value::Str(a), Value::Str(b)) => Some(a.cmp(b)),
        (Value::Char(a), Value::Char(b)) => Some(a.cmp(b)),
        (Value::Tuple(a), Value::Tuple(b)) => {
            for (x, y) in a.iter().zip(b.iter()) {
                match value_ord(x, y)? {
                    std::cmp::Ordering::Equal => {}
                    o => return Some(o),
                }
            }
            Some(a.len().cmp(&b.len()))
        }
        _ => None,
    }
}
