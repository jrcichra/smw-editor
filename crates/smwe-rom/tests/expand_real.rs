use smwe_rom::{
    rom_expansion::{expand_rom, expansion_targets, has_smc_header, smc_header_offset},
    snes_utils::rom::Rom,
};

/// The ROM is a real 2 MB LoROM hack. Expansion must work on a genuine
/// image, not just the synthetic fixtures, and must keep the ROM parseable.
#[test]
#[ignore]
fn expand_a_real_2mb_rom() {
    let path = std::env::var("ROM_PATH").expect("set ROM_PATH");
    let raw = std::fs::read(&path).expect("read ROM");
    println!("file {} bytes, SMC header? {}", raw.len(), has_smc_header(&raw));
    assert!(has_smc_header(&raw), "the test ROM carries a 512-byte header");
    assert_eq!(smc_header_offset(&raw), 0x200);

    let body = &raw[smc_header_offset(&raw)..];
    let rom = Rom::new(body.to_vec()).expect("parse headerless body");
    println!("body {:#X}, targets offered {:?}", rom.bytes().len(), expansion_targets(rom.bytes().len()));
    assert_eq!(rom.bytes().len(), 0x20_0000, "2 MB is an accepted expansion source");

    let expanded = expand_rom(&rom, 0x40_0000).expect("2 MB must expand to 4 MB");
    let bytes = expanded.bytes();
    assert_eq!(bytes.len(), 0x40_0000);

    // The appended half must be untouched $FF fill.
    assert!(bytes[0x20_0000..].iter().all(|&b| b == 0xFF), "new space must be $FF");
    // The original content must be preserved apart from the 5 header bytes.
    assert_eq!(&bytes[..0x7FD7], &body[..0x7FD7], "content before the size byte changed");

    // It must still re-parse, and the new space must be usable free space.
    let reparsed = Rom::new(bytes.to_vec()).expect("expanded image must re-parse");
    let _ = smwe_rom::internal_header::RomInternalHeader::parse(&reparsed).expect("header must parse");
    let free = smwe_rom::freespace::find_free_space(bytes, 0x1000, 0x20_0000, 0);
    println!("free space found in the new half at {:?}", free.map(|v| format!("{v:#X}")));
    assert!(free.is_some(), "the appended space must be findable as free space");
}
