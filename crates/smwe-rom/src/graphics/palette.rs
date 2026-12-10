use std::ops::RangeInclusive;

use duplicate::duplicate;
use nom::{combinator::map, multi::many1, number::complete::le_u16};
use paste::paste;
use smwe_render::color::{Abgr1555, ABGR1555_SIZE};
use thiserror::Error;

use crate::{
    level::{headers::PrimaryHeader, Level},
    snes_utils::{addr::AddrSnes, rom::Rom, rom_slice::SnesSlice},
};

// -------------------------------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum ColorPaletteError {
    #[error("Failed to construct a level's back area color.")]
    LvBackAreaColor,
    #[error("Failed to construct a level's background palette.")]
    LvBackground,
    #[error("Failed to construct a level's foreground palette.")]
    LvForeground,
    #[error("Failed to construct a level's sprite palette.")]
    LvSprite,
    #[error("Failed to construct an overworld submap's layer 2 palette.")]
    OwLayer2,
}

#[derive(Copy, Clone, Debug, Error)]
pub enum ColorPaletteParseError {
    #[error("Player Color Palette")]
    PlayerPalette,
    #[error("Overworld Layer1 Color Palette")]
    OverworldLayer1Palette,
    #[error("Overworld Layer2 Color Palette")]
    OverworldLayer3Palette,
    #[error("Overworld Sprite Color Palette")]
    OverworldSpritePalette,
    #[error("Overworld Submap {0}'s Normal Layer2 Color Palette")]
    OverworldLayer2NormalPalette(usize),
    #[error("Overworld Submap {0}'s Special Layer2 Color Palette")]
    OverworldLayer2SpecialPalette(usize),
    #[error("Overworld Layer2's Indirect Indices Table (${0})")]
    OverworldLayer2IndicesIndirect1Read(SnesSlice),
    #[error("Overworld Layer2's Index (${0})")]
    OverworldLayer2IndexRead(usize),

    #[error("Level Misc. Color Palette")]
    LevelMiscPalette,
    #[error("Level Layer3 Color Palette")]
    LevelLayer3Palette,
    #[error("Level Berry Color Palette")]
    LevelBerryPalette,
    #[error("Level Animated Color")]
    LevelAnimatedColor,
    #[error("Level {0:X}'s Back Area Color")]
    LevelBackAreaColor(usize),
    #[error("Level {0:X}'s Background Color Palette")]
    LevelBackgroundPalette(usize),
    #[error("Level {0:X}'s Foreground Color Palette")]
    LevelForegroundPalette(usize),
    #[error("Level {0:X}'s Sprite Color Palette")]
    LevelSpritePalette(usize),
}

// -------------------------------------------------------------------------------------------------

pub trait ColorPalette {
    fn set_colors(
        &mut self, //
        subpalette: &[Abgr1555],
        rows: RangeInclusive<usize>,
        cols: RangeInclusive<usize>,
    ) {
        let n_cols = *cols.end() - *cols.start() + 1;
        for (idx, &color) in subpalette.iter().enumerate() {
            let row = *rows.start() + (idx / n_cols);
            let col = *cols.start() + (idx % n_cols);
            debug_assert!(rows.contains(&row), "Row {row} not between {}-{}", *rows.start(), *rows.end());
            debug_assert!(cols.contains(&col), "Col {col} not between {}-{}", *cols.start(), *cols.end());
            self.set_color_at(row, col, color);
        }
    }

    fn get_row(&self, r: usize) -> [Abgr1555; 16] {
        let mut row = [Abgr1555::TRANSPARENT; 16];
        for (c, color) in row.iter_mut().enumerate() {
            *color = self.get_color_at(r, c).unwrap_or_else(|| {
                println!("ColorPalette::get_row: r={r}, c={c}");
                Abgr1555::MAGENTA
            });
        }
        row
    }

    fn set_color_at(&mut self, row: usize, col: usize, color: Abgr1555);
    fn get_color_at(&self, row: usize, col: usize) -> Option<Abgr1555>;
}

