//! Lunar Magic `.mwl` level file import/export.
//!
//! MWL is FuSoYa's level-exchange format for Super Mario World: one file holds
//! everything Lunar Magic needs to recreate a level (secondary header, Layer 1
//! objects, Layer 2 objects or background tilemap, sprites) plus placeholder
//! sections for palettes, secondary entrances and ExGFX/bypass data, a
//! documented ExAnimation section (section 6) carrying this editor's native
//! ExAnimation encoding (see [`crate::exanimation`]), and a documented
//! Direct Map16 section (section 8) carrying this editor's native Direct
//! Map16 encoding (see [`crate::direct_map16`]).
//!
//! # Format (binary MWL v3.63, clean-room description)
//!
//! * 0x40-byte header: signature `LM`, version `u16` (3.63 = `0x0363`),
//!   directory offset `u32`, directory byte-length `u32`, flags `u32`,
//!   48-byte comment block.
//! * Directory at the offset: entries of `(u32 file_offset, u32 byte_length)`.
//!   Real Lunar Magic 3.63 writes exactly 8; this editor's own Direct Map16
//!   extension adds a ninth (section 8). The decoder tolerates fewer or
//!   more entries.
//! * Section 8 (Direct Map16, editor-native extension): a `direct_map16`
//!   payload encoding only this level's objects. On import, a non-empty
//!   section 8 replaces the target level's Direct Map16 objects; an empty
//!   section leaves existing data untouched.
//! * Section 0 (level info): exactly 0x40 bytes — level number `u16`,
//!   4-byte secondary header, 1-byte flags, 4-byte midway fields, main
//!   entrance X/Y, Layer 2 scroll-extension byte, the rest reserved.
//! * Sections 1-3 (Layer 1, Layer 2, sprites): 8-byte prefix of `(u32
//!   descriptor, u32 source_address)` followed by the payload (the sprite
//!   prefix is all zeros). The Layer 1 payload is the 5-byte primary header
//!   plus the terminated object stream; the Layer 2 payload is the 5-byte
//!   Layer 2 header plus the object stream, *or* — when the source address
//!   is in bank `$FF` — an 0x800-byte little-endian tilemap. The sprite
//!   payload is the 1-byte sprite header plus the terminated sprite stream.
//! * Layer 2 backgrounds are the tricky part. In the ROM they are 0x360
//!   low-byte entries (LC-RLE1) plus a single shared high byte (page 0/1)
//!   chosen by the game from the pointer value (`$E8FE` boundary in bank
//!   `$0C`). In the MWL they expand to 1,024 little-endian Map16 words:
//!   legacy entries `0x000..0x1AF` map to words `0x000..0x1AF`, entries
//!   `0x1B0..0x35F` map to words `0x200..0x3AF`, unused words are zero, and
//!   the descriptor is `$08` (high byte 0) or `$18` (high byte 1).
//!
//! # Scope of this module (v1)
//!
//! Vanilla levels only: legacy Layer 2 backgrounds and object layers,
//! sprites, primary/secondary headers, this editor's native ExAnimation
//! section, and the ExGFX/bypass section (file references + bypass
//! overrides in Lunar Magic's section-7 format: import inserts the
//! referenced files into free space and re-homes the bypass record to the
//! target level). Palette and secondary entrances sections are exported
//! empty and rejected on import when non-empty. RATS-tagged and

//! LC_LZ2/LC_LZ3-compressed streams are not produced (LC-RLE1 is what the
//! vanilla ROM uses).

use thiserror::Error;

use crate::{
    compression::lc_rle1,
    direct_map16::{self, DirectMap16Data},
    exanimation::{self, ExAnimationData},
    exgfx, freespace,
    level::{
        dimensions::VANILLA_HORIZONTAL_HEIGHT_TILES,
        headers::{SecondaryHeader, SECONDARY_HEADER_SIZE},
        Layer2Data, Level, LAYER2_HEADER_SIZE, PRIMARY_HEADER_SIZE, SPRITE_HEADER_SIZE,
    },
    snes_utils::{
        addr::{AddrPc, AddrSnes},
        rom::{Rom, RomError},
        rom_slice::SnesSlice,
    },
    SmwRom,
};

// -------------------------------------------------------------------------------------------------
// Constants
// -------------------------------------------------------------------------------------------------

/// Lunar Magic version stamped into exported files (3.63).
pub const MWL_VERSION: u16 = 0x0363;

/// Byte offset of the section directory in a canonical MWL file.
pub const MWL_DIRECTORY_OFFSET: u32 = 0x40;
/// Byte offset where section data begins: right after the directory.
pub const MWL_DATA_OFFSET: u32 = MWL_DIRECTORY_OFFSET + (SECTION_COUNT as u32) * 8;

/// Section indexes in the MWL directory.
pub const SECTION_LEVEL_INFO: usize = 0;
pub const SECTION_LAYER1: usize = 1;
pub const SECTION_LAYER2: usize = 2;
pub const SECTION_SPRITES: usize = 3;
pub const SECTION_PALETTE: usize = 4;
pub const SECTION_SECONDARY_ENTRANCES: usize = 5;
pub const SECTION_EXANIMATION: usize = 6;
pub const SECTION_EXGFX_BYPASS: usize = 7;
pub const SECTION_COUNT: usize = 9;
/// Section 8 (editor-native extension): Direct Map16 objects for this level.
///
/// Real Lunar Magic 3.63 files carry exactly eight sections; a ninth
/// directory entry is this editor's own extension, documented in the
/// Direct Map16 row of `docs/LUNAR_MAGIC_PARITY.md`. Section 8 holds a
/// `direct_map16` payload (see that module) encoding only this level's
/// objects. `MwlFile::encode` only emits the ninth entry when section 8 is
/// non-empty, so files without Direct Map16 objects keep LM's exact
/// 8-entry shape. On import, a non-empty section 8 replaces the target
/// level's Direct Map16 objects; an empty section leaves existing data
/// untouched.
pub const SECTION_DIRECT_MAP16: usize = 8;

/// Exact size of the level-info section.
pub const LEVEL_INFO_SIZE: usize = 0x40;

/// Size of the section prefix `(u32 descriptor, u32 source_address)`.
pub const SECTION_PREFIX_SIZE: usize = 8;

/// Bank byte marking a Layer 2 source address as a background tilemap.
pub const LAYER2_BG_BANK: u8 = 0xFF;
// The background Map16 bank boundary and pointer→bank helper live with the
// background tilemap model; re-exported here for existing users.
pub use crate::level::background::{bg_high_byte_for_pointer, LAYER2_BG_HIGH_BOUNDARY};

/// Decompressed size of a legacy Layer 2 background's low-byte plane.
pub const BG_LEGACY_LEN: usize = 0x360;
/// Word count of the MWL Layer 2 background tilemap.
pub const BG_WORD_COUNT: usize = 0x400;
/// Byte size of the MWL Layer 2 background tilemap payload.
pub const BG_MWL_PAYLOAD_LEN: usize = BG_WORD_COUNT * 2;

/// Descriptor for a legacy Layer 2 background with high byte 0.
pub const BG_DESCRIPTOR_HIGH0: u32 = 0x08;
/// Descriptor for a legacy Layer 2 background with high byte 1.
pub const BG_DESCRIPTOR_HIGH1: u32 = 0x18;

/// Layer 2 source-address sentinel meaning "no Layer 2".
const LAYER2_NONE_SENTINEL: u32 = 0xFFFFFF;

/// Comment block Lunar Magic 3.63 writes (3 lines of 16 bytes).
fn mwl_attribution() -> [u8; 48] {
    let mut out = [0u8; 48];
    let line1 = b"Lunar Magic 3.63";
    let line2 = b"  @2024 FuSoYa  ";
    let line3 = b"Defender of Relm";
    out[..line1.len()].copy_from_slice(line1);
    out[16..16 + line2.len()].copy_from_slice(line2);
    out[32..32 + line3.len()].copy_from_slice(line3);
    out
}

