//! Shared raster + level-render helpers for the `src/bin/render_*` screenshot tools.
//!
//! These were copy-pasted across a dozen binaries; the bodies here are the
//! canonical versions extracted verbatim so behavior is identical.

use ab_glyph::{Font, FontRef, Glyph, Point, PxScale, ScaleFont};
use image::{Rgb, RgbImage};
use smwe_emu::Cpu;

// ── fonts ──────────────────────────────────────────────────────────────

/// TrueType fonts the `render_*` binaries rasterise labels with, in order of
/// preference. Each lists several locations because they differ by distro:
/// Debian/Ubuntu ship DejaVu under `truetype/`, GNOME ships Adwaita, and a
/// machine with neither would otherwise fail every one of those tools.
pub const SANS_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
];

/// Bold sans face, for headings. The regular faces are the last resort: some
/// installations ship a sans family with no bold weight at all (GNOME's
/// Adwaita is one), and rendering a heading in the regular face beats
/// refusing to produce the image.
pub const SANS_BOLD_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/Adwaita/AdwaitaSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
];

/// Monospace face, for hex dumps and addresses.
pub const MONO_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf",
    "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
];

/// Load the first font file in `candidates` that exists (leaked for `'static`).
pub fn load_font(candidates: &[&str]) -> anyhow::Result<FontRef<'static>> {
    for p in candidates {
        if let Ok(data) = std::fs::read(p) {
            let leaked: &'static [u8] = Box::leak(data.into_boxed_slice());
            return FontRef::try_from_slice(leaked).map_err(|e| anyhow::anyhow!("{p}: {e}"));
        }
    }
    anyhow::bail!("no font file found; tried {candidates:?}")
}

/// Alpha-blended text with its top-left at (`x`, `y`); returns the advance width in px.
pub fn draw_text(img: &mut RgbImage, font: &FontRef, text: &str, x: i32, y: i32, px: f32, color: Rgb<u8>) -> i32 {
    let scaled = font.as_scaled(PxScale::from(px));
    let mut caret_x = x as f32;
    let baseline = y as f32 + scaled.ascent();
    let mut prev = None;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        if let Some(p) = prev {
            caret_x += scaled.kern(p, id);
        }
        let glyph = Glyph { id, scale: PxScale::from(px), position: Point { x: caret_x, y: baseline } };
        if let Some(o) = scaled.outline_glyph(glyph) {
            let bb = o.px_bounds();
            o.draw(|gx, gy, v| {
                let (px_x, px_y) = (bb.min.x as i32 + gx as i32, bb.min.y as i32 + gy as i32);
                if px_x >= 0 && px_y >= 0 && (px_x as u32) < img.width() && (px_y as u32) < img.height() {
                    let d = img.get_pixel(px_x as u32, px_y as u32).0;
                    // Full coverage can round to exactly 256.0, which would
                    // underflow the inverse below.
                    let a = ((v * 255.0) as u16).min(255);
                    let mix = |s: u8, d: u8| ((s as u16 * a + d as u16 * (255 - a)) / 255) as u8;
                    img.put_pixel(
                        px_x as u32,
                        px_y as u32,
                        Rgb([mix(color[0], d[0]), mix(color[1], d[1]), mix(color[2], d[2])]),
                    );
                }
            });
        }
        caret_x += scaled.h_advance(id);
        prev = Some(id);
    }
    (caret_x - x as f32) as i32
}

// ── SNES helpers ─────────────────────────────────────────────────────────────

/// VRAM byte address of tile (`col`, `row`) in a 64x64 BG tilemap made of four 32x32 screens.
pub fn tilemap_vram_addr(base: usize, col: u32, row: u32) -> usize {
    let quadrant = ((row / 32) * 2) + (col / 32);
    base + (quadrant as usize * 1024 + (row % 32) as usize * 32 + (col % 32) as usize) * 2
}

// ── RgbImage drawing ─────────────────────────────────────────────────────────

