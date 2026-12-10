use egui_glow::glow::*;
use emath::*;
use serde::{Deserialize, Serialize};
use shrinkwraprs::Shrinkwrap;
use smwe_math::coordinates::{OnCanvas, OnScreen};
use thiserror::Error;

use crate::{
    basic_renderer::{BasicRenderer, BindUniforms, GlVertexAttribute, ShaderSources},
    gfx_buffers::GfxBuffers,
};

const VERTEX_SHADER_SRC: &str = include_str!("tile.vs.glsl");
const GEOMETRY_SHADER_SRC: &str = include_str!("tile.gs.glsl");
const FRAGMENT_SHADER_SRC: &str = include_str!("tile.fs.glsl");

#[derive(Debug)]
pub struct TileRenderer {
    renderer: BasicRenderer,
}

#[derive(Debug)]
pub struct TileUniforms {
    pub gfx_bufs: GfxBuffers,
    pub screen_size: Vec2,
    pub offset: Vec2,
    pub zoom: f32,
}

#[derive(Copy, Clone, Debug, Default, Shrinkwrap)]
#[shrinkwrap(mutable)]
pub struct Tile(pub [u32; 4]);

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TileJson {
    x: u32,
    y: u32,
    tile_id: u32,
    scale: u8,
    color_row: u8,
    flip_x: bool,
    flip_y: bool,
}

#[derive(Debug, Error)]
#[error("Could not deserialize tile")]
pub struct TileDeserializeError;

impl TileRenderer {
    pub fn new(gl: &Context) -> Self {
        let shader_sources = ShaderSources {
            vertex_shader: VERTEX_SHADER_SRC,
            geometry_shader: Some(GEOMETRY_SHADER_SRC),
            fragment_shader: FRAGMENT_SHADER_SRC,
        };
        let vertex_attribute = GlVertexAttribute { index: 0, size: 4, data_type: INT, stride: 0, offset: 0 };
        let renderer = BasicRenderer::new(gl, shader_sources, vertex_attribute, POINTS);
        Self { renderer }
    }

    pub fn destroy(&mut self, gl: &Context) {
        self.renderer.destroy(gl);
    }

    pub fn paint(&self, gl: &Context, uniforms: &TileUniforms) {
        self.renderer.paint(gl, uniforms);
    }

    pub fn set_tiles(&mut self, gl: &Context, tiles: Vec<Tile>) {
        self.renderer.set_vertices(gl, tiles);
    }
}

impl BindUniforms for TileUniforms {
    unsafe fn bind_uniforms(&self, gl: &Context, shader_program: Program) {
        let u = gl.get_uniform_location(shader_program, "offset");
        gl.uniform_2_f32(u.as_ref(), self.offset.x, self.offset.y);

        let u = gl.get_uniform_location(shader_program, "screen_size");
        gl.uniform_2_f32(u.as_ref(), self.screen_size.x, self.screen_size.y);

        let u = gl.get_uniform_location(shader_program, "zoom");
        gl.uniform_1_f32(u.as_ref(), self.zoom);

        gl.bind_buffer_base(UNIFORM_BUFFER, 0, Some(self.gfx_bufs.palette_buf));
        let palette_block =
            gl.get_uniform_block_index(shader_program, "Color").expect("Failed to get uniform block 'Color'");
        gl.uniform_block_binding(shader_program, palette_block, 0);

        gl.bind_buffer_base(UNIFORM_BUFFER, 1, Some(self.gfx_bufs.vram_buf));
        let vram_block =
            gl.get_uniform_block_index(shader_program, "Graphics").expect("Failed to get uniform block 'Graphics'");
        gl.uniform_block_binding(shader_program, vram_block, 1);
    }
}

impl Tile {
    #[inline]
    pub fn from_le_bytes(bytes: [u8; 16]) -> Self {
        Self([
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
        ])
    }

    #[inline]
    pub fn pos(self) -> OnCanvas<Pos2> {
        OnCanvas(pos2(self.0[0] as f32, self.0[1] as f32))
    }

    #[inline]
    pub fn rect(self) -> OnCanvas<Rect> {
        let min = self.pos().0;
        let size = Vec2::splat(self.scale() as f32);
        OnCanvas(Rect::from_min_size(min, size))
    }

    #[inline]
    pub fn tile_num(self) -> u32 {
        self.0[2]
    }

    #[inline]
    pub fn scale(self) -> u32 {
        self.0[3] & 0xFF
    }

    #[inline]
    pub fn color_row(self) -> u32 {
        (self.0[3] >> 8) & 0xF
    }

    #[inline]
    pub fn flip_x(self) -> bool {
        (self.0[3] & 0x4000) != 0
    }

    #[inline]
    pub fn flip_y(self) -> bool {
        (self.0[3] & 0x8000) != 0
    }

    #[inline]
    pub fn toggle_flip_x(&mut self) {
        let flag = ((self.0[3] & 0x4000) == 0) as i32;
        self.0[3] ^= ((-flag) as u32 ^ self.0[3]) & 0x4000;
    }

    #[inline]
    pub fn toggle_flip_y(&mut self) {
        let flag = ((self.0[3] & 0x8000) == 0) as i32;
        self.0[3] ^= ((-flag) as u32 ^ self.0[3]) & 0x8000;
    }

    #[inline]
    pub fn move_by(&mut self, offset: OnCanvas<Vec2>) {
        self.0[0] = (self.0[0] as i32 + offset.0[0] as i32) as u32;
        self.0[1] = (self.0[1] as i32 + offset.0[1] as i32) as u32;
    }

