//! Level → PNG export (Lunar Magic v2.30 "Export level to PNG", v3.20
//! "Export Multiple Levels to Image Files").
//!
//! This is the shared render pipeline behind both the File-menu export
//! actions and the headless `render_level` binary. It drives the real
//! emulator (`decompress_sublevel` + the composed VRAM tilemap path from
//! `render_util`), so exports match what the editor shows — backdrop color,
//! Layer 2 then Layer 1, then sprites — and renders from ROM bytes with
//! unsaved edits already merged in (the caller merges open tabs first, like
//! the BPS/IPS export does).

use std::sync::Arc;

use anyhow::{Context, Result};
use image::{ImageBuffer, Rgb};
use smwe_emu::{emu::CheckedMem, rom::Rom as EmuRom, Cpu};

use crate::render_util::{level_header, render_layer, render_sp_tile, wram_block_screens};

/// Options for a level PNG export.
#[derive(Debug, Clone, Copy)]
pub struct LevelPngOptions {
    /// Render Layer 1 (foreground objects).
    pub include_layer1: bool,
    /// Render Layer 2 / background tilemap (no-op cost on levels without one).
    pub include_layer2: bool,
    /// Run the sprite engine and paint OAM sprites.
    pub include_sprites: bool,
}

impl Default for LevelPngOptions {
    fn default() -> Self {
        Self { include_layer1: true, include_layer2: true, include_sprites: true }
    }
}