/// Fill a rectangle on an `RgbImage`, clipped to the image bounds.
pub fn fill_rect(img: &mut RgbImage, x: u32, y: u32, w: u32, h: u32, c: Rgb<u8>) {
    for yy in y..(y + h).min(img.height()) {
        for xx in x..(x + w).min(img.width()) {
            img.put_pixel(xx, yy, c);
        }
    }
}

/// 1px border rectangle on an `RgbImage`.
pub fn rect_border(img: &mut RgbImage, x: u32, y: u32, w: u32, h: u32, c: Rgb<u8>) {
    fill_rect(img, x, y, w, 1, c);
    fill_rect(img, x, y + h - 1, w, 1, c);
    fill_rect(img, x, y, 1, h, c);
    fill_rect(img, x + w - 1, y, 1, h, c);
}

// ── level rendering (from the composed VRAM tilemaps) ────────────────────────

/// Render one layer (`bg` = Layer 2/BG vs Layer 1) of a decompressed level
/// into a raw RGB `pixels` buffer (`width` px wide).
/// Screens of block data the game's WRAM layout reserves for a level mode.
///
/// This is a per-mode constant, used to find where layer 2's block map starts.
/// It is NOT the level's length: a 4-screen level still reserves the full
/// amount. Sizing a canvas with it pads every short level with empty screens,
/// so `level_header` exists for that instead.
pub fn wram_block_screens(vertical: bool, has_layer2: bool) -> u32 {
    match (vertical, has_layer2) {
        (false, false) => 0x20,
        (true, false) => 0x1C,
        (false, true) => 0x10,
        (true, true) => 0x0E,
    }
}

/// A level's primary-header fields the render paths need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelHeader {
    /// Screens the level actually spans (`level_length + 1`).
    pub screens: u32,
    /// Height in tiles. Vanilla 27 for a horizontal level unless the level has
    /// a custom height stored, which the editor's canvas honours.
    pub height_tiles: u32,
    /// Backdrop colour behind layers 1/2, resolved from the level's
    /// back-area index the same way the editor's central panel does.
    pub backdrop: [u8; 3],
}

/// SNES address of the ROM's eight per-level backdrop colours. Matches
/// `BACK_AREA_COLORS` in `smwe_rom::graphics::palette`; the next table
/// (`BG_PALETTES`) begins right after it, which pins the count at eight.
const BACK_AREA_COLORS_SNES: u32 = 0x00B0A0;
const BACK_AREA_COLOR_COUNT: u32 = 8;

/// Read `level`'s primary header straight from a raw ROM image.
///
/// Returns `None` when the image is too small or the pointers are outside it,
/// rather than panicking: this runs on user-supplied ROMs.
pub fn level_header(rom_bytes: &[u8], level: u16) -> Option<LevelHeader> {
    use smwe_rom::{
        level::headers::PrimaryHeader,
        snes_utils::addr::{AddrPc, AddrSnes},
    };

    let body = &rom_bytes[smwe_rom::rom_expansion::smc_header_offset(rom_bytes)..];
    // Layer-1 pointer table: SNES $05E000, one 3-byte pointer per level.
    let table_pc = AddrPc::try_from_lorom(AddrSnes(0x05E000)).ok()?.as_index();
    let entry = table_pc + level as usize * 3;
    if entry + 3 > body.len() {
        return None;
    }
    let pointer = u32::from_le_bytes([body[entry], body[entry + 1], body[entry + 2], 0]);
    let header_pc = AddrPc::try_from_lorom(AddrSnes(pointer)).ok()?.as_index();
    if header_pc + smwe_rom::level::headers::PRIMARY_HEADER_SIZE > body.len() {
        return None;
    }
    let header = PrimaryHeader::new(&body[header_pc..header_pc + smwe_rom::level::headers::PRIMARY_HEADER_SIZE]);
    let index = header.back_area_color() as u32;
    // Out-of-range indices fall back to the first entry rather than failing the
    // whole render; the editor's own lookup does the same via `.copied()`.
    let index = index.min(BACK_AREA_COLOR_COUNT - 1);
    let addr = AddrPc::try_from_lorom(AddrSnes(BACK_AREA_COLORS_SNES + index * 2)).ok()?.as_index();
    if addr + 2 > body.len() {
        return None;
    }
    let raw = u16::from_le_bytes([body[addr], body[addr + 1]]);
    let rgb = egui::Color32::from(smwe_render::color::Abgr1555(raw));
    // A custom height comes from the editor's own height block; the vanilla
    // game ignores it, so it has to be read here rather than from WRAM.
    let height_tiles =
        smwe_rom::level::dimensions::LevelHeights::parse(body).map(|h| h.get(level) as u32).unwrap_or(27);
    Some(LevelHeader { screens: header.level_length() as u32 + 1, height_tiles, backdrop: [rgb[0], rgb[1], rgb[2]] })
}