    #[inline]
    pub fn move_to(&mut self, point: OnCanvas<Pos2>) {
        self.0[0] = point.floor().0[0] as u32;
        self.0[1] = point.floor().0[1] as u32;
    }

    #[inline]
    pub fn snap_to_grid(&mut self, cell_size: u32, cell_origin: OnScreen<Vec2>) {
        let cell_size = cell_size as f32;
        self.0[0] = {
            let origin_pos = self.0[0] as f32 + cell_origin.0.x;
            let unscaled = origin_pos / cell_size;
            let cell_coord = unscaled.floor();
            (cell_coord * cell_size) as u32
        };
        self.0[1] = {
            let origin_pos = self.0[1] as f32 + cell_origin.0.y;
            let unscaled = origin_pos / cell_size;
            let cell_coord = unscaled.floor();
            (cell_coord * cell_size) as u32
        };
    }

    #[inline]
    pub fn contains_point(self, point: OnCanvas<Pos2>) -> bool {
        self.rect().contains(point)
    }

    #[inline]
    pub fn intersects_rect(self, rect: OnCanvas<Rect>) -> bool {
        self.rect().intersects(rect)
    }
}

impl From<Tile> for TileJson {
    fn from(value: Tile) -> Self {
        Self {
            x: value[0],
            y: value[1],
            tile_id: value.tile_num(),
            scale: value.scale() as u8,
            color_row: value.color_row() as u8,
            flip_x: value.flip_x(),
            flip_y: value.flip_y(),
        }
    }
}

impl From<TileJson> for Tile {
    fn from(value: TileJson) -> Self {
        Self([
            value.x,
            value.y,
            value.tile_id,
            value.scale as u32
                | ((value.color_row as u32 & 0xF) << 8)
                | (0x4000 * value.flip_x as u32)
                | (0x8000 * value.flip_y as u32),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Tile` is four little-endian u32s read straight out of a buffer the GPU
    /// consumes, so the byte order in `from_le_bytes` has to be exact - a wrong
    /// one still compiles and produces tiles at plausible-looking positions.
    #[test]
    fn tile_bytes_are_read_little_endian() {
        let bytes = [
            0x01, 0x02, 0x03, 0x04, // x
            0x10, 0x20, 0x30, 0x40, // y
            0xAA, 0xBB, 0xCC, 0xDD, // tile number
            0x01, 0x02, 0x03, 0x04, // scale + colour row + flips
        ];
        let t = Tile::from_le_bytes(bytes);
        assert_eq!(t.0[0], 0x04030201, "first u32 is little endian");
        assert_eq!(t.0[1], 0x40302010);
        assert_eq!(t.0[2], 0xDDCCBBAA);
        assert_eq!(t.tile_num(), 0xDDCCBBAA);
    }

    /// The fourth word packs several fields. Each is masked to its own width so
    /// a neighbour's bits cannot leak in.
    #[test]
    fn fourth_word_fields_do_not_leak_into_each_other() {
        let mut bytes = [0u8; 16];
        // scale = 0x1F, colour row = 0x7, flip_x set, flip_y clear
        let word: u32 = 0x1F | (0x7 << 8) | 0x4000;
        bytes[12..16].copy_from_slice(&word.to_le_bytes());
        let t = Tile::from_le_bytes(bytes);

        assert_eq!(t.scale(), 0x1F, "scale is the low byte");
        assert_eq!(t.color_row(), 0x7, "colour row is 4 bits above it");
        assert!(t.flip_x());
        assert!(!t.flip_y(), "bit 15 must not be set by the fields above");

        bytes[12..16].copy_from_slice(&(0x1Fu32 | (0xF << 8) | 0x8000).to_le_bytes());
        let t = Tile::from_le_bytes(bytes);
        assert_eq!(t.color_row(), 0xF, "colour row is 4 bits, not more");
        assert!(!t.flip_x());
        assert!(t.flip_y());
    }

    /// Both toggles have to be involutive: toggling twice returns the original.
    /// They are written as `x ^= ((-flag) ^ x) & mask`, which is a great deal
    /// harder to read than `x ^= mask`, so the behaviour is worth pinning.
    #[test]
    fn flips_toggle_both_ways_and_leave_the_other_alone() {
        let mut bytes = [0u8; 16];
        // flip_y is bit 15 (0x8000); 0x400 in the low byte stands in for
        // another field so the toggle provably leaves it alone.
        bytes[12..16].copy_from_slice(&(0x8000u32 | 0x400).to_le_bytes());
        let mut t = Tile::from_le_bytes(bytes);
        let other = t.0[3];

        t.toggle_flip_x();
        assert!(t.flip_x(), "first toggle sets it");
        assert_eq!(t.0[3] ^ other, 0x4000, "only bit 14 may change");

        t.toggle_flip_x();
        assert!(!t.flip_x(), "second toggle clears it");
        assert_eq!(t.0[3], other, "toggling twice returns the original word");

        t.toggle_flip_y();
        assert!(!t.flip_y(), "first toggle clears the bit that was set");
        t.toggle_flip_y();
        assert!(t.flip_y(), "second toggle restores it");

        // Moving must not disturb the packed word.
        t.move_by(OnCanvas(vec2(5.0, -3.0)));
        assert_eq!(t.flip_x(), false);
        assert_eq!(t.flip_y(), true);
    }
}