// -------------------------------------------------------------------------------------------------
// Errors
// -------------------------------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum MwlError {
    #[error("Not an MWL file: missing 'LM' signature")]
    BadSignature,
    #[error("MWL file is truncated (needed {needed} bytes, have {have})")]
    Truncated { needed: usize, have: usize },
    #[error("MWL directory entry {0} is out of bounds")]
    BadDirectoryEntry(usize),
    #[error("Level-info section must be exactly 0x40 bytes, got {0}")]
    BadLevelInfoSize(usize),
    #[error("Section {0} prefix is truncated")]
    BadSectionPrefix(usize),
    #[error("Section {0} is shorter than its payload prefix claims")]
    BadSectionPayload(usize),
    #[error("Layer 2 background tilemap must be exactly 0x800 bytes, got {0:#X}")]
    BadBackgroundSize(usize),
    #[error("Layer 2 background words use mixed high bytes; vanilla levels use a single page")]
    MixedBackgroundHighByte,
    #[error("secondary entrance {0:#04X} is outside the vanilla 0x000-0x1FF range")]
    BadEntranceId(u16),
    #[error("this level uses Lunar Magic v3.00 secondary-entrance options, which this importer does not model; the ROM was left unchanged")]
    UnsupportedEntranceExtension,
    #[error("Layer {0} payload is too short for its header")]
    ShortLayerPayload(u8),
    #[error("Level number {0:#X} is out of range")]
    BadLevelNumber(u32),
    #[error("No free space for {0} ({1} bytes needed)")]
    NoFreeSpace(&'static str, usize),
    #[error("this ROM does not have Lunar Magic's palette engine installed ($0095E9 is not $5C); the custom palette lives at $0EF600, which is vanilla bank-$0E data without it, so writing there would corrupt the game; the ROM was left unchanged")]
    NoPaletteEngine,
    #[error("Invalid SNES address {0:#X}")]
    BadAddress(u32),
    #[error("Bad ExAnimation section: {0}")]
    BadExAnimation(#[from] exanimation::ExAnimError),
    #[error("ExGFX/bypass section: {0}")]
    ExGfx(#[from] crate::exgfx::ExGfxError),

    #[error("Bad Direct Map16 section: {0}")]
    BadDirectMap16(#[from] direct_map16::Dm16Error),
    #[error("Bad dynamic level height: {0}")]
    BadLevelHeight(#[from] crate::level::dimensions::LevelHeightError),
    #[error("ROM error: {0}")]
    Rom(#[from] RomError),
}

// -------------------------------------------------------------------------------------------------
// Container
// -------------------------------------------------------------------------------------------------

/// A decoded `.mwl` file: header fields plus the raw sections.
///
/// Real Lunar Magic 3.63 files have exactly eight directory entries; this
/// editor's own Direct Map16 extension adds a ninth (see
/// [`SECTION_DIRECT_MAP16`]). Decode tolerates files with fewer entries and
/// never rejects longer directories.
#[derive(Debug, Clone)]
pub struct MwlFile {
    pub version: u16,
    pub flags: u32,
    pub attribution: [u8; 48],
    /// Raw section payloads in directory order (level info, L1, L2,
    /// sprites, palette, secondary entrances, ExAnimation, ExGFX/bypass,
    /// Direct Map16).
    pub sections: [Vec<u8>; SECTION_COUNT],
}

impl MwlFile {
    /// Decode an MWL file from its bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, MwlError> {
        // Minimum viable file: header + 8 directory entries (real Lunar
        // Magic shape); the ninth entry is optional.
        if bytes.len() < MWL_DIRECTORY_OFFSET as usize + 8 * 8 {
            return Err(MwlError::Truncated { needed: MWL_DIRECTORY_OFFSET as usize + 8 * 8, have: bytes.len() });
        }
        if &bytes[0..2] != b"LM" {
            return Err(MwlError::BadSignature);
        }
        let version = u16::from_le_bytes([bytes[2], bytes[3]]);
        let dir_offset = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let dir_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let flags = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
        let mut attribution = [0u8; 48];
        attribution.copy_from_slice(&bytes[16..64]);

        if dir_offset + dir_len > bytes.len() || dir_len % 8 != 0 {
            return Err(MwlError::Truncated { needed: dir_offset + dir_len, have: bytes.len() });
        }
        // Read up to SECTION_COUNT directory entries. Real Lunar Magic 3.63
        // files carry exactly eight; a ninth is this editor's Direct Map16
        // extension (see SECTION_DIRECT_MAP16). Longer directories are
        // tolerated: extra entries are ignored.
        let mut sections: [Vec<u8>; SECTION_COUNT] = Default::default();
        for i in 0..(dir_len / 8).min(SECTION_COUNT) {
            let e = dir_offset + i * 8;
            let offset = u32::from_le_bytes(bytes[e..e + 4].try_into().unwrap()) as usize;
            let length = u32::from_le_bytes(bytes[e + 4..e + 8].try_into().unwrap()) as usize;
            if offset.checked_add(length).is_none_or(|end| end > bytes.len()) {
                return Err(MwlError::BadDirectoryEntry(i));
            }
            sections[i] = bytes[offset..offset + length].to_vec();
        }
        Ok(Self { version, flags, attribution, sections })
    }

    /// Encode this file to its canonical byte layout.
    ///
    /// Compatibility: the ninth directory entry (Direct Map16) is only
    /// emitted when section 8 is non-empty. Files without Direct Map16
    /// objects therefore keep Lunar Magic 3.63's exact 8-entry directory
    /// shape; files that use the feature carry the documented extension.
    pub fn encode(&self) -> Result<Vec<u8>, MwlError> {
        let dir_entries = if self.sections[SECTION_DIRECT_MAP16].is_empty() { 8 } else { SECTION_COUNT };
        let data_start = MWL_DIRECTORY_OFFSET as usize + dir_entries * 8;
        let mut out = Vec::with_capacity(data_start);
        out.extend_from_slice(b"LM");
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&MWL_DIRECTORY_OFFSET.to_le_bytes());
        out.extend_from_slice(&((dir_entries * 8) as u32).to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&self.attribution);
        debug_assert_eq!(out.len(), MWL_DIRECTORY_OFFSET as usize);

        // Directory.
        let mut data_offset = data_start;
        for section in &self.sections[..dir_entries] {
            out.extend_from_slice(&(data_offset as u32).to_le_bytes());
            out.extend_from_slice(&(section.len() as u32).to_le_bytes());
            data_offset += section.len();
        }
        debug_assert_eq!(out.len(), data_start);
        // Section data.
        for section in &self.sections[..dir_entries] {
            out.extend_from_slice(section);
        }
        Ok(out)
    }
}

// -------------------------------------------------------------------------------------------------
// Section prefix helpers
// -------------------------------------------------------------------------------------------------

/// Build a Layer 1 / Layer 2 / sprite section body: 8-byte prefix of
/// `(u32 descriptor, u32 source_address)` followed by the payload.
pub fn encode_section(descriptor: u32, source_address: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(SECTION_PREFIX_SIZE + payload.len());
    out.extend_from_slice(&descriptor.to_le_bytes());
    out.extend_from_slice(&source_address.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Split a Layer 1 / Layer 2 / sprite section body into
/// `(descriptor, source_address, payload)`.
pub fn decode_section(index: usize, section: &[u8]) -> Result<(u32, u32, &[u8]), MwlError> {
    if section.len() < SECTION_PREFIX_SIZE {
        return Err(MwlError::BadSectionPrefix(index));
    }
    let descriptor = u32::from_le_bytes(section[0..4].try_into().unwrap());
    let source = u32::from_le_bytes(section[4..8].try_into().unwrap());
    Ok((descriptor, source, &section[SECTION_PREFIX_SIZE..]))
}

// -------------------------------------------------------------------------------------------------
// Layer 2 background conversion
// -------------------------------------------------------------------------------------------------

/// Expand a legacy Layer 2 background (0x360 low-byte entries plus the shared
/// high byte) into the 1,024 little-endian Map16 words an MWL file stores.
///
/// Legacy entries `0x000..0x1AF` become words `0x000..0x1AF`, entries
/// `0x1B0..0x35F` become words `0x200..0x3AF`; all other words are zero.
pub fn bg_legacy_to_words(entries: &[u8; BG_LEGACY_LEN], high_byte: u8) -> [u16; BG_WORD_COUNT] {
    let mut words = [0u16; BG_WORD_COUNT];
    let high = (high_byte as u16) << 8;
    for i in 0..0x1B0 {
        words[i] = entries[i] as u16 | high;
    }
    for i in 0..0x1B0 {
        words[0x200 + i] = entries[0x1B0 + i] as u16 | high;
    }
    words
}

/// Collapse MWL background words back to legacy entries, requiring the
/// single shared high byte vanilla levels use.
///
/// Returns the 0x360 entries and the shared high byte.
pub fn bg_words_to_legacy(words: &[u16; BG_WORD_COUNT]) -> Result<([u8; BG_LEGACY_LEN], u8), MwlError> {
    // All non-zero words must agree on the high byte; the zero padding words
    // are skipped.
    let mut high: Option<u8> = None;
    for &w in words.iter() {
        if w == 0 {
            continue;
        }
        let h = (w >> 8) as u8;
        match high {
            None => high = Some(h),
            Some(prev) if prev == h => {}
            _ => return Err(MwlError::MixedBackgroundHighByte),
        }
    }
    let high_byte = high.unwrap_or(0);
    let mut entries = [0u8; BG_LEGACY_LEN];
    for i in 0..0x1B0 {
        entries[i] = (words[i] & 0xFF) as u8;
    }
    for i in 0..0x1B0 {
        entries[0x1B0 + i] = (words[0x200 + i] & 0xFF) as u8;
    }
    Ok((entries, high_byte))
}

/// The Layer 2 section descriptor for a legacy background: `$08` with the
/// high byte in bits 4-6.
pub fn bg_descriptor(high_byte: u8) -> u32 {
    BG_DESCRIPTOR_HIGH0 | ((high_byte as u32 & 1) << 4)
}

// -------------------------------------------------------------------------------------------------
// Level-info section
// -------------------------------------------------------------------------------------------------

/// The 64-byte level-info section: level number `u16`, 4-byte secondary
/// header, 1-byte flags, 4-byte midway fields, main-entrance X/Y,
/// header, dynamic level height `u16` (bytes 6-7, 0 = vanilla/default 27
/// tiles — LM v3.00 dynamic dimensions), LM 3.40+ extension bytes at
/// offsets 14-17 (`$06FC00`, `$06FE00`, expanded-level-format byte,
/// `$06FA00` Layer 2 scroll extension), the rest reserved (zero).
pub fn encode_level_info(level_num: u16, secondary: &SecondaryHeader, height_tiles: u16) -> [u8; LEVEL_INFO_SIZE] {
    let mut out = [0u8; LEVEL_INFO_SIZE];
    out[0..2].copy_from_slice(&level_num.to_le_bytes());
    out[2..6].copy_from_slice(&secondary.bytes);
    // 0 encodes the vanilla default so MWL files from before this field
    // existed (all zeroes in the reserved area) keep meaning "default".
    let stored = if height_tiles == VANILLA_HORIZONTAL_HEIGHT_TILES { 0 } else { height_tiles };
    out[6..8].copy_from_slice(&stored.to_le_bytes());
    // Byte 17: LM 3.40+ Layer 2 scroll extension ($06FA00, SHCvvvvv).
    out[17] = secondary.scroll_ext;
    out
}

/// Decoded level-info section.
#[derive(Debug, Clone)]
pub struct LevelInfo {
    pub level_num: u16,
    pub secondary: SecondaryHeader,
    /// Dynamic level height in tiles (LM v3.00); 0 in the file means the
    /// vanilla default (27).
    pub height_tiles: u16,
    pub raw: [u8; LEVEL_INFO_SIZE],
}

pub fn decode_level_info(section: &[u8]) -> Result<LevelInfo, MwlError> {
    if section.len() != LEVEL_INFO_SIZE {
        return Err(MwlError::BadLevelInfoSize(section.len()));
    }
    let level_num = u16::from_le_bytes([section[0], section[1]]);
    let mut sec = [0u8; SECONDARY_HEADER_SIZE];
    sec.copy_from_slice(&section[2..6]);
    let mut raw = [0u8; LEVEL_INFO_SIZE];
    raw.copy_from_slice(section);
    let secondary = SecondaryHeader { bytes: sec, scroll_ext: section[17] };
    let height_tiles = u16::from_le_bytes([section[6], section[7]]);
    Ok(LevelInfo { level_num, secondary, height_tiles, raw })
}

// -------------------------------------------------------------------------------------------------
// Export
// -------------------------------------------------------------------------------------------------

/// Read the 24-bit little-endian pointer at a SNES address from raw ROM bytes.
fn read_pointer24(rom: &Rom, addr: AddrSnes) -> Result<u32, MwlError> {
    let slice = SnesSlice::new(addr, 3);
    let b = rom.slice_lorom(slice)?;
    Ok(b[0] as u32 | ((b[1] as u32) << 8) | ((b[2] as u32) << 16))
}

/// Export `level_num` (0-based, as used by this crate) to an MWL file.
pub fn export_level(rom: &SmwRom, level_num: u32) -> Result<MwlFile, MwlError> {
    if level_num as usize >= rom.levels.len() {
        return Err(MwlError::BadLevelNumber(level_num));
    }
    let level: &Level = &rom.levels[level_num as usize];

    // --- Section 0: level info ---
    let section0 =
        encode_level_info(level_num as u16, &level.secondary_header, rom.level_heights.get(level_num as u16)).to_vec();

    // --- Section 1: Layer 1 ---
    let l1_ptr = read_pointer24(&rom.rom, AddrSnes(0x05E000 + level_num * 3))?;
    let mut l1_payload = Vec::with_capacity(PRIMARY_HEADER_SIZE + level.layer1.as_bytes().len());
    l1_payload.extend_from_slice(&level.primary_header.0);
    l1_payload.extend_from_slice(level.layer1.as_bytes());
    let section1 = encode_section(0, l1_ptr, &l1_payload);

    // --- Section 2: Layer 2 ---
    let l2_ptr = read_pointer24(&rom.rom, AddrSnes(0x05E600 + level_num * 3))?;
    let section2 = if l2_ptr == LAYER2_NONE_SENTINEL {
        // No Layer 2: still emit the prefix so the section is well-formed.
        encode_section(0, l2_ptr, &[])
    } else if (l2_ptr >> 16) as u8 == LAYER2_BG_BANK {
        // Background: expand the decompressed legacy entries into words.
        let Layer2Data::Background(bg) = &level.layer2 else {
            unreachable!("layer2 pointer bank $FF but parsed data is not a background");
        };
        let high = bg_high_byte_for_pointer(l2_ptr);
        let entries: &[u8; BG_LEGACY_LEN] =
            bg.tile_ids().try_into().map_err(|_| MwlError::BadBackgroundSize(bg.tile_ids().len()))?;
        let words = bg_legacy_to_words(entries, high);
        let mut payload = Vec::with_capacity(BG_MWL_PAYLOAD_LEN);
        for w in words {
            payload.extend_from_slice(&w.to_le_bytes());
        }
        encode_section(bg_descriptor(high), l2_ptr, &payload)
    } else {
        // Layer 2 objects: 5-byte header + object stream. The header comes
        // from the parsed model (it is user-editable in the level editor),
        // which matches the ROM bytes it was parsed from.
        let Layer2Data::Objects { header, objects: objs } = &level.layer2 else {
            unreachable!("layer2 pointer is not $FF but parsed data is a background");
        };
        let mut payload = Vec::with_capacity(LAYER2_HEADER_SIZE + objs.as_bytes().len());
        payload.extend_from_slice(header);
        payload.extend_from_slice(objs.as_bytes());
        encode_section(0, l2_ptr, &payload)
    };

    // --- Section 3: sprites ---
    // The sprite section's 8-byte prefix is all zeros; the payload is the
    // 1-byte sprite header plus the terminated sprite stream.
    let mut spr_payload = Vec::with_capacity(SPRITE_HEADER_SIZE + level.sprite_layer.as_bytes().len());
    spr_payload.push(level.sprite_header.0);
    spr_payload.extend_from_slice(level.sprite_layer.as_bytes());
    let section3 = encode_section(0, 0, &spr_payload);

    // --- Section 7: ExGFX/bypass ---
    // The level's Super GFX Bypass record plus every ExGFX file the record
    // references (empty when the level has no bypass record).
    let section7 = encode_section(0, 0, &exgfx::encode_mwl_section(&rom.gfx_bypass, &rom.exgfx, level_num as u16));

    // Section 5 carries its own 8-byte header rather than encode_section's.
    let section5 = export_secondary_entrances(&rom.rom, level_num)?;

    // A level without a custom palette exports an empty section, which is what
    // Lunar Magic does for one.
    let (palette, palette_source) = export_palette(rom.rom_bytes(), level_num)?;
    // Lunar Magic fills the section's source-address field with where the palette
    // came from in the ROM. Verified against its export for two levels: 0x14B834
    // and 0x14D4FB, each equal to that level's $0EF600 entry.
    let section4 = if palette.is_empty() {
        Vec::new()
    } else {
        encode_section(0, palette_source, &palette)
    };

    Ok(MwlFile {
        version: MWL_VERSION,
        flags: 0,
        attribution: mwl_attribution(),
        sections: [
            section0,
            section1,
            section2,
            section3,
            section4, // custom palette: verbatim from $0EF600
            section5,
            exanimation_section(rom, level_num as u16),
            section7,
            direct_map16_section(rom, level_num as u16),
        ],
    })
}

/// Read a level's custom palette out of the ROM for MWL section 4, or `None`
/// when the level uses SMW's shared palette system.
///
/// The payload is copied verbatim rather than reinterpreted. Its layout is
/// 257 BGR555 words with word 0 the back area colour, and the `.mwl` payload
/// has the same shape as the ROM blob, so a copy is the faithful round trip.
/// Reordering it would need the back-area position to be known beyond doubt,
/// and this direction does not need that: whatever Lunar Magic put in the ROM
/// goes back out unchanged.
fn export_palette(rom_bytes: &[u8], level_num: u32) -> Result<(Vec<u8>, u32), MwlError> {
    // `SmwRom::rom_bytes()` has the SMC header drained by `Rom::new`, so every
    // address here is a bare PC offset with no header to add.
    let entry = snes_to_file(LM_CUSTOM_PALETTE_TABLE + level_num * 3, 0)?;
    if entry + 3 > rom_bytes.len() {
        return Ok((Vec::new(), 0));
    }

    // Without Lunar Magic's palette engine this table does not exist: $0EF600 is
    // bank-$0E content, and on a clean ROM it is the $FF gap. Reading a pointer
    // from there yields $FFFFFF, which followed lands far past the end of the ROM
    // and made export_level fail on every non-Lunar-Magic image.
    let flag = snes_to_file(LM_PALETTE_ENGINE_FLAG, 0)?;
    if flag >= rom_bytes.len() || rom_bytes[flag] != 0x5C {
        return Ok((Vec::new(), 0));
    }

    let snes = u32::from_le_bytes([rom_bytes[entry], rom_bytes[entry + 1], rom_bytes[entry + 2], 0]);
    // Zero is the only "no custom palette" value Lunar Magic's apply routine
    // honours, but $FFFFFF also appears in the wild as "none".
    if snes == 0 || snes == 0x00FF_FFFF {
        return Ok((Vec::new(), 0));
    }
    let pc = match AddrPc::try_from_lorom(AddrSnes(snes)) {
        Ok(p) => p.0 as usize,
        // A pointer that is not a valid LoROM address cannot name a palette.
        Err(_) => return Ok((Vec::new(), 0)),
    };
    let start = pc;
    let end = start + MWL_PALETTE_PAYLOAD_LEN;
    if end > rom_bytes.len() {
        // Not a palette blob either; treat the level as having none rather than
        // failing the whole export over one unreadable table entry.
        return Ok((Vec::new(), 0));
    }
    // The file's order differs from the ROM's by one word. See rotate_palette_payload.
    Ok((rotate_palette_payload(true, &rom_bytes[start..end]), snes))
}

/// Section 5 payload: one 8-byte record per secondary entrance that LEADS TO the
/// exported level.
///
/// Measured against Lunar Magic 3.71's own export, not inferred. Exporting a
/// level and reading its section 5 gives the entrance IDs whose destination is
/// that level:
///
/// | level | entrances pointing at it | Lunar Magic exported |
/// |---|---|---|
/// | `0x001` | `[0x1]` | `0x001` |
/// | `0x105` | `[0x1cb]` | `0x1cb` |
///
/// Two earlier attempts got this wrong, and the second one was shipped before the
/// mistake was found:
///
/// - Scanning the lanes for non-zero entries gave byte-identical output for every
///   level, because those tables are indexed by entrance ID globally. Lunar Magic's
///   own help file says so: "This table is shared between all levels."
/// - Taking the IDs from the level's object stream also failed. Level `0x105` has
///   no exit objects at all, yet Lunar Magic exports one record for it.
///
/// Record layout, verified byte for byte against Lunar Magic for entrance `0x1cb`:
/// bytes 2-4 are the `$05FA00`, `$05FC00` and `$05FE00` lanes, and bytes 5-7 are
/// zero. The destination lane (`$05F800`) is NOT in the record - the specs' "implied
/// by the level ID" was right about that - and here it is implied the other way
/// round: the record exists *because* the entrance points at this level.
///
/// One caveat, also measured: 1 entrance in 512 in `hack.smc` uses Lunar Magic's
/// "X/Y position method 2" (`$05FE00` bit 6). For that one Lunar Magic's byte 4
/// differs from the lane and byte 5 is non-zero, and no source found describes the
/// transformation. Those entrances export imperfectly and are documented rather
/// than guessed at.
fn export_secondary_entrances(
    rom: &Rom, level_num: u32,
) -> Result<Vec<u8>, MwlError> {
    use crate::level::secondary_entrance::{SecondaryEntrance, SECONDARY_ENTRANCE_COUNT_VANILLA};

    let mut ids: Vec<u16> = Vec::new();
    for id in 0..SECONDARY_ENTRANCE_COUNT_VANILLA {
        let entry = match SecondaryEntrance::read_from_rom(rom, id) {
            Ok(e) => e,
            Err(_) => continue,
        };
        // The destination is 9 bits: the low byte in $05F800 and the high bit in
        // $05FE00 bit 3. Entrance 0x1cb is 0x05 | 0x100 = 0x105, which is what
        // Lunar Magic exports for level 0x105.
        if entry.destination_level() == level_num as u16 {
            ids.push(id as u16);
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut payload = Vec::with_capacity(ids.len() * MWL_SECONDARY_ENTRANCE_BYTES);
    for id in ids {
        let entry = SecondaryEntrance::read_from_rom(rom, id as usize)
            .map_err(|_| MwlError::BadEntranceId(id))?;
        let b = entry.bytes();
        // Bytes 2-4 are the three lanes; byte 0 is the destination, which the
        // record does not carry. Bytes 5-7 are zero.
        payload.extend_from_slice(&id.to_le_bytes());
        payload.extend_from_slice(&[b[1], b[2], b[3], 0, 0, 0]);
    }

    // Both sources and Lunar Magic's own output agree on an 8-byte header, all
    // zero, before the records.
    let mut section = Vec::with_capacity(8 + payload.len());
    section.extend_from_slice(&[0u8; 8]);
    section.extend_from_slice(&payload);
    Ok(section)
}

/// Section 8 payload: this editor's native [`direct_map16`] encoding of the
/// level's Direct Map16 objects (empty section when the level has none).
fn direct_map16_section(rom: &SmwRom, level_num: u16) -> Vec<u8> {
    let objects = rom.direct_map16.objects_for(level_num);
    if objects.is_empty() {
        return Vec::new();
    }
    let mut data = DirectMap16Data::default();
    data.levels.insert(level_num, objects.to_vec());
    encode_section(0, 0, &data.encode())
}

/// Section 6 payload: this editor's native [`exanimation`] encoding of the
/// level's animation list (empty section when the level has none).
fn exanimation_section(rom: &SmwRom, level_num: u16) -> Vec<u8> {
    let Some(anim) = rom.exanimation.levels.get(&level_num) else {
        return Vec::new();
    };
    match exanimation::encode_animation(anim) {
        Ok(payload) => encode_section(0, 0, &payload),
        Err(e) => {
            log::warn!("Skipping ExAnimation MWL export for level {level_num:03X}: {e}");
            Vec::new()
        }
    }
}

// -------------------------------------------------------------------------------------------------
// Import
// -------------------------------------------------------------------------------------------------

/// SNES address of the four transposed secondary-header byte tables.
const SECONDARY_HEADER_TABLES: [u32; 4] = [0x05F000, 0x05F200, 0x05F400, 0x05F600];
/// SNES address of the Layer 1 pointer table.
const LAYER1_PTR_TABLE: u32 = 0x05E000;
/// SNES address of the Layer 2 pointer table.
const LAYER2_PTR_TABLE: u32 = 0x05E600;
/// SNES address of the sprite pointer table (16-bit entries, bank `$07`).
const SPRITE_PTR_TABLE: u32 = 0x05EC00;

/// Convert a SNES address to a file offset in raw ROM bytes.
fn snes_to_file(addr: u32, header_offset: usize) -> Result<usize, MwlError> {
    let pc = AddrPc::try_from_lorom(AddrSnes(addr)).map_err(|_| MwlError::BadAddress(addr))?;
    Ok(pc.0 as usize + header_offset)
}

/// Write `data` at SNES address `addr` in raw ROM bytes.
fn write_snes(rom_bytes: &mut [u8], addr: u32, data: &[u8], header_offset: usize) -> Result<(), MwlError> {
    let file = snes_to_file(addr, header_offset)?;
    let end = file.checked_add(data.len()).ok_or(MwlError::Truncated { needed: usize::MAX, have: rom_bytes.len() })?;
    if end > rom_bytes.len() {
        return Err(MwlError::Truncated { needed: end, have: rom_bytes.len() });
    }
    rom_bytes[file..end].copy_from_slice(data);
    Ok(())
}

/// Write `data` at PC address `pc` in raw ROM bytes.
fn write_pc(rom_bytes: &mut [u8], pc: usize, data: &[u8], header_offset: usize) -> Result<(), MwlError> {
    let file = pc + header_offset;
    let end = file.checked_add(data.len()).ok_or(MwlError::Truncated { needed: usize::MAX, have: rom_bytes.len() })?;
    if end > rom_bytes.len() {
        return Err(MwlError::Truncated { needed: end, have: rom_bytes.len() });
    }
    rom_bytes[file..end].copy_from_slice(data);
    Ok(())
}

/// Find free space for `data` in LoROM bank `bank` (PC `bank * 0x8000`), write
/// it there, and return the SNES address it was written to.
/// Write `data` to free space. Returns its SNES address and the PC one past its
/// end.
///
/// `min_pc` keeps sequential writes from overlapping, and the returned end is
/// what the next write passes. `find_free_space` defines free space as a run of
/// `0xFF`, and an object stream ends with `0xFF`, so without this the next
/// allocation lands on the terminator of the write that just happened - which is
/// how layer 2 used to be written two bytes inside layer 1.
///
/// The SNES address is derived from the PC actually used rather than from
/// `bank`: the search runs to the end of the ROM, so an allocation can land in a
/// later bank, and building the address from `bank` would point at the wrong
/// place.
fn write_to_bank(
    rom_bytes: &mut [u8], data: &[u8], bank: u8, label: &'static str,
    min_pc: usize, header_offset: usize,
) -> Result<(u32, usize), MwlError> {
    let pc_start = min_pc.max((bank as usize) * 0x8000);
    let pc = freespace::find_free_space(rom_bytes, data.len(), pc_start, header_offset)
        .ok_or(MwlError::NoFreeSpace(label, data.len()))?;
    write_pc(rom_bytes, pc, data, header_offset)?;
    let snes = (((pc >> 15) & 0x7F) as u32) << 16 | ((pc & 0x7FFF) as u32) | 0x8000;
    Ok((snes, pc + data.len()))
}

/// One secondary-entrance record from MWL section 5.
///
/// Lunar Magic writes 8 bytes per entrance:
///
/// ```text
/// 0-1  entrance ID, 16-bit little endian
/// 2    value for the $05FA00 lane (bbffyyyy)
/// 3    value for the $05FC00 lane (xxxSSSSS)
/// 4    value for the $05FE00 lane
/// 5    value for the table at read3($05DC86)
/// 6    value for the table at read3($05DC8B)
/// 7    unused
/// ```
///
/// Two independent community specifications agree on this layout byte for byte
/// (`docs/reference/lm_mwl_sections_4_5.md`), and the three lane bit layouts it
/// gives match what `level::secondary_entrance` decodes from SMWDisX.
#[derive(Debug, Clone, Copy)]
pub struct MwlSecondaryEntrance {
    pub id: u16,
    pub fa00: u8,
    pub fc00: u8,
    pub fe00: u8,
    /// Byte for Lunar Magic's dynamically allocated table at `read3($05DC86)`.
    pub dyn_86: u8,
    /// Byte for the table at `read3($05DC8B)`.
    pub dyn_8b: u8,
}

pub const MWL_SECONDARY_ENTRANCE_BYTES: usize = 8;

/// MWL section 4 payload: 257 BGR555 words. Word 0 is the back area colour,
/// then 256 colours forming a complete CGRAM image. Measured from Lunar Magic's
/// own ROM writes rather than from a spec: every entry the table at `$0EF600`
/// names in `hack.smc` points at 514 bytes whose 257 words all have bit 15
/// clear, as BGR555 requires, behind a RATS tag whose size field reads 513.
pub const MWL_PALETTE_PAYLOAD_LEN: usize = 0x202;

/// Rotate the 257-word palette payload between the ROM and the `.mwl` file.
///
/// Measured byte for byte against a Lunar Magic 3.71 export, not taken from a
/// spec. The ROM holds `[back area colour, then 256 colours]`; the `.mwl` holds
/// the same 514 bytes **rotated left by one word**, so the back area colour is
/// last there. Verified exactly:
///
/// ```text
/// ROM  level 1: word 0 = 0x7b4b, last = 0x0000
/// .mwl level 1: word 0 = 0x0000, last = 0x7b4b
/// rom[2..] + rom[..2] == mwl payload   -> true
/// ```
///
/// That is why the two community specifications disagreed and neither was lying:
/// SMW Speedruns describes the ROM ("the first color being the back area color")
/// and Ankouno describes the `.mwl` ("The final color is the back area color").
/// Copying the payload across unrotated puts the wrong colour in the backdrop.
fn rotate_palette_payload(from_rom_to_file: bool, bytes: &[u8]) -> Vec<u8> {
    assert_eq!(bytes.len(), MWL_PALETTE_PAYLOAD_LEN);
    let mut out = Vec::with_capacity(bytes.len());
    if from_rom_to_file {
        // ROM word 0 becomes the file's last word.
        out.extend_from_slice(&bytes[2..]);
        out.extend_from_slice(&bytes[..2]);
    } else {
        // The file's last word becomes ROM word 0.
        out.extend_from_slice(&bytes[MWL_PALETTE_PAYLOAD_LEN - 2..]);
        out.extend_from_slice(&bytes[..MWL_PALETTE_PAYLOAD_LEN - 2]);
    }
    out
}

/// Lunar Magic's per-level custom-palette pointer table: 3 bytes per level,
/// 0x200 entries. A zero entry means the level uses SMW's shared palette
/// system. The bank-$0E twin of the ExGFX table at `$0FF600`.
const LM_CUSTOM_PALETTE_TABLE: u32 = 0x0EF600;

/// `$0095E9 == 0x5C` is Lunar Magic's palette-engine-installed detector. It is
/// what makes `$0EF600` safe to write: without the engine that address is
/// vanilla bank-$0E code, and a pointer there would corrupt the game.
const LM_PALETTE_ENGINE_FLAG: u32 = 0x0095E9;

/// The inverse of `AddrPc::try_from_lorom` for data addresses. The forward
/// mapping discards bit 15 because LoROM mirrors it, but a stored SNES pointer
/// carries it: `hack.smc` holds `$14B834` for the payload at PC `$A3834`.
fn pc_to_snes_pointer(pc: usize) -> u32 {
    (((pc >> 15) & 0x7F) as u32) << 16 | ((pc & 0x7FFF) as u32) | 0x8000
}

/// Write a level's custom palette the way Lunar Magic stores it: a RATS-tagged
/// 514-byte blob in free space, with a 3-byte pointer in the table at
/// `$0EF600` naming the payload. Lunar Magic points at the payload rather than
/// at the tag that precedes it, which is the opposite of the usual convention
/// and is why this is written out longhand instead of reusing a helper.
fn import_palette(
    rom_bytes: &mut [u8], payload: &[u8], target_level: u32, min_pc: usize, header_offset: usize,
) -> Result<(), MwlError> {
    if payload.len() != MWL_PALETTE_PAYLOAD_LEN {
        return Err(MwlError::BadSectionPayload(SECTION_PALETTE));
    }

    // Both checks below run before the first write, so a refusal cannot leave
    // a half-written blob behind.
    let flag_file = snes_to_file(LM_PALETTE_ENGINE_FLAG, header_offset)?;
    if rom_bytes[flag_file] != 0x5C {
        return Err(MwlError::NoPaletteEngine);
    }

    // The file's payload is rotated relative to the ROM's; the ROM is what the
    // game reads, so rotate back before writing. See rotate_palette_payload.
    let payload = rotate_palette_payload(false, payload);

    let total = 8 + payload.len(); // RATS tag + blob
    let pc = crate::freespace::find_free_space(rom_bytes, total, min_pc, header_offset)
        .ok_or(MwlError::NoFreeSpace("custom palette", total))?;
    let base = pc + header_offset;
    if base + total > rom_bytes.len() {
        return Err(MwlError::NoFreeSpace("custom palette", total));
    }

    // Standard RATS size semantics: the size field is payload_len - 1.
    let size_field = (payload.len() - 1) as u16;
    rom_bytes[base..base + 4].copy_from_slice(b"STAR");
    rom_bytes[base + 4..base + 6].copy_from_slice(&size_field.to_le_bytes());
    rom_bytes[base + 6..base + 8].copy_from_slice(&(!size_field).to_le_bytes());
    rom_bytes[base + 8..base + total].copy_from_slice(&payload);

    // The table names the payload, which is the tag plus 8.
    let snes = pc_to_snes_pointer(pc + 8);
    write_snes(
        rom_bytes,
        LM_CUSTOM_PALETTE_TABLE + target_level * 3,
        &[(snes & 0xFF) as u8, ((snes >> 8) & 0xFF) as u8, ((snes >> 16) & 0xFF) as u8],
        header_offset,
    )
}

/// Decode section 5. Both sources describe an 8-byte header before the records;
/// the header is treated as opaque because neither says what is in it.
pub fn decode_secondary_entrances(section: &[u8]) -> Result<Vec<MwlSecondaryEntrance>, MwlError> {
    // An empty section means the level has no secondary entrances. Export writes
    // it empty, so treating that as a malformed prefix would make every
    // export-then-import round trip of a level fail.
    if section.is_empty() {
        return Ok(Vec::new());
    }
    let (_, _, payload) = decode_section(SECTION_SECONDARY_ENTRANCES, section)?;
    if payload.len() % MWL_SECONDARY_ENTRANCE_BYTES != 0 {
        return Err(MwlError::BadSectionPayload(SECTION_SECONDARY_ENTRANCES));
    }
    payload
        .chunks(MWL_SECONDARY_ENTRANCE_BYTES)
        .map(|r| {
            Ok(MwlSecondaryEntrance {
                id: u16::from_le_bytes([r[0], r[1]]),
                fa00: r[2],
                fc00: r[3],
                fe00: r[4],
                dyn_86: r[5],
                dyn_8b: r[6],
            })
        })
        .collect()
}

/// Import an MWL file into `target_level` (0-based), repointing Layer 1,
/// Layer 2 and sprite data into free space the same way the level editor's
/// save path does.
///
/// `rom_bytes` is the raw ROM image; `header_offset` is `0x200` for
/// SMC-headered ROMs, `0` otherwise.
pub fn import_level(
    rom_bytes: &mut [u8], mwl: &MwlFile, target_level: u32, header_offset: usize,
) -> Result<(), MwlError> {
    if target_level >= 0x200 {
        return Err(MwlError::BadLevelNumber(target_level));
    }

    // Section 7 is decoded here rather than where it is written, for the same
    // reason as sections 4 and 5. It sits late in the write order - after Layer 1,
    // Layer 2, sprites and ExAnimation - so a section that fails to decode left
    // those writes behind. Lunar Magic's own files fail here, since its section is
    // a 32-byte 16-word record where this importer expects its own encoding.
    let exgfx_section = if mwl.sections[SECTION_EXGFX_BYPASS].is_empty() {
        None
    } else {
        let (_, _, payload) = decode_section(SECTION_EXGFX_BYPASS, &mwl.sections[SECTION_EXGFX_BYPASS])?;
        Some(exgfx::decode_mwl_section(payload)?)
    };

    // Section 4 is validated here rather than where it is written, so a refusal
    // cannot leave the earlier steps' writes behind.
    let palette_payload = if mwl.sections[SECTION_PALETTE].is_empty() {
        None
    } else {
        let (_, _, payload) = decode_section(SECTION_PALETTE, &mwl.sections[SECTION_PALETTE])?;
        if payload.len() != MWL_PALETTE_PAYLOAD_LEN {
            return Err(MwlError::BadSectionPayload(SECTION_PALETTE));
        }
        // Needs Lunar Magic's palette engine, which is what makes $0EF600 a
        // pointer table rather than vanilla bank-$0E code.
        let flag_file = snes_to_file(LM_PALETTE_ENGINE_FLAG, header_offset)?;
        if rom_bytes[flag_file] != 0x5C {
            return Err(MwlError::NoPaletteEngine);
        }
        Some(payload)
    };

    // Section 5 is validated here rather than where it is written, so a refusal
    // cannot leave the earlier steps' writes behind.
    let section5_entrances = decode_secondary_entrances(&mwl.sections[SECTION_SECONDARY_ENTRANCES])?;
    for e in &section5_entrances {
        if e.dyn_86 != 0 || e.dyn_8b != 0 {
            // Those two bytes belong to tables Lunar Magic allocates at
            // read3($05DC86)/read3($05DC8B). This editor does not model them,
            // and dropping them silently would lose v3.00 entrance data.
            return Err(MwlError::UnsupportedEntranceExtension);
        }
        if e.id as usize >= crate::level::secondary_entrance::SECONDARY_ENTRANCE_COUNT_VANILLA {
            return Err(MwlError::BadEntranceId(e.id));
        }
    }

    // --- Section 0: secondary header ---
    let info = decode_level_info(&mwl.sections[SECTION_LEVEL_INFO])?;
    for (i, table) in SECONDARY_HEADER_TABLES.iter().enumerate() {
        write_snes(rom_bytes, table + target_level, &[info.secondary.bytes[i]], header_offset)?;
    }
    // LM 3.40+ Layer 2 scroll extension byte ($06FA00, SHCvvvvv).
    write_snes(rom_bytes, 0x06FA00 + target_level, &[info.secondary.scroll_ext], header_offset)?;

    // --- Section 0 (continued): dynamic level height (LM v3.00) ---
    // Stored in the level-info reserved bytes 6-7 (0 = vanilla/default).
    // Merged into the "SMWLVLH1" RATS block like the editor's own save path.
    // A default height (0/27) clears the target's entry so importing an old
    // MWL over a customized level restores vanilla instead of leaving the
    // stale custom height behind.
    {
        use crate::level::dimensions::{LevelHeights, VANILLA_HORIZONTAL_HEIGHT_TILES};
        let height = info.height_tiles;
        let mut heights = match LevelHeights::parse(rom_bytes) {
            Ok(data) => data,
            Err(crate::level::dimensions::LevelHeightError::NotFound) => LevelHeights::default(),
            Err(e) => return Err(MwlError::BadLevelHeight(e)),
        };
        if height != 0 && height != VANILLA_HORIZONTAL_HEIGHT_TILES {
            // The target level's screen count comes from the primary header
            // at the start of the Layer 1 payload (byte 0, low 5 bits).
            let (_, _, l1_payload) = decode_section(SECTION_LAYER1, &mwl.sections[SECTION_LAYER1])?;
            let screens = l1_payload.first().map(|b| (b & 0x1F) as u32 + 1).unwrap_or(1);
            heights.set(target_level as u16, height, screens)?;
        } else {
            heights.clear(target_level as u16);
        }
        heights.write_to_rom(rom_bytes, header_offset)?;
    }

    // One cursor for every free-space write below, so no allocation can land
    // inside one that already happened. Starts at the layer banks' base.
    let mut next_pc = 0x05usize * 0x8000;

    // --- Section 1: Layer 1 (5-byte primary header + object stream) ---
    {
        let (_, _, payload) = decode_section(SECTION_LAYER1, &mwl.sections[SECTION_LAYER1])?;
        if payload.len() < PRIMARY_HEADER_SIZE {
            return Err(MwlError::ShortLayerPayload(1));
        }
        let (snes, end) = write_to_bank(rom_bytes, payload, 0x05, "Layer 1 data", next_pc, header_offset)?;
        next_pc = end;
        let ptr = [(snes & 0xFF) as u8, ((snes >> 8) & 0xFF) as u8, ((snes >> 16) & 0xFF) as u8];
        write_snes(rom_bytes, LAYER1_PTR_TABLE + target_level * 3, &ptr, header_offset)?;
    }

    // --- Section 2: Layer 2 ---
    {
        let (_, source, payload) = decode_section(SECTION_LAYER2, &mwl.sections[SECTION_LAYER2])?;
        if source == LAYER2_NONE_SENTINEL {
            // No Layer 2: clear the pointer.
            write_snes(rom_bytes, LAYER2_PTR_TABLE + target_level * 3, &[0xFF, 0xFF, 0xFF], header_offset)?;
        } else if (source >> 16) as u8 == LAYER2_BG_BANK {
            import_background(rom_bytes, payload, target_level, header_offset)?;
        } else {
            // Layer 2 objects: 5-byte header + object stream.
            if payload.len() < 5 {
                return Err(MwlError::ShortLayerPayload(2));
            }
            let (snes, end) =
                write_to_bank(rom_bytes, payload, 0x05, "Layer 2 object data", next_pc, header_offset)?;
            next_pc = end;
            let ptr = [(snes & 0xFF) as u8, ((snes >> 8) & 0xFF) as u8, ((snes >> 16) & 0xFF) as u8];
            write_snes(rom_bytes, LAYER2_PTR_TABLE + target_level * 3, &ptr, header_offset)?;
        }
    }

    // --- Section 3: sprites (1-byte header + sprite stream) ---
    {
        let (_, _, payload) = decode_section(SECTION_SPRITES, &mwl.sections[SECTION_SPRITES])?;
        if payload.len() < SPRITE_HEADER_SIZE {
            return Err(MwlError::ShortLayerPayload(3));
        }
        let (snes, end) = write_to_bank(rom_bytes, payload, 0x07, "sprite data", next_pc, header_offset)?;
        next_pc = end;
        let ptr = ((snes & 0xFFFF) as u16).to_le_bytes();
        write_snes(rom_bytes, SPRITE_PTR_TABLE + target_level * 2, &ptr, header_offset)?;
    }

    // --- Section 6: ExAnimation (this editor's native encoding) ---
    {
        let section = &mwl.sections[SECTION_EXANIMATION];
        if !section.is_empty() {
            let (_, _, payload) = decode_section(SECTION_EXANIMATION, section)?;
            // Lunar Magic writes the 8-byte section header even for a level with
            // no animation, so an empty payload means "none", not a corrupt block.
            // Decoding it as an animation rejected every Lunar Magic file whose
            // level had no ExAnimation, which is most of them. Skipping the write
            // leaves any animation already in the ROM alone.
            if !payload.is_empty() {
                let (anim, _) =
                    exanimation::decode_animation(payload).map_err(MwlError::BadExAnimation)?;
                let mut data = match ExAnimationData::parse(rom_bytes) {
                    Ok(d) => d,
                    Err(exanimation::ExAnimError::NotFound) => ExAnimationData::default(),
                    Err(e) => return Err(MwlError::BadExAnimation(e)),
                };
                data.levels.insert(target_level as u16, anim);
                data.write_to_rom(rom_bytes, header_offset).map_err(MwlError::BadExAnimation)?;
            }
        }
    }

    // --- Section 7: ExGFX/bypass ---
    // Insert the referenced ExGFX files and install the bypass record for
    // the target level. An empty section (old .mwl files) means "no data".
    {
        if let Some((bypass, files)) = &exgfx_section {
            let bypass = *bypass;
            let files = files.clone();
            if !files.is_empty() {
                let mut data = exgfx::ExGfxData::parse(rom_bytes);
                for (index, raw) in files {
                    data.insert_raw(index, raw)?;
                }
                data.write_to_rom(rom_bytes, header_offset)?;
            }
            if let Some((src_level, slots)) = bypass {
                let _ = src_level; // the record is re-homed to the target level
                let mut table = exgfx::BypassData::parse(rom_bytes).unwrap_or_default();
                for (slot, &value) in slots.iter().enumerate() {
                    table.set_slot(target_level as u16, slot, value)?;
                }
                table.write_to_rom(rom_bytes, header_offset)?;
            }
        }
    }

    // --- Section 8: Direct Map16 (this editor's native encoding) ---
    // A non-empty section replaces the target level's Direct Map16 objects;
    // an empty section leaves existing data untouched.
    {
        let section = &mwl.sections[SECTION_DIRECT_MAP16];
        if !section.is_empty() {
            let (_, _, payload) = decode_section(SECTION_DIRECT_MAP16, section)?;
            let data = DirectMap16Data::decode(payload).map_err(MwlError::BadDirectMap16)?;
            let mut rom_data = match DirectMap16Data::parse(rom_bytes) {
                Ok(d) => d,
                Err(direct_map16::Dm16Error::NotFound) => DirectMap16Data::default(),
                Err(e) => return Err(MwlError::BadDirectMap16(e)),
            };
            let objects: Vec<direct_map16::DirectMap16Object> =
                data.levels.into_values().flat_map(|v| v.into_iter()).collect();
            if objects.is_empty() {
                rom_data.levels.remove(&(target_level as u16));
            } else {
                rom_data.levels.insert(target_level as u16, objects);
            }
            rom_data.write_to_rom(rom_bytes, header_offset).map_err(MwlError::BadDirectMap16)?;
        }
    }

    // --- Section 4: custom palette ---
    if let Some(payload) = &palette_payload {
        import_palette(rom_bytes, payload, target_level, next_pc, header_offset)?;
    }

    // --- Section 5: secondary entrances ---
    //
    // The three vanilla lanes are written. The destination lane ($05F800,
    // `dddddddd`) is deliberately left alone: the specs say it is "implied by
    // the level ID", which read literally would point every exit back at the
    // exported level, and that contradicts how SMW destinations work. Not
    // writing a byte I cannot resolve is incomplete rather than corrupting, and
    // for a file exported from this same ROM the existing destination is
    // already right. See docs/reference/lm_mwl_sections_4_5.md.
    if !section5_entrances.is_empty() {
        for e in &section5_entrances {
            let idx = e.id as usize;
            write_snes(rom_bytes, 0x05FA00 + idx as u32, &[e.fa00], header_offset)?;
            write_snes(rom_bytes, 0x05FC00 + idx as u32, &[e.fc00], header_offset)?;
            write_snes(rom_bytes, 0x05FE00 + idx as u32, &[e.fe00], header_offset)?;
        }
    }

    Ok(())
}

/// Import a Layer 2 background tilemap: collapse the 1,024 MWL words to the
/// 0x360 legacy entries, compress them, place the result in bank `$0C` on the
/// side of the `$E8FE` boundary the high byte requires, and point the level
/// at it with bank `$FF`.
fn import_background(
    rom_bytes: &mut [u8], payload: &[u8], target_level: u32, header_offset: usize,
) -> Result<(), MwlError> {
    if payload.len() != BG_MWL_PAYLOAD_LEN {
        return Err(MwlError::BadBackgroundSize(payload.len()));
    }
    let mut words = [0u16; BG_WORD_COUNT];
    for (i, w) in words.iter_mut().enumerate() {
        *w = u16::from_le_bytes([payload[2 * i], payload[2 * i + 1]]);
    }
    let (entries, high_byte) = bg_words_to_legacy(&words)?;
    if high_byte > 1 {
        return Err(MwlError::MixedBackgroundHighByte);
    }
    let compressed = lc_rle1::compress(&entries);

    // Bank $0C spans PC 0x60000..0x68000; the game fills the high-byte plane
    // with page 1 at/above SNES $0CE8FE (PC 0x668FE), page 0 below it.
    const BANK0C_PC: usize = 0x0C * 0x8000;
    const BOUNDARY_PC: usize = BANK0C_PC + (LAYER2_BG_HIGH_BOUNDARY as usize - 0x8000);
    let (pc_start, pc_end) = if high_byte == 1 { (BOUNDARY_PC, BANK0C_PC + 0x8000) } else { (BANK0C_PC, BOUNDARY_PC) };
    let pc = freespace::find_free_space_in(rom_bytes, compressed.len(), pc_start, pc_end, header_offset)
        .ok_or(MwlError::NoFreeSpace("Layer 2 background", compressed.len()))?;
    write_pc(rom_bytes, pc, &compressed, header_offset)?;

    // Bank-$FF pointer: the game redirects it into bank $0C.
    let snes = 0xFF0000 | ((pc - BANK0C_PC) as u32 + 0x8000);
    let ptr = [(snes & 0xFF) as u8, ((snes >> 8) & 0xFF) as u8, 0xFF];
    write_snes(rom_bytes, LAYER2_PTR_TABLE + target_level * 3, &ptr, header_offset)?;
    Ok(())
}

// -------------------------------------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A ROM with room for a palette blob and Lunar Magic's palette-engine flag
    /// set, which is what makes `$0EF600` a pointer table rather than vanilla
    /// bank-$0E code.
    fn palette_test_rom() -> Vec<u8> {
        // Free space is 0xFF fill, and the search never spans a LoROM bank
        // boundary, so the expanded area starts at its own bank edge.
        let mut rom = vec![0x00u8; 0x80000];
        rom.extend(std::iter::repeat(0xFFu8).take(0x8000));
        rom.resize(0x80000 + 0x2000, 0xFF);
        let flag = snes_to_file(LM_PALETTE_ENGINE_FLAG, 0x200).unwrap();
        rom[flag] = 0x5C;
        rom
    }

    /// Follow a pointer the way the game would: SNES address back to PC.
    fn payload_of(snes: u32) -> usize {
        let pc = AddrPc::try_from_lorom(AddrSnes(snes)).unwrap().0 as usize;
        pc + 0x200
    }

    /// The palette must land in the shape Lunar Magic itself writes, because
    /// the layout was measured from its output rather than taken from a spec:
    /// a RATS tag whose size field reads 513, sitting immediately before a
    /// 514-byte payload, with the `$0EF600` entry naming the payload rather
    /// than the tag.
    #[test]
    fn custom_palette_lands_in_lunar_magic_format() {
        let mut rom = palette_test_rom();
        let payload: Vec<u8> = (0..MWL_PALETTE_PAYLOAD_LEN).map(|i| (i % 251) as u8).collect();
        import_palette(&mut rom, &payload, 7, 0x008000, 0x200).unwrap();

        let entry = snes_to_file(LM_CUSTOM_PALETTE_TABLE + 7 * 3, 0x200).unwrap();
        let snes = u32::from_le_bytes([rom[entry], rom[entry + 1], rom[entry + 2], 0]);
        assert_ne!(snes, 0, "the $0EF600 entry was not written");

        let pay = payload_of(snes);
        assert_eq!(&rom[pay - 8..pay - 4], b"STAR", "expected a RATS tag before the payload");
        let size = u16::from_le_bytes([rom[pay - 4], rom[pay - 3]]);
        assert_eq!(size, (MWL_PALETTE_PAYLOAD_LEN - 1) as u16, "RATS size field is payload_len - 1");
        let comp = u16::from_le_bytes([rom[pay - 2], rom[pay - 1]]);
        assert_eq!(size ^ comp, 0xFFFF, "RATS validity check");
        // The file's payload is rotated relative to the ROM's, so what lands in the
        // ROM is the file rotated back by one word.
        let expected = rotate_palette_payload(false, &payload);
        assert_eq!(&rom[pay..pay + MWL_PALETTE_PAYLOAD_LEN], &expected[..], "payload bytes");
    }

    /// The back area colour must reach ROM word 0, which is what the game reads
    /// for the backdrop. In the `.mwl` file it is the LAST word, so an import that
    /// copied the payload across unrotated would put some other colour there and
    /// silently recolor the level - the exact failure this section was blocked on.
    ///
    /// Measured from Lunar Magic 3.71: ROM level 1 has word 0 = 0x7b4b, and its
    /// `.mwl` export has that same value as the last word.
    #[test]
    fn back_area_colour_reaches_rom_word_zero() {
        let mut rom = palette_test_rom();
        let mut payload = vec![0xAAu8; MWL_PALETTE_PAYLOAD_LEN];
        // Lunar Magic puts the back area colour last in the file.
        payload[MWL_PALETTE_PAYLOAD_LEN - 2..].copy_from_slice(&0x001Fu16.to_le_bytes());
        import_palette(&mut rom, &payload, 0, 0x008000, 0x200).unwrap();

        let entry = snes_to_file(LM_CUSTOM_PALETTE_TABLE, 0x200).unwrap();
        let snes = u32::from_le_bytes([rom[entry], rom[entry + 1], rom[entry + 2], 0]);
        let pay = payload_of(snes);
        assert_eq!(u16::from_le_bytes([rom[pay], rom[pay + 1]]), 0x001F,
            "the file's last word did not become the ROM's back area colour");
        // And it must not also be sitting at the end of the ROM payload.
        assert_ne!(u16::from_le_bytes([rom[pay + MWL_PALETTE_PAYLOAD_LEN - 2],
                                       rom[pay + MWL_PALETTE_PAYLOAD_LEN - 1]]),
            0x001F, "the payload was copied unrotated");
    }

    /// Without Lunar Magic's palette engine, `$0EF600` is vanilla bank-$0E
    /// code. Writing a pointer there would corrupt the game, so this must
    /// refuse and leave the ROM exactly as it was.
    #[test]
    fn palette_refuses_without_the_engine_and_leaves_the_rom_untouched() {
        let mut rom = palette_test_rom();
        let flag = snes_to_file(LM_PALETTE_ENGINE_FLAG, 0x200).unwrap();
        rom[flag] = 0x00;
        let before = rom.clone();
        let payload = vec![0u8; MWL_PALETTE_PAYLOAD_LEN];

        assert!(matches!(
            import_palette(&mut rom, &payload, 3, 0x008000, 0x200),
            Err(MwlError::NoPaletteEngine)
        ));
        assert_eq!(rom, before, "a refusal must not mutate the ROM");
    }

    #[test]
    fn palette_refuses_a_wrong_length_before_writing() {
        let mut rom = palette_test_rom();
        let before = rom.clone();
        assert!(matches!(
            import_palette(&mut rom, &vec![0u8; 0x100], 0, 0x008000, 0x200),
            Err(MwlError::BadSectionPayload(_))
        ));
        assert_eq!(rom, before);
    }

    /// The inverse mapping has to reproduce real pointers. `hack.smc` holds
    /// `$14B834` for the payload at PC `$A3834`, so bit 15 - which the forward
    /// LoROM mapping discards because it mirrors - is present in a stored
    /// pointer. An implementation that forgets it writes an address 0x8000 low.
    #[test]
    fn snes_pointer_round_trips_a_real_entry() {
        assert_eq!(pc_to_snes_pointer(0xA3834), 0x14B834);
        assert_eq!(pc_to_snes_pointer(0xA778C), 0x14F78C);
    }

    #[test]
    fn container_round_trip() {
        let file = MwlFile {
            version: MWL_VERSION,
            flags: 0,
            attribution: mwl_attribution(),
            sections: [vec![1, 2, 3], vec![4, 5], vec![], vec![6], vec![], vec![], vec![], vec![], vec![]],
        };
        let bytes = file.encode().unwrap();
        assert_eq!(&bytes[0..2], b"LM");
        assert_eq!(u16::from_le_bytes([bytes[2], bytes[3]]), MWL_VERSION);
        let back = MwlFile::decode(&bytes).unwrap();
        assert_eq!(back.version, MWL_VERSION);
        assert_eq!(back.sections[0], vec![1, 2, 3]);
        assert_eq!(back.sections[3], vec![6]);
        assert!(back.sections[2].is_empty());
    }

    #[test]
    fn encode_emits_8_entries_without_dm16_and_9_with() {
        // The Direct Map16 ninth directory entry is only emitted when the
        // level actually has DM16 data, so files without it keep Lunar
        // Magic 3.63's exact 8-entry directory shape.
        let mut file =
            MwlFile { version: MWL_VERSION, flags: 0, attribution: mwl_attribution(), sections: Default::default() };
        file.sections[SECTION_LEVEL_INFO] = vec![1, 2, 3];

        let bytes = file.encode().unwrap();
        let dir_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        assert_eq!(dir_len, 8 * 8, "no DM16: directory must match LM's 8 entries");
        let back = MwlFile::decode(&bytes).unwrap();
        assert!(back.sections[SECTION_DIRECT_MAP16].is_empty());
        assert_eq!(back.sections[SECTION_LEVEL_INFO], vec![1, 2, 3]);

        file.sections[SECTION_DIRECT_MAP16] = vec![9, 9, 9];
        let bytes = file.encode().unwrap();
        let dir_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        assert_eq!(dir_len, 9 * 8, "with DM16: ninth entry must be present");
        let back = MwlFile::decode(&bytes).unwrap();
        assert_eq!(back.sections[SECTION_DIRECT_MAP16], vec![9, 9, 9]);
        assert_eq!(back.sections[SECTION_LEVEL_INFO], vec![1, 2, 3]);
    }

    #[test]
    fn rejects_bad_signature() {
        let mut bytes =
            MwlFile { version: MWL_VERSION, flags: 0, attribution: mwl_attribution(), sections: Default::default() }
                .encode()
                .unwrap();
        bytes[0] = b'X';
        assert!(matches!(MwlFile::decode(&bytes), Err(MwlError::BadSignature)));
    }

    #[test]
    fn section_prefix_round_trip() {
        let body = encode_section(0x18, 0xFFD900, &[1, 2, 3]);
        let (d, s, payload) = decode_section(2, &body).unwrap();
        assert_eq!(d, 0x18);
        assert_eq!(s, 0xFFD900);
        assert_eq!(payload, &[1, 2, 3]);
    }

    #[test]
    fn level_info_round_trip() {
        let sec = SecondaryHeader { bytes: [0x1A, 0x2B, 0x3C, 0x4D], scroll_ext: 0xA5 };
        let raw = encode_level_info(0x105, &sec, 40);
        assert_eq!(raw.len(), LEVEL_INFO_SIZE);
        // Byte 17 carries the LM 3.40+ Layer 2 scroll extension ($06FA00).
        assert_eq!(raw[17], 0xA5);
        let info = decode_level_info(&raw).unwrap();
        assert_eq!(info.level_num, 0x105);
        assert_eq!(info.secondary.bytes, sec.bytes);
        assert_eq!(info.secondary.scroll_ext, 0xA5);
        assert_eq!(info.height_tiles, 40);
        // The vanilla default encodes as 0 so pre-existing MWL files (zeroed
        // reserved bytes) keep decoding as "default".
        let raw_default = encode_level_info(0x105, &sec, VANILLA_HORIZONTAL_HEIGHT_TILES);
        assert_eq!(&raw_default[6..8], &[0, 0]);
        assert_eq!(decode_level_info(&raw_default).unwrap().height_tiles, 0);
    }

    #[test]
    fn bg_descriptor_values() {
        // Lunar Magic's own values for legacy backgrounds (verified against
        // the LM 3.63 binary's descriptor selection).
        assert_eq!(bg_descriptor(0), 0x08);
        assert_eq!(bg_descriptor(1), 0x18);
    }

    #[test]
    fn bg_high_byte_boundary() {
        assert_eq!(bg_high_byte_for_pointer(0xFFD900), 0);
        assert_eq!(bg_high_byte_for_pointer(0xFFE8FD), 0);
        assert_eq!(bg_high_byte_for_pointer(0xFFE8FE), 1);
        assert_eq!(bg_high_byte_for_pointer(0xFFFFFF), 1);
    }

    #[test]
    fn bg_words_round_trip() {
        let mut entries = [0u8; BG_LEGACY_LEN];
        for (i, e) in entries.iter_mut().enumerate() {
            *e = (i * 7 % 251) as u8;
        }
        for high in [0u8, 1] {
            let words = bg_legacy_to_words(&entries, high);
            assert_eq!(words.len(), BG_WORD_COUNT);
            // Unused bands stay zero.
            assert!(words[0x1B0..0x200].iter().all(|&w| w == 0));
            assert!(words[0x3B0..0x400].iter().all(|&w| w == 0));
            // Spot-check the two remapped bands.
            assert_eq!(words[0], entries[0] as u16 | ((high as u16) << 8));
            assert_eq!(words[0x1AF], entries[0x1AF] as u16 | ((high as u16) << 8));
            assert_eq!(words[0x200], entries[0x1B0] as u16 | ((high as u16) << 8));
            assert_eq!(words[0x3AF], entries[0x35F] as u16 | ((high as u16) << 8));
            let (back, back_high) = bg_words_to_legacy(&words).unwrap();
            assert_eq!(back, entries);
            assert_eq!(back_high, high);
        }
    }

    #[test]
    fn exanimation_section_round_trip() {
        use crate::exanimation::{ExAnimFrame, ExAnimFrameKind, ExAnimTrigger, ExAnimation};
        let anim = ExAnimation {
            frames: vec![
                ExAnimFrame {
                    kind: ExAnimFrameKind::Line8x8,
                    dest: 0x1940,
                    speed: 0,
                    trigger: ExAnimTrigger::Always,
                    trigger_num: 0,
                    frames: 3,
                    units_per_frame: 1,
                    payload: vec![0x1920, 0x1930, 0x1950],
                },
                ExAnimFrame {
                    kind: ExAnimFrameKind::PaletteRotate,
                    dest: 0x00,
                    speed: 0,
                    trigger: ExAnimTrigger::Always,
                    trigger_num: 0,
                    frames: 3,
                    units_per_frame: 3,
                    payload: vec![0x0000, 0x2000, 0x4000],
                },
            ],
            disable_original: true,
        };
        let body = exanimation::encode_animation(&anim).unwrap();
        let section = encode_section(0x18, 0xFFD900, &body);
        let (_, _, payload) = decode_section(SECTION_EXANIMATION, &section).unwrap();
        let (back, _) = exanimation::decode_animation(payload).unwrap();
        assert_eq!(back.frames.len(), 2);
        assert_eq!(back.frames[0].dest, 0x1940);
        assert_eq!(back.frames[0].payload, vec![0x1920, 0x1930, 0x1950]);
        assert_eq!(back.frames[1].kind, ExAnimFrameKind::PaletteRotate);
        assert!(back.disable_original);
    }

    #[test]
    fn bg_words_reject_mixed_high_byte() {
        let mut words = [0u16; BG_WORD_COUNT];
        words[0] = 0x0012;
        words[1] = 0x0134;
        assert!(matches!(bg_words_to_legacy(&words), Err(MwlError::MixedBackgroundHighByte)));
    }

    // Real-ROM tests: need `ROM_PATH` pointing at a headerless SMW ROM.
    fn test_rom() -> Option<SmwRom> {
        let path = std::env::var("ROM_PATH").ok()?;
        SmwRom::from_file(&path).ok()
    }


    /// The layout this section writes was measured from Lunar Magic's own ROM
    /// writes, so check it against the ROM rather than only against a synthetic
    /// buffer: follow the existing `$0EF600` entries, confirm each names a
    /// payload with a RATS tag immediately before it, then write one and confirm
    /// the result has the same shape.
    ///
    /// `SmwRom::from_file` strips the SMC header, so `rom_bytes()` is headerless
    /// and `header_offset` is 0 - not 0x200, which is the file's offset.
    #[test]
    #[ignore]
    fn palette_matches_lunar_magic_layout_on_the_real_rom() {
        let rom = test_rom().expect("ROM_PATH must point at a headered SMW ROM");
        let bytes = rom.rom_bytes();
        let hdr = 0;

        let tbl = snes_to_file(LM_CUSTOM_PALETTE_TABLE, hdr).unwrap();
        let mut followed = 0;
        // This layout only exists where Lunar Magic's palette engine is
        // installed. On a vanilla ROM $0EF600 is bank-$0E music data, so a
        // non-zero entry there is not a pointer and following it would read
        // out of range rather than report anything useful.
        let flag = snes_to_file(LM_PALETTE_ENGINE_FLAG, hdr).unwrap();
        assert_eq!(bytes[flag], 0x5C,
            "this test needs a ROM with Lunar Magic's palette engine installed; \u{0}$0EF600 is vanilla music data without it");

        for lvl in 0..0x200u32 {
            let e = tbl + (lvl * 3) as usize;
            let snes = u32::from_le_bytes([bytes[e], bytes[e + 1], bytes[e + 2], 0]);
            if snes == 0 {
                continue; // no custom palette for this level
            }
            let pc = match AddrPc::try_from_lorom(AddrSnes(snes)) {
                Ok(p) => p.0 as usize,
                Err(_) => panic!("level {lvl} palette pointer {snes:#06X} is not a valid LoROM address"),
            };
            let fo = pc + hdr;
            assert!(fo >= 8 && fo + MWL_PALETTE_PAYLOAD_LEN <= bytes.len(),
                "level {lvl} palette pointer {snes:#06X} points outside the ROM");
            assert_eq!(&bytes[fo - 8..fo - 4], b"STAR", "level {lvl} payload has no RATS tag before it");
            let size = u16::from_le_bytes([bytes[fo - 4], bytes[fo - 3]]);
            assert_eq!(size, (MWL_PALETTE_PAYLOAD_LEN - 1) as u16, "level {lvl} payload size");
            followed += 1;
        }
        assert!(followed > 0, "expected at least one level with a custom palette");

        // Writing one has to produce that same shape.
        let mut written = bytes.to_vec();
        let payload: Vec<u8> = (0..MWL_PALETTE_PAYLOAD_LEN).map(|i| (i % 251) as u8).collect();
        import_palette(&mut written, &payload, 0x66, 0x008000, hdr).unwrap();

        let e = tbl + (0x66 * 3) as usize;
        let snes = u32::from_le_bytes([written[e], written[e + 1], written[e + 2], 0]);
        let pc = AddrPc::try_from_lorom(AddrSnes(snes)).unwrap().0 as usize;
        let fo = pc + hdr;
        assert_eq!(&written[fo - 8..fo - 4], b"STAR");
        assert_eq!(u16::from_le_bytes([written[fo - 4], written[fo - 3]]), (MWL_PALETTE_PAYLOAD_LEN - 1) as u16);
        assert_eq!(&written[fo..fo + MWL_PALETTE_PAYLOAD_LEN], &payload[..]);
    }



    /// Export must carry a level's custom palette out verbatim, and must leave
    /// the section empty for a level that uses SMW's shared palettes.
    ///
    /// `hack.smc` has custom palettes on levels 1, 2, 3, 4 and 6, so this
    /// checks a level that has one and a level that does not rather than
    /// asserting against a fixture.
    #[test]
    #[ignore]
    fn export_carries_the_custom_palette_verbatim() {
        let rom = test_rom().expect("ROM_PATH must point at a headered SMW ROM");
        let bytes = rom.rom_bytes();

        for lvl in [1u32, 2, 3, 4, 6] {
            let file = export_level(&rom, lvl).unwrap();
            let section = &file.sections[SECTION_PALETTE];
            assert!(!section.is_empty(), "level {lvl} has a custom palette");
            let (_, _, payload) = decode_section(SECTION_PALETTE, section).unwrap();
            assert_eq!(payload.len(), MWL_PALETTE_PAYLOAD_LEN);

            // The payload is the ROM blob unchanged, not a reordered copy.
            let (direct, _) = export_palette(bytes, lvl).unwrap();
            assert_eq!(payload, &direct[..], "level {lvl} payload");

            // And every colour is a legal BGR555 word.
            for w in payload.chunks_exact(2) {
                assert!(u16::from_le_bytes([w[0], w[1]]) & 0x8000 == 0,
                    "level {lvl} has a word with bit 15 set, which BGR555 never uses");
            }
        }

        // A level without one exports an empty section, as Lunar Magic does.
        for lvl in [0u32, 0x66] {
            let file = export_level(&rom, lvl).unwrap();
            assert!(file.sections[SECTION_PALETTE].is_empty(), "level {lvl} should export empty");
        }
    }



    /// End to end: export a level, import it back, and check the result still
    /// parses and the level still looks like the same level.
    ///
    /// The unit tests check bytes. This checks that nothing upstream - the
    /// parser, the renderer - is left with a ROM it cannot read, which is the
    /// property that matters after the free-space allocator changed.
    ///
    /// A level whose Layer 2 background cannot fit the region the game reads it
    /// from is refused rather than written badly, and that is also a valid
    /// outcome: the refusal must leave the buffer alone.
    #[test]
    #[ignore]
    fn import_round_trips_end_to_end_on_the_real_rom() {
        let raw = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
        let hdr = if raw.len() % 0x400 == 0x200 { 0x200 } else { 0 };
        let mut imported = 0;
        let mut refused = 0;

        for lvl in [0x1u32, 0x9, 0x66, 0x105] {
            let rom = test_rom().expect("ROM_PATH must point at a headered SMW ROM");
            let mwl = export_level(&rom, lvl).unwrap();
            let mut buf = raw.clone();
            if import_level(&mut buf, &mwl, lvl, hdr).is_err() {
                refused += 1;
                continue;
            }
            let rom2 = SmwRom::from_rom(Rom::new(buf).unwrap())
                .unwrap_or_else(|e| panic!("level {lvl:#05x} does not reparse after import: {e}"));
            let l = &rom2.levels[lvl as usize];
            // The import repointed the data but must not have changed the level.
            assert_eq!(l.primary_header.0, rom.levels[lvl as usize].primary_header.0,
                "level {lvl:#05x} primary header changed");
            assert_eq!(l.layer1.objects().len(), rom.levels[lvl as usize].layer1.objects().len(),
                "level {lvl:#05x} object count changed");
            imported += 1;
        }
        assert!(imported > 0, "no level imported at all");
        assert!(refused + imported == 4);
    }


    /// The path a user actually takes: export a level that HAS a custom palette,
    /// import it into another level, and check the palette landed.
    ///
    /// The unit tests call `import_palette` directly, and the only test that goes
    /// through `import_level` uses a wrong-length payload to check refusal. So the
    /// integration - decode section 4, validate, write - was untested.
    #[test]
    #[ignore]
    fn importing_a_level_carries_its_palette_through_import_level() {
        let rom = test_rom().expect("ROM_PATH must point at a headered SMW ROM");
        // This test needs a level that actually has a custom palette, which only
        // exists on a ROM with Lunar Magic's palette engine. Without the check it
        // failed as BadSectionPrefix(4) from decoding an empty section, which reads
        // like a format bug rather than the wrong ROM.
        let raw_for_flag = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
        let hdr_for_flag = if raw_for_flag.len() % 0x400 == 0x200 { 0x200 } else { 0 };
        let flag = snes_to_file(LM_PALETTE_ENGINE_FLAG, hdr_for_flag).unwrap();
        assert_eq!(raw_for_flag[flag], 0x5C,
            "this test needs a ROM with Lunar Magic's palette engine installed");

        let src = 1u32; // hack.smc has a custom palette here
        let dst = 0x77u32;

        let mwl = export_level(&rom, src).unwrap();
        let (_, _, expected) = decode_section(SECTION_PALETTE, &mwl.sections[SECTION_PALETTE]).unwrap();
        assert!(!expected.is_empty(), "level {src} should have a custom palette to carry");

        let original = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
        let mut raw = original.clone();
        let hdr = if raw.len() % 0x400 == 0x200 { 0x200 } else { 0 };
        import_level(&mut raw, &mwl, dst, hdr).unwrap();

        // Follow the destination's $0EF600 entry and compare against the source.
        let entry = snes_to_file(LM_CUSTOM_PALETTE_TABLE + dst * 3, hdr).unwrap();
        let snes = u32::from_le_bytes([raw[entry], raw[entry + 1], raw[entry + 2], 0]);
        assert_ne!(snes, 0, "the destination's palette pointer was not written");
        let pc = AddrPc::try_from_lorom(AddrSnes(snes)).unwrap().0 as usize;
        assert_eq!(&raw[pc + hdr..pc + hdr + MWL_PALETTE_PAYLOAD_LEN], &expected[..],
            "the palette written by import_level differs from the one exported");

        // And the source must be untouched.
        let src_entry = snes_to_file(LM_CUSTOM_PALETTE_TABLE + src * 3, hdr).unwrap();
        assert_eq!(&raw[src_entry..src_entry + 3],
            &original[src_entry..src_entry + 3],
            "importing into {dst:#X} changed level {src:#X}'s palette entry");
    }

    /// Section 4 must carry PER-LEVEL data.
    ///
    /// This is the question that caught a wrong section-5 export: the vanilla
    /// lane tables are indexed by entrance ID globally, so exporting "the
    /// level's exits" by scanning them produced byte-identical output for every
    /// level. Unit tests and round-trip tests both passed on that, because
    /// neither asked whether different levels gave different results.
    ///
    /// Palettes genuinely are per-level, so this asserts both halves: some levels
    /// have one, and they do not all share the same bytes.
    #[test]
    #[ignore]
    fn exported_palettes_are_per_level_not_global() {
        let rom = test_rom().expect("ROM_PATH must point at a headered SMW ROM");
        let mut payloads: Vec<Vec<u8>> = Vec::new();
        let mut with_palette = 0;
        for lvl in 0..0x200u32 {
            // Some levels cannot export at all (a background that is not 0x800);
            // that is a pre-existing limit, not what this test is about.
            let file = match export_level(&rom, lvl) {
                Ok(f) => f,
                Err(_) => continue,
            };
            if file.sections[SECTION_PALETTE].is_empty() {
                continue;
            }
            with_palette += 1;
            let (_, _, p) = decode_section(SECTION_PALETTE, &file.sections[SECTION_PALETTE]).unwrap();
            payloads.push(p.to_vec());
        }
        assert!(with_palette > 0, "expected this ROM to have at least one custom palette");

        let distinct: std::collections::HashSet<&Vec<u8>> = payloads.iter().collect();
        assert!(
            distinct.len() > 1,
            "every level exported the same {} bytes - a palette export has to be per-level, \
             the same mistake a global-lane scan makes",
            payloads[0].len()
        );
    }


    /// Section 5 has to survive export -> import -> export.
    ///
    /// Import writes the three lane bytes from each record into the ROM's lanes.
    /// Re-export reads the level's object stream for the entrance IDs and reads
    /// those same lanes back, so the section should come out identical.
    ///
    /// The round-trip test above compares only Layer 1, Layer 2 and sprites, so
    /// without this the section-5 export could drift and nothing would notice.

    /// The section-6 import glue, which no test reached before this.
    ///
    /// `exanimation_section_round_trip` covers encode -> decode_section ->
    /// decode_animation. It never calls `import_level`, so the path that decodes,
    /// merges into the ROM's ExAnimation data and writes it back was untested -
    /// the same shape of gap section 5 had, where the codec was fine and the glue
    /// was not.
    #[test]
    #[ignore]
    fn section6_import_writes_the_level_animation() {
        use crate::exanimation::{ExAnimFrame, ExAnimFrameKind, ExAnimTrigger, ExAnimation, ExAnimationData};

        let rom = test_rom().expect("ROM_PATH must point at a headered SMW ROM");
        let raw = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
        let hdr = if raw.len() % 0x400 == 0x200 { 0x200 } else { 0 };
        let dst = 0x40u32;

        let mut file = export_level(&rom, 0x1).unwrap();
        let anim = ExAnimation {
            frames: vec![ExAnimFrame {
                kind: ExAnimFrameKind::Line8x8,
                dest: 0x1940,
                speed: 1,
                trigger: ExAnimTrigger::Always,
                trigger_num: 0,
                frames: 2,
                units_per_frame: 1,
                payload: vec![0x1920, 0x1930],
            }],
            disable_original: true,
        };
        let body = exanimation::encode_animation(&anim).unwrap();
        file.sections[SECTION_EXANIMATION] = encode_section(0x18, 0xFFD900, &body);

        let mut buf = raw.clone();
        import_level(&mut buf, &file, dst, hdr).unwrap();

        // The animation must be readable back from the ROM, on the target level.
        let data = ExAnimationData::parse(&buf).expect("import should have written an ExAnimation block");
        let stored = data.levels.get(&(dst as u16)).expect("the target level has no animation");
        assert_eq!(stored.frames.len(), 1);
        assert_eq!(stored.frames[0].dest, 0x1940);
        assert_eq!(stored.frames[0].payload, vec![0x1920, 0x1930]);
        assert!(stored.disable_original);

        // And it must be per-level: another level must not have picked it up.
        let other = data.levels.get(&0x41u16);
        assert!(other.is_none() || other.map(|a| a.frames.is_empty()).unwrap_or(true),
            "importing into {dst:#X} also wrote level {:#X}", 0x41u16);
    }

    #[test]
    #[ignore]
    fn section5_survives_an_export_import_export_cycle() {
        let rom = test_rom().expect("ROM_PATH must point at a headered SMW ROM");
        let raw = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
        let hdr = if raw.len() % 0x400 == 0x200 { 0x200 } else { 0 };

        // Find a level that actually uses secondary exits.
        let mut src = None;
        for lvl in 0..0x200u32 {
            if let Ok(f) = export_level(&rom, lvl) {
                if !f.sections[SECTION_SECONDARY_ENTRANCES].is_empty() {
                    src = Some((lvl, f));
                    break;
                }
            }
        }
        let (lvl, first) = src.expect("no level in this ROM uses a secondary exit");

        let mut buf = raw.clone();
        import_level(&mut buf, &first, lvl, hdr).unwrap();
        let rom2 = crate::SmwRom::from_rom(Rom::new(buf).unwrap()).unwrap();
        let second = export_level(&rom2, lvl).unwrap();

        assert_eq!(
            second.sections[SECTION_SECONDARY_ENTRANCES],
            first.sections[SECTION_SECONDARY_ENTRANCES],
            "level {lvl:#05x}'s secondary entrances changed across import"
        );
    }

    #[test]
    #[ignore]
    fn export_level_105_shape() {
        let rom = test_rom().expect("ROM_PATH must point at a headerless SMW ROM");
        let mwl = export_level(&rom, 0x105).unwrap();
        assert_eq!(mwl.version, MWL_VERSION);
        let bytes = mwl.encode().unwrap();
        let back = MwlFile::decode(&bytes).unwrap();

        // Level info: level number + secondary header round-trip.
        let info = decode_level_info(&back.sections[SECTION_LEVEL_INFO]).unwrap();
        assert_eq!(info.level_num, 0x105);
        assert_eq!(info.secondary.bytes, rom.levels[0x105].secondary_header.bytes);
        // Byte 17: scroll extension ($06FA00) round-trips. Asserted against
        // whatever the ROM holds rather than against $FF, because $FF is only
        // true of an uninstalled vanilla ROM - a Lunar Magic hack has the
        // scroll extension installed and this assertion made the test
        // unrunnable on any ROM the repository actually has. The line above is
        // the round-trip check; this one only pinned a vanilla fact.
        assert_eq!(info.secondary.scroll_ext, rom.levels[0x105].secondary_header.scroll_ext);

        // Layer 1: 5-byte primary header + terminated object stream.
        let (d1, _, p1) = decode_section(SECTION_LAYER1, &back.sections[SECTION_LAYER1]).unwrap();
        assert_eq!(d1, 0);
        assert_eq!(&p1[..5], &rom.levels[0x105].primary_header.0);
        assert_eq!(&p1[5..], rom.levels[0x105].layer1.as_bytes());

        // Layer 2: level 105 uses a background in the vanilla ROM.
        let (d2, src2, p2) = decode_section(SECTION_LAYER2, &back.sections[SECTION_LAYER2]).unwrap();
        assert_eq!((src2 >> 16) as u8, LAYER2_BG_BANK);
        assert_eq!(p2.len(), BG_MWL_PAYLOAD_LEN);
        let high = bg_high_byte_for_pointer(src2);
        assert_eq!(d2, bg_descriptor(high));

        // Sprites: 1-byte header + terminated stream, zero prefix.
        let (d3, s3, p3) = decode_section(SECTION_SPRITES, &back.sections[SECTION_SPRITES]).unwrap();
        assert_eq!((d3, s3), (0, 0));
        assert_eq!(p3[0], rom.levels[0x105].sprite_header.0);
        assert_eq!(&p3[1..], rom.levels[0x105].sprite_layer.as_bytes());

        // Unsupported sections stay empty; section 7 (ExGFX/bypass) encodes
        // to its minimal "no bypass record" form on a vanilla level.
        for i in [4, 5, 6] {
            assert!(back.sections[i].is_empty(), "section {i} should be empty");
        }
        let (_, _, p7) = decode_section(SECTION_EXGFX_BYPASS, &back.sections[SECTION_EXGFX_BYPASS]).unwrap();
        let (b7, f7) = exgfx::decode_mwl_section(p7).unwrap();
        assert!(b7.is_none(), "vanilla level 105 has no bypass record");
        assert!(f7.is_empty());
    }

    #[test]
    #[ignore]
    fn exgfx_bypass_mwl_export_import_round_trip() {
        // Section 7 end-to-end on a scratch copy of the real ROM: stage an
        // ExGFX file + bypass record, export the level, then import into a
        // fresh scratch ROM as a different level and verify the bypass
        // re-homes and the file is inserted. Level 0x9 uses Layer 2 objects
        // (not a background) so the import fits the scratch ROM's free space.
        let path = std::env::var("ROM_PATH").expect("ROM_PATH must point at a real SMW ROM");
        let rom_bytes = std::fs::read(&path).expect("read ROM");
        let header_offset = if rom_bytes.len() % 0x400 == 0x200 { 0x200 } else { 0 };
        let (smc_header, body) = rom_bytes.split_at(header_offset);
        let expanded = crate::rom_expansion::expand_rom(&crate::Rom::new(body.to_vec()).unwrap(), 0x40_0000)
            .expect("expand scratch ROM");
        let mut rom_bytes = smc_header.to_vec();
        rom_bytes.extend_from_slice(expanded.bytes());

        let raw: Vec<u8> = (0..exgfx::EXGFX_FILE_BYTES).map(|i| (i & 0xFF) as u8).collect();
        let mut data = exgfx::ExGfxData::parse(&rom_bytes);
        data.insert_raw(0x80, raw.clone()).unwrap();
        data.write_to_rom(&mut rom_bytes, header_offset).unwrap();
        let mut bypass = exgfx::BypassData::parse(&rom_bytes).unwrap_or_default();
        bypass.set_slot(0x9, 0, 0x80).unwrap(); // FG1 <- ExGFX80
        bypass.set_slot(0x9, 5, 0x0D).unwrap(); // SP2 <- vanilla GFX0D
        bypass.write_to_rom(&mut rom_bytes, header_offset).unwrap();

        let rom = crate::SmwRom::from_rom(crate::Rom::new(rom_bytes.clone()).unwrap()).unwrap();
        let mwl = export_level(&rom, 0x9).unwrap();
        assert!(!mwl.sections[SECTION_EXGFX_BYPASS].is_empty(), "section 7 should carry the bypass + file reference");

        let mut rom2 = rom_bytes.clone();
        import_level(&mut rom2, &mwl, 0x107, header_offset).unwrap();
        let b2 = exgfx::BypassData::parse(&rom2).unwrap();
        assert_eq!(b2.slot(0x107, 0), Some(0x80));
        assert_eq!(b2.slot(0x107, 5), Some(0x0D));
        assert_eq!(b2.slot(0x107, 1), Some(exgfx::BYPASS_DEFAULT));
        let d2 = exgfx::ExGfxData::parse(&rom2);
        assert_eq!(d2.files.get(&0x80).unwrap().raw_bytes(), raw.as_slice());
    }

    #[test]
    #[ignore]
    fn export_import_round_trip() {
        // Level 0x0 exercises the background path: its BG compresses small
        // enough to fit the vanilla ROM's bank-$0C free space.
        round_trip_level(0x0);
    }

    #[test]
    #[ignore]
    fn export_import_round_trip_l2_objects() {
        // Level 0x9 uses Layer 2 objects instead of a background.
        round_trip_level(0x9);
    }

    #[test]
    fn direct_map16_section_round_trip() {
        use crate::direct_map16::{DirectMap16Condition, DirectMap16Data, DirectMap16Object};
        let mut data = DirectMap16Data::default();
        data.levels.insert(
            0x105,
            vec![DirectMap16Object {
                x: 3,
                y: 5,
                w: 4,
                h: 2,
                pw: 2,
                ph: 1,
                tiles: vec![0x25, 0x26],
                condition: Some(DirectMap16Condition { ram_addr: 0x14AF, bit: 8 }),
            }],
        );
        let section = encode_section(0, 0, &data.encode());
        let (_, _, payload) = decode_section(SECTION_DIRECT_MAP16, &section).unwrap();
        let back = DirectMap16Data::decode(payload).unwrap();
        let objs = back.objects_for(0x105);
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].x, 3);
        assert_eq!(objs[0].tiles, vec![0x25, 0x26]);
        assert_eq!(objs[0].condition, Some(DirectMap16Condition { ram_addr: 0x14AF, bit: 8 }));
    }

    #[test]
    #[ignore]
    fn direct_map16_mwl_export_import_round_trip() {
        use crate::direct_map16::{DirectMap16Data, DirectMap16Object};
        let path = std::env::var("ROM_PATH").expect("ROM_PATH must point at a headerless SMW ROM");
        let mut bytes = std::fs::read(&path).unwrap();

        // Author DM16 objects for level 0x0 directly on the scratch ROM.
        // (0x0's Layer 2 background compresses small enough to fit the
        // vanilla ROM's bank-$0C free space on reimport; 0x105's does not,
        // which is a pre-existing import_level limitation unrelated to DM16.)
        let mut data = DirectMap16Data::default();
        data.levels.insert(
            0x0,
            vec![DirectMap16Object { x: 8, y: 16, w: 3, h: 3, pw: 1, ph: 1, tiles: vec![0x130], condition: None }],
        );
        data.write_to_rom(&mut bytes, 0).unwrap();
        let rom = SmwRom::from_rom(Rom::new(bytes.clone()).unwrap()).expect("reparse authored ROM");

        // Export: section 8 carries the objects.
        let mwl = export_level(&rom, 0x0).unwrap();
        assert!(!mwl.sections[SECTION_DIRECT_MAP16].is_empty());

        // Import into level 0x107 of a fresh scratch copy.
        let mut bytes2 = std::fs::read(&path).unwrap();
        import_level(&mut bytes2, &mwl, 0x107, 0).unwrap();
        let rom2 = SmwRom::from_rom(Rom::new(bytes2).unwrap()).expect("reparse imported ROM");
        let objs = rom2.direct_map16.objects_for(0x107);
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].x, 8);
        assert_eq!(objs[0].w, 3);
        assert_eq!(objs[0].tiles, vec![0x130]);
        // Level 0x0 of the fresh copy has no DM16 data.
        assert!(rom2.direct_map16.objects_for(0x0).is_empty());
    }

    #[test]
    #[ignore]
    fn import_default_height_clears_custom() {
        use crate::level::dimensions::{LevelHeights, VANILLA_HORIZONTAL_HEIGHT_TILES};
        // Level 0x9 uses Layer 2 objects, so its import needs no bank-$0C
        // free space (the height RATS block allocator scans forward from
        // PC 0x8000 and can fragment bank $0C's runs on a scratch ROM).
        let rom = test_rom().expect("ROM_PATH must point at a headerless SMW ROM");
        let screens = rom.levels[0x9].primary_header.level_length() as u32 + 1;

        // Scratch ROM with a custom height stored for level 0x9.
        // These tests read the file raw, so the SMC header is still in it and
        // every address has to account for it. Passing 0 used to make them read
        // the wrong bytes and fail on any headered ROM.
        let mut bytes = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
        let hdr = if bytes.len() % 0x400 == 0x200 { 0x200 } else { 0 };
        let mut heights = LevelHeights::default();
        heights.set(0x9, 40, screens).unwrap();
        heights.write_to_rom(&mut bytes, hdr).unwrap();
        assert_eq!(LevelHeights::parse(&bytes).unwrap().get(0x9), 40);

        // Export the level, then rewrite section 0 with a default (vanilla)
        // height — as an old/zeroed MWL would carry — and import it.
        let mut mwl = export_level(&rom, 0x9).unwrap();
        let info = decode_level_info(&mwl.sections[SECTION_LEVEL_INFO]).unwrap();
        mwl.sections[SECTION_LEVEL_INFO] =
            encode_level_info(0x9, &info.secondary, VANILLA_HORIZONTAL_HEIGHT_TILES).to_vec();
        import_level(&mut bytes, &mwl, 0x9, 0).unwrap();

        // The stale custom height must be gone, not left behind. Clearing
        // the only entry erases the RATS block entirely (`NotFound`), which
        // also reads as vanilla.
        match LevelHeights::parse(&bytes) {
            Ok(h) => assert_eq!(h.get(0x9), VANILLA_HORIZONTAL_HEIGHT_TILES),
            Err(crate::level::dimensions::LevelHeightError::NotFound) => {}
            Err(e) => panic!("unexpected parse error: {e:?}"),
        }
    }

    /// Every rejection in `import_level` has to happen before the first write.
    ///
    /// The section checks used to sit at the END, after heights, background,
    /// ExAnimation, ExGFX and Direct Map16 had already been written into the
    /// caller's buffer. That was latent rather than user-visible - the one
    /// production caller uses `?`, so the failure propagated before the ROM
    /// reached disk - but a function that mutates its argument and then fails is
    /// a trap for the next caller that does not discard the buffer.
    ///
    /// This used to trigger on an unsupported palette section. Section 4 is
    /// implemented now, so it triggers on a wrong-length one instead; the
    /// property under test is unchanged.
    #[test]
    #[ignore]
    fn rejected_import_leaves_rom_untouched() {
        let rom_path = std::env::var("ROM_PATH").expect("set ROM_PATH");
        let rom = crate::SmwRom::from_file(std::env::var("ROM_PATH").unwrap()).unwrap();
        let mut mwl = export_level(&rom, 0x105).unwrap();

        // What Lunar Magic always writes: a non-empty palette section.
        mwl.sections[SECTION_PALETTE] = encode_section(SECTION_PALETTE as u32, 0x00C600, &[0u8; 0x20]);

        let before = std::fs::read(&rom_path).unwrap();
        let mut bytes = before.clone();
        let err = import_level(&mut bytes, &mwl, 0x105, 0);

        assert!(
            matches!(err, Err(MwlError::BadSectionPayload(SECTION_PALETTE))),
            "expected BadSectionPayload for the palette, got {err:?}"
        );
        assert_eq!(bytes, before, "a rejected import modified the ROM anyway");
    }

    fn round_trip_level(level_num: u32) {
        let rom = test_rom().expect("ROM_PATH must point at a headerless SMW ROM");
        let mwl = export_level(&rom, level_num).unwrap();

        // Import into a scratch copy of the ROM at the same level. Read raw, so
        // the SMC header is still present and the offset is not 0.
        let mut bytes = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
        let hdr = if bytes.len() % 0x400 == 0x200 { 0x200 } else { 0 };
        import_level(&mut bytes, &mwl, level_num, hdr).unwrap();

        // Re-export from the modified ROM: every payload must be identical
        // (only the source addresses in the prefixes change, since the data
        // was repointed into free space).
        let rom2 = SmwRom::from_rom(Rom::new(bytes).unwrap()).expect("reparse modified ROM");
        let mwl2 = export_level(&rom2, level_num).unwrap();
        assert_eq!(mwl2.sections[SECTION_LEVEL_INFO], mwl.sections[SECTION_LEVEL_INFO]);
        for &i in &[SECTION_LAYER1, SECTION_LAYER2, SECTION_SPRITES] {
            let (_, _, p1) = decode_section(i, &mwl.sections[i]).unwrap();
            let (d2, _, p2) = decode_section(i, &mwl2.sections[i]).unwrap();
            assert_eq!(p1, p2, "section {i} payload changed across import");
            if i == SECTION_LAYER2 {
                let (d1, _, _) = decode_section(i, &mwl.sections[i]).unwrap();
                assert_eq!(d1, d2, "background descriptor changed across import");
            }
        }
    }
}

#[cfg(test)]
mod sec5_tests {
    use super::*;

    fn rec(id: u16, fa: u8, fc: u8, fe: u8, d86: u8, d8b: u8) -> [u8; 8] {
        let mut r = [0u8; 8];
        r[0..2].copy_from_slice(&id.to_le_bytes());
        r[2] = fa;
        r[3] = fc;
        r[4] = fe;
        r[5] = d86;
        r[6] = d8b;
        r
    }

    #[test]
    fn section5_records_decode() {
        let mut section = encode_section(SECTION_SECONDARY_ENTRANCES as u32, 0x00C600, &[]);
        section.extend_from_slice(&rec(0x0007, 0xA5, 0x31, 0x09, 0, 0));
        section.extend_from_slice(&rec(0x0010, 0x12, 0x34, 0x56, 0, 0));

        let got = decode_secondary_entrances(&section).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].id, got[0].fa00, got[0].fc00, got[0].fe00), (0x0007, 0xA5, 0x31, 0x09));
        assert_eq!(got[1].id, 0x0010);
    }

    /// The vanilla range is 0x000..0x200, so 0x1FF is the last legal index and
    /// 0x200 is one past it. Both sides have to behave.
    #[test]
    fn section5_index_boundary() {
        let mut section = encode_section(SECTION_SECONDARY_ENTRANCES as u32, 0x00C600, &[]);
        section.extend_from_slice(&rec(0x01FF, 1, 2, 3, 0, 0));
        assert_eq!(decode_secondary_entrances(&section).unwrap()[0].id, 0x01FF);

        let mut over = encode_section(SECTION_SECONDARY_ENTRANCES as u32, 0x00C600, &[]);
        over.extend_from_slice(&rec(0x0200, 1, 2, 3, 0, 0));
        let mwl = MwlFile {
            version: 0x0300,
            flags: 0,
            attribution: [0u8; 48],
            sections: {
                let mut s: [Vec<u8>; SECTION_COUNT] = Default::default();
                s[SECTION_SECONDARY_ENTRANCES] = over;
                s
            },
        };
        let mut rom = vec![0xFFu8; 0x20_0000];
        let before = rom.clone();
        let err = import_level(&mut rom, &mwl, 0, 0x200);
        assert!(matches!(err, Err(MwlError::BadEntranceId(0x0200))), "got {err:?}");
        assert_eq!(rom, before, "a refused import must not touch the ROM");
    }

    #[test]
    fn section5_truncated_record_is_rejected() {
        let mut section = encode_section(SECTION_SECONDARY_ENTRANCES as u32, 0x00C600, &[]);
        section.extend_from_slice(&[1, 2, 3]);
        assert!(matches!(decode_secondary_entrances(&section), Err(MwlError::BadSectionPayload(_))));
    }

    /// A real import has to land in the ROM, not just decode. Run with
    /// `ROM_PATH=/path/to/smw.smc cargo test -p smwe-rom --lib -- --ignored
    /// section5_import_writes_the_vanilla_lanes`.
    #[test]
    #[ignore]
    fn section5_import_writes_the_vanilla_lanes() {
        let rom_path = std::env::var("ROM_PATH").expect("set ROM_PATH");
        let rom = crate::SmwRom::from_file(std::env::var("ROM_PATH").unwrap()).unwrap();
        let mut mwl = export_level(&rom, 0x105).unwrap();

        let mut section = encode_section(SECTION_SECONDARY_ENTRANCES as u32, 0x00C600, &[]);
        section.extend_from_slice(&rec(0x0007, 0xA5, 0x31, 0x09, 0, 0));
        mwl.sections[SECTION_SECONDARY_ENTRANCES] = section;

        let mut bytes = std::fs::read(&rom_path).unwrap();
        let header_offset = crate::rom_expansion::smc_header_offset(&bytes);
        import_level(&mut bytes, &mwl, 0x105, header_offset).expect("import");

        // Read the three lanes back the way the game would.
        let rom2 = crate::Rom::new(bytes).unwrap();
        let e = crate::level::secondary_entrance::SecondaryEntrance::read_from_rom(&rom2, 0x0007).unwrap();
        assert_eq!(e.bg_initial_pos(), 0xA5 >> 6, "$05FA00 lane landed");
        assert_eq!(e.screen_number(), 0x31 & 0x1F, "$05FC00 lane landed");

        // The destination lane must be untouched: the specs disagree about it
        // and this importer deliberately does not write it.
        let before = crate::Rom::new(std::fs::read(&rom_path).unwrap()).unwrap();
        assert_eq!(
            e.bytes()[0],
            crate::level::secondary_entrance::SecondaryEntrance::read_from_rom(&before, 0x0007).unwrap().bytes()[0],
            "the destination byte must not be modified"
        );
    }

    /// The v3.00 option bytes cannot be placed, so the import must refuse
    /// rather than drop them.
    #[test]
    fn section5_dynamic_bytes_refuse_rather_than_silently_drop() {
        let mut section = encode_section(SECTION_SECONDARY_ENTRANCES as u32, 0x00C600, &[]);
        section.extend_from_slice(&rec(0x0001, 0, 0, 0, 0x11, 0x22));
        let mwl = MwlFile { version: 0x0300, flags: 0, attribution: [0u8; 48], sections: Default::default() };
        let mut mwl = mwl;
        mwl.sections[SECTION_SECONDARY_ENTRANCES] = section;
        mwl.sections[SECTION_LEVEL_INFO] = vec![0u8; LEVEL_INFO_SIZE];

        let mut rom = vec![0xFFu8; 0x20_0000];
        let before = rom.clone();
        let err = import_level(&mut rom, &mwl, 0, 0x200);
        assert!(matches!(err, Err(MwlError::UnsupportedEntranceExtension)), "expected the v3.00 refusal, got {err:?}");
        assert_eq!(rom, before, "a refused import must not touch the ROM");
    }
}