pub fn render_layer(cpu: &mut Cpu, bg: bool, width: u32, pixels: &mut [u8]) {
    let map16_bank = cpu.mem.cart.resolve("Map16Common").expect("Cannot resolve Map16Common") & 0xFF0000;
    // Resolve Map16 addresses on a scratch clone so the trampoline never
    // disturbs live CPU/WRAM state, and cache extended-block lookups.
    let mut scratch = cpu.clone();
    let map16_bg = smwe_emu::emu::lm_bg_map16_base(&mut scratch)
        .unwrap_or_else(|| cpu.mem.cart.resolve("Map16BGTiles").expect("Cannot resolve Map16BGTiles"));
    let mut ext_cache: std::collections::HashMap<u16, u32> = std::collections::HashMap::new();
    let vertical = cpu.mem.load_u8(0x5B) & if bg { 2 } else { 1 } != 0;
    let mode = cpu.mem.load_u8(0x1925);
    let renderer_table = cpu.mem.cart.resolve("CODE_058955").unwrap() + 9;
    let renderer = cpu.mem.load_u24(renderer_table + (mode as u32) * 3);
    let l2_renderers = [cpu.mem.cart.resolve("CODE_058B8D"), cpu.mem.cart.resolve("CODE_058C71")];
    let has_layer2 = l2_renderers.contains(&Some(renderer));

    let scr_len = wram_block_screens(vertical, has_layer2);
    let scr_size = if vertical { 16 * 32 } else { 16 * 27 };
    let (blocks_lo_addr, blocks_hi_addr) = match (bg, has_layer2) {
        (true, true) => {
            let offset = scr_len * scr_size;
            (0x7EC800 + offset, 0x7FC800 + offset)
        }
        (true, false) => (0x7EB900, 0x7EBD00),
        (false, _) => (0x7EC800, 0x7FC800),
    };
    let len = if has_layer2 { 256 * 27 } else { 512 * 27 };

    for idx in 0..len {
        let (block_x, block_y) = if vertical {
            let (screen, sidx) = (idx / (16 * 16), idx % (16 * 16));
            let (row, column) = (sidx / 16, sidx % 16);
            let (sub_y, sub_x) = (screen / 2, screen % 2);
            (column * 16 + sub_x * 256, row * 16 + sub_y * 256)
        } else {
            let (screen, sidx) = (idx / (16 * 27), idx % (16 * 27));
            let (row, column) = (sidx / 16, sidx % 16);
            (column * 16 + screen * 256, row * 16)
        };

        let idx_adj = if bg && !has_layer2 { idx % (16 * 27 * 2) } else { idx };
        let block_id = cpu.mem.load_u8(blocks_lo_addr + idx_adj) as u16
            | (((cpu.mem.load_u8(blocks_hi_addr + idx_adj) as u16) & 0x3F) << 8);
        if block_id == 0 {
            continue;
        }
        let block_ptr = if bg && !has_layer2 {
            block_id as u32 * 8 + map16_bg
        } else if block_id >= 0x200 {
            *ext_cache
                .entry(block_id)
                .or_insert_with(|| smwe_emu::emu::lm_ext_map16_data_addr(&mut scratch, block_id).unwrap_or(0))
        } else {
            cpu.mem.load_u16(0x0FBE + block_id as u32 * 2) as u32 + map16_bank
        };
        if block_ptr == 0 {
            continue;
        }

        for (sub, (off_x, off_y)) in (0..4).zip([(0u32, 0u32), (0, 8), (8, 0), (8, 8)]) {
            let t = cpu.mem.load_u16(block_ptr + sub * 2);
            render_bg_tile(&cpu.mem.vram, &cpu.mem.cgram, block_x + off_x, block_y + off_y, t, width, pixels);
        }
    }
}

