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

/// Find the first "STAR" run whose size/complement pair does not validate.
///
/// Lunar Magic requires `(size ^ complement) == 0xFFFF`; a block failing that is
/// a write that did not finish. Random data can contain the bytes for "STAR", so
/// only runs whose neighbours look like a tag are considered.
fn malformed_rats(rom: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i + 8 <= rom.len() {
        if &rom[i..i + 4] == b"STAR" {
            let size = u16::from_le_bytes([rom[i + 4], rom[i + 5]]);
            let comp = u16::from_le_bytes([rom[i + 6], rom[i + 7]]);
            if size ^ comp == 0xFFFF {
                i += 8 + size as usize + 1; // skip the block it protects
                continue;
            }
            // The template is zeros and 0xFF, so every "STAR" here came from an
            // import. One whose size/complement pair does not validate is a block
            // that was written incompletely.
            return Some(i);
        }
        i += 1;
    }
    None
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

/// `import_level` mutates the caller's ROM buffer, so it is the more dangerous of
/// the two MWL entry points: a panic leaves a half-written image, and a silent
/// write of invented bytes corrupts a hack. The decode fuzz above does not reach
/// it, because decode never touches the ROM.
///
/// Every mutant must either be refused with an error or complete, never panic.
#[test]
fn mutated_mwl_imports_never_panic_or_write_past_the_rom() {
    use smwe_rom::mwl::import_level;

    // A 512 KiB image with real free space to allocate into, so the allocator
    // has somewhere to go and the write paths are actually exercised.
    let mut rom_template = vec![0x00u8; 0x80000];
    for start in [0x10000usize, 0x20000, 0x30000, 0x40000] {
        for i in 0..0x4000 {
            rom_template[start + i] = 0xFF;
        }
    }
    // Mark Lunar Magic's palette engine as installed. Without it every mutant is
    // refused at the guard and the write paths never run, which makes the fuzz
    // vacuous - it reported 3000 refused and 0 accepted before this line.
    // $0095E9 in LoROM bank $00 is PC 0x15E9.
    rom_template[0x15E9] = 0x5C;

    let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
    let mut accepted = 0usize;
    let mut refused = 0usize;

    for i in 0..3000u32 {
        let mut rom = rom_template.clone();
        let file = MwlFile {
            version: MWL_VERSION,
            flags: 0,
            attribution: [0u8; 48],
            sections: [
                vec![0u8; 64],
                encode_section(0, 0x05E000, &[0u8; 16]),
                // Export always writes a prefix for sections 1-3, even when the
                // payload is empty, and import decodes them unconditionally. An
                // empty section here is refused as truncated, which is correct -
                // it is not what export produces.
                encode_section(0, 0x00FF_FFFF, &[]), // the no-Layer-2 sentinel
                encode_section(0, 0x05EC00, &[0u8; 4]),
                encode_section(0, 0, &[0u8; 0x202]), // a well-formed palette
                vec![],
                vec![],
                vec![],
                vec![],
            ],
        }
        .encode()
        .unwrap();

        // Mutate the decoded structure, not the container bytes, so mutants stay
        // decodable and actually reach the import paths.
        let mut mutant = match MwlFile::decode(&file) {
            Ok(f) => f,
            Err(_) => continue,
        };
        for _ in 0..(1 + (rng.next() % 4)) {
            let which = (rng.next() >> 32) as usize % 9;
            if mutant.sections[which].is_empty() {
                continue;
            }
            let at = ((rng.next() >> 40) as usize) % mutant.sections[which].len();
            mutant.sections[which][at] = (rng.next() >> 48) as u8;
        }
        let level = ((rng.next() >> 16) as u32) % 0x200;

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            import_level(&mut rom, &mutant, level, 0)
        }));
        match result {
            Ok(Ok(())) => {
                // A successful import must leave every RATS tag it wrote
                // well-formed. A tag whose complement does not validate is a
                // half-written block - Lunar Magic refuses those, and so should
                // anything else reading the ROM.
                if let Some(bad) = malformed_rats(&rom) {
                    panic!("mutant {i} left a malformed RATS tag at {bad:#x}");
                }
                accepted += 1;
            }
            Ok(Err(_)) => refused += 1,
            Err(_) => panic!("import_level panicked on mutant {i}"),
        }
    }
    println!("MWL import: {accepted} accepted, {refused} refused, 0 panicked");
    assert!(accepted + refused > 0, "no mutant reached import_level at all");
}