#[cfg(test)]
mod sec5_export_tests {
    use super::*;

    /// The mistake this replaces: the lane tables are indexed by entrance ID
    /// globally, so scanning them gives the same records for every level.
    /// Section 5 has to come from the level's object stream instead.
    #[test]
    #[ignore]
    fn section5_export_is_per_level() {
        let rom = crate::SmwRom::from_file(std::env::var("ROM_PATH").unwrap()).unwrap();
        let mut sections: Vec<(u32, Vec<u8>)> = Vec::new();
        for lvl in 0..0x200u32 {
            let file = match export_level(&rom, lvl) {
                Ok(f) => f,
                Err(_) => continue,
            };
            if !file.sections[SECTION_SECONDARY_ENTRANCES].is_empty() {
                sections.push((lvl, file.sections[SECTION_SECONDARY_ENTRANCES].clone()));
            }
        }
        assert!(
            !sections.is_empty(),
            "expected at least one level in this ROM to use a secondary exit"
        );

        // Two levels with exits must not produce identical records.
        let distinct: std::collections::HashSet<&Vec<u8>> = sections.iter().map(|(_, s)| s).collect();
        assert!(
            distinct.len() > 1 || sections.len() == 1,
            "{} levels exported identical section 5 - the lanes are global, so this \
             means the export is scanning them instead of the object stream",
            sections.len()
        );

        // And every record must decode, with an id inside the vanilla range.
        for (lvl, s) in &sections {
            let decoded = decode_secondary_entrances(s)
                .unwrap_or_else(|e| panic!("level {lvl:#05x} produced an undecodable section: {e}"));
            assert!(!decoded.is_empty());
            for e in decoded {
                assert!((e.id as usize) < crate::level::secondary_entrance::SECONDARY_ENTRANCE_COUNT_VANILLA);
            }
        }
    }
}