/// Render one BG Map16 tile (`t` = tilemap word) at pixel `(x, y)`.
pub fn render_bg_tile(vram: &[u8], cgram: &[u8], x: u32, y: u32, t: u16, width: u32, pixels: &mut [u8]) {
    let tile = (t & 0x3FF) as usize;
    let pal = ((t >> 10) & 0x7) as usize;
    render_tile(vram, cgram, tile, pal, (t & 0x4000) != 0, (t & 0x8000) != 0, x, y, width, pixels);
}

/// Render one sprite/OAM tile (`t` = OAM tile word) at pixel `(x, y)`.
pub fn render_sp_tile(vram: &[u8], cgram: &[u8], x: u32, y: u32, t: u16, width: u32, pixels: &mut [u8]) {
    let tile = ((t & 0x1FF) + 0x600) as usize;
    let pal = (((t >> 9) & 0x7) + 8) as usize;
    render_tile(vram, cgram, tile, pal, (t & 0x4000) != 0, (t & 0x8000) != 0, x, y, width, pixels);
}

/// Render one 8x8 4bpp tile from VRAM with CGRAM palette at pixel `(x0, y0)`.
#[allow(clippy::too_many_arguments)]
pub fn render_tile(
    vram: &[u8], cgram: &[u8], tile_id: usize, palette: usize, flip_x: bool, flip_y: bool, x0: u32, y0: u32,
    width: u32, pixels: &mut [u8],
) {
    let tile_base = tile_id * 32;
    for ty in 0..8u32 {
        for tx in 0..8u32 {
            let px = if flip_x { 7 - tx } else { tx };
            let py = if flip_y { 7 - ty } else { ty };
            let row_off = tile_base + (py as usize) * 2;
            if row_off + 17 >= vram.len() {
                continue;
            }
            let b0 = vram[row_off];
            let b1 = vram[row_off + 1];
            let b2 = vram[row_off + 16];
            let b3 = vram[row_off + 17];
            let bit = 7 - px as usize;
            let color_idx =
                (((b0 >> bit) & 1) | (((b1 >> bit) & 1) << 1) | (((b2 >> bit) & 1) << 2) | (((b3 >> bit) & 1) << 3))
                    as usize;
            if color_idx == 0 {
                continue;
            }
            let rgb = read_color(cgram, palette * 16 + color_idx);
            let off = (((y0 + ty) * width + x0 + tx) * 3) as usize;
            if off + 2 < pixels.len() {
                pixels[off] = rgb[0];
                pixels[off + 1] = rgb[1];
                pixels[off + 2] = rgb[2];
            }
        }
    }
}

/// Decode one 15-bit CGRAM color to 8-bit RGB.
pub fn read_color(cgram: &[u8], idx: usize) -> [u8; 3] {
    let off = idx * 2;
    if off + 1 >= cgram.len() {
        return [0, 0, 0];
    }
    let lo = cgram[off] as u16;
    let hi = cgram[off + 1] as u16;
    let rgb = lo | (hi << 8);
    [((rgb & 0x1F) << 3) as u8, (((rgb >> 5) & 0x1F) << 3) as u8, (((rgb >> 10) & 0x1F) << 3) as u8]
}

