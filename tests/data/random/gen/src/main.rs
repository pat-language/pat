//! tests/data/random/expected.txt: the draws std.random must give, made
//! by rand 0.8.5, rand_chacha 0.3.1, rand_core 0.6.4 and rand_pcg 0.3.1
//! (versions pinned in Cargo.toml; Cargo.lock beside it).
//!
//!   cd tests/data/random/gen && cargo run --release > ../expected.txt
//!
//! examples/random.pat prints the same lines with std.random; the test
//! random_matches_rand (src/codegen/mod.rs) compares the two in the
//! interpreter, Cranelift and LLVM, and tools/sweep.sh checks the JIT and
//! wasm against the interpreter. Each line is `label: values`; a float is
//! written as its IEEE 754 bits in hex. Every section draws from one
//! generator in sequence, so a draw that reads one word too many or too
//! few shifts every later line of its section.

use rand::distributions::{Distribution, Uniform};
use rand::seq::{index, SliceRandom};
use rand::{Rng, RngCore, SeedableRng};
use rand_chacha::{ChaCha12Rng, ChaCha20Rng, ChaCha8Rng};
use rand_pcg::Pcg32;

const SEEDS: [u64; 4] = [0, 1, 42, u64::MAX];

fn join<T: ToString>(xs: &[T]) -> String {
    xs.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ")
}

/// 1,000 words, ten a line.
fn words<R: RngCore>(name: &str, seed: u64, r: &mut R) {
    for line in 0..100 {
        let ws: Vec<u32> = (0..10).map(|_| r.next_u32()).collect();
        println!("{} {} {}: {}", name, seed, line * 10, join(&ws));
    }
}

/// next_u32 and next_u64 mixed (one u32, two u64, repeated): a u64 read
/// across the buffer's end at every alignment.
fn mixed<R: RngCore>(name: &str, r: &mut R) {
    for line in 0..20 {
        let mut vs: Vec<String> = Vec::new();
        for _ in 0..5 {
            vs.push(r.next_u32().to_string());
            vs.push(r.next_u64().to_string());
            vs.push(r.next_u64().to_string());
        }
        println!("mixed {} {}: {}", name, line, vs.join(" "));
    }
}

/// randbytes(n) (`fill_bytes`) of several lengths, then one word.
fn bytes<R: RngCore>(name: &str, r: &mut R) {
    for n in [0usize, 1, 3, 4, 5, 7, 8, 9, 13, 16, 33, 255, 256, 300] {
        let mut b = vec![0u8; n];
        r.fill_bytes(&mut b);
        let hex: String = b.iter().map(|x| format!("{:02x}", x)).collect();
        println!("bytes {} {}: {} {}", name, n, hex, r.next_u32());
    }
}

