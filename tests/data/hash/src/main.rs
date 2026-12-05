//! tests/data/hash/expected.txt: the hashes std.hash must give, made by
//! Rust's std (`DefaultHasher`, the deprecated `SipHasher`, which is
//! SipHash-2-4), siphasher 1.0.3 (keyed SipHash-1-3 and 2-4) and fnv 1.0.7
//! (`FnvHasher`, FNV-1a 64), versions pinned in Cargo.toml (Cargo.lock
//! beside it):
//!
//!   cd tests/data/hash && cargo run --release > expected.txt
//!
//! examples/hash.pat prints the same lines with std.hash; the test
//! hash_matches_rust (src/codegen/mod.rs) compares the two in the
//! interpreter, Cranelift and LLVM, and tools/sweep.sh checks the JIT and
//! wasm against the interpreter. Each line is `label: hashes`, the hashes
//! as unsigned decimals in the order sip13 (keys 0, 0: `DefaultHasher`),
//! sip13 keyed, sip24 (keys 0, 0: std's `SipHasher::new()`), sip24 keyed,
//! fnv1a64. Random cases come from splitmix64, which the pat program
//! carries too.

#![allow(deprecated)]

use fnv::FnvHasher;
use siphasher::sip::{SipHasher13, SipHasher24};
use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher, SipHasher};

/// The key of the SipHash paper's test vectors: k0 = 0x0706050403020100,
/// k1 = 0x0f0e0d0c0b0a0908 (the bytes 0 to 15, little-endian).
const K0: u64 = 0x0706050403020100;
const K1: u64 = 0x0f0e0d0c0b0a0908;

struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
}

/// The five hashers, keyed with (k0, k1) where they take keys.
fn hashers(k0: u64, k1: u64) -> Vec<Box<dyn Hasher>> {
    vec![
        Box::new(DefaultHasher::new()),
        Box::new(SipHasher13::new_with_keys(k0, k1)),
        Box::new(SipHasher::new()),
        Box::new(SipHasher24::new_with_keys(k0, k1)),
        Box::new(FnvHasher::default()),
    ]
}

/// Each hasher fed by `feed`, its hash.
fn all(k0: u64, k1: u64, feed: &dyn Fn(&mut dyn Hasher)) -> Vec<u64> {
    let mut out = Vec::new();
    for mut h in hashers(k0, k1) {
        feed(h.as_mut());
        out.push(h.finish());
    }
    // the std and siphasher implementations agree where both exist
    let mut a = SipHasher13::new_with_keys(0, 0);
    feed(&mut a);
    assert_eq!(a.finish(), out[0]);
    let mut b = SipHasher::new_with_keys(k0, k1);
    feed(&mut b);
    assert_eq!(b.finish(), out[3]);
    out
}

fn join(xs: &[u64]) -> String {
    xs.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ")
}

/// A model of a feature-selection program: its features (a `BTreeMap<usize, i8>`) and
/// `betas: Option<Vec<f64>>` at None, hashed as its `compute_hash` does.
fn model_hash(feats: &[(usize, i8)]) -> u64 {
    let m: BTreeMap<usize, i8> = feats.iter().cloned().collect();
    let betas: Option<Vec<u64>> = None;
    let mut h = DefaultHasher::new();
    m.hash(&mut h);
    betas.hash(&mut h);
    h.finish()
}