// ── Background tile map editor ───────────────────────────────────────────────

/// Canvas size of the background tile map editor (32x27 cells of 16x16 px).
pub const BG_TILEMAP_CANVAS_W: u32 = 512;
pub const BG_TILEMAP_CANVAS_H: u32 = 432;

/// Decode a single 8×8 SNES 4bpp tile from VRAM and write RGBA pixels.
/// The palette and flip bits come from the tile word `t`, as Map16 stores
/// them. Canonical version of the helper that lived in the tile picker.
pub fn render_map16_sub_tile(vram: &[u8], cgram: &[u8], t: u16, x0: u32, y0: u32, pixels: &mut [u8], stride: usize) {
    let tile_num = (t & 0x3FF) as usize;
    let pal = ((t >> 10) & 0x7) as usize;
    let flip_x = (t & 0x4000) != 0;
    let flip_y = (t & 0x8000) != 0;

    let tile_base = tile_num * 32;
    for ty in 0..8u32 {
        for tx in 0..8u32 {
            let px = if flip_x { 7 - tx } else { tx };
            let py = if flip_y { 7 - ty } else { ty };
            let row_off = tile_base + (py as usize) * 2;
            if row_off + 17 >= vram.len() {
                continue;
            }
            let b0 = vram[row_off];
            let b1 = vram[row_off + 1];
            let b2 = vram[row_off + 16];
            let b3 = vram[row_off + 17];
            let bit = 7 - px as usize;
            let color_idx =
                (((b0 >> bit) & 1) | (((b1 >> bit) & 1) << 1) | (((b2 >> bit) & 1) << 2) | (((b3 >> bit) & 1) << 3))
                    as usize;

            if color_idx == 0 {
                continue;
            }

            let rgb = read_color(cgram, pal * 16 + color_idx);
            let px_abs = x0 + tx;
            let py_abs = y0 + ty;
            let off = ((py_abs as usize) * stride + px_abs as usize) * 4;
            if off + 3 < pixels.len() {
                pixels[off] = rgb[0];
                pixels[off + 1] = rgb[1];
                pixels[off + 2] = rgb[2];
                pixels[off + 3] = 255;
            }
        }
    }
}

/// Render a legacy 32×27 background tilemap (`tiles`: Map16 block IDs within
/// `page`) to a 512×432 RGBA image using the level's real BG Map16 table,
/// VRAM and CGRAM. Tile 0 is the editor's erase tile and shows the backdrop
/// color (CGRAM index 0), matching the main level view.
pub fn render_bg_tilemap(tiles: &[u8], page: u8, block_words: &[[u16; 4]], vram: &[u8], cgram: &[u8]) -> Vec<u8> {
    use smwe_rom::level::background::{bg_cell_pos, BG_TILEMAP_LEN};
    let (w, h) = (BG_TILEMAP_CANVAS_W as usize, BG_TILEMAP_CANVAS_H as usize);
    let mut pixels = vec![0u8; w * h * 4];
    let bd = read_color(cgram, 0);
    for px in pixels.chunks_exact_mut(4) {
        px[0] = bd[0];
        px[1] = bd[1];
        px[2] = bd[2];
        px[3] = 255;
    }
    let page = (page.min(1) as usize) * 256;
    // Same quadrant order as the BG tile picker.
    let sub = [(0u32, 0u32), (0, 8), (8, 0), (8, 8)];
    for (idx, &tile) in tiles.iter().enumerate().take(BG_TILEMAP_LEN) {
        if tile == 0 {
            continue;
        }
        let Some((col, row)) = bg_cell_pos(idx) else { continue };
        let words = block_words.get(page + tile as usize).copied().unwrap_or([0; 4]);
        let (x0, y0) = (col * 16, row * 16);
        for (k, (dx, dy)) in sub.iter().enumerate() {
            render_map16_sub_tile(vram, cgram, words[k], x0 + dx, y0 + dy, &mut pixels, w);
        }
    }
    pixels
}

