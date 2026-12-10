//! Mutation fuzzing over the two paths that write bytes into the user's ROM.
//!
//! Both must reject malformed input with an error rather than panic or write
//! something invented. Deterministic seed, no external fuzzing dependency, and
//! few enough iterations to stay quick in the normal suite — raise the counts
//! if you want a longer run.
use smwe_rom::mwl::{encode_section, MwlFile, MWL_VERSION};

/// xorshift64, so a failure is reproducible from the seed alone.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn mutate(base: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut out = base.to_vec();
    for _ in 0..(1 + (rng.next() % 4)) {
        let i = ((rng.next() >> 32) as usize) % out.len();
        out[i] = (rng.next() >> 40) as u8;
    }
    out
}

fn run_fuzz(name: &str, base: &[u8], iterations: u32, check: impl Fn(&[u8]) -> bool) {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let (mut ok, mut err) = (0usize, 0usize);
    for i in 0..iterations {
        let mutant = mutate(base, &mut rng);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(&mutant)));
        match result {
            Ok(true) => ok += 1,
            Ok(false) => err += 1,
            Err(_) => panic!("{name} panicked on mutant {i}"),
        }
    }
    println!("{name}: {ok} accepted, {err} rejected, 0 panicked");
    assert_eq!(ok + err, iterations as usize);
}

#[test]
fn mutated_mwl_files_never_panic() {
    let base = MwlFile {
        version: MWL_VERSION,
        flags: 0,
        attribution: [0u8; 48],
        sections: [
            vec![0u8; 64],
            encode_section(0, 0x05E000, &[0u8; 32]),
            vec![],
            vec![7, 7],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
    }
    .encode()
    .unwrap();
    run_fuzz("MWL", &base, 4000, |bytes| MwlFile::decode(bytes).is_ok());
}

#[test]
fn mutated_ips_patches_never_panic() {
    let source = vec![0u8; 4096];
    let mut target = source.clone();
    for i in 0..64 {
        target[100 + i] = 0xAB;
    }
    let base = smwe_ips::create_patch(&source, &target).expect("create patch");
    run_fuzz("IPS", &base, 2000, |patch| smwe_ips::apply_patch(&source, patch).is_ok());
}
