# Functions with no callers

Found 2026-09-16 by grepping every `pub fn` in the workspace and counting
references. A function appearing exactly once is only its definition.

591 `pub fn` declarations; **24 never referenced anywhere**.

These are left in place rather than deleted, deliberately. Rust does not warn
about `pub` items in a lib crate, so nothing here is flagged by the build - but
several look like API someone intended to keep, and removing 24 functions
across 12 files in one pass is a sweeping change to make on a guess.

Each is listed with its size so the trivial ones can be cut without much
thought and the substantive ones judged individually.

## Trivial helpers (2-4 lines each)

Likely safe to delete; these are accessors and thin wrappers.

| Function | File |
|---|---|
| `is_squished_tile` | `crates/smwe-rom/src/overworld/level_names.rs` |
| `n_pixels` | `crates/smwe-rom/src/graphics/gfx_file/mod.rs` |
| `parse_all` | `crates/smwe-rom/src/overworld/sprites.rs` |
| `rasterize_message_bytes` | `crates/smwe-rom/src/message_raster.rs` - 3-line wrapper over `rasterize_message`, which is used |
| `read_u32` | `crates/smwe-emu/src/rom.rs` |
| `resolve_addr` | `crates/smwe-rom/src/graphics/gfx_file/mod.rs` |
| `rom_size_in_kb` | `crates/smwe-rom/src/internal_header.rs` |
| `tiles_from_block` | `crates/smwe-rom/src/graphics/mod.rs` |
| `to_rgba` | `crates/smwe-rom/src/graphics/gfx_file/mod.rs` |
| `to_rgba_with_substitute_at` | `crates/smwe-rom/src/graphics/gfx_file/mod.rs` |
| `with_absolute` | `crates/smwe-rom/src/snes_utils/addr.rs` |
| `with_high` | `crates/smwe-rom/src/snes_utils/addr.rs` |
| `with_low` | `crates/smwe-rom/src/snes_utils/addr.rs` |
| `xy` | `crates/smwe-rom/src/objects/mod.rs` |

Note `n_pixels`, `to_rgba`, `to_rgba_with_substitute_at` and `resolve_addr` are
in `smwe-rom`, not `smwe-render` as an earlier draft of this file claimed. The
paths here were generated from the tree rather than recalled.

## Substantive - judge individually

| Function | File | Lines | Why it might be intentional |
|---|---|---|---|
| `trigger_irq` | `crates/wdc65816/src/lib.rs` | ~12 | Standard 65816 operation; an emulator without it is incomplete |
| `trigger_nmi` | `crates/wdc65816/src/lib.rs` | ~7 | Same |
| `new_with_mapper` | `crates/smwe-emu/src/rom.rs` | ~3 | Mapper selection |
| `set_mapper` | `crates/smwe-emu/src/rom.rs` | ~3 | Same |
| `sram_size_in_kb` | `crates/smwe-rom/src/internal_header.rs` | ~6 | Header field the editor does not currently read |
| `page_name` | `crates/smwe-rom/src/map16_file.rs` | ~9 | Map16 page naming |
| `highest_used_bg_page` | `crates/smwe-rom/src/map16_expanded.rs` | ~10 | Background page analysis |
| `read_oam_snapshot` | `crates/smwe-emu/src/emu.rs` | ~14 | OAM inspection |
| `summarize_enemy_name_stripe` | `crates/smwe-rom/src/title_credits.rs` | ~30 | Title screen analysis |
| `parse_from_ram` | `crates/smwe-rom/src/objects/mod.rs` | ~36 | Parses objects from a RAM buffer; checked, and this is **not** a duplicate of a used path - it is simply unused |

`new_with_mapper` and `set_mapper` are in `smwe-emu`, not `smwe-rom`.

## Substantive - judge individually

| Function | File | Lines | Why it might be intentional |
|---|---|---|---|
| `trigger_irq` | `wdc65816/src/lib.rs` | ~12 | Standard 65816 operation; an emulator without it is incomplete |
| `trigger_nmi` | `wdc65816/src/lib.rs` | ~7 | Same |
| `new_with_mapper` | `smwe-rom/src/snes_utils/rom.rs` | ~3 | Mapper selection |
| `set_mapper` | `smwe-rom/src/snes_utils/rom.rs` | ~3 | Same |
| `sram_size_in_kb` | `smwe-rom/src/internal_header.rs` | ~6 | Header field the editor does not currently read |
| `page_name` | `smwe-rom/src/level/map16_file.rs` | ~9 | Map16 page naming |
| `highest_used_bg_page` | `smwe-rom/src/map16_expanded.rs` | ~10 | Background page analysis |
| `read_oam_snapshot` | `smwe-emu/src/emu.rs` | ~14 | OAM inspection |
| `summarize_enemy_name_stripe` | `smwe-rom/src/title_credits.rs` | ~30 | Title screen analysis |
| `parse_from_ram` | `smwe-rom/src/objects/mod.rs` | ~36 | Parses objects from a RAM buffer; checked, and this is **not** a duplicate of a used path - it is simply unused |

## How to check

```
grep -rn "fn NAME" crates src --include=*.rs
```

If the only hit is the definition, it has no callers. `cargo check` will not
tell you: `pub` items in a library crate are assumed to be public API.

## Already removed

`SmwRom::save_to_file` was deleted in `22146ba`. It was unused **and** unsafe -
it wrote with `File::create` directly while the other eleven ROM-writing paths
go through `atomic_write_with_backup`. That combination is worth the difference
between deleting and reporting: dead code is untidy, but dead code that could
corrupt a user's ROM is a trap.
