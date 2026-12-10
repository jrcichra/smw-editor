//! BPS (Binary Patch) format implementation
//! Allows creation of BPS patches for ROM distribution

use std::io::Write;

use thiserror::Error;

mod encoding;
pub use encoding::*;

#[derive(Debug, Error)]
pub enum BpsError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid patch data")]
    InvalidPatch,
}

/// Creates a BPS patch that transforms source into target
///
/// This uses the linear algorithm which is simpler but may create larger patches
/// compared to the delta algorithm used by Flips.
pub fn create_patch(source: &[u8], target: &[u8]) -> Result<Vec<u8>, BpsError> {
    let mut patch = Vec::new();

    // Write header
    patch.write_all(b"BPS1")?;

    // Write sizes
    encode_number(source.len() as u64, &mut patch)?;
    encode_number(target.len() as u64, &mut patch)?;

    // Write metadata
    encode_number(0, &mut patch)?;

    // Calculate checksums
    let source_crc = crc32_sum(source);
    let target_crc = crc32_sum(target);

    // Encode patch commands
    let mut source_offset = 0;
    let mut target_offset = 0;

    while target_offset < target.len() {
        // Try to use SourceRead for matching bytes
        if source_offset < source.len() && source[source_offset] == target[target_offset] {
            let mut length = 0;
            while source_offset + length < source.len()
                && target_offset + length < target.len()
                && source[source_offset + length] == target[target_offset + length]
                && length < 0x1000000
            // Reasonable limit
            {
                length += 1;
            }

            // Encode SourceRead command
            let cmd = (length - 1) << 2;
            encode_number(cmd as u64, &mut patch)?;
            source_offset += length;
            target_offset += length;
        } else {
            // Use TargetRead for differing bytes
            let mut length = 0;
            while target_offset + length < target.len()
                && (source_offset + length >= source.len()
                    || source[source_offset + length] != target[target_offset + length])
                && length < 0x1000000
            {
                length += 1;
            }

            if length == 0 {
                length = 1;
            }

            // Encode TargetRead command
            let cmd = 1 | ((length - 1) << 2);
            encode_number(cmd as u64, &mut patch)?;
            patch.write_all(&target[target_offset..target_offset + length])?;
            target_offset += length;
            source_offset += length;
        }
    }

    // Write footer. The patch checksum covers every byte except its own last
    // four, so it must be taken after the source and target checksums are
    // already in the buffer.
    patch.write_all(&source_crc.to_le_bytes())?;
    patch.write_all(&target_crc.to_le_bytes())?;
    let patch_crc = crc32_sum(&patch);
    patch.write_all(&patch_crc.to_le_bytes())?;

    Ok(patch)
}

/// Calculate CRC32 checksum
fn crc32_sum(data: &[u8]) -> u32 {
    let crc = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC);
    let mut digest = crc.digest();
    digest.update(data);
    digest.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_patch() {
        let source = b"Hello World";
        let target = b"Hello Rust!";

        let patch = create_patch(source, target).expect("patch creation failed");

        // Should have BPS1 header, sizes, metadata, commands, and footer
        assert!(patch.starts_with(b"BPS1"));
        assert!(patch.len() > 16); // At least header + footer
    }

    #[test]
    fn test_identical_files() {
        let data = b"Same content";
        let patch = create_patch(data, data).expect("patch creation failed");

        assert!(patch.starts_with(b"BPS1"));
    }

    /// The patch checksum must cover every byte except its own trailing four.
    /// Taking it earlier (over `patch[..len-12]`) makes every patcher reject
    /// the file.
    #[test]
    fn patch_crc_covers_everything_but_its_own_footer() {
        for (source, target) in fixtures() {
            let patch = create_patch(&source, &target).expect("patch creation failed");
            let stored = u32::from_le_bytes(patch[patch.len() - 4..].try_into().unwrap());
            assert_eq!(stored, crc32_sum(&patch[..patch.len() - 4]), "bad patch CRC for {source:?}");
        }
    }

    /// Replay the patch with the linear-algorithm semantics every BPS applier
    /// uses: SourceRead copies from the source at the current write offset,
    /// TargetRead copies literal bytes out of the patch.
    fn apply_linear(patch: &[u8], source: &[u8]) -> Vec<u8> {
        let mut pos = 4;
        let read = |pos: &mut usize| {
            let mut cursor = std::io::Cursor::new(&patch[*pos..]);
            let value = decode_number(&mut cursor).expect("decode failed");
            *pos += cursor.position() as usize;
            value
        };

        let source_size = read(&mut pos) as usize;
        let target_size = read(&mut pos) as usize;
        let metadata = read(&mut pos) as usize;
        assert_eq!(source_size, source.len());
        pos += metadata;

        let mut out = vec![0u8; target_size];
        let mut write_offset = 0;
        while write_offset < target_size {
            let cmd = read(&mut pos);
            let bytespan = (cmd >> 2) as usize + 1;
            match cmd & 3 {
                0 => out[write_offset..write_offset + bytespan]
                    .copy_from_slice(&source[write_offset..write_offset + bytespan]),
                1 => {
                    out[write_offset..write_offset + bytespan].copy_from_slice(&patch[pos..pos + bytespan]);
                    pos += bytespan;
                }
                opcode => panic!("unsupported opcode {opcode}"),
            }
            write_offset += bytespan;
        }
        out
    }

    #[test]
    fn patches_replay_to_the_target() {
        for (source, target) in fixtures() {
            let patch = create_patch(&source, &target).expect("patch creation failed");
            assert_eq!(apply_linear(&patch, &source), target, "replay mismatch for {source:?}");
        }
    }

    /// Source/target pairs covering same-size edits, growth, shrink, an insert
    /// in the middle, and an empty source.
    fn fixtures() -> Vec<(Vec<u8>, Vec<u8>)> {
        vec![
            (b"Hello World".to_vec(), b"Hello Rust!".to_vec()),
            ((0u8..=255).cycle().take(4096).collect(), vec![0xFFu8; 4096]),
            (b"ABCDEF".to_vec(), b"ABCDEFXYZ".to_vec()),
            (b"ABCDEFGH".to_vec(), b"AB".to_vec()),
            (b"ABCDEFGHIJ".to_vec(), b"ABCDEzzFGHIJ".to_vec()),
            (Vec::new(), b"ABC".to_vec()),
        ]
    }
}