/// A rendered level: 24-bit RGB pixels, `width * height` in size.
pub struct LevelPng {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Number of SMW translevels LM's batch export addresses.
pub const LEVEL_COUNT: u16 = 0x200;

/// Per-level filename for batch exports, e.g. `level_105.png`.
///
/// Hex, zero-padded to 3 digits — matches how the editor names translevels
/// everywhere else.
pub fn level_export_filename(level: u16) -> String {
    format!("level_{level:03X}.png")
}

/// Build an emulator CPU with `level` decompressed, ready to render.///
/// Shared by the export pipeline and the headless `render_level` binary
/// (which needs the CPU for its `--inspect=` debug mode).
pub fn load_level_cpu(rom_bytes: &[u8], level: u16) -> Result<Cpu> {
    let body = &rom_bytes[smwe_rom::rom_expansion::smc_header_offset(rom_bytes)..];
    // Validate before running the game's level init against it. `EmuRom` is a
    // plain memory buffer and accepts anything, so without this an empty or
    // mis-sized file silently produced a nonsense PNG instead of an error.
    smwe_rom::snes_utils::rom::Rom::new(body.to_vec()).context("ROM image is not a valid SMW ROM")?;
    let mut emu_rom = EmuRom::new(body.to_vec());
    emu_rom.load_symbols(include_str!("../symbols/SMW_U.sym"));
    let mut cpu = Cpu::new(CheckedMem::new(Arc::new(emu_rom)));

    smwe_emu::emu::decompress_sublevel(&mut cpu, level);
    Ok(cpu)
}

/// Render `level` to raw RGB pixels.
///
/// Logic mirrors the `render_level` headless binary exactly (screen-length
/// table, vertical layout, backdrop fill, layer order, sprite pass) so the
/// two can never drift apart.
pub fn render_level_png(rom_bytes: &[u8], level: u16, opts: &LevelPngOptions) -> Result<LevelPng> {
    let mut cpu = load_level_cpu(rom_bytes, level)?;
    // The canvas is sized from the level's own length. Falling back to the WRAM
    // table would pad a short level with empty screens.
    let header = level_header(rom_bytes, level);
    render_level_png_from_cpu(
        &mut cpu,
        opts,
        header.map(|h| h.screens).unwrap_or_default(),
        header.map(|h| h.height_tiles).unwrap_or(27),
        header.map(|h| h.backdrop),
    )
}

/// Render from an already-loaded [`Cpu`]: same pipeline as
/// [`render_level_png`], for callers that set up emulator state (e.g. the
/// "Special World Passed" view flag) before the game's level init ran.
pub fn render_level_png_from_cpu(
    mut cpu: &mut Cpu, opts: &LevelPngOptions, screens: u32, height_tiles: u32, backdrop: Option<[u8; 3]>,
) -> Result<LevelPng> {
    let level_mode = cpu.mem.load_u8(0x1925);
    let vertical = cpu.mem.load_u8(0x5B) & 1 != 0;
    let renderer_table = cpu.mem.cart.resolve("CODE_058955").context("symbol CODE_058955 not found")? + 9;
    let renderer = cpu.mem.load_u24(renderer_table + (level_mode as u32) * 3);
    let l2_renderers = [cpu.mem.cart.resolve("CODE_058B8D"), cpu.mem.cart.resolve("CODE_058C71")];
    let has_layer2 = l2_renderers.contains(&Some(renderer));

    // A caller that has not loaded the level's header yet gets the WRAM
    // reservation, which is the best available guess.
    let screens = if screens > 0 { screens } else { wram_block_screens(vertical, has_layer2) };
    let (width, height) =
        if vertical { (32 * 16, screens * 16 * 16) } else { (screens * 16 * 16, height_tiles.max(1) * 16) };

    // Fill the canvas with the level's backdrop instead of leaving it black.
    //
    // This comes from the level's back-area entry in the ROM, not CGRAM index
    // 0: `decompress_sublevel` never runs the game's palette upload, so CGRAM
    // is still zeroes here and reading it painted every level dark red. The
    // editor's central panel resolves the same ROM entry.
    let mut pixels = vec![0u8; (width * height * 3) as usize];
    {
        let backdrop = backdrop.unwrap_or([0, 0, 0]);
        for px in pixels.chunks_exact_mut(3) {
            px.copy_from_slice(&backdrop);
        }
    }
    if opts.include_layer2 {
        render_layer(&mut cpu, true, width, &mut pixels);
    }
    if opts.include_layer1 {
        render_layer(&mut cpu, false, width, &mut pixels);
    }
    if opts.include_sprites {
        render_sprites(&mut cpu, width, &mut pixels);
    }

    Ok(LevelPng { width, height, pixels })
}

/// Render `level` and PNG-encode it, ready to write to disk.
pub fn level_png_bytes(rom_bytes: &[u8], level: u16, opts: &LevelPngOptions) -> Result<Vec<u8>> {
    let img = render_level_png(rom_bytes, level, opts)?;
    let buf = ImageBuffer::<Rgb<u8>, _>::from_raw(img.width, img.height, img.pixels)
        .context("rendered pixel buffer has wrong length for its dimensions")?;
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(buf)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .context("PNG encoding failed")?;
    Ok(out)
}

fn render_sprites(cpu: &mut Cpu, width: u32, pixels: &mut [u8]) {
    smwe_emu::emu::exec_sprites(cpu);
    for spr in (0..64).rev() {
        let x = cpu.mem.load_u8(0x300 + spr * 4) as u32;
        let y = cpu.mem.load_u8(0x301 + spr * 4) as u32;
        if y >= 0xE0 {
            continue;
        }
        let tile = cpu.mem.load_u16(0x302 + spr * 4);
        let size = cpu.mem.load_u8(0x460 + spr);
        if size & 0x02 != 0 {
            let (xn, xf) = if tile & 0x4000 == 0 { (0, 8) } else { (8, 0) };
            let (yn, yf) = if tile & 0x8000 == 0 { (0, 8) } else { (8, 0) };
            render_sp_tile(&cpu.mem.vram, &cpu.mem.cgram, x + xn, y + yn, tile, width, pixels);
            render_sp_tile(&cpu.mem.vram, &cpu.mem.cgram, x + xf, y + yn, tile + 1, width, pixels);
            render_sp_tile(&cpu.mem.vram, &cpu.mem.cgram, x + xn, y + yf, tile + 16, width, pixels);
            render_sp_tile(&cpu.mem.vram, &cpu.mem.cgram, x + xf, y + yf, tile + 17, width, pixels);
        } else {
            render_sp_tile(&cpu.mem.vram, &cpu.mem.cgram, x, y, tile, width, pixels);
        }
    }
}

// ── Shared level geometry (block-map tile math) ─────────────────────────────
// Extracted from the `render_exit_tiles` headless binary so the undefined-
// exit scan and any future block-map consumer share one implementation —
// the two can never drift apart.

/// Screen/tile geometry of a decompressed level: the same screen-length
/// table and vertical-layout math the editor and the render binaries use.
#[derive(Debug, Clone, Copy)]
pub struct LevelGeom {
    pub vertical: bool,
    pub has_layer2: bool,
    pub scr_len: u32,
    pub scr_size: u32,
    pub width: u32,
    pub height: u32,
    pub level_mode: u8,
}

/// Read [`LevelGeom`] from a CPU with the level already decompressed
/// (see [`load_level_cpu`]).
pub fn level_geom_of(cpu: &mut Cpu) -> LevelGeom {
    let vertical = cpu.mem.load_u8(0x5B) & 1 != 0;
    let level_mode = cpu.mem.load_u8(0x1925);
    let renderer_table = cpu.mem.cart.resolve("CODE_058955").unwrap() + 9;
    let renderer = cpu.mem.load_u24(renderer_table + (level_mode as u32) * 3);
    let l2_renderers = [cpu.mem.cart.resolve("CODE_058B8D"), cpu.mem.cart.resolve("CODE_058C71")];
    let has_layer2 = l2_renderers.contains(&Some(renderer));
    let scr_len = wram_block_screens(vertical, has_layer2);
    let scr_size = if vertical { 16 * 32 } else { 16 * 27 };
    let (width, height) = if vertical { (32 * 16, scr_len * 16 * 16) } else { (scr_len * 16 * 16, 27 * 16) };
    LevelGeom { vertical, has_layer2, scr_len, scr_size, width, height, level_mode }
}

/// Map16 block ID at tile (tx, ty) on the block map starting at `lo_base`
/// (the hi plane is 0x10000 above). Same screen/tile math the editor uses.
pub fn block_at(cpu: &mut Cpu, g: &LevelGeom, tx: u32, ty: u32, lo_base: u32) -> u16 {
    let idx = if g.vertical {
        let sub_x = tx / 16;
        let sub_y = ty / 32;
        let screen = sub_y * 2 + sub_x;
        screen * g.scr_size + (ty % 32) * 16 + (tx % 16)
    } else {
        (tx / 16) * g.scr_size + ty * 16 + (tx % 16)
    };
    cpu.mem.load_u8(lo_base + idx) as u16 | (((cpu.mem.load_u8(lo_base + 0x10000 + idx) as u16) & 0x3F) << 8)
}

/// Screen number containing tile (tx, ty): the same basis the 4-byte
/// screen-exit objects use for their `screen_number` field.
pub fn screen_at(g: &LevelGeom, tx: u32, ty: u32) -> u8 {
    (if g.vertical { (ty / 32) * 2 + tx / 16 } else { tx / 16 }) as u8
}

/// Base of the Layer 1 block map in WRAM (Layer 2 follows at
/// `+ scr_len * scr_size` when the level has one).
pub const BLOCK_MAP_BASE: u32 = 0x7EC800;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_filename_is_hex_padded() {
        assert_eq!(level_export_filename(0x000), "level_000.png");
        assert_eq!(level_export_filename(0x105), "level_105.png");
        assert_eq!(level_export_filename(0x1FF), "level_1FF.png");
    }

