//! LIR functions built by hand, run through both translators: the
//! Cranelift JIT and LLVM (the text compiled by `cc`); each must give
//! the expected values.

use super::*;

/// `t_*` functions of no parameter returning an `I64`, with their
/// expected results.
fn cases() -> (Module, Vec<(&'static str, i64)>) {
    let mut m = Module::default();
    let i64s = |n: usize| Sig::new(&vec![Ty::I64; n], Some(Ty::I64));
    let mut want = Vec::new();

    // sum_to(n): a loop over a variable
    let mut b = FuncBuilder::new("lir_sum_to", i64s(1), Linkage::Local);
    let n = b.block_params(b.entry_block())[0];
    let (i, s) = (b.declare_var(Ty::I64), b.declare_var(Ty::I64));
    let zero = b.iconst(Ty::I64, 0);
    b.def_var(i, zero);
    b.def_var(s, zero);
    let (head, body, done) = (b.create_block(), b.create_block(), b.create_block());
    b.jump(head, &[]);
    b.switch_to_block(head);
    let iv = b.use_var(i);
    let more = b.icmp(IntCC::Slt, iv, n);
    b.brif(more, body, &[], done, &[]);
    b.switch_to_block(body);
    let (iv, sv) = (b.use_var(i), b.use_var(s));
    let sv = b.iadd(sv, iv);
    b.def_var(s, sv);
    let iv = b.iadd_imm(iv, 1);
    b.def_var(i, iv);
    b.jump(head, &[]);
    b.switch_to_block(done);
    let sv = b.use_var(s);
    b.ret(Some(sv));
    m.funcs.push(b.finish());

    // gcd(a, b): block parameters, a branch passing arguments both ways
    let mut b = FuncBuilder::new("lir_gcd", i64s(2), Linkage::Local);
    let (x, y) = (b.block_params(b.entry_block())[0], b.block_params(b.entry_block())[1]);
    let head = b.create_block();
    let (hx, hy) = (b.append_block_param(head, Ty::I64), b.append_block_param(head, Ty::I64));
    let done = b.create_block();
    let dv = b.append_block_param(done, Ty::I64);
    b.jump(head, &[x, y]);
    b.switch_to_block(head);
    let r = b.int(IntOp::URem, hx, hy);
    let z = b.icmp_imm(IntCC::Eq, r, 0);
    b.brif(z, done, &[hy], head, &[hy, r]);
    b.switch_to_block(done);
    b.ret(Some(dv));
    m.funcs.push(b.finish());

    let mut t = |name: &'static str, v: i64, build: &dyn Fn(&mut FuncBuilder) -> Value| {
        let mut b = FuncBuilder::new(name, i64s(0), Linkage::Export);
        let r = build(&mut b);
        b.ret(Some(r));
        m.funcs.push(b.finish());
        want.push((name, v));
    };
    t("t_sum", 4950, &|b| {
        let n = b.iconst(Ty::I64, 100);
        b.call("lir_sum_to", &i64s(1), &[n]).unwrap()
    });
    t("t_gcd", 21, &|b| {
        let (x, y) = (b.iconst(Ty::I64, 1071), b.iconst(Ty::I64, 462));
        b.call("lir_gcd", &i64s(2), &[x, y]).unwrap()
    });
    // overflow: i64::MAX + 1 flags, 2 + 3 does not; result 5 * 10 + flags
    t("t_overflow", 51, &|b| {
        let (mx, one) = (b.iconst(Ty::I64, i64::MAX), b.iconst(Ty::I64, 1));
        let (_, f1) = b.overflow(Ovf::SAdd, mx, one);
        let (two, three) = (b.iconst(Ty::I64, 2), b.iconst(Ty::I64, 3));
        let (s, f2) = b.overflow(Ovf::SAdd, two, three);
        let ten = b.iconst(Ty::I64, 10);
        let s = b.imul(s, ten);
        let f1 = b.conv(Conv::Uextend, Ty::I64, f1);
        let f2 = b.conv(Conv::Uextend, Ty::I64, f2);
        let s = b.iadd(s, f1);
        b.iadd(s, f2)
    });
    // vectors: 10 + 250 saturates at 255; shifted up a lane, lane 0 is
    // 0 and lane 1 the old lane 0; all-equal of a vector with itself
    t("t_vector", 255 * 1_000_000 + 0 * 1000 + 255 * 10 + 1, &|b| {
        let v16 = Ty::Vec(Lane::I8, 16);
        let (ten, big) = (b.iconst(Ty::I8, 10), b.iconst(Ty::I8, 250));
        let (ten, big) = (b.splat(v16, ten), b.splat(v16, big));
        let s = b.int(IntOp::UAddSat, ten, big);
        let sh = b.shift_lanes(s, 1);
        let lane = |b: &mut FuncBuilder, v: Value, i: u8| {
            let x = b.extract_lane(v, i);
            b.conv(Conv::Uextend, Ty::I64, x)
        };
        let (a, z, c) = (lane(b, s, 0), lane(b, sh, 0), lane(b, sh, 1));
        let eq = b.vec_all_eq(s, s);
        let eq = b.conv(Conv::Uextend, Ty::I64, eq);
        let k = |b: &mut FuncBuilder, x: Value, m: i64| {
            let m = b.iconst(Ty::I64, m);
            b.imul(x, m)
        };
        let (a, z, c) = (k(b, a, 1_000_000), k(b, z, 1000), k(b, c, 10));
        let r = b.iadd(a, z);
        let r = b.iadd(r, c);
        b.iadd(r, eq)
    });
    // bits: ctz(40) = 3, clz(1) = 63, popcnt(255) = 8 → 3 * 10000 + 63 * 100 + 8
    t("t_bits", 36308, &|b| {
        let (x, y, z) = (b.iconst(Ty::I64, 40), b.iconst(Ty::I64, 1), b.iconst(Ty::I64, 255));
        let (x, y, z) = (b.unary(UnOp::Ctz, x), b.unary(UnOp::Clz, y), b.unary(UnOp::Popcnt, z));
        let (h, c) = (b.iconst(Ty::I64, 10000), b.iconst(Ty::I64, 100));
        let x = b.imul(x, h);
        let y = b.imul(y, c);
        let r = b.iadd(x, y);
        b.iadd(r, z)
    });
    // floats: trunc(sqrt(2) * 1000), -0.0 kept through a constant
    t("t_float", 1414, &|b| {
        let (two, k) = (b.fconst(Ty::F64, 2.0), b.fconst(Ty::F64, 1000.0));
        let r = b.unary(UnOp::Sqrt, two);
        let r = b.float(FloatOp::Mul, r, k);
        let neg0 = b.fconst(Ty::F64, -0.0);
        let r = b.float(FloatOp::Add, r, neg0);
        b.conv(Conv::FloatToSint, Ty::I64, r)
    });
    // a stack slot: two words stored, read back
    t("t_slot", 42, &|b| {
        let s = b.create_stack_slot(16, 8);
        let a = b.stack_addr(s, 0);
        let (x, y) = (b.iconst(Ty::I64, 40), b.iconst(Ty::I64, 2));
        b.store(x, a, 0);
        b.store(y, a, 8);
        let (x, y) = (b.load(Ty::I64, a, 0), b.load(Ty::I64, a, 8));
        b.iadd(x, y)
    });
    // an indirect call, a select
    t("t_indirect", 4950, &|b| {
        let f = b.func_addr("lir_sum_to");
        let n = b.iconst(Ty::I64, 100);
        let r = b.call_indirect(&i64s(1), f, &[n]).unwrap();
        let (c, o) = (b.iconst(Ty::I8, 1), b.iconst(Ty::I64, 0));
        b.select(c, r, o)
    });
    // C's: labs, and strlen over a data object
    t("t_extern", 12, &|b| {
        let x = b.iconst(Ty::I64, -7);
        let a = b.call("labs", &i64s(1), &[x]).unwrap();
        let d = b.data_addr("lir_hello");
        let n = b.call("strlen", &i64s(1), &[d]).unwrap();
        b.iadd(a, n)
    });
    // zeros at an alignment, and a word that holds their address
    t("t_zeros", 42, &|b| {
        let (at, room) = (b.data_addr("lir_where"), b.data_addr("lir_room"));
        let p = b.load(Ty::I64, at, 0);
        let (same, page) = (b.isub(p, room), b.iconst(Ty::I64, 4095));
        let low = b.int(IntOp::And, p, page);
        let last = b.load(Ty::I64, p, 7992);
        let c = b.iconst(Ty::I64, 42);
        b.store(c, p, 0);
        let x = b.load(Ty::I64, room, 0);
        let (s, r) = (b.iadd(same, low), b.iadd(last, x));
        b.iadd(s, r)
    });
    m.declare("labs", i64s(1));
    m.declare("strlen", i64s(1));
    m.data.push(Data { name: "lir_where".into(), init: Init::Address("lir_room".into()), align: 8, writable: true, export: false, external: false });
    m.data.push(Data { name: "lir_room".into(), init: Init::Zeros(8000), align: 4096, writable: true, export: false, external: false });
    m.data.push(Data { name: "lir_hello".into(), init: Init::Bytes(b"hello\0".to_vec()), align: 8, writable: false, export: false, external: false });
    (m, want)
}