#[cfg(test)]
mod lm_fixture_tests {
    use super::*;

    /// Ground truth from Lunar Magic 3.71, captured by exporting `hack.smc`
    /// with the real tool:
    ///
    ///     Lunar Magic.exe -ExportLevel rom.smc out.mwl 1
    ///     Lunar Magic.exe -ExportLevel rom.smc l0x105.mwl 0x105
    ///
    /// These two files are the only direct evidence in this repository of what
    /// Lunar Magic writes. Everything about the MWL format here was derived from
    /// specs and disassembly until they existed, and two of those derivations were
    /// wrong about section 5.
    fn fixture(name: &str) -> MwlFile {
        let bytes = std::fs::read(format!("{}/tests/fixtures/{name}",
            std::env::var("CARGO_MANIFEST_DIR").unwrap().trim_end_matches("crates/smwe-rom")))
            .unwrap_or_else(|e| panic!("missing fixture {name}: {e}"));
        MwlFile::decode(&bytes).unwrap()
    }

    /// Section 5 must contain the entrances that point AT the level - not the
    /// exits in its object stream, and not the lanes it happens to use.
    #[test]
    fn section5_records_match_lunar_magic() {
        // Level 0x105 has no exit objects at all, yet Lunar Magic still exports
        // one entrance for it. That is what rules out the object-stream reading.
        let f = fixture("lm371_level_0105.mwl");
        let (_, _, payload) = decode_section(SECTION_SECONDARY_ENTRANCES, &f.sections[SECTION_SECONDARY_ENTRANCES]).unwrap();
        assert_eq!(payload.len(), MWL_SECONDARY_ENTRANCE_BYTES);
        let rec = decode_secondary_entrances(&f.sections[SECTION_SECONDARY_ENTRANCES]).unwrap();
        assert_eq!(rec.len(), 1);
        assert_eq!(rec[0].id, 0x1cb);
        // Bytes 2-4 are the three lanes, and Lunar Magic wrote them verbatim.
        assert_eq!((rec[0].fa00, rec[0].fc00, rec[0].fe00), (0xa9, 0x08, 0x0e));
        assert_eq!((rec[0].dyn_86, rec[0].dyn_8b), (0, 0));

        // Level 1's entrance uses X/Y position method 2, the one case in 512 where
        // Lunar Magic's bytes differ from the lanes. Recorded here so the difference
        // is pinned rather than rediscovered.
        let f1 = fixture("lm371_level_0001.mwl");
        let rec1 = decode_secondary_entrances(&f1.sections[SECTION_SECONDARY_ENTRANCES]).unwrap();
        assert_eq!(rec1.len(), 1);
        assert_eq!(rec1[0].id, 0x001);
        assert_eq!(rec1[0].fa00, 0xa7);
        assert_eq!(rec1[0].fc00, 0x42);
    }