    #[test]
    fn level_count_matches_smw_translevel_range() {
        assert_eq!(LEVEL_COUNT, 0x200);
    }

    /// An edit must reach the rendered image, not just round-trip in memory.
    /// Every other check in this repo compares bytes before and after a write;
    /// none compares pixels, so a feature could store its data somewhere the
    /// render never reads and still pass.
    ///
    /// Custom level height is the clearest case: the editor's canvas honours
    /// it (`LevelProperties::screen_dimensions_in_tiles`), and the export used
    /// to hardcode 27 tiles regardless, so the two disagreed.
    #[test]
    #[ignore]
    fn custom_level_height_changes_the_export() {
        let rom_path = std::env::var("ROM_PATH").expect("set ROM_PATH");
        let level = 0x105u16;
        let before = std::fs::read(&rom_path).unwrap();
        let opts = LevelPngOptions::default();

        let vanilla = render_level_png(&before, level, &opts).expect("render vanilla");
        assert_eq!(vanilla.height, 27 * 16, "vanilla horizontal level is 27 tiles tall");

        use smwe_rom::level::dimensions::{LevelHeightError, LevelHeights};
        let mut heights = match LevelHeights::parse(&before) {
            Ok(h) => h,
            Err(LevelHeightError::NotFound) => LevelHeights::default(),
            Err(e) => panic!("height read failed: {e}"),
        };
        let taller = 40u16;
        heights.set(level, taller, vanilla.width / (16 * 16)).expect("set height");
        let mut edited = before.clone();
        heights.write_to_rom(&mut edited, smwe_rom::rom_expansion::smc_header_offset(&before)).expect("write");

        let after = render_level_png(&edited, level, &opts).expect("render edited");
        assert_eq!(
            after.height as u32,
            taller as u32 * 16,
            "the export ignored the custom height the editor's canvas honours"
        );
        assert_eq!(after.width, vanilla.width, "only the height should change");
    }