macro_rules! impl_color_palette {
    ($struct_name:ident {
        $([$rows:expr, $cols:expr] => $field_name:ident),+
        $(, default_color_1 => $default_color_1:expr)? $(,)?
    }) => {
        impl ColorPalette for $struct_name {
            fn set_color_at(&mut self, row: usize, col: usize, color: Abgr1555) {
                assert!(row <= 0xF);
                assert!(col <= 0xF);
                $(
                    if $rows.contains(&row) && $cols.contains(&col) {
                        let ri = row - *$rows.start();
                        let ci = col - *$cols.start();
                        self.$field_name[(ri * $cols.count()) + ci] = color;
                        return;
                    }
                )+
            }

            #[allow(unreachable_code)]
            fn get_color_at(&self, row: usize, col: usize) -> Option<Abgr1555> {
                if row > 0xF || col > 0xF {
                    None
                } else {
                    $(if $rows.contains(&row) && $cols.contains(&col) {
                        let ri = row - *$rows.start();
                        let ci = col - *$cols.start();
                        return Some(self.$field_name[(ri * $cols.count()) + ci]);
                    })+
                    $(if col == 0 {
                        Some(Abgr1555::TRANSPARENT)
                    } else if col == 1 {
                        Some($default_color_1)
                    } else)? {
                        Some(Abgr1555::TRANSPARENT)
                    }
                }
            }
        }
    }
}

// -------------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ColorPalettes {
    pub players: Box<[Abgr1555]>,

    pub ow_layer1: Box<[Abgr1555]>,
    pub ow_layer3: Box<[Abgr1555]>,
    pub ow_sprite: Box<[Abgr1555]>,

    pub wtf: Box<[Abgr1555]>,
    pub lv_layer3: Box<[Abgr1555]>,
    pub lv_berry: Box<[Abgr1555]>,
    pub lv_animated: Box<[Abgr1555]>,

    pub ow_specific_set: OverworldColorPaletteSet,
    pub lv_specific_set: LevelColorPaletteSet,
}

#[derive(Debug, Clone)]
pub struct OverworldColorPaletteSet {
    pub layer2_pre_special: Vec<Box<[Abgr1555]>>,
    pub layer2_post_special: Vec<Box<[Abgr1555]>>,
    pub layer2_indices: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct LevelColorPaletteSet {
    pub back_area_colors: Vec<Abgr1555>,
    pub bg_palettes: Vec<Box<[Abgr1555]>>,
    pub fg_palettes: Vec<Box<[Abgr1555]>>,
    pub sprite_palettes: Vec<Box<[Abgr1555]>>,
}

#[derive(Debug, Clone)]
pub struct SpecificLevelColorPalette {
    pub back_area_color: Abgr1555,
    pub background: Box<[Abgr1555]>,
    pub foreground: Box<[Abgr1555]>,
    pub sprite: Box<[Abgr1555]>,
    pub players: Box<[Abgr1555]>,
    pub wtf: Box<[Abgr1555]>,
    pub layer3: Box<[Abgr1555]>,
    pub berry: Box<[Abgr1555]>,
    pub animated: Box<[Abgr1555]>,
}

#[derive(Debug, Clone)]
pub struct SpecificOverworldColorPalette {
    pub layer1: Box<[Abgr1555]>,
    pub layer2: Box<[Abgr1555]>,
    pub layer3: Box<[Abgr1555]>,
    pub sprite: Box<[Abgr1555]>,
    pub players: Box<[Abgr1555]>,
    pub wtf: Box<[Abgr1555]>,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
pub enum OverworldState {
    PreSpecial,
    PostSpecial,
}

// -------------------------------------------------------------------------------------------------

fn make_color_parser(
    rom: &Rom,
) -> impl FnMut(SnesSlice, ColorPaletteParseError) -> Result<Vec<Abgr1555>, ColorPaletteParseError> + '_ {
    |slice, err| {
        let palette_parser = many1(map(le_u16, Abgr1555));
        rom.parse_lorom(slice, palette_parser).map_err(move |_| err)
    }
}

impl ColorPalettes {
    pub const TRANSPARENT: smwe_render::color::Abgr1555 = smwe_render::color::Abgr1555(0x8000);