    /// This repo's decoder has to accept a real Lunar Magic file. It is not a
    /// bit-exact LM writer - re-encoding these sections produces different bytes,
    /// because the editor writes its own encodings for ExGFX and the rest - so the
    /// property asserted here is that decoding LM's output works and keeps the
    /// sections it was given, not that encoding reproduces them.
    #[test]
    fn decodes_a_real_lunar_magic_file() {
        for name in ["lm371_level_0105.mwl", "lm371_level_0001.mwl"] {
            let f = fixture(name);
            // The fixtures are Lunar Magic 3.71 while this editor targets 3.63.
            // It decodes the newer file fine, which is the point of the test.
            assert_eq!(f.version, 0x371, "fixture is not the LM 3.71 export it claims to be");
            assert!(f.sections.len() >= 8);
            // Every section Lunar Magic wrote must survive the decode intact.
            let bytes = std::fs::read(format!("{}/tests/fixtures/{name}",
                std::env::var("CARGO_MANIFEST_DIR").unwrap().trim_end_matches("crates/smwe-rom"))).unwrap();
            let again = MwlFile::decode(&bytes).unwrap();
            for i in 0..f.sections.len() {
                assert_eq!(again.sections[i], f.sections[i], "{name} section {i} differs between decodes");
            }
            // And section 5 must be decodable, since it is the one whose layout was
            // guessed at twice.
            if !f.sections[SECTION_SECONDARY_ENTRANCES].is_empty() {
                assert!(decode_secondary_entrances(&f.sections[SECTION_SECONDARY_ENTRANCES]).is_ok(),
                    "{name} section 5 did not decode");
            }
        }
    }
}


