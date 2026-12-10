//! Every changed region must survive a create -> apply round trip, including
//! mixed-byte regions and regions larger than the 16-bit record fields.
use smwe_ips::{apply_patch, create_patch};

fn round_trip(source: &[u8], target: &[u8]) {
    let patch = create_patch(source, target).expect("patch creation failed");
    let applied = apply_patch(source, &patch).expect("apply failed");
    assert_eq!(applied, target, "round trip lost bytes");
}

#[test]
fn mixed_byte_region_round_trips() {
    let source = vec![0u8; 22];
    let mut target = vec![0u8; 22];
    // One 6-byte changed region whose most common byte is only half of it.
    target[16..22].copy_from_slice(b"AAAAAB");
    round_trip(&source, &target);
}

#[test]
fn region_larger_than_16bit_field_round_trips() {
    let source = vec![0u8; 70_000];
    let mut target = source.clone();
    for (i, byte) in target.iter_mut().enumerate() {
        *byte = ((i % 251) as u8).wrapping_add(1);
    }
    round_trip(&source, &target);
}

#[test]
fn uniform_region_still_uses_rle() {
    let source = vec![0u8; 200];
    let mut target = vec![0u8; 200];
    target[50..150].fill(0xAB);
    let patch = create_patch(&source, &target).expect("patch creation failed");
    // A 100-byte run must stay compact: offset(3) + size(2) + count(2) + byte(1).
    assert!(patch.len() < 20, "uniform run was not RLE-encoded: {} bytes", patch.len());
    round_trip(&source, &target);
}