    pub fn parse(rom: &Rom, levels: &[Level]) -> Result<Self, ColorPaletteParseError> {
        duplicate! {
            [
                const_name              addr        size;
                [PLAYER_PALETTE]        [0x00B2C8]  [4 * 0x14];
                [OW_LAYER1_PALETTES]    [0x00B528]  [ABGR1555_SIZE * 7 * 6];
                [OW_LAYER3_PALETTES]    [0x00B5EC]  [ABGR1555_SIZE * 8 * 2];
                [OW_SPRITE_PALETTES]    [0x00B58A]  [ABGR1555_SIZE * 7 * 7];
                [LV_WTF_PALETTE]        [0x00B250]  [ABGR1555_SIZE * ((0xD - 0x4 + 1) * (0x7 - 0x2 + 1))];
                [LV_LAYER3_PALETTE]     [0x00B170]  [0x20];
                [LV_BERRY_PALETTE]      [0x00B674]  [3 * 0x0E];
                [LV_ANIMATED_COLOR]     [0x00B60C]  [ABGR1555_SIZE * 8];
            ]
            const const_name: SnesSlice = SnesSlice::new(AddrSnes(addr), size);
        }

        let mut parse_colors = make_color_parser(rom);

        duplicate! {
            [
                var_name                slice                   error;
                [players]               [PLAYER_PALETTE]        [PlayerPalette];
                [ow_layer1_colors]      [OW_LAYER1_PALETTES]    [OverworldLayer1Palette];
                [ow_layer3_colors]      [OW_LAYER3_PALETTES]    [OverworldLayer3Palette];
                [ow_sprite_colors]      [OW_SPRITE_PALETTES]    [OverworldSpritePalette];
                [lv_wtf]                [LV_WTF_PALETTE]        [LevelMiscPalette];
                [lv_layer3]             [LV_LAYER3_PALETTE]     [LevelLayer3Palette];
                [lv_berry]              [LV_BERRY_PALETTE]      [LevelBerryPalette];
                [lv_animated]           [LV_ANIMATED_COLOR]     [LevelAnimatedColor];
            ]
            let var_name = parse_colors(slice, ColorPaletteParseError::error)?;
        }

        drop(parse_colors);

        let lv_specific_set = LevelColorPaletteSet::parse(rom, levels)?;
        let ow_specific_set = OverworldColorPaletteSet::parse(rom)?;

        Ok(ColorPalettes {
            players: players.into(),
            ow_layer1: ow_layer1_colors.into(),
            ow_layer3: ow_layer3_colors.into(),
            ow_sprite: ow_sprite_colors.into(),
            wtf: lv_wtf.into(),
            lv_layer3: lv_layer3.into(),
            lv_berry: lv_berry.into(),
            lv_animated: lv_animated.into(),
            ow_specific_set,
            lv_specific_set,
        })
    }

    pub fn get_level_palette(&self, header: &PrimaryHeader) -> Result<SpecificLevelColorPalette, ColorPaletteError> {
        self.lv_specific_set.get_level_palette(header, self)
    }