#[cfg(test)]
mod lm_palette_tests {
    use super::*;

    /// Section 4 export must be byte-identical to what Lunar Magic 3.71 wrote.
    ///
    /// Two things had to be right for that, and neither was known before the
    /// fixtures existed:
    ///
    /// - the payload is rotated one word between ROM and file, so the back area
    ///   colour is first in the ROM and last in the file
    /// - the section's source-address field carries where the palette came from,
    ///   not zero
    ///
    /// Copying the payload across unrotated, or writing a zero source address,
    /// each produce 522 well-formed bytes that are still wrong.
    #[test]
    #[ignore]
    fn palette_export_matches_lunar_magic_byte_for_byte() {
        let rom = crate::SmwRom::from_file(std::env::var("ROM_PATH").unwrap())
            .expect("ROM_PATH must point at a headered SMW ROM");
        let dir: String = std::env::var("CARGO_MANIFEST_DIR").unwrap().trim_end_matches("crates/smwe-rom").to_string();

        for (lvl, name) in [(1u32, "lm371_level_0001.mwl"), (0x105, "lm371_level_0105.mwl")] {
            let mine = export_level(&rom, lvl).unwrap();
            let bytes = std::fs::read(format!("{dir}/tests/fixtures/{name}"))
                .unwrap_or_else(|e| panic!("missing fixture {name}: {e}"));
            let theirs = MwlFile::decode(&bytes).unwrap();

            assert_eq!(
                mine.sections[SECTION_PALETTE], theirs.sections[SECTION_PALETTE],
                "level {lvl:#05x} section 4 differs from Lunar Magic's export"
            );
        }
    }
}