/// Read all 512 BG Map16 blocks (pages 0+1) as 4 tile words each, straight
/// from the ROM. `lm_bg_map16_base` is side-effecting, so it runs on a
/// scratch CPU clone; the words themselves are pure ROM data.
pub fn bg_map16_block_words(cpu: &mut Cpu) -> Vec<[u16; 4]> {
    let mut scratch = cpu.clone();
    let map16_bg = smwe_emu::emu::lm_bg_map16_base(&mut scratch)
        .unwrap_or_else(|| scratch.mem.cart.resolve("Map16BGTiles").unwrap_or(0));
    let mut words = vec![[0u16; 4]; 512];
    for block in 0..512u32 {
        let block_ptr = map16_bg + block * 8;
        for k in 0..4u32 {
            let lo = scratch.mem.cart.read(block_ptr + k * 2).unwrap_or(0);
            let hi = scratch.mem.cart.read(block_ptr + k * 2 + 1).unwrap_or(0);
            words[block as usize][k as usize] = lo as u16 | ((hi as u16) << 8);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::load_font;

    /// Font locations seen across the distros this runs on. The `render_*`
    /// binaries list only the DejaVu one, so on a machine without it they exit
    /// with an error; this proves the loader itself works wherever a font
    /// *does* exist, and that a genuinely missing font is an error rather than
    /// a panic.
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
        "/usr/share/fonts/gnu-free/FreeSans.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        "C:/Windows/Fonts/arial.ttf",
    ];

    #[test]
    fn a_missing_font_is_an_error_not_a_panic() {
        let err = load_font(&["/definitely/not/a/font.ttf"]).unwrap_err();
        assert!(err.to_string().contains("no font file found"), "unhelpful message: {err}");
    }

    #[test]
    fn an_existing_font_loads_and_parses() {
        let Some(found) = CANDIDATES.iter().find(|p| std::path::Path::new(p).exists()) else {
            eprintln!("no font on this machine; skipping");
            return;
        };
        let font =
            load_font(&["/definitely/not/a/font.ttf", found]).expect("should fall through to the font that exists");
        // A parsed font must be able to measure and rasterise a glyph.
        use ab_glyph::{Font, ScaleFont};
        let scaled = font.as_scaled(ab_glyph::PxScale::from(16.0));
        let id = font.glyph_id('A');
        assert!(scaled.h_advance(id) > 0.0, "font parsed but 'A' has zero advance");
    }
}

#[cfg(test)]
mod header_tests {
    use super::level_header;

    /// Matches `Level::parse_ph_and_l1` in smwe-rom: the layer-1 pointer table
    /// at SNES $05E000, three bytes per level, primary header at the pointer.
    #[test]
    #[ignore]
    fn reads_screen_count_and_backdrop_from_a_real_rom() {
        let path = std::env::var("ROM_PATH").expect("set ROM_PATH");
        let rom = std::fs::read(path).unwrap();
        // reference hack ROM: level 0x105 is 4 screens (level_length 3).
        let h = level_header(&rom, 0x105).expect("level 0x105 header");
        println!("level 0x105: screens={} backdrop={:?}", h.screens, h.backdrop);
        assert_eq!(h.screens, 4);
        // The editor paints this level's backdrop sky blue (measured
        // srgb(0,105,201) from the GUI); CGRAM is empty at this point, so the
        // old code produced dark red instead.
        assert!(h.backdrop[2] > h.backdrop[0], "backdrop should be blue-ish, not red");
        // An out-of-range level must not panic.
        assert!(level_header(&rom, 0xFFFF).is_none());
        assert!(level_header(&[0u8; 16], 0).is_none());
    }
}