    /// Real-ROM render test (ignored by default; run with
    /// `ROM_PATH=~/workspace/smw-editor/smw.smc cargo test -p smw-editor --lib -- --ignored`).
    ///
    /// Level 0x105 (Yoshi's Island 1) is horizontal with no Layer 2, so the
    /// export must be exactly 0x20 screens wide and 27 blocks tall.
    #[test]
    #[ignore]
    fn real_rom_level_105_export_dimensions() {
        let rom_path = std::env::var("ROM_PATH").expect("ROM_PATH must point at a real SMW ROM");
        let rom_bytes = std::fs::read(&rom_path).expect("cannot read ROM");
        let img = render_level_png(&rom_bytes, 0x105, &LevelPngOptions::default()).expect("render level 0x105");
        // Sized from the level's own length, not the WRAM reservation. This test
        // used to assert 0x20 screens — the fixed table — which padded a
        // 4-screen level with 28 screens of empty canvas.
        let header = crate::render_util::level_header(&rom_bytes, 0x105).expect("level 0x105 header");
        assert_eq!(header.screens, 4, "the reference ROM's level 0x105 spans 4 screens");
        assert_eq!(img.width, header.screens * 16 * 16, "canvas width follows the level length");
        assert_eq!(img.height, 27 * 16, "horizontal level is 27 blocks tall");
        assert_eq!(img.pixels.len(), (img.width * img.height * 3) as usize);

        // The canvas is filled with the level's backdrop, and layers are drawn
        // over it. Both halves have to hold: the backdrop must appear somewhere,
        // and so must real level content. (The first pixel is not a safe probe —
        // this level paints into the top-left corner.)
        let backdrop = header.backdrop;
        assert!(img.pixels.chunks_exact(3).any(|px| px == backdrop), "backdrop colour should appear on the canvas");
        assert!(img.pixels.chunks_exact(3).any(|px| px != backdrop), "rendered level must contain non-backdrop pixels");

        // PNG round-trip: encoded bytes decode back to the same dimensions.
        let png = level_png_bytes(&rom_bytes, 0x105, &LevelPngOptions::default()).expect("PNG encode level 0x105");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']), "must be a real PNG stream");
        let decoded = image::load_from_memory(&png).expect("PNG must decode");
        assert_eq!(decoded.width(), img.width);
        assert_eq!(decoded.height(), img.height);
    }

    /// Smoke test: a few levels across the translevel range render without
    /// error (some test/debug levels are sparse — only dimensions matter).
    #[test]
    #[ignore]
    fn real_rom_several_levels_render() {
        let rom_path = std::env::var("ROM_PATH").expect("ROM_PATH must point at a real SMW ROM");
        let rom_bytes = std::fs::read(&rom_path).expect("cannot read ROM");
        for level in [0x000u16, 0x100, 0x1FF] {
            let img = render_level_png(&rom_bytes, level, &LevelPngOptions::default())
                .unwrap_or_else(|e| panic!("render level {level:03X}: {e}"));
            assert!(img.width > 0 && img.height > 0, "level {level:03X} has zero dimensions");
            assert_eq!(img.pixels.len(), (img.width * img.height * 3) as usize);
        }
    }
}