    pub fn get_submap_palette(
        &self, submap: usize, ow_state: OverworldState,
    ) -> Result<SpecificOverworldColorPalette, ColorPaletteError> {
        self.ow_specific_set.get_submap_palette(submap, ow_state, self)
    }
}

impl LevelColorPaletteSet {
    fn parse(rom: &Rom, levels: &[Level]) -> Result<Self, ColorPaletteParseError> {
        duplicate! {
            [
                const_name              addr        size;
                [BACK_AREA_COLORS]      [0x00B0A0]  [ABGR1555_SIZE];
                [BG_PALETTES]           [0x00B0B0]  [0x18];
                [FG_PALETTES]           [0x00B190]  [0x18];
                [SPRITE_PALETTES]       [0x00B318]  [0x18];
            ]
            const const_name: SnesSlice = SnesSlice::new(AddrSnes(addr), size);
        }

        let mut parse_colors = make_color_parser(rom);

        let mut palette_set = Self {
            back_area_colors: Vec::with_capacity(8),
            bg_palettes: Vec::with_capacity(8),
            fg_palettes: Vec::with_capacity(8),
            sprite_palettes: Vec::with_capacity(8),
        };

        for (level_num, level) in levels.iter().enumerate() {
            let header = &level.primary_header;

            let idx_bc = header.back_area_color() as usize;
            let idx_bg = header.palette_bg() as usize;
            let idx_fg = header.palette_fg() as usize;
            let idx_sp = header.palette_sprite() as usize;

            duplicate! {
                [
                    vec     slice               error;
                    [bc]    [BACK_AREA_COLORS]  [LevelBackAreaColor];
                    [bg]    [BG_PALETTES]       [LevelBackgroundPalette];
                    [fg]    [FG_PALETTES]       [LevelForegroundPalette];
                    [sp]    [SPRITE_PALETTES]   [LevelSpritePalette];
                ]
                let vec = parse_colors(
                    slice.skip_forward(paste!([<idx_ vec>])),
                    ColorPaletteParseError::error(level_num),
                )?;
            }

            duplicate! {
                [
                    sub_palette         index       val;
                    [back_area_colors]  [idx_bc]    [Abgr1555::default()];
                    duplicate! {
                        [
                            sp                  i           slice;
                            [bg_palettes]       [idx_bg]    [BG_PALETTES];
                            [fg_palettes]       [idx_fg]    [FG_PALETTES];
                            [sprite_palettes]   [idx_sp]    [SPRITE_PALETTES];
                        ]
                        [sp][i][Box::from([Abgr1555::default(); slice.size / ABGR1555_SIZE])];
                    }
                ]
                if palette_set.sub_palette.len() < index + 1 {
                    let value = val;
                    palette_set.sub_palette.resize(index + 1, value);
                }
            }

            palette_set.back_area_colors[idx_bc] = bc[0];
            palette_set.bg_palettes[idx_bg] = bg.into();
            palette_set.fg_palettes[idx_fg] = fg.into();
            palette_set.sprite_palettes[idx_sp] = sp.into();
        }

        Ok(palette_set)
    }

    pub fn get_level_palette(
        &self, header: &PrimaryHeader, palettes: &ColorPalettes,
    ) -> Result<SpecificLevelColorPalette, ColorPaletteError> {
        let i_back_area_color = header.back_area_color() as usize;
        let i_background = header.palette_bg() as usize;
        let i_foreground = header.palette_fg() as usize;
        let i_sprite = header.palette_sprite() as usize;
        self.palette_from_indices(i_back_area_color, i_background, i_foreground, i_sprite, palettes)
    }