#[test]
fn cranelift_runs_the_cases() {
    let (m, want) = cases();
    let mut flags = cranelift_codegen::settings::builder();
    cranelift_codegen::settings::Configurable::set(&mut flags, "opt_level", "speed").unwrap();
    let isa = cranelift_codegen::isa::lookup(target_lexicon::HOST).unwrap().finish(cranelift_codegen::settings::Flags::new(flags)).unwrap();
    let jb = cranelift_jit::JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
    let mut jm = cranelift_jit::JITModule::new(jb);
    let ids = to_clif::translate(&mut jm, &m).expect("translate");
    jm.finalize_definitions().unwrap();
    for (name, v) in want {
        let p = jm.get_finalized_function(ids.funcs[name]);
        let f: extern "C" fn() -> i64 = unsafe { std::mem::transmute(p) };
        assert_eq!(f(), v, "{} (Cranelift)", name);
    }
}

// (it compiles with clang, for the native builds Windows has not yet)
#[cfg(not(windows))]
#[test]
fn llvm_runs_the_cases() {
    let (m, want) = cases();
    let ir = to_llvm::module_text(&m).expect("translate");
    let dir = std::env::temp_dir().join(format!("pat_lir_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (ll, c, exe) = (dir.join("m.ll"), dir.join("main.c"), dir.join("m"));
    std::fs::write(&ll, &ir).unwrap();
    let mut main = String::from("#include <stdio.h>\n");
    for (n, _) in &want {
        main.push_str(&format!("long {}(void);\n", n));
    }
    main.push_str("int main(void) {\n");
    for (n, _) in &want {
        main.push_str(&format!("  printf(\"%ld\\n\", {}());\n", n));
    }
    main.push_str("  return 0;\n}\n");
    std::fs::write(&c, main).unwrap();
    let st = std::process::Command::new(crate::codegen::ir_cc().unwrap()).args(["-O2", "-Wno-override-module"]).arg(&ll).arg(&c).arg("-o").arg(&exe).output().unwrap();
    assert!(st.status.success(), "cc: {}\n{}", String::from_utf8_lossy(&st.stderr), ir);
    let out = std::process::Command::new(&exe).output().unwrap();
    let got: Vec<i64> = String::from_utf8_lossy(&out.stdout).lines().map(|l| l.parse().unwrap()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    for ((name, v), g) in want.iter().zip(got) {
        assert_eq!(g, *v, "{} (LLVM)", name);
    }
}

/// The accesses of memory outside the stack of an AArch64 function, and
/// its calls, in the code's order: `r4` a load of 4 bytes, `w1` a store of
/// one, `call` (whose address, loaded after an `adrp`, is left out).
fn aarch64_trace(object: &[u8], function: &str) -> Vec<String> {
    use cranelift_object::object::{self, Object, ObjectSection, ObjectSymbol};
    let f = object::File::parse(object).unwrap();
    let s = f.symbols().find(|s| s.name() == Ok(function)).unwrap_or_else(|| panic!("no {}", function));
    let code = f.section_by_index(s.section_index().unwrap()).unwrap().data().unwrap();
    let code = &code[s.address() as usize..(s.address() + s.size()) as usize];
    let (mut out, mut before) = (Vec::new(), 0);
    for w in code.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())) {
        let page = before & 0x9f00_0000 == 0x9000_0000 && before & 31 == (w >> 5) & 31;
        let of_stack = page || matches!((w >> 5) & 31, 29 | 31);
        before = w;
        if w & 0xfc00_0000 == 0x9400_0000 || w & 0xffff_fc1f == 0xd63f_0000 {
            out.push("call".to_string());
        } else if matches!(w & 0x3b00_0000, 0x3900_0000 | 0x3800_0000) && !of_stack {
            out.push(format!("{}{}", if (w >> 22) & 3 != 0 { "r" } else { "w" }, 1 << (w >> 30)));
        } else if w & 0x3a00_0000 == 0x2800_0000 && !of_stack {
            out.push("pair".to_string());
        }
    }
    out
}

/// The accesses of region `VOLATILE` in the machine code Cranelift makes:
/// each once, in order, at its width, where it leaves out or merges some
/// of the same accesses of another region.
#[test]
fn cranelift_makes_each_volatile_access_once() {
    let module = |region: u8| {
        let mut m = Module::default();
        let sig = |n: usize| Sig::new(&vec![Ty::I64; n], Some(Ty::I64));
        let sync = Sig::new(&[], None);
        m.declare("lir_sync", sync.clone());
        let mut want: Vec<(String, &'static str)> = Vec::new();
        let mut f = |name: &str, accesses: &'static str, build: &dyn Fn(&mut FuncBuilder, Value) -> Value| {
            let mut b = FuncBuilder::new(name, sig(1), Linkage::Export);
            let p = b.block_params(b.entry_block())[0];
            let r = build(&mut b, p);
            b.ret(Some(r));
            m.funcs.push(b.finish());
            want.push((name.to_string(), accesses));
        };
        for (t, name, accesses) in [(Ty::I8, "copy1", "r1 w1"), (Ty::I16, "copy2", "r2 w2"), (Ty::I32, "copy4", "r4 w4"), (Ty::I64, "copy8", "r8 w8"), (Ty::F32, "copyf4", "r4 w4"), (Ty::F64, "copyf8", "r8 w8")] {
            f(name, accesses, &|b, p| {
                let v = b.load_in(t, p, 0, region);
                b.store_in(v, p, 8, region);
                p
            });
        }
        f("unused", "r4", &|b, p| {
            b.load_in(Ty::I32, p, 0, region);
            p
        });
        f("twice", "r8 r8", &|b, p| {
            let (x, y) = (b.load_in(Ty::I64, p, 0, region), b.load_in(Ty::I64, p, 0, region));
            b.iadd(x, y)
        });
        f("known", "w8 r8", &|b, p| {
            b.store_in(p, p, 0, region);
            b.load_in(Ty::I64, p, 0, region)
        });
        f("back", "r8 w8", &|b, p| {
            let v = b.load_in(Ty::I64, p, 0, region);
            b.store_in(v, p, 0, region);
            p
        });
        f("same", "w8 w8 w8", &|b, p| {
            let one = b.iconst(Ty::I64, 1);
            b.store_in(one, p, 0, region);
            b.store_in(one, p, 0, region);
            b.store_in(p, p, 0, region);
            p
        });
        f("neighbours", "w4 w4 r4 r4", &|b, p| {
            let one = b.iconst(Ty::I32, 1);
            b.store_in(one, p, 0, region);
            b.store_in(one, p, 4, region);
            let (x, y) = (b.load_in(Ty::I32, p, 0, region), b.load_in(Ty::I32, p, 4, region));
            let s = b.iadd(y, x);
            b.conv(Conv::Uextend, Ty::I64, s)
        });
        f("order", "w8 call r8 call w8", &|b, p| {
            b.store_in(p, p, 0, region);
            b.call("lir_sync", &sync, &[]);
            let v = b.load_in(Ty::I64, p, 8, region);
            b.call("lir_sync", &sync, &[]);
            b.store_in(v, p, 16, region);
            v
        });
        // a loop that waits, after a first read of the same register
        f("wait", "r8 r8", &|b, p| {
            b.load_in(Ty::I64, p, 0, region);
            let (head, done) = (b.create_block(), b.create_block());
            b.jump(head, &[]);
            b.switch_to_block(head);
            let v = b.load_in(Ty::I64, p, 0, region);
            b.brif(v, done, &[], head, &[]);
            b.switch_to_block(done);
            p
        });
        (m, want)
    };
    let differ = |region: u8| -> Vec<String> {
        let (m, want) = module(region);
        let mut out = Vec::new();
        for triple in ["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"] {
            let mut flags = cranelift_codegen::settings::builder();
            cranelift_codegen::settings::Configurable::set(&mut flags, "opt_level", "speed").unwrap();
            cranelift_codegen::settings::Configurable::set(&mut flags, "is_pic", "true").unwrap();
            let isa = cranelift_codegen::isa::lookup(triple.parse().unwrap()).unwrap().finish(cranelift_codegen::settings::Flags::new(flags)).unwrap();
            let builder = cranelift_object::ObjectBuilder::new(isa, "t", cranelift_module::default_libcall_names()).unwrap();
            let mut om = cranelift_object::ObjectModule::new(builder);
            to_clif::translate(&mut om, &m).unwrap_or_else(|e| panic!("{}: {}", triple, e));
            let object = om.finish().emit().unwrap();
            if let Ok(dir) = std::env::var("PAT_LIR_OBJECTS") {
                std::fs::write(format!("{}/{}-{}.o", dir, triple, region), &object).unwrap();
            }
            if triple.starts_with("aarch64") {
                out.extend(want.iter().filter(|(f, accesses)| aarch64_trace(&object, f).join(" ") != *accesses).map(|(f, _)| f.clone()));
            }
        }
        out
    };
    assert_eq!(differ(VOLATILE), Vec::<String>::new());
    // the test sees an access left out: of another region some are
    assert!(["twice", "known"].iter().all(|f| differ(PTR_ELEMENT).contains(&f.to_string())));
}
