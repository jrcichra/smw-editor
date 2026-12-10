use egui::{vec2, Color32, Rect, Sense, Slider, Ui};

use super::{layer3_settings::Layer3SettingsDialog, UiLevelEditor};
use crate::ui::editing_mode::EditingMode;

impl UiLevelEditor {
    pub(super) fn left_panel(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(ui.spacing().item_spacing.y);
            ui.group(|ui| {
                ui.allocate_space(vec2(ui.available_width(), 0.));
                self.controls_panel(ui);
            });
        });
    }

    fn controls_panel(&mut self, ui: &mut Ui) {
        // Level navigation, zoom, edit-target, editing mode, layer selection, and
        // the sub-editor launchers now live in the top toolbar (Lunar Magic-style).
        // The left panel keeps the tile/sprite palette and the selection inspector.

        // ── Direct Map16 ───────────────────────────────────
        ui.separator();
        ui.label("Direct Map16:");
        ui.horizontal(|ui| {
            if ui
                .button("Add Objects…")
                .on_hover_text("Rectangular Map16 patterns as resizable level objects (LM v1.70+)")
                .clicked()
            {
                self.dm16_add_open = true;
            }
            if ui
                .button("Remap…")
                .on_hover_text("Remap Map16 tile IDs across this level's Direct Map16 objects")
                .clicked()
            {
                if self.dm16_remap_rows.is_empty() {
                    self.dm16_remap_rows.push((0, 0));
                }
                self.dm16_remap_open = true;
            }
        });
        ui.small("Ctrl+Shift+RightClick fills an enclosed blank area with the selected pattern.");

        // ── Draw mode tile picker ──────────────────────────
        if self.editing_mode == EditingMode::Draw && self.edit_sprites {
            ui.separator();
            ui.label("Place sprite:");
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Sprite: {:#04X} {}",
                    self.draw_sprite_id,
                    super::sprite_catalog::sprite_display_name(self.draw_sprite_id, self.draw_sprite_extra_bits)
                ));
                let mut sid = self.draw_sprite_id as u16;
                if ui.add(Slider::new(&mut sid, 0..=0xFF).hexadecimal(2, false, false).show_value(false)).changed() {
                    self.draw_sprite_id = sid as u8;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Extra bits:");
                let mut extra = self.draw_sprite_extra_bits as u16;
                if ui.add(Slider::new(&mut extra, 0..=3)).changed() {
                    self.draw_sprite_extra_bits = extra as u8;
                }
            });
            if let Some(required_tileset) = super::sprite_catalog::preview_sprite_tileset(self.draw_sprite_id) {
                let current_tileset = self.level_properties.sprite_gfx;
                if current_tileset != required_tileset {
                    ui.colored_label(
                        Color32::from_rgb(220, 170, 80),
                        format!(
                            "Current level sprite GFX is {:X}, but this sprite previews with vanilla tileset {:X}. In-level graphics will look wrong until the level sprite GFX/header matches.",
                            current_tileset, required_tileset
                        ),
                    );
                }
            }
            ui.add(egui::TextEdit::singleline(&mut self.sprite_search).hint_text("Search sprites"));
            self.sprite_picker(ui);
        } else if self.editing_mode == EditingMode::Draw {
            ui.separator();
            ui.label("Paint block:");
            ui.horizontal(|ui| {
                ui.label(format!("Selected: {:#05X}", self.draw_block_id));
                // Small inline slider for precise control
                let mut bid = self.draw_block_id;
                if ui.add(Slider::new(&mut bid, 0..=0x1FF).hexadecimal(3, false, false).show_value(false)).changed() {
                    self.draw_block_id = bid;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Size:");
                let mut w = (self.draw_object_settings & 0x0F) as u16 + 1;
                let mut h = (self.draw_object_settings >> 4) as u16 + 1;
                let mut changed = false;
                if ui.add(Slider::new(&mut w, 1..=16).prefix("W ")).changed() {
                    changed = true;
                }
                if ui.add(Slider::new(&mut h, 1..=16).prefix("H ")).changed() {
                    changed = true;
                }
                if changed {
                    self.draw_object_settings = ((h.saturating_sub(1) as u8) << 4) | (w.saturating_sub(1) as u8 & 0x0F);
                }
            });

            // Custom Collections of Objects (LM 3.60): arming an entry makes
            // the next canvas click place that extended object.
            self.custom_collections_picker(ui);

            let bg_l2_mode = self.edit_layer == 2 && self.layer2_objects.is_none();
            if bg_l2_mode {
                ui.small("Layer 2 background mode uses background tile IDs and repeats across the background strip.");
            }

            let tex =
                if bg_l2_mode { self.bg_tile_picker.texture(ui.ctx()) } else { self.tile_picker.texture(ui.ctx()) };
            let tex_size = tex.resolution();
            let max_w = ui.available_width().min(300.0);
            let display_w = max_w.min(tex_size[0] as f32 * 2.0);
            let display_h = display_w * (tex_size[1] as f32 / tex_size[0] as f32);
            let (rect, resp) = ui.allocate_exact_size(vec2(display_w, display_h), Sense::click());
            ui.painter().image(
                tex.id(),
                rect,
                Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(1.0, 1.0)),
                Color32::WHITE,
            );

            // Click to select a block
            if resp.clicked_by(egui::PointerButton::Primary) {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let rel = pos - rect.min;
                    let px = rel.x / display_w * tex_size[0] as f32;
                    let py = rel.y / display_h * tex_size[1] as f32;
                    let block_id = if bg_l2_mode {
                        self.bg_tile_picker.block_at_pixel(px, py)
                    } else {
                        self.tile_picker.block_at_pixel(px, py)
                    };
                    if let Some(block_id) = block_id {
                        self.draw_block_id = block_id;
                    }
                }
            }

            // Highlight the selected block
            let block_px = tex_size[0] as f32 / 16.0; // pixels per block in texture
            let (sel_col, sel_row) = if bg_l2_mode {
                self.bg_tile_picker
                    .block_grid_pos(self.draw_block_id.min(0xFF) as u8)
                    .unwrap_or((self.draw_block_id as usize % 16, self.draw_block_id as usize / 16))
            } else {
                (self.draw_block_id as usize % 16, self.draw_block_id as usize / 16)
            };
            let scale_x = display_w / tex_size[0] as f32;
            let scale_y = display_h / tex_size[1] as f32;
            let sel_rect = Rect::from_min_size(
                rect.min + vec2(sel_col as f32 * block_px * scale_x, sel_row as f32 * block_px * scale_y),
                vec2(block_px * scale_x, block_px * scale_y),
            );
            ui.painter().rect_stroke(
                sel_rect,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(2.0_f32, Color32::YELLOW),
                egui::StrokeKind::Outside,
            );

            // Lunar Magic v3.70: the "Mark exit-enabled tiles" view option
            // also shows in the Map16 editor. Paint the same pink markers
            // over the FG blocks whose act-as root is exit-enabled, using the
            // current level's mode (the same predicate as the canvas
            // overlay) and the effective acts table so markers track staged
            // acts-like changes. BG tiles have no act-as values, so the BG
            // grid is left unmarked.
            if self.mark_exit_tiles && !bg_l2_mode {
                use smwe_rom::{block_behavior::is_exit_enabled, map16_expanded::act_as_of};
                let acts = self.effective_acts_table();
                let level_mode = self.level_properties.level_mode;
                let fill = Color32::from_rgba_unmultiplied(255, 110, 180, 70);
                let edge = Color32::from_rgba_unmultiplied(255, 110, 180, 230);
                let mark_stroke = egui::Stroke::new(2.0_f32, edge);
                for block_id in 0..0x200u16 {
                    if !is_exit_enabled(act_as_of(&acts, block_id), level_mode) {
                        continue;
                    }
                    let (col, row) = (block_id as usize % 16, block_id as usize / 16);
                    let r = Rect::from_min_size(
                        rect.min + vec2(col as f32 * block_px * scale_x, row as f32 * block_px * scale_y),
                        vec2(block_px * scale_x, block_px * scale_y),
                    );
                    ui.painter().rect_filled(r, egui::CornerRadius::ZERO, fill);
                    ui.painter().rect_stroke(r, egui::CornerRadius::ZERO, mark_stroke, egui::StrokeKind::Inside);
                }
            }
        }

        ui.separator();
        ui.label(format!("Level {:03X}", self.level_num));
        // Lunar Magic v1.11 "Open Level from Address": the displayed level
        // number stays the ordinary slot; show where Layer 1 came from.
        if let Some(pc) = self.layer1_source_address {
            ui.small(format!("Layer 1 ← PC 0x{pc:05X} (not in pointer table)"));
        }
        let is_vertical = self.level_properties.is_vertical;
        {
            let props = self.level_properties;
            ui.label(format!(
                "Screens: {}  Size: {}x{} tiles",
                props.num_screens(),
                props.level_dimensions_in_tiles().0,
                props.level_dimensions_in_tiles().1
            ));
        }

        ui.separator();

        // ── Tile preview ────────────────────────────────────
        // In draw mode, show the draw block. Otherwise, show the selected tile.
        let preview_block = if self.editing_mode == EditingMode::Draw && !self.edit_sprites {
            Some(("Paint", self.draw_block_id, 0xFFFF_FFFF)) // sentinel for draw mode
        } else if let Some((x, y)) = self.selected_tile {
            self.block_id_at(x, y).map(|bid| ("Tile", bid, (x & 0xFFF) | ((y & 0xFFF) << 12)))
        } else {
            None
        };

        if let Some((label, block_id, cache_key)) = preview_block {
            ui.label(format!("{label}: {block_id:#05X}"));
            if self.preview_for.map(|(x, y)| x | (y << 16)) != Some(cache_key) {
                let image = if self.edit_layer == 2 && self.layer2_objects.is_none() {
                    super::tile_picker::render_bg_block_image(block_id.min(0xFF) as u8, &mut self.cpu)
                } else {
                    super::tile_picker::render_block_image(block_id, &mut self.cpu)
                };
                let handle =
                    ui.ctx().load_texture(format!("block_preview_{cache_key}"), image, egui::TextureOptions::NEAREST);
                self.preview_texture = Some(handle);
                self.preview_for = Some((cache_key & 0xFFFF, cache_key >> 16));
            }
            if let Some(ref tex) = self.preview_texture {
                let display_size = 64.0;
                let (rect, _) = ui.allocate_exact_size(vec2(display_size, display_size), Sense::hover());
                ui.painter().image(
                    tex.id(),
                    rect,
                    Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }

        // Selected tile details (position, screen)
        if let Some((x, y)) = self.selected_tile {
            ui.monospace(format!("Pos: ({x}, {y}) [L{}]", self.edit_layer));
            if let Some(block_id) = self.block_id_at(x, y) {
                ui.monospace(format!("  Block: {block_id:#04X}"));
                let screen = if is_vertical { y / 512 } else { x / 256 };
                ui.monospace(format!("  Screen: {screen:X}"));
            }
        }

        // Selected Direct Map16 objects (mutually exclusive with the
        // vanilla object/sprite selections).
        self.dm16_inspector(ui);

        // Selected object properties
        if self.edit_sprites && !self.selected_sprite_indices.is_empty() {
            ui.separator();
            ui.label("Selected Sprite:");
            let selected = self.sprites.read(|sprites| {
                self.selected_sprite_indices.iter().filter_map(|&i| sprites.sprites.get(i).copied()).collect::<Vec<_>>()
            });
            if selected.len() == 1 {
                let spr = selected[0];
                ui.label(format!(
                    "  ID: {:02X} {}",
                    spr.sprite_id,
                    super::sprite_catalog::sprite_display_name(spr.sprite_id, spr.extra_bits)
                ));
                ui.label(format!("  Pos: ({}, {})", spr.x, spr.y));
                ui.label(format!("  Extra bits: {}", spr.extra_bits));

                let mut changed = false;
                let mut new_x = spr.x as i32;
                let mut new_y = spr.y as i32;
                let mut new_id = spr.sprite_id as i32;
                let mut new_extra = spr.extra_bits as i32;

                ui.horizontal(|ui| {
                    ui.label("X:");
                    changed |= ui.add(Slider::new(&mut new_x, 0..=4095)).changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Y:");
                    changed |= ui.add(Slider::new(&mut new_y, 0..=511)).changed();
                });
                ui.horizontal(|ui| {
                    ui.label("ID:");
                    changed |= ui.add(Slider::new(&mut new_id, 0..=0xFF).hexadecimal(2, false, false)).changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Extra:");
                    changed |= ui.add(Slider::new(&mut new_extra, 0..=3)).changed();
                });

                if changed {
                    let indices: Vec<usize> = self.selected_sprite_indices.iter().copied().collect();
                    let idx = indices[0];
                    self.sprites.write(|sprites| {
                        if let Some(spr) = sprites.sprites.get_mut(idx) {
                            spr.x = new_x.max(0) as u32;
                            spr.y = new_y.max(0) as u32;
                            spr.sprite_id = new_id as u8;
                            spr.extra_bits = new_extra as u8;
                        }
                    });
                    self.mark_edited();
                    self.rebuild_sprite_tiles();
                }
            }
        } else if !self.selected_object_indices.is_empty() {
            ui.separator();
            ui.label("Selected Object:");

            // Read object data first
            let Some(layer_data) = self.editing_objects() else {
                ui.label("  No object-backed data on this layer");
                return;
            };
            let selected_data: Vec<_> = layer_data.read(|layer| {
                self.selected_object_indices.iter().filter_map(|&i| layer.objects.get(i).copied()).collect()
            });

            if selected_data.len() == 1 {
                let obj = selected_data[0];
                // We need to edit, but can't borrow layer1 mutably while selected_data exists.
                // Drop selected_data first, then edit.
                ui.label(format!("  ID: {:02X}", if obj.is_extended { obj.extended_id } else { obj.id }));
                ui.label(format!("  Pos: ({}, {})", obj.x, obj.y));
                let w = if obj.is_extended { 1 } else { (obj.settings & 0x0F) + 1 };
                let h = if obj.is_extended { 1 } else { (obj.settings >> 4) + 1 };
                ui.label(format!("  Size: {}x{}", w, h));
                if obj.is_extended {
                    ui.label("  Extended");
                }

                // Editable fields
                drop(selected_data);

                let mut changed = false;
                let mut new_x = obj.x as i32;
                let mut new_y = obj.y as i32;
                let mut new_id = if obj.is_extended { obj.extended_id } else { obj.id } as i32;
                let mut new_w = w as i32;
                let mut new_h = h as i32;

                ui.horizontal(|ui| {
                    ui.label("X:");
                    changed |= ui.add(Slider::new(&mut new_x, 0..=4095)).changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Y:");
                    changed |= ui.add(Slider::new(&mut new_y, 0..=511)).changed();
                });
                ui.horizontal(|ui| {
                    ui.label("ID:");
                    changed |= ui.add(Slider::new(&mut new_id, 0..=0xFF).hexadecimal(2, false, false)).changed();
                });
                if !obj.is_extended {
                    ui.horizontal(|ui| {
                        ui.label("W:");
                        changed |= ui.add(Slider::new(&mut new_w, 1..=16)).changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("H:");
                        changed |= ui.add(Slider::new(&mut new_h, 1..=16)).changed();
                    });
                }

                if changed {
                    let indices: Vec<usize> = self.selected_object_indices.iter().copied().collect();
                    let idx = indices[0];
                    self.editing_objects_mut().expect("editable object layer missing").write(|layer| {
                        if let Some(obj) = layer.objects.get_mut(idx) {
                            obj.x = new_x as u32;
                            obj.y = new_y as u32;
                            if obj.is_extended {
                                obj.extended_id = new_id as u8;
                            } else {
                                obj.id = new_id as u8;
                                obj.settings =
                                    ((new_h.saturating_sub(1) as u8) << 4) | (new_w.saturating_sub(1) as u8 & 0x0F);
                            }
                        }
                    });
                    self.mark_edited();
                }
            } else {
                ui.label(format!("  {} objects selected", selected_data.len()));
            }
        }
    }

    fn sprite_picker(&mut self, ui: &mut Ui) {
        let selected_preview = self.sprite_preview_texture(ui.ctx(), self.draw_sprite_id);
        ui.horizontal(|ui| {
            ui.image((selected_preview.id(), vec2(32.0, 32.0)));
            ui.vertical(|ui| {
                ui.monospace(format!("ID {:02X}", self.draw_sprite_id));
                ui.small(super::sprite_catalog::sprite_name(self.draw_sprite_id));
            });
        });

        let mut visible_ids = Vec::new();
        for id in 0u8..=0xFF {
            if super::sprite_catalog::sprite_matches_search(id, &self.sprite_search) {
                visible_ids.push(id);
            }
        }

        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for chunk in visible_ids.chunks(2) {
                ui.columns(2, |cols| {
                    for (col, id) in chunk.iter().copied().enumerate() {
                        let selected = self.draw_sprite_id == id;
                        cols[col].group(|ui| {
                            let preview = self.sprite_preview_texture(ui.ctx(), id);
                            ui.horizontal(|ui| {
                                // egui 0.38 removed ImageButton; a Button holding an Image is the
                                // equivalent, and keeps the selected highlight.
                                let image = egui::Button::image(egui::Image::from_texture(
                                    egui::load::SizedTexture::from_handle(&preview),
                                ))
                                .min_size(vec2(32.0, 32.0))
                                .selected(selected);
                                if ui.add(image).on_hover_text(super::sprite_catalog::sprite_tooltip(id)).clicked() {
                                    self.draw_sprite_id = id;
                                }
                                ui.vertical(|ui| {
                                    if ui
                                        .selectable_label(selected, format!("{id:02X}"))
                                        .on_hover_text(super::sprite_catalog::sprite_tooltip(id))
                                        .clicked()
                                    {
                                        self.draw_sprite_id = id;
                                    }
                                    if ui
                                        .small_button(super::sprite_catalog::sprite_name(id))
                                        .on_hover_text(super::sprite_catalog::sprite_tooltip(id))
                                        .clicked()
                                    {
                                        self.draw_sprite_id = id;
                                    }
                                });
                            });
                        });
                    }
                });
            }
        });
    }

    fn sprite_preview_texture(&mut self, ctx: &egui::Context, sprite_id: u8) -> egui::TextureHandle {
        if let Some(tex) = self.sprite_preview_textures.get(&sprite_id) {
            return tex.clone();
        }

        // Shooters, generators, special spawn commands and cluster activators
        // occupy no normal sprite slot, so running their INIT routine in one
        // and reading OAM renders unrelated tiles. Show a category swatch
        // instead of garbage.
        let category = smwe_rom::sprite_categories::SpriteCategory::of(sprite_id);
        if !category.has_slot_preview() {
            let image = super::sprite_catalog::category_placeholder_image(category);
            let tex = ctx.load_texture(format!("sprite_preview_{sprite_id:02X}"), image, egui::TextureOptions::NEAREST);
            self.sprite_preview_textures.insert(sprite_id, tex.clone());
            return tex;
        }

        let (mut image, mut best_score) =
            if let Some(preferred_tileset) = super::sprite_catalog::preview_sprite_tileset(sprite_id) {
                let mut cpu_pref = self.cpu.clone();
                smwe_emu::emu::upload_sprite_tileset(&mut cpu_pref, preferred_tileset);
                let tiles_pref = smwe_emu::emu::sprite_oam_tiles(&mut cpu_pref, sprite_id);
                let image_pref = super::tile_picker::render_sprite_preview_image(&tiles_pref, &mut cpu_pref);
                let score_pref = score_sprite_preview(&image_pref);
                (image_pref, score_pref)
            } else {
                let mut cpu = self.cpu.clone();
                let sprite_tiles = self.sprite_oam_tiles(sprite_id);
                let image = super::tile_picker::render_sprite_preview_image(&sprite_tiles, &mut cpu);
                let score = score_sprite_preview(&image);
                (image, score)
            };

        // If the initial preview is weak, search the vanilla sprite tilesets
        // using the real UploadSpriteGFX path.
        if best_score < 220 {
            for tileset in 0u8..=15 {
                let mut cpu_try = self.cpu.clone();
                smwe_emu::emu::upload_sprite_tileset(&mut cpu_try, tileset);
                let tiles_try = smwe_emu::emu::sprite_oam_tiles(&mut cpu_try, sprite_id);
                let image_try = super::tile_picker::render_sprite_preview_image(&tiles_try, &mut cpu_try);
                let score_try = score_sprite_preview(&image_try);
                if score_try > best_score {
                    best_score = score_try;
                    image = image_try;
                }
            }
        }

        if best_score < 260 {
            image = super::tile_picker::render_sprite_fallback_image(48);
        }

        let handle = ctx.load_texture(
            format!("level_sprite_preview_{:03X}_{sprite_id:02X}", self.level_num),
            image,
            egui::TextureOptions::NEAREST,
        );
        self.sprite_preview_textures.insert(sprite_id, handle.clone());
        handle
    }
}

