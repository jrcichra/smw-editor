//! Exercises the patch crates against real ROM-sized data, the way the
//! editor's Export BPS/IPS actions do: base image, edited image, patch,
//! apply, compare.
//!
//! Like the repo's other real-ROM tests these are `#[ignore]`d and run with
//! `ROM_PATH=/path/to/rom.smc cargo test --test patch_real_rom -- --ignored`.
use smw_editor::config_path;
use smwe_bps::{create_patch as bps_patch, decode_number};

fn load_rom() -> Vec<u8> {
    let path = std::env::var("ROM_PATH").expect("set ROM_PATH");
    std::fs::read(&path).expect("read ROM")
}

/// Replay a BPS patch with the linear-algorithm semantics every applier uses.
fn apply_bps(patch: &[u8], source: &[u8]) -> Vec<u8> {
    let mut pos = 4;
    let read = |pos: &mut usize| {
        let mut c = std::io::Cursor::new(&patch[*pos..]);
        let v = decode_number(&mut c).expect("decode");
        *pos += c.position() as usize;
        v
    };
    let src_size = read(&mut pos) as usize;
    let tgt_size = read(&mut pos) as usize;
    let meta = read(&mut pos) as usize;
    assert_eq!(src_size, source.len());
    pos += meta;
    let mut out = vec![0u8; tgt_size];
    let mut w = 0;
    while w < tgt_size {
        let cmd = read(&mut pos);
        let n = (cmd >> 2) as usize + 1;
        match cmd & 3 {
            0 => out[w..w + n].copy_from_slice(&source[w..w + n]),
            1 => {
                out[w..w + n].copy_from_slice(&patch[pos..pos + n]);
                pos += n;
            }
            op => panic!("opcode {op}"),
        }
        w += n;
    }
    out
}

#[test]
#[ignore]
fn ips_round_trips_a_real_rom_edit() {
    let base = load_rom();
    let mut edited = base.clone();
    // A realistic edit: rewrite one level's worth of bytes in the middle.
    let start = base.len() / 3;
    for (i, b) in edited[start..start + 0x2000].iter_mut().enumerate() {
        *b = b.wrapping_add(i as u8);
    }
    let patch = smwe_ips::create_patch(&base, &edited).expect("create IPS patch");
    let applied = smwe_ips::apply_patch(&base, &patch).expect("apply IPS patch");
    assert_eq!(applied, edited, "IPS round trip lost bytes on a real ROM");
}

#[test]
#[ignore]
fn bps_round_trips_a_real_rom_edit() {
    let base = load_rom();
    let mut edited = base.clone();
    let start = base.len() / 2;
    edited[start..start + 0x4000].fill(0xA5);
    let patch = bps_patch(&base, &edited).expect("create BPS patch");

    // The footer checksum must cover everything but its own four bytes.
    let stored = u32::from_le_bytes(patch[patch.len() - 4..].try_into().unwrap());
    assert_eq!(stored, crc32(&patch[..patch.len() - 4]), "BPS patch checksum range is wrong");

    assert_eq!(apply_bps(&patch, &base), edited, "BPS round trip lost bytes on a real ROM");
}

fn crc32(data: &[u8]) -> u32 {
    // Same table the crate uses, so this test does not depend on the `crc` crate.
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFF;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

#[test]
fn config_dir_helper_is_unaffected_by_the_patch_work() {
    // Sanity: the patch tests share a process with the settings code, which now
    // reads config_path. Make sure that module still behaves.
    let p = config_path::store_path("x.json");
    assert!(p.is_absolute());
}