fn main() {
    // ------------------------------------------- the bytes 0, 1, ..., n-1
    // (sip24 keyed: the SipHash paper's 64 test vectors)
    for n in 0..=64usize {
        let msg: Vec<u8> = (0..n).map(|i| i as u8).collect();
        println!("bytes {}: {}", n, join(&all(K0, K1, &|h| h.write(&msg))));
    }

    // ------------------------------------------ random messages and keys
    let mut r = SplitMix(1);
    for i in 0..60 {
        let k0 = r.next();
        let k1 = r.next();
        let n = (r.next() % 300) as usize;
        let msg: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
        println!("random {} {} {} {}: {}", i, k0, k1, n, join(&all(k0, k1, &|h| h.write(&msg))));
    }

    // -------------------------- a message written in pieces of every size
    {
        let msg: Vec<u8> = (0..100u32).map(|i| (i * 37 + 11) as u8).collect();
        for c in 1..=17usize {
            println!("pieces {}: {}", c, join(&all(K0, K1, &|h| {
                for p in msg.chunks(c) {
                    h.write(p);
                }
            })));
        }
    }

    // ---------------------------------------- str: its bytes, then 0xff
    for s in ["", "a", "abc", "hello world", "héllo", "0123456789abcdef", "π≈3.14159, ∑ 𝄞", "model 105:1,1317:1"] {
        let hs = all(K0, K1, &|h| s.hash(&mut HashAdapter(h)));
        let mut d = DefaultHasher::new();
        s.hash(&mut d);
        assert_eq!(d.finish(), hs[0]);
        println!("str {:?}: {}", s, join(&hs));
    }
    // a tuple of strs: each its bytes and 0xff
    println!("str pair: {}", join(&all(K0, K1, &|h| ("ab", "c").hash(&mut HashAdapter(h)))));

    // ------------------------------------- the integer writes, at every
    // alignment of the tail (0 to 8 leading bytes)
    for lead in 0..=8usize {
        println!("ints {}: {}", lead, join(&all(K0, K1, &|h| {
            for i in 0..lead {
                h.write_u8(i as u8 + 200);
            }
            h.write_u64(0x0123456789abcdef);
            h.write_u8(0xab);
            h.write_u16(0xbeef);
            h.write_u32(0xdeadbeef);
            h.write_i8(-1);
            h.write_i16(-2);
            h.write_i32(-3);
            h.write_i64(-4);
            h.write_usize(5);
            h.write_i64(i64::MIN);
            h.write_u64(u64::MAX);
            h.write_i32(i32::MIN);
            h.write_u16(1);
        })));
    }
    // Rust's Hash of values: a Vec<i64> (its length as a usize, then each
    // i64), a u8 slice (the length, then the bytes in one write), a
    // tuple, an Option
    println!("hash vec_i64: {}", join(&all(K0, K1, &|h| vec![1i64, -2, 3].hash(&mut HashAdapter(h)))));
    println!("hash vec_u8: {}", join(&all(K0, K1, &|h| vec![1u8, 2, 3, 4, 5].hash(&mut HashAdapter(h)))));
    println!("hash tuple: {}", join(&all(K0, K1, &|h| (7u32, -1i16, true, 'x').hash(&mut HashAdapter(h)))));
    println!("hash some: {}", join(&all(K0, K1, &|h| Some(42u64).hash(&mut HashAdapter(h)))));
    println!("hash none: {}", join(&all(K0, K1, &|h| None::<u64>.hash(&mut HashAdapter(h)))));

    // ----------------------- finish does not end the hasher (`&self`)
    {
        let mut out = Vec::new();
        for mut h in hashers(K0, K1) {
            h.write(b"abc");
            let a = h.finish();
            h.write_u64(9);
            out.push(a);
            out.push(h.finish());
        }
        println!("finish twice: {}", join(&out));
    }

    // ----------------------------------- such models (a reference
    // population's features)
    let models: Vec<Vec<(usize, i8)>> = vec![
        vec![(105, 1), (1317, 1)],
        vec![(172, 1)],
        vec![(14, -1), (31, 1)],
        vec![(161, -1), (706, 1)],
        vec![(52, -4)],
        vec![(703, -4), (1133, -4)],
        vec![(53, 1), (122, 1), (187, 1), (967, 1)],
        vec![],
        vec![(0, -128), (usize::MAX, 127)],
    ];
    for m in &models {
        let text: Vec<String> = m.iter().map(|(f, c)| format!("{}:{}", f, c)).collect();
        println!("model {}: {}", text.join(","), model_hash(m));
    }
}

/// A `&mut dyn Hasher` as a `Hasher` that `Hash::hash` takes.
struct HashAdapter<'a>(&'a mut dyn Hasher);

impl Hasher for HashAdapter<'_> {
    fn finish(&self) -> u64 {
        self.0.finish()
    }
    fn write(&mut self, b: &[u8]) {
        self.0.write(b)
    }
    fn write_u8(&mut self, v: u8) {
        self.0.write_u8(v)
    }
    fn write_u16(&mut self, v: u16) {
        self.0.write_u16(v)
    }
    fn write_u32(&mut self, v: u32) {
        self.0.write_u32(v)
    }
    fn write_u64(&mut self, v: u64) {
        self.0.write_u64(v)
    }
    fn write_usize(&mut self, v: usize) {
        self.0.write_usize(v)
    }
    fn write_i8(&mut self, v: i8) {
        self.0.write_i8(v)
    }
    fn write_i16(&mut self, v: i16) {
        self.0.write_i16(v)
    }
    fn write_i32(&mut self, v: i32) {
        self.0.write_i32(v)
    }
    fn write_i64(&mut self, v: i64) {
        self.0.write_i64(v)
    }
    fn write_isize(&mut self, v: isize) {
        self.0.write_isize(v)
    }
}