// ── Level Header Panel ────────────────────────────────────────────────────────

impl UiLevelEditor {
    pub(super) fn level_header_panel_window(&mut self, ctx: &egui::Context) {
        if !self.show_level_header {
            return;
        }
        let mut open = self.show_level_header;
        egui::Window::new("Level Header").open(&mut open).resizable(false).show(ctx, |ui| {
            let mut rebuild_tiles = false;
            let mut refresh_sprites = false;
            let mut open_gfx_slots = false;
            let mut open_layer3_settings = false;
            let mut changed = false;

            ui.strong("Primary Header");
            egui::Grid::new("primary_header_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                let p = &mut self.level_properties;

                macro_rules! row_slider {
                    ($label:expr, $field:expr, $range:expr) => {{
                        ui.label($label);
                        let mut v = $field as i32;
                        if ui.add(Slider::new(&mut v, $range)).changed() {
                            $field = v as _;
                            changed = true;
                        }
                        ui.end_row();
                    }};
                }
                macro_rules! row_slider_hex {
                    ($label:expr, $field:expr, $range:expr, $digits:expr) => {{
                        ui.label($label);
                        let mut v = $field as i32;
                        if ui.add(Slider::new(&mut v, $range).hexadecimal($digits, false, false)).changed() {
                            $field = v as _;
                            changed = true;
                        }
                        ui.end_row();
                    }};
                }
                macro_rules! row_check {
                    ($label:expr, $field:expr) => {{
                        ui.label($label);
                        if ui.checkbox(&mut $field, "").changed() {
                            changed = true;
                        }
                        ui.end_row();
                    }};
                }

                row_slider!("Level Length:", p.level_length, 0..=31_i32);
                // Shrinking the tilemap-RAM budget (more screens) can leave
                // the height over budget: clamp it immediately so the height
                // slider and the save path never disagree.
                {
                    let max_h = smwe_rom::level::dimensions::max_height_tiles(p.num_screens());
                    if !p.is_vertical && p.level_height_tiles > max_h {
                        p.level_height_tiles = max_h;
                        changed = true;
                    }
                }
                row_slider_hex!("Level Mode:", p.level_mode, 0..=31_i32, 2);

                // ── Dynamic level dimensions (LM v3.00) ──
                // Horizontal levels can be taller than the vanilla 27 tiles,
                // limited by the tilemap-RAM budget (screens × height ≤ 896).
                // The height is stored in a RATS block ("SMWLVLH1"), not the
                // vanilla header: without LM's in-game dynamic-dimensions
                // engine the ROM still plays 27 tiles.
                {
                    let max_h = smwe_rom::level::dimensions::max_height_tiles(p.num_screens()) as i32;
                    ui.label("Level Height:");
                    ui.horizontal(|ui| {
                        if p.is_vertical {
                            let mut v = 16_i32;
                            ui.add_enabled(false, Slider::new(&mut v, 16..=16_i32)).on_hover_text(
                                "Vertical levels are always 16 tiles per screen; \
                                 dynamic height is horizontal-only (LM v3.00).",
                            );
                        } else {
                            let mut v = p.level_height_tiles as i32;
                            let resp = ui.add(Slider::new(&mut v, 1..=max_h)).on_hover_text(format!(
                                "LM v3.00 dynamic level height (vanilla: 27 tiles).\n\
                                 Tilemap RAM budget: screens × height ≤ 896 — \
                                 with {} screen(s) the max is {} tiles.\n\
                                 In-game playback needs LM's dynamic-dimensions engine; \
                                 without it the ROM plays 27 tiles.",
                                p.num_screens(),
                                max_h
                            ));
                            if resp.changed() {
                                p.level_height_tiles = v as u16;
                                changed = true;
                            }
                        }
                    });
                    ui.end_row();
                    if !p.is_vertical && p.level_height_tiles > 32 {
                        ui.label("");
                        ui.label(
                            egui::RichText::new(
                                "Objects can only be placed on rows 0–31: the vanilla \
                                 object stream gives Y five bits. Lunar Magic reaches \
                                 higher rows some other way, which this editor does not \
                                 write yet.",
                            )
                            .small()
                            .weak(),
                        );
                        ui.end_row();
                    }
                }

                ui.label("FG/BG GFX:");
                {
                    ui.horizontal(|ui| {
                        let mut v = p.fg_bg_gfx as i32;
                        if ui.add(Slider::new(&mut v, 0..=15_i32).hexadecimal(1, false, false)).changed() {
                            p.fg_bg_gfx = v as u8;
                            changed = true;
                            rebuild_tiles = true;
                        }
                        if ui
                            .small_button("Slots…")
                            .on_hover_text(
                                "Browse this level's FG1/FG2/FG3/BG1 + SP1–SP4 GFX files and jump into the 8x8 tile editor",
                            )
                            .clicked()
                        {
                            open_gfx_slots = true;
                        }
                    });
                }
                ui.end_row();

                ui.label("Sprite GFX:");
                {
                    ui.horizontal(|ui| {
                        let mut v = p.sprite_gfx as i32;
                        if ui.add(Slider::new(&mut v, 0..=15_i32).hexadecimal(1, false, false)).changed() {
                            p.sprite_gfx = v as u8;
                            changed = true;
                            refresh_sprites = true;
                        }
                        if ui
                            .small_button("Slots…")
                            .on_hover_text(
                                "Browse this level's FG1/FG2/FG3/BG1 + SP1–SP4 GFX files and jump into the 8x8 tile editor",
                            )
                            .clicked()
                        {
                            open_gfx_slots = true;
                        }
                    });
                }
                ui.end_row();

                ui.label("Music:");
                {
                    // Named vanilla track list (SMWDisX `LevelMusicTable`);
                    // the raw header value stays visible so ROM hacks with a
                    // remapped music table remain identifiable.
                    let before = p.music;
                    egui::ComboBox::from_id_salt("music_track_picker")
                        .selected_text(smwe_rom::music::format_music_track(p.music))
                        .show_ui(ui, |ui| {
                            for t in 0..smwe_rom::music::MUSIC_TRACK_COUNT {
                                ui.selectable_value(&mut p.music, t, smwe_rom::music::format_music_track(t));
                            }
                        });
                    if p.music != before {
                        changed = true;
                    }
                }
                ui.end_row();
                row_slider!("Timer:", p.timer, 0..=3_i32);
                // Music & time-limit bypass (LM v1.70): when the current
                // level has a bypass, say what it overrides so the header
                // rows can't be misread as the effective settings.
                if self.music_bypass_data.get(self.level_num).is_some() {
                    ui.label("Bypass:");
                    if ui
                        .small_button(format!(
                            "Music/time overridden → {}",
                            self.music_bypass_data.effective_music_label(self.level_num, p.music)
                        ))
                        .on_hover_text("Open the \"Change Music & Time Limit Settings\" dialog")
                        .clicked()
                    {
                        self.show_music_time_bypass = true;
                    }
                    ui.end_row();
                }
                row_slider_hex!("BG Palette:", p.palette_bg, 0..=7_i32, 1);
                row_slider_hex!("FG Palette:", p.palette_fg, 0..=7_i32, 1);
                row_slider_hex!("Sprite Palette:", p.palette_sprite, 0..=7_i32, 1);
                row_slider_hex!("Back Area Color:", p.back_area_color, 0..=7_i32, 1);
                row_slider!("Item Memory:", p.item_memory, 0..=3_i32);
                row_slider!("Vertical Scroll:", p.vertical_scroll, 0..=3_i32);
                row_check!("Layer 3 Priority:", p.layer3_priority);
            });

            ui.separator();
            ui.strong("Secondary Header");
            let mut scroll_ext_touched = false;
            egui::Grid::new("secondary_header_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                let p = &mut self.level_properties;

                macro_rules! row_slider {
                    ($label:expr, $field:expr, $range:expr) => {{
                        ui.label($label);
                        let mut v = $field as i32;
                        if ui.add(Slider::new(&mut v, $range)).changed() {
                            $field = v as _;
                            changed = true;
                        }
                        ui.end_row();
                    }};
                }
                macro_rules! row_check {
                    ($label:expr, $field:expr) => {{
                        ui.label($label);
                        if ui.checkbox(&mut $field, "").changed() {
                            changed = true;
                        }
                        ui.end_row();
                    }};
                }

                row_check!("Vertical Level:", p.is_vertical);
                row_check!("No Yoshi:", p.no_yoshi_level);
                ui.label("Layer 2 Scroll:");
                {
                    // Named paired presets (vanilla 0-7, LM 3.00 additions 8-11);
                    // LM 3.40's Fast/Auto-Scroll modes live in the separate H/V
                    // settings below.
                    use smwe_rom::level::scroll::paired_scroll_label;
                    let before = p.layer2_scroll;
                    egui::ComboBox::from_id_salt("layer2_scroll_preset")
                        .selected_text(paired_scroll_label(p.layer2_scroll))
                        .show_ui(ui, |ui| {
                            for preset in 0..16u8 {
                                ui.selectable_value(&mut p.layer2_scroll, preset, paired_scroll_label(preset));
                            }
                        });
                    if p.layer2_scroll != before {
                        changed = true;
                    }
                }
                ui.end_row();
                {
                    let before = p.layer2_scroll_separate;
                    row_check!("Separate H/V Scroll:", p.layer2_scroll_separate);
                    if p.layer2_scroll_separate != before {
                        scroll_ext_touched = true;
                    }
                }
                if p.layer2_scroll_separate {
                    use smwe_rom::level::scroll::{hscroll_entry, HSCROLL_ENTRIES, VSCROLL_NAMES};
                    ui.label("H Scroll:");
                    {
                        let before_h = (p.layer2_hscroll_auto, p.layer2_scroll);
                        let selected = hscroll_entry(p.layer2_hscroll_auto, p.layer2_scroll)
                            .map(|e| e.name)
                            .unwrap_or("?");
                        egui::ComboBox::from_id_salt("layer2_hscroll")
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for e in HSCROLL_ENTRIES {
                                    let is_selected = p.layer2_hscroll_auto == e.h_bit && p.layer2_scroll == e.hhhh;
                                    if ui.selectable_label(is_selected, e.name).clicked() {
                                        p.layer2_hscroll_auto = e.h_bit;
                                        p.layer2_scroll = e.hhhh;
                                    }
                                }
                            });
                        if (p.layer2_hscroll_auto, p.layer2_scroll) != before_h {
                            changed = true;
                            scroll_ext_touched = true;
                        }
                    }
                    ui.end_row();
                    ui.label("V Scroll:");
                    {
                        let before_v = p.layer2_vscroll;
                        egui::ComboBox::from_id_salt("layer2_vscroll")
                            .selected_text(VSCROLL_NAMES[(p.layer2_vscroll & 0x1F) as usize])
                            .show_ui(ui, |ui| {
                                for (i, name) in VSCROLL_NAMES.iter().enumerate() {
                                    ui.selectable_value(&mut p.layer2_vscroll, i as u8, *name);
                                }
                            });
                        if p.layer2_vscroll != before_v {
                            changed = true;
                            scroll_ext_touched = true;
                        }
                    }
                    ui.end_row();
                }
                ui.label("Auto-Set Screens:");
                {
                    let before = p.layer2_auto_set_screens;
                    if ui
                        .checkbox(&mut p.layer2_auto_set_screens, "")
                        .on_hover_text(
                            "Lunar Magic 3.40: when saving, the level's Number of Screens is \
                             set to the screens actually used by its objects and sprites. \
                             Touching this installs the per-level settings on ROMs that \
                             don't have them yet.",
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if p.layer2_auto_set_screens != before {
                        scroll_ext_touched = true;
                    }
                }
                ui.end_row();
                row_slider!("Layer 3:", p.layer3, 0..=3_i32);
                ui.label("");
                if ui.button("Layer 3 Settings…").on_hover_text(
                    "Change Layer 3 Settings: named tide/scroll behavior, WYSIWYG stripe preview, per-level GFX bypass (Lunar Magic parity)"
                ).clicked() {
                    open_layer3_settings = true;
                }
                ui.end_row();
                row_slider!("Entrance Action:", p.main_entrance_action, 0..=7_i32);
                row_slider!("Midway Screen:", p.midway_entrance_screen, 0..=15_i32);
                row_slider!("FG Initial Pos:", p.fg_initial_pos, 0..=3_i32);
                row_slider!("BG Initial Pos:", p.bg_initial_pos, 0..=3_i32);
            });