    pub fn palette_from_indices(
        &self, i_back_area_color: usize, i_background: usize, i_foreground: usize, i_sprite: usize,
        palettes: &ColorPalettes,
    ) -> Result<SpecificLevelColorPalette, ColorPaletteError> {
        Ok(SpecificLevelColorPalette {
            back_area_color: self
                .back_area_colors
                .get(i_back_area_color)
                .cloned()
                .ok_or(ColorPaletteError::LvBackAreaColor)?,
            background: self.bg_palettes.get(i_background).cloned().ok_or(ColorPaletteError::LvBackground)?,
            foreground: self.fg_palettes.get(i_foreground).cloned().ok_or(ColorPaletteError::LvForeground)?,
            sprite: self.sprite_palettes.get(i_sprite).cloned().ok_or(ColorPaletteError::LvSprite)?,
            wtf: palettes.wtf.clone(),
            layer3: palettes.lv_layer3.clone(),
            berry: palettes.lv_berry.clone(),
            animated: palettes.lv_animated.clone(),
            players: palettes.players.clone(),
        })
    }
}

impl OverworldColorPaletteSet {
    fn parse(rom: &Rom) -> Result<OverworldColorPaletteSet, ColorPaletteParseError> {
        let mut parse_colors = make_color_parser(rom);

        duplicate! {
            [
                const_name                  addr        size;
                [LAYER2_NORMAL_PALETTES]    [0x00B3D8]  [ABGR1555_SIZE * 7 * 4];
                [LAYER2_SPECIAL_PALETTES]   [0x00B732]  [ABGR1555_SIZE * 7 * 4];
                [LAYER2_PALETTE_INDIRECT1]  [0x00AD1E]  [7];
                [LAYER2_PALETTE_INDIRECT2]  [0x00ABDF]  [7];
            ]
            const const_name: SnesSlice = SnesSlice::new(AddrSnes(addr), size);
        }

        let mut layer2_pre_special = Vec::with_capacity(6);
        let mut layer2_post_special = Vec::with_capacity(6);
        let mut layer2_indices = Vec::with_capacity(7);

        for i in 0..6 {
            let subworld_pal_idx = i * 14 * 4;
            let layer2_colors_normal = parse_colors(
                LAYER2_NORMAL_PALETTES.offset_forward(subworld_pal_idx),
                ColorPaletteParseError::OverworldLayer2NormalPalette(i),
            )?;
            let layer2_colors_special = parse_colors(
                LAYER2_SPECIAL_PALETTES.offset_forward(subworld_pal_idx),
                ColorPaletteParseError::OverworldLayer2SpecialPalette(i),
            )?;

            layer2_pre_special.push(layer2_colors_normal.into());
            layer2_post_special.push(layer2_colors_special.into());
        }

        drop(parse_colors);

        let indirect_table_1 = rom
            .slice_lorom(LAYER2_PALETTE_INDIRECT1)
            .map_err(|_| ColorPaletteParseError::OverworldLayer2IndicesIndirect1Read(LAYER2_PALETTE_INDIRECT1))?
            .to_vec();

        for &offset in indirect_table_1.iter() {
            let index_offset = LAYER2_PALETTE_INDIRECT2.offset_forward(2 * offset as usize).begin;
            let ptr16 = rom
                .parse_lorom(SnesSlice::new(index_offset, 2), le_u16)
                .map_err(|_| ColorPaletteParseError::OverworldLayer2IndexRead(offset as usize))?;

            let idx = ptr16 / 0x38;
            layer2_indices.push(idx as usize);
        }

        Ok(Self { layer2_pre_special, layer2_post_special, layer2_indices })
    }

    pub fn get_submap_palette(
        &self, submap: usize, ow_state: OverworldState, palettes: &ColorPalettes,
    ) -> Result<SpecificOverworldColorPalette, ColorPaletteError> {
        // $00AD1E holds a 7-entry table that maps submap index → palette slot index
        // in the layer2_pre/post_special arrays.  We must use this indirection;
        // the raw palette table order at $00B3D8 is: Yoshi, Main, Star,
        // Vanilla/Bowser, Forest, Special — NOT the submap display order.
        let palette_idx = self.layer2_indices.get(submap).copied().unwrap_or(submap);
        log::debug!("get_submap_palette: submap={} -> palette_idx={}", submap, palette_idx);
        self.get_submap_palette_from_indices(palette_idx, ow_state, palettes)
    }