/// Pin what importing a real Lunar Magic file does today.
///
/// This is a canary, not an endorsement. Most Lunar Magic files do NOT import -
/// measured over 57 of them, 2 succeed. The dominant cause is section 7: Lunar
/// Magic writes a 32-byte 16-word GFX bypass record and this editor expects its own
/// encoding with a leading flag byte.
///
/// If section 7 support is added, this test fails, and that is the point: the
/// numbers in docs/known_bugs.md are then stale and should be re-measured rather
/// than left describing a limitation that no longer exists.
#[test]
#[ignore]
fn importing_a_lunar_magic_file_today() {
    let dir: String = std::env::var("CARGO_MANIFEST_DIR").unwrap()
        .trim_end_matches("crates/smwe-rom").to_string();
    let raw0 = std::fs::read(std::env::var("ROM_PATH").unwrap()).unwrap();
    let hdr = if raw0.len() % 0x400 == 0x200 { 0x200 } else { 0 };

    // Level 0x105's file is the one that exercises section 7: its bypass record is
    // non-empty, so Lunar Magic writes all 32 bytes.
    let bytes = std::fs::read(format!("{dir}/tests/fixtures/lm371_level_0105.mwl")).unwrap();
    let file = MwlFile::decode(&bytes).unwrap();
    assert!(!file.sections[SECTION_EXGFX_BYPASS].is_empty(),
        "fixture should carry a bypass record");

    let mut raw = raw0.clone();
    let err = import_level(&mut raw, &file, 0x77, hdr).unwrap_err();
    // Whatever the exact wording, the outcome is a refusal, and the ROM must be
    // untouched - that part is the contract this repo holds itself to.
    assert_eq!(raw, raw0, "a refused import must leave the ROM unchanged");
    eprintln!("importing LM's level-0105 file is refused with: {err}");
}