fn main() {
    // ---------------------------------------------------- the generators
    for seed in SEEDS {
        words("chacha8", seed, &mut ChaCha8Rng::seed_from_u64(seed));
        words("chacha12", seed, &mut ChaCha12Rng::seed_from_u64(seed));
        words("chacha20", seed, &mut ChaCha20Rng::seed_from_u64(seed));
        words("pcg32", seed, &mut Pcg32::seed_from_u64(seed));
    }
    // a key of its own: the bytes 0, 1, ..., 31 (ChaCha20 with this key
    // and stream 0 is RFC 8439's block function at nonce 0)
    let key: [u8; 32] = core::array::from_fn(|i| i as u8);
    {
        let mut r = ChaCha8Rng::from_seed(key);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("key chacha8: {}", join(&ws));
        let mut r = ChaCha12Rng::from_seed(key);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("key chacha12: {}", join(&ws));
        let mut r = ChaCha20Rng::from_seed(key);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("key chacha20: {}", join(&ws));
    }
    // Pcg32::new(state, stream)
    for (state, stream) in [(0u64, 0u64), (0xcafef00dd15ea5e5, 0xa02bdbf7bb3c0a7), (u64::MAX, u64::MAX)] {
        let mut r = Pcg32::new(state, stream);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("pcg32_new {} {}: {}", state, stream, join(&ws));
    }
    mixed("chacha8", &mut ChaCha8Rng::seed_from_u64(7));
    mixed("chacha20", &mut ChaCha20Rng::seed_from_u64(7));
    mixed("pcg32", &mut Pcg32::seed_from_u64(7));
    bytes("chacha8", &mut ChaCha8Rng::seed_from_u64(8));
    bytes("pcg32", &mut Pcg32::seed_from_u64(8));

    // ----------------------------------------- streams and word positions
    {
        let mut r = ChaCha8Rng::seed_from_u64(9);
        r.set_stream(5);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("stream 5 fresh: {} pos {}", join(&ws), r.get_word_pos());
        for _ in 0..50 {
            r.next_u32();
        }
        r.set_stream(9);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("stream 9 at 70: {} pos {} stream {}", join(&ws), r.get_word_pos(), r.get_stream());
        r.set_word_pos(1000003);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("word_pos 1000003: {} pos {}", join(&ws), r.get_word_pos());
        r.set_word_pos(127);
        let ws: Vec<u64> = (0..3).map(|_| r.next_u64()).collect();
        println!("word_pos 127 u64: {} pos {}", join(&ws), r.get_word_pos());
        let mut r = ChaCha20Rng::seed_from_u64(9);
        r.set_stream(u64::MAX);
        r.set_word_pos(64 * 1000 + 5);
        let ws: Vec<u32> = (0..20).map(|_| r.next_u32()).collect();
        println!("chacha20 stream max pos 64005: {} pos {}", join(&ws), r.get_word_pos());
    }

    // ------------------------------------------------- integer ranges
    // gen_range on i64 (as u64, usize and isize: one next_u64 a try)
    let spans: [u64; 22] = [
        1,
        2,
        3,
        6,
        7,
        10,
        100,
        1000,
        1_000_000_007,
        (1 << 31) - 1,
        1 << 31,
        (1 << 31) + 1,
        (1 << 32) - 1,
        1 << 32,
        (1 << 32) + 1,
        (1 << 53) + 1,
        (1 << 62) + 3,
        (1 << 63) - 1,
        1 << 63,
        (1 << 63) + 1,
        u64::MAX - 1,
        u64::MAX,
    ];
    let mut r = ChaCha8Rng::seed_from_u64(2024);
    for low in [0i64, -5, i64::MIN, 1 << 40] {
        for span in spans {
            // spans that fit above low
            let high = (low as i128) + span as i128;
            if high > i64::MAX as i128 + 1 {
                continue;
            }
            if high <= i64::MAX as i128 {
                let h = high as i64;
                let vs: Vec<i64> = (0..12).map(|_| r.gen_range(low..h)).collect();
                println!("randrange {} {}: {}", low, h, join(&vs));
            }
            let h = (high - 1) as i64;
            let vs: Vec<i64> = (0..12).map(|_| r.gen_range(low..=h)).collect();
            println!("randint {} {}: {}", low, h, join(&vs));
        }
    }
    // the whole i64 range
    let vs: Vec<i64> = (0..12).map(|_| r.gen_range(i64::MIN..=i64::MAX)).collect();
    println!("randint {} {}: {}", i64::MIN, i64::MAX, join(&vs));
    // gen_range on u32 and i32 (one next_u32 a try)
    let spans32: [u64; 14] = [1, 2, 3, 6, 7, 10, 100, 1000, 1_000_000_007, (1 << 31) - 1, 1 << 31, (1 << 31) + 1, (1 << 32) - 1, 1 << 32];
    let mut r = Pcg32::seed_from_u64(2025);
    for span in spans32 {
        if span < (1 << 32) {
            let vs: Vec<u32> = (0..12).map(|_| r.gen_range(0..span as u32)).collect();
            println!("randrange32 0 {}: {}", span, join(&vs));
        }
        let vs: Vec<u32> = (0..12).map(|_| r.gen_range(0..=(span - 1) as u32)).collect();
        println!("randint32 0 {}: {}", span - 1, join(&vs));
        let low = i32::MIN;
        let h = (low as i64 + span as i64 - 1) as i32;
        let vs: Vec<i32> = (0..12).map(|_| r.gen_range(low..=h)).collect();
        println!("randint32 {} {}: {}", low, h, join(&vs));
        if span <= 1 << 31 {
            let vs: Vec<i32> = (0..12).map(|_| r.gen_range(-7..(-7 + span as i64) as i32)).collect();
            println!("randrange32 -7 {}: {}", -7 + span as i64, join(&vs));
        }
    }
    // Uniform::new (the exact rejection zone) on i64 and u32
    let mut r = ChaCha12Rng::seed_from_u64(2026);
    for (a, b) in [(0i64, 1i64), (0, 6), (-3, 1000), (0, 1_000_000_007), (0, 1 << 33), (i64::MIN, i64::MAX), (5, (1 << 62) + 7)] {
        let d = Uniform::new(a, b);
        let vs: Vec<i64> = (0..12).map(|_| d.sample(&mut r)).collect();
        println!("uniform_int {} {}: {}", a, b, join(&vs));
    }
    for (a, b) in [(0u32, 1u32), (0, 6), (3, 1000), (0, 1_000_000_007), (0, 3_000_000_000), (0, u32::MAX)] {
        let d = Uniform::new(a, b);
        let vs: Vec<u32> = (0..12).map(|_| d.sample(&mut r)).collect();
        println!("uniform_int32 {} {}: {}", a, b, join(&vs));
    }
    {
        let d = Uniform::new_inclusive(0u32, u32::MAX);
        let vs: Vec<u32> = (0..6).map(|_| d.sample(&mut r)).collect();
        println!("uniform_int32_incl 0 4294967295: {}", join(&vs));
        let d = Uniform::new_inclusive(i64::MIN, i64::MAX);
        let vs: Vec<i64> = (0..6).map(|_| d.sample(&mut r)).collect();
        println!("uniform_int_incl {} {}: {}", i64::MIN, i64::MAX, join(&vs));
        let d = Uniform::new_inclusive(i32::MIN, i32::MAX);
        let vs: Vec<i32> = (0..6).map(|_| d.sample(&mut r)).collect();
        println!("uniform_int32_incl {} {}: {}", i32::MIN, i32::MAX, join(&vs));
    }

    // ------------------------------------------------------- booleans
    let mut r = ChaCha8Rng::seed_from_u64(2027);
    let ps: [f64; 12] = [0.0, 1.0, 0.5, 0.1, 1.0 / 3.0, 0.75, 0.999999, 1e-300, 1.0 - f64::EPSILON / 2.0, 1.0 - f64::EPSILON, 5e-324, 0.25];
    for p in ps {
        let bs: String = (0..40).map(|_| if r.gen_bool(p) { '1' } else { '0' }).collect();
        println!("gen_bool {:016x}: {} {}", p.to_bits(), bs, r.next_u32());
    }
    for (n, d) in [(0u32, 1u32), (1, 1), (1, 3), (2, 3), (7, 10), (4294967294, 4294967295)] {
        let bs: String = (0..40).map(|_| if r.gen_ratio(n, d) { '1' } else { '0' }).collect();
        println!("gen_ratio {} {}: {} {}", n, d, bs, r.next_u32());
    }

    // --------------------------------------------------------- floats
    let mut r = ChaCha20Rng::seed_from_u64(2028);
    for line in 0..10 {
        let vs: Vec<String> = (0..10).map(|_| format!("{:016x}", r.gen::<f64>().to_bits())).collect();
        println!("random {}: {}", line, vs.join(" "));
    }
    for line in 0..5 {
        let vs: Vec<String> = (0..10).map(|_| format!("{:08x}", r.gen::<f32>().to_bits())).collect();
        println!("random_f32 {}: {}", line, vs.join(" "));
    }
    let ranges: [(f64, f64); 9] = [
        (0.0, 1.0),
        (-1.0, 1.0),
        (10.0, 20.5),
        (-1e-300, 1e-300),
        (1.0, 1.0 + f64::EPSILON),
        (0.0, 5e-324),
        (-3.5, -3.25),
        (1e300, 1.5e300),
        (100.0, 100.00000000000003),
    ];
    for (a, b) in ranges {
        let vs: Vec<String> = (0..10).map(|_| format!("{:016x}", r.gen_range(a..b).to_bits())).collect();
        println!("uniform {:016x} {:016x}: {} {}", a.to_bits(), b.to_bits(), vs.join(" "), r.next_u32());
    }

    // ---------------------------------------------- sequences
    let mut r = ChaCha8Rng::seed_from_u64(2029);
    for n in [0usize, 1, 2, 3, 10, 100, 1000] {
        let mut xs: Vec<usize> = (0..n).collect();
        xs.shuffle(&mut r);
        let shown: Vec<usize> = xs.iter().copied().take(40).collect();
        let sum: usize = xs.iter().enumerate().map(|(i, x)| i * x).sum();
        println!("shuffle {}: {} sum {} {}", n, join(&shown), sum, r.next_u32());
    }
    for n in [1usize, 2, 5, 1000, 100000] {
        let xs: Vec<usize> = (0..n).map(|i| i * 7).collect();
        let vs: Vec<usize> = (0..12).map(|_| *xs.choose(&mut r).unwrap()).collect();
        println!("choose {}: {}", n, join(&vs));
    }
    let empty: Vec<usize> = Vec::new();
    println!("choose 0: {}", if empty.choose(&mut r).is_none() { "None" } else { "Some" });
    // index::sample: Floyd's (fully shuffled below 50 values, else
    // shuffled after), the in-place partial shuffle, rejection (u32's
    // Uniform; usize's above u32::MAX), by rand's f32 rule
    let cases: [(usize, usize); 25] = [
        (0, 0),
        (1, 0),
        (1, 1),
        (5, 5),
        (10, 3),
        (1000, 11),
        (1000, 12),
        (100, 12),
        (100, 20),
        (1000, 49),
        (1000, 50),
        (10000, 60),
        (6359, 60),
        (6360, 60),
        (1000, 500),
        (1000, 1000),
        (53999, 200),
        (54000, 200),
        (100000, 300),
        (600000, 20),
        (1000000, 100),
        (600000, 5000),
        (500000, 20000),
        (4294967295, 7),
        (4294967301, 5),
    ];
    for (length, amount) in cases {
        let vs = index::sample(&mut r, length, amount).into_vec();
        let shown: Vec<usize> = vs.iter().copied().take(30).collect();
        let sum: usize = vs.iter().enumerate().map(|(i, x)| (i + 1).wrapping_mul(*x)).fold(0, usize::wrapping_add);
        println!("sample {} {}: {} sum {} {}", length, amount, join(&shown), sum, r.next_u32());
    }
    let xs: Vec<usize> = (0..200).map(|i| i * i).collect();
    for k in [0usize, 1, 5, 50, 199, 200, 300] {
        let vs: Vec<usize> = xs.choose_multiple(&mut r, k).copied().collect();
        let shown: Vec<usize> = vs.iter().copied().take(30).collect();
        println!("choose_multiple 200 {}: {} n {} {}", k, join(&shown), vs.len(), r.next_u32());
    }
}