            // ── LM v3.00 entrance extras (main entrance) ──────────────────────
            // No vanilla ROM storage — persisted in the editor's SMWENTR1 RATS
            // block on save (see `entrance_extras_dirty`).
            ui.separator();
            ui.strong("Entrance Extras (LM v3.00)");
            ui.label(
                "Main-entrance options with no vanilla ROM storage. Saved into the\n\
                 editor's RATS block (SMWENTR1); in-game playback needs Lunar Magic's\n\
                 ASM hacks, which this editor does not install.",
            );
            let mut extras_changed = false;
            {
                let p = &mut self.level_properties;
                egui::Grid::new("entrance_extras_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    macro_rules! row_check_x {
                        ($label:expr, $field:expr, $hover:expr) => {{
                            ui.label($label).on_hover_text($hover);
                            if ui.checkbox(&mut $field, "").on_hover_text($hover).changed() {
                                changed = true;
                                extras_changed = true;
                            }
                            ui.end_row();
                        }};
                    }
                    row_check_x!(
                        "Face Left:",
                        p.face_left,
                        "LM v3.00: Mario faces the left direction on the main entrance (also flips the \"Shoot From Slanted Pipe Right\" entrance action)."
                    );
                    row_check_x!(
                        "New FG/BG Init System:",
                        p.new_fg_bg_init,
                        "LM v3.00: the FG initial position is relative to the player, and the BG position is calculated from the FG position, scroll settings, level height, and BG height."
                    );
                    ui.label("BG Relative to FG Only:").on_hover_text(
                        "LM v3.00 sub-option, meant mainly for Layer 2 levels. Only meaningful with the new FG/BG init system.",
                    );
                    {
                        let mut rel = p.bg_relative_to_fg_only;
                        if ui
                            .add_enabled(p.new_fg_bg_init, egui::Checkbox::new(&mut rel, ""))
                            .on_hover_text(
                                "LM v3.00 sub-option, meant mainly for Layer 2 levels. Only meaningful with the new FG/BG init system.",
                            )
                            .changed()
                        {
                            p.bg_relative_to_fg_only = rel;
                            changed = true;
                            extras_changed = true;
                        }
                    }
                    ui.end_row();
                    ui.label("BG Height:").on_hover_text(
                        "LM v3.00: BG height setting in the \"Change Other Properties\" dialog. 0 = unset (behaves like the vanilla game).",
                    );
                    {
                        let mut v = p.bg_height as i32;
                        if ui
                            .add(Slider::new(&mut v, 0..=255_i32).hexadecimal(2, false, false))
                            .on_hover_text(
                                "LM v3.00: BG height setting in the \"Change Other Properties\" dialog. 0 = unset (behaves like the vanilla game).",
                            )
                            .changed()
                        {
                            p.bg_height = v as u8;
                            changed = true;
                            extras_changed = true;
                        }
                    }
                    ui.end_row();
                });
            }
            if extras_changed {
                self.entrance_extras_dirty = true;
            }

            if self.level_properties.has_layer2 {
                ui.separator();
                ui.strong("Layer 2 Header");
                ui.label(
                    "5 bytes at the Layer 2 pointer. The game skips them entirely\n\
                     (SMWDisX bank_05.asm: +5 \"to ignore Layer 2's header\"); they usually\n\
                     mirror the level's primary header. Edits are written back on save.",
                )
                .on_hover_text("Vanilla SMW never reads these bytes; Lunar Magic copies them verbatim.");
                let p = &mut self.level_properties;
                egui::Grid::new("l2_header_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (i, byte) in p.layer2_header.iter_mut().enumerate() {
                        ui.label(format!("Byte {i}:"));
                        let mut v = *byte as i32;
                        if ui.add(Slider::new(&mut v, 0..=255_i32).hexadecimal(2, false, false)).changed() {
                            *byte = v as u8;
                            changed = true;
                        }
                        ui.end_row();
                    }
                });
            }

            if changed {
                self.mark_edited();
            }
            if scroll_ext_touched {
                self.scroll_ext_dirty = true;
            }
            if rebuild_tiles {
                self.rebuild_tiles();
            }
            if refresh_sprites {
                self.refresh_sprite_gfx();
            }
            if open_gfx_slots {
                self.show_gfx_slots = true;
            }
            if open_layer3_settings {
                self.show_layer3_settings = true;
                // (Re)create the dialog from current header state.
                let bypass_gfx = self.layer3_bypass.get(self.level_num);
                self.layer3_dialog = Some(Layer3SettingsDialog::new(
                    self.level_properties.layer3,
                    bypass_gfx,
                ));
            }
        });
        self.show_level_header = open;
    }
}

