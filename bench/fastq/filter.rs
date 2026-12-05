//! FASTQ quality filter: keep the reads whose mean Phred quality (+33)
//! is at least 30 and which hold at most one N; write them out.
//!
//! Prints the number of reads, the number kept, and the bases kept.
//!
//! usage: filter <reads.fastq> <kept.fastq>   (build: rustc -O filter.rs)

use std::io::{BufRead, BufReader, BufWriter, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut f = BufReader::new(std::fs::File::open(&args[1]).expect("cannot open"));
    let mut out = BufWriter::new(std::fs::File::create(&args[2]).expect("cannot create"));
    let (mut reads, mut kept, mut bases) = (0u64, 0u64, 0u64);
    let (mut name, mut seq, mut plus, mut qual) = (String::new(), String::new(), String::new(), String::new());
    loop {
        name.clear();
        if f.read_line(&mut name).expect("cannot read") == 0 {
            break;
        }
        for s in [&mut seq, &mut plus, &mut qual] {
            s.clear();
            f.read_line(s).expect("cannot read");
        }
        reads += 1;
        let q = qual.trim_end_matches('\n');
        let s = seq.trim_end_matches('\n');
        let total: u64 = q.bytes().map(|b| (b - 33) as u64).sum();
        let n_count = s.bytes().filter(|&b| b == b'N').count();
        if total >= 30 * q.len() as u64 && n_count <= 1 {
            out.write_all(name.as_bytes()).unwrap();
            out.write_all(seq.as_bytes()).unwrap();
            out.write_all(plus.as_bytes()).unwrap();
            out.write_all(qual.as_bytes()).unwrap();
            kept += 1;
            bases += s.len() as u64;
        }
    }
    println!("{} {} {}", reads, kept, bases);
}