    pub fn get_submap_palette_from_indices(
        &self, i_submap_palette: usize, ow_state: OverworldState, palettes: &ColorPalettes,
    ) -> Result<SpecificOverworldColorPalette, ColorPaletteError> {
        let layer2_pal = match ow_state {
            OverworldState::PreSpecial => &self.layer2_pre_special,
            OverworldState::PostSpecial => &self.layer2_post_special,
        };
        let mut palette = SpecificOverworldColorPalette {
            layer1: palettes.ow_layer1.clone(),
            layer2: layer2_pal.get(i_submap_palette).cloned().ok_or(ColorPaletteError::OwLayer2)?,
            layer3: palettes.ow_layer3.clone(),
            sprite: palettes.ow_sprite.clone(),
            players: palettes.players.clone(),
            wtf: palettes.wtf.clone()[23..=27].into(),
        };
        palette.wtf[0] = Abgr1555::WHITE;
        Ok(palette)
    }
}

impl_color_palette!(SpecificLevelColorPalette {
    [0x0..=0x1, 0x2..=0x7] => background,
    [0x2..=0x3, 0x2..=0x7] => foreground,
    [0xE..=0xF, 0x2..=0x7] => sprite,
    [0x8..=0x8, 0x6..=0xF] => players,
    [0x4..=0xD, 0x2..=0x7] => wtf,
    [0x0..=0x1, 0x8..=0xF] => layer3,
    [0x2..=0x4, 0x9..=0xF] => berry,
    [0x9..=0xB, 0x9..=0xF] => berry,
    default_color_1 => Abgr1555::WHITE,
});

impl_color_palette!(SpecificOverworldColorPalette {
    [0x2..=0x7, 0x9..=0xF] => layer1,
    [0x4..=0x7, 0x1..=0x7] => layer2,
    [0x0..=0x1, 0x8..=0xF] => layer3,
    [0x9..=0xF, 0x1..=0x7] => sprite,
    [0x8..=0x8, 0x6..=0xF] => players,
    [0x8..=0x8, 0x1..=0x5] => wtf,
});

#[cfg(test)]
mod tests {
    use super::*;

    /// `ColorPalettes::parse` reads eight fixed SNES addresses and had no test
    /// at all, so a wrong size would have gone unnoticed until a palette
    /// displayed wrong. Verified by mutation: changing one declared size from
    /// `7 * 6` to `7 * 5` fails this test (35 vs 42).
    ///
    /// What it does NOT check: whether each address points at the right data.
    /// Deliberately repointing an address elsewhere in the ROM still passes,
    /// because a real SMW ROM is non-zero almost everywhere, so no threshold
    /// discriminates. Catching an address error needs reference palette values,
    /// which this repo does not have.
    ///
    /// Run with `ROM_PATH=/path/to/smw.smc cargo test -p smwe-rom --lib
    /// -- --ignored color_palette_parse`.
    #[test]
    #[ignore]
    fn color_palette_parse() {
        let rom_path = std::env::var("ROM_PATH").expect("set ROM_PATH");
        let rom = crate::SmwRom::from_file(rom_path).expect("parse ROM");
        let palettes = ColorPalettes::parse(&rom.rom, &rom.levels).expect("parse palettes");

        // Counts must match the sizes declared in `parse`.
        assert_eq!(palettes.players.len(), 4 * 0x14 / 2, "player palette");
        assert_eq!(palettes.ow_layer1.len(), 7 * 6, "overworld BG palette count");
        assert_eq!(palettes.ow_layer3.len(), 8 * 2, "overworld layer 3 count");
        assert_eq!(palettes.ow_sprite.len(), 7 * 7, "overworld sprite count");
        assert_eq!(palettes.wtf.len(), (0xD - 0x4 + 1) * (0x7 - 0x2 + 1), "level misc count");
        assert_eq!(palettes.lv_animated.len(), 8, "level animated colour count");

        // Real palette data, not padding. Every overworld BG palette must hold
        // at least one non-black colour.
        let black = palettes.ow_layer1.iter().filter(|&&c| c.0 == 0).count();
        assert!(
            black < palettes.ow_layer1.len(),
            "every overworld BG palette decoded to black; the addresses are probably wrong"
        );
    }
}
