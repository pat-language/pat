//! k-mer counting: every 21-mer of every read, 2-bit encoded (a k-mer
//! with an N is skipped), counted in a hash map (std's HashMap and its
//! default hasher: no crates).
//!
//! Prints the number of k-mers counted, the number of distinct ones,
//! and the five most frequent (count descending, then code ascending).
//!
//! usage: kmer <reads.fastq>   (build: rustc -O kmer.rs)

use std::collections::HashMap;
use std::io::{BufRead, BufReader};

const K: u32 = 21;

fn main() {
    let path = std::env::args().nth(1).expect("usage: kmer <reads.fastq>");
    let mask: u64 = (1u64 << (2 * K)) - 1;
    let reader = BufReader::new(std::fs::File::open(&path).expect("cannot open"));
    let mut counts: HashMap<u64, u64> = HashMap::new();
    let mut total: u64 = 0;
    for (line_no, line) in reader.lines().enumerate() {
        if line_no % 4 != 1 {
            continue;
        }
        let line = line.expect("cannot read");
        let mut code: u64 = 0;
        let mut valid = 0;
        for c in line.bytes() {
            let b = match c {
                b'A' => 0,
                b'C' => 1,
                b'G' => 2,
                b'T' => 3,
                _ => {
                    valid = 0;
                    code = 0;
                    continue;
                }
            };
            code = ((code << 2) | b) & mask;
            valid += 1;
            if valid >= K {
                *counts.entry(code).or_insert(0) += 1;
                total += 1;
            }
        }
    }
    let mut top: Vec<(u64, u64)> = counts.iter().map(|(c, n)| (*c, *n)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    println!("{} {}", total, counts.len());
    for (code, n) in top.iter().take(5) {
        println!("{} {}", code, n);
    }
}