fn score_sprite_preview(image: &egui::ColorImage) -> i32 {
    let [w, h] = image.resolution();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut opaque = 0i32;
    let mut distinct = std::collections::BTreeSet::new();
    let mut mask = vec![false; w * h];

    for y in 0..h {
        for x in 0..w {
            let px = image.pixels()[y * w + x];
            if px.a() == 0 {
                continue;
            }
            opaque += 1;
            mask[y * w + x] = true;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            distinct.insert((px.r(), px.g(), px.b()));
        }
    }

    if opaque == 0 {
        return -10_000;
    }

    let area = ((max_x - min_x + 1) * (max_y - min_y + 1)) as i32;
    let density = opaque * 100 / area.max(1);
    let color_bonus = (distinct.len().min(16) as i32) * 8;
    let largest_component = largest_opaque_component(&mask, w, h) as i32;
    let component_penalty = (opaque - largest_component).max(0) * 3;
    let fullness_penalty = if area > ((w * h) as i32 * 3 / 4) { area / 3 } else { 0 };
    opaque + density + color_bonus + largest_component * 2 - component_penalty - area / 8 - fullness_penalty
}

fn largest_opaque_component(mask: &[bool], w: usize, h: usize) -> usize {
    let mut seen = vec![false; mask.len()];
    let mut best = 0usize;
    let mut stack = Vec::new();

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if !mask[idx] || seen[idx] {
                continue;
            }

            seen[idx] = true;
            stack.push((x, y));
            let mut size = 0usize;

            while let Some((cx, cy)) = stack.pop() {
                size += 1;
                for (nx, ny) in [(cx.wrapping_sub(1), cy), (cx + 1, cy), (cx, cy.wrapping_sub(1)), (cx, cy + 1)] {
                    if nx >= w || ny >= h {
                        continue;
                    }
                    let nidx = ny * w + nx;
                    if !mask[nidx] || seen[nidx] {
                        continue;
                    }
                    seen[nidx] = true;
                    stack.push((nx, ny));
                }
            }

            best = best.max(size);
        }
    }

    best
}
