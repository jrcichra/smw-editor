#![allow(clippy::identity_op)]

use std::sync::Arc;

use wdc65816::{Cpu, Mem};

use crate::rom::Rom;

#[derive(Debug, Clone)]
pub struct CheckedMem {
    pub cart: Arc<Rom>,
    pub wram: Vec<u8>,
    pub regs: Vec<u8>,
    pub vram: Vec<u8>,
    pub cgram: Vec<u8>,
    pub extram: Vec<u8>,
    pub error: Option<u32>,
    pub err_value: Option<u8>,
    pub last_store: Option<u32>,
}

impl CheckedMem {
    pub fn new(rom: Arc<Rom>) -> Self {
        Self {
            cart: rom,
            wram: Vec::from([0; 0x20000]),
            regs: Vec::from([0; 0x6000]),
            vram: Vec::from([0; 0x10000]),
            cgram: Vec::from([0; 0x200]),
            extram: Vec::from([0; 0x10000]),
            error: None,
            err_value: None,
            last_store: None,
        }
    }

    pub fn load_u8(&mut self, addr: u32) -> u8 {
        self.load(addr)
    }

    pub fn store_u8(&mut self, addr: u32, value: u8) {
        self.store(addr, value)
    }

    pub fn load_u16(&mut self, addr: u32) -> u16 {
        let l = self.load(addr);
        let h = self.load(addr + 1);
        u16::from_le_bytes([l, h])
    }

    pub fn load_u24(&mut self, addr: u32) -> u32 {
        let l = self.load(addr);
        let h = self.load(addr + 1);
        let b = self.load(addr + 2);
        u32::from_le_bytes([l, h, b, 0])
    }

    pub fn store_u16(&mut self, addr: u32, val: u16) {
        let val = val.to_le_bytes();
        self.store(addr, val[0]);
        self.store(addr + 1, val[1]);
    }

    pub fn store_u24(&mut self, addr: u32, val: u32) {
        let val = val.to_le_bytes();
        self.store(addr, val[0]);
        self.store(addr + 1, val[1]);
        self.store(addr + 2, val[2]);
    }

    pub fn process_dma_ch(&mut self, ch: u32) {
        let a = self.load_u24(0x4302 + ch);
        let size = self.load_u16(0x4305 + ch) as u32;
        let b = self.load(0x4301 + ch);
        let params = self.load(0x4300 + ch);
        if b == 0x18 {
            let dest = self.load_u16(0x2116) as u32;
            if params & 0x8 == 0 {
                for i in 0..size {
                    self.vram[(dest * 2 + i) as usize] = self.load(a + i);
                }
            }
            self.store_u16(0x2116, (dest + size) as u16);
        } else if b == 0x22 {
            let dest = self.load(0x2121) as u32;
            for i in 0..size {
                self.cgram[(dest * 2 + i) as usize] = self.load(a + i);
            }
            self.store_u16(0x2121, (dest + size) as u16);
        } else {
            log::debug!("DMA size {size:04X}: ${b:02X} ${a:06X}");
        }
    }

    pub fn process_dma(&mut self) {
        let dma = self.load(0x420B);
        if dma != 0 {
            for i in 0..8 {
                if dma & (1 << i) != 0 {
                    self.process_dma_ch(i * 0x10);
                }
            }
            self.store(0x420B, 0);
        }
    }

    pub fn map(&mut self, addr: u32, write: Option<u8>) -> u8 {
        let bank = addr >> 16;
        let mutable = if bank & 0xFE == 0x7E {
            &mut self.wram[(addr & 0x1FFFF) as usize]
        } else if bank == 0x60 {
            &mut self.extram[(addr & 0xFFFF) as usize]
        } else if addr & 0xFFFF < 0x2000 {
            &mut self.wram[(addr & 0x1FFF) as usize]
        } else if addr & 0xFFFF < 0x8000 {
            let ptr = (addr & 0x7FFF) as usize;
            if let Some(value) = write {
                if ptr == 0x2118 {
                    let a = self.load_u16(0x2116);
                    self.vram[(a as usize) * 2] = value;
                } else if ptr == 0x2119 {
                    let a = self.load_u16(0x2116);
                    self.vram[(a as usize) * 2 + 1] = value;
                    self.store_u16(0x2116, a + 1);
                } else if ptr == 0x2122 {
                    // CGRAM data port: writes alternate low/high byte of a color entry.
                    // $2121 (regs[0x0121]) holds the current word address; bit 0 of
                    // an internal latch (regs[0x0120]) tracks which byte we're writing.
                    let latch = self.regs[0x0120];
                    let word_addr = self.regs[0x0121] as usize;
                    let byte_offset = word_addr * 2 + latch as usize;
                    if byte_offset < self.cgram.len() {
                        self.cgram[byte_offset] = value;
                    }
                    if latch == 0 {
                        self.regs[0x0120] = 1;
                    } else {
                        self.regs[0x0120] = 0;
                        // Advance word address after writing the high byte.
                        let next = (word_addr + 1) as u8;
                        self.regs[0x0121] = next;
                    }
                } else if ptr == 0x2121 {
                    // Writing to CGRAM address register resets the latch.
                    self.regs[0x0120] = 0;
                }
            }
            &mut self.regs[ptr - 0x2000]
        } else if addr & 0xFFFF >= 0x8000 {
            if let Some(c) = self.cart.read(addr) {
                return c;
            } else {
                self.error = Some(addr);
                self.err_value.get_or_insert(0)
            }
        } else {
            self.error = Some(addr);
            self.err_value.get_or_insert(0)
        };
        if let Some(c) = write {
            *mutable = c;
        }
        *mutable
    }
}

impl Mem for CheckedMem {
    fn load(&mut self, addr: u32) -> u8 {
        self.map(addr, None)
    }

    fn store(&mut self, addr: u32, value: u8) {
        self.map(addr, Some(value));
        self.last_store = Some(addr);
    }
}

/// Hitting an illegal instruction while running these routines is an *expected*
/// outcome, not an error: the editor deliberately runs partial game routines
/// (sprite init, animation, level/overworld setup) that legitimately run off
/// into code we don't fully emulate. Log it at debug level, and collapse the
/// bursts of the same address that happen when many sprites fail at the same
/// spot, so it doesn't flood the log.
fn log_illegal_instruction(pbr: u8, pc: u16) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static LAST: AtomicU32 = AtomicU32::new(u32::MAX);
    let key = ((pbr as u32) << 16) | pc as u32;
    if LAST.swap(key, Ordering::Relaxed) != key {
        log::debug!("illegal instruction at {pbr:02X}:{pc:04X}");
    }
}

fn run_routines(cpu: &mut Cpu<CheckedMem>, routines: &[&str], cycle_limit: u64) -> u64 {
    cpu.emulation = false;
    cpu.ill = false;
    cpu.s = 0x1FF;
    cpu.pc = 0x2000;
    cpu.pbr = 0x00;
    cpu.dbr = 0x00;
    cpu.trace = false;

    // Resolve targets up front (panics on unknown symbol, as before).
    let mut addr = 0x2000u32;
    for symbol in routines {
        cpu.mem.store(addr, 0x22);
        cpu.mem.store_u24(addr + 1, cpu.mem.cart.resolve(symbol).unwrap_or_else(|| panic!("no symbol: {symbol}")));
        addr += 4;
    }
    let end = addr as u16;

    let mut cy = 0u64;
    loop {
        cy += cpu.dispatch() as u64;
        if cpu.ill {
            log_illegal_instruction(cpu.pbr, cpu.pc);
            break;
        }
        if cpu.pbr == 0 && cpu.pc == end {
            break;
        }
        if cy > cycle_limit {
            log::debug!("exceeded cycle limit");
            break;
        }
        cpu.mem.process_dma();
    }
    cy
}

/// Run a small instruction sequence on a scratch trampoline (same fake-memory
/// region the routine-list trampolines use) and stop when the end marker is
/// reached. Returns false if the CPU hit an illegal instruction or ran away.
///
/// NOTE: this mutates CPU registers and any WRAM the executed routine touches.
/// Callers that must not disturb live emulator state (the level editor reuses a
/// single persistent `Cpu` across frames for animation and sprites) should run
/// this on a `cpu.clone()`, never on the live CPU.
fn run_trampoline(cpu: &mut Cpu<CheckedMem>, code: &[u8]) -> bool {
    const BASE: u32 = 0x2F00;
    cpu.emulation = false;
    cpu.ill = false;
    cpu.s = 0x1FF;
    cpu.pbr = 0;
    cpu.dbr = 0;
    cpu.pc = BASE as u16;
    for (i, byte) in code.iter().enumerate() {
        cpu.mem.store(BASE + i as u32, *byte);
    }
    let end = BASE as u16 + code.len() as u16 - 1; // last byte must be the NOP end marker
    let mut steps = 0u32;
    loop {
        cpu.dispatch();
        steps += 1;
        if cpu.ill || steps > 100_000 {
            return false;
        }
        if cpu.pbr == 0 && cpu.pc == end {
            return true;
        }
    }
}

/// Lunar Magic's "get Map16 data address" routine, installed at $06F540 in
/// LM-saved ROMs (vanilla has empty $FF space there). Given a Map16 block
/// number*2 in 16-bit A, it returns the data address low word in A and the
/// bank in the high byte of $0B.
const LM_GET_MAP16_SNES: u32 = 0x06F540;

/// Resolve an extended (id >= 0x200) Map16 block to the SNES address of its
/// 8 tile-word bytes by running Lunar Magic's own resolver in the emulator.
/// Returns None when the ROM has no LM resolver (e.g. vanilla) or the result
/// is implausible; callers should fall back to their static path.
///
/// Side-effecting: run on a scratch `cpu.clone()`, not the live editor CPU.
pub fn lm_ext_map16_data_addr(cpu: &mut Cpu<CheckedMem>, block_id: u16) -> Option<u32> {
    // Guard: LM's routine starts with CMP #$xxxx (C9 ..); vanilla ROMs have
    // $FF filler here.
    if cpu.mem.cart.read(LM_GET_MAP16_SNES) != Some(0xC9) {
        return None;
    }
    let id2 = block_id.wrapping_mul(2).to_le_bytes();
    let target = LM_GET_MAP16_SNES.to_le_bytes();
    let code = [
        0xC2, 0x30, // REP #$30
        0xA9, id2[0], id2[1], // LDA #block_id*2
        0x22, target[0], target[1], target[2], // JSL LM resolver
        0xEA,      // NOP (end marker)
    ];
    if !run_trampoline(cpu, &code) {
        return None;
    }
    let addr = cpu.a as u32;
    let bank = (cpu.mem.load_u16(0x0B) >> 8) as u32;
    if bank == 0 || addr < 0x8000 {
        return None;
    }
    Some((bank << 16) | addr)
}

/// The SNES address where the vanilla level-load code loads the background
/// Map16 base (`LDA #Map16BGTiles` = `A9 00 91`, i.e. low word $9100) and then
/// stores the 24-bit pointer into $0A-$0C. Lunar Magic hijacks the instruction
/// right after the `LDA #$9100` (`STA`/etc.) with a `JSL <resolver> / NOP`, so
/// the JSL sits at +3. The resolver reads the per-level BG flag at $7FC00B and
/// leaves the relocated 24-bit BG Map16 data base in $0A-$0C.
const LM_BG_MAP16_LDA_SNES: u32 = 0x058DA1; // `A9 00 91`
const LM_BG_MAP16_HIJACK_SNES: u32 = LM_BG_MAP16_LDA_SNES + 3; // the hijacked JSL

/// Resolve the 24-bit base address of the background Map16 tile-definition
/// table for the currently loaded level (BG block data = base + id*8). For
/// LM-saved ROMs this runs LM's resolver (which reads the per-level BG flag
/// at $7FC00B set during level load, so call this only after
/// `decompress_sublevel`); for vanilla ROMs returns None and callers should
/// use `Map16BGTiles`.
///
/// Side-effecting: run on a scratch `cpu.clone()`, not the live editor CPU.
pub fn lm_bg_map16_base(cpu: &mut Cpu<CheckedMem>) -> Option<u32> {
    // Guard: the `LDA #$9100` must be present (both vanilla and LM have it) and
    // the following instruction must be a JSL (`22`) — LM's hijack. Vanilla has
    // a `STA`/`TAX`/etc. there instead, so it correctly returns None.
    if cpu.mem.cart.read(LM_BG_MAP16_LDA_SNES) != Some(0xA9)
        || cpu.mem.cart.read(LM_BG_MAP16_LDA_SNES + 1) != Some(0x00)
        || cpu.mem.cart.read(LM_BG_MAP16_LDA_SNES + 2) != Some(0x91)
        || cpu.mem.cart.read(LM_BG_MAP16_HIJACK_SNES) != Some(0x22)
    {
        return None;
    }
    let target = [
        cpu.mem.cart.read(LM_BG_MAP16_HIJACK_SNES + 1)?,
        cpu.mem.cart.read(LM_BG_MAP16_HIJACK_SNES + 2)?,
        cpu.mem.cart.read(LM_BG_MAP16_HIJACK_SNES + 3)?,
    ];
    // Reproduce the hijack context: A = vanilla base low ($9100), then the JSL.
    // The resolver writes the relocated 24-bit base into $0A-$0C.
    let code = [
        0xC2, 0x30, // REP #$30
        0xA9, 0x00, 0x91, // LDA #$9100
        0x22, target[0], target[1], target[2], // JSL LM BG resolver
        0xEA,      // NOP (end marker)
    ];
    if !run_trampoline(cpu, &code) {
        return None;
    }
    let base = cpu.mem.load_u24(0x0A) & 0xFFFFFF;
    let bank = base >> 16;
    if bank == 0 || (base & 0xFFFF) < 0x8000 {
        return None;
    }
    Some(base)
}

pub fn fetch_anim_frame(cpu: &mut Cpu<CheckedMem>) -> u64 {
    // CODE_00A5F9 is SMW's full animated-tile init loop: it cycles through all
    // 8 sub-frames so every animated VRAM slot (coins, ? blocks, turn blocks,
    // etc.) gets its correct graphics regardless of update interval.
    run_routines(cpu, &["CODE_00A5F9"], 20_000_000)
}

/// Advance the global SMW frame counter ($0014) by one tick and re-run the
/// animation routine so VRAM reflects the next animation frame.  Call this
/// once per desired animation tick, then re-upload VRAM to the renderer.
pub fn advance_anim_frame(cpu: &mut Cpu<CheckedMem>) {
    let counter = cpu.mem.load_u8(0x0014).wrapping_add(1);
    cpu.mem.store(0x0014, counter);
    fetch_anim_frame(cpu);
}

/// Replicates the overworld VBlank upload in `CODE_00A4E3` (`bank_00.asm`): the
/// 352-byte `GfxDecompOWAni` animated-tile buffer ($7E0AF6) is DMA'd to VRAM
/// word address $0750 every frame, so VRAM tiles 117-127 show the current
/// animation frame. The game reaches the buffer through the bank-$00 WRAM
/// mirror ($000AF6); the DMA register setup below matches the game's.
fn upload_ow_anim_tiles(cpu: &mut Cpu<CheckedMem>) {
    cpu.mem.store(0x2115, 0x80); // VRAM auto-increment: one word per write
    cpu.mem.store_u16(0x2116, 0x0750); // VRAM destination (word address)
    cpu.mem.store(0x4320, 0x01); // DMA mode: two-register write
    cpu.mem.store(0x4321, 0x18); // B-bus: VRAM data port $2118
    cpu.mem.store_u16(0x4322, 0x0AF6); // source address low word
    cpu.mem.store(0x4324, 0x00); // source bank $00 (WRAM mirror of $7E0AF6)
    cpu.mem.store_u16(0x4325, 0x0160); // 352 bytes
    cpu.mem.process_dma_ch(0x20); // DMA channel 2, like the game's MDMAEN=$04
}

/// Advance the overworld animated tiles by one visible frame, replicating
/// `OW_Tile_Animation` (`bank_04.asm`) in Rust. The real routine runs once per
/// game frame and only changes graphics when `TrueFrame` ($13) hits a multiple
/// of 8, so each visible step is 8 frames (133ms at 60fps). We bump $13 by 8
/// per call so every call produces the next visible frame, then replicate the
/// VBlank DMA that carries the buffer into VRAM tiles 117-127.
///
/// We transcribe rather than execute the ASM because the emulator's
/// `run_routines` trampoline cannot faithfully invoke these bank-$04
/// RTS-terminated routines (dbr/D/pbr invariants differ from the real
/// same-bank JSR call path).
pub fn advance_ow_anim_frame(cpu: &mut Cpu<CheckedMem>) -> u64 {
    let counter = cpu.mem.load_u8(0x0013).wrapping_add(8);
    cpu.mem.store(0x0013, counter);
    // OW_Tile_Animation only animates when TrueFrame & 7 == 0, which is always
    // true here since we bump by 8.
    ow_anim_tick_water(cpu);
    upload_ow_anim_tiles(cpu);
    // Cycle count is nominal; the transcription is not cycle-accurate.
    1000
}

/// Replicates the water bit-rotation in `OW_Tile_Animation` (bank_04.asm
/// `CODE_0480E8`): each of the 32 bytes in buffer[0x00..0x20] is rotated by 1
/// bit, left for even 8-byte groups and right for odd groups.
fn ow_anim_tick_water(cpu: &mut Cpu<CheckedMem>) {
    for x in (0..0x20u32).rev() {
        let addr = 0x7E0AF6 + x;
        let v = cpu.mem.load_u8(addr);
        let nv = if x & 8 == 0 {
            // ASL _0 / ROL buffer[X]: rotate left through original bit 7
            (v << 1) | (v >> 7)
        } else {
            // LSR _0 / ROR buffer[X]: rotate right through original bit 0
            (v >> 1) | (v << 7)
        };
        cpu.mem.store_u8(addr, nv);
    }
    // Waterfall tiles (buffer[0x40..0x60]): rotate left (ASM at $048103).
    for x in (0..0x20u32).rev() {
        let addr = 0x7E0AF6 + 0x40 + x;
        let v = cpu.mem.load_u8(addr);
        cpu.mem.store_u8(addr, (v << 1) | (v >> 7));
    }
}

/// Initialize the overworld animated-tile water buffer ($7E0AF6, 96 bytes)
/// from decompressed GFX14 data, replicating `CODE_048086` + `CODE_0480B9`
/// (bank_04.asm) in Rust. See `advance_ow_anim_frame` for why we transcribe.
fn init_ow_anim_water(cpu: &mut Cpu<CheckedMem>) {
    // DATA_048000: three 32-byte source chunks in bank $7E.
    const SRCS: [u32; 3] = [0x7EB480, 0x7EB498, 0x7EB4B0];
    for (i, src) in SRCS.iter().enumerate() {
        let dst = 0x7E0AF6 + (i as u32) * 0x20;
        // CODE_0480B9 first loop: 8 words.
        for j in 0..8u32 {
            let w = cpu.mem.load_u16(src + j * 2);
            cpu.mem.store_u16(dst + j * 2, w);
        }
        // CODE_0480B9 second loop: 8 bytes -> 8 words (low byte only).
        for j in 0..8u32 {
            let b = cpu.mem.load_u8(src + 16 + j);
            cpu.mem.store_u16(dst + 16 + j * 2, b as u16);
        }
    }
}

pub fn upload_sprite_tileset(cpu: &mut Cpu<CheckedMem>, sprite_tileset: u8) -> u64 {
    cpu.mem.store(0x192B, sprite_tileset);
    run_routines(cpu, &["UploadSpriteGFX"], 20_000_000)
}

/// Upload one vanilla GFX file to a VRAM word address using the game's own
/// `UploadGFXFile` routine (`bank_00.asm`).
///
/// This is bit-exact where a manual reimplementation would be fragile: the
/// routine expands 3bpp files to 4bpp VRAM with Nintendo's tile-dependent
/// bitplane-3 mask, takes the `FilterSomeRAM` path for files $08/$1E, skips
/// conversion for files $01/$17, and applies the post-Special-World koopa
/// palette swap. The Super GFX Bypass preview uses this for vanilla-file
/// slots so bypassed graphics match the real game (and Lunar Magic).
///
/// `vram_word_addr` is the SNES VRAM *word* address (byte address / 2):
/// 0x0000/0x0800/0x1000/0x1800 for FG1/FG2/FG3/BG1, 0x7800/0x7000/0x6800/0x6000
/// for SP1-SP4 — see `smwe_rom::exgfx::bypass_slot_vram_span`.
///
/// `UploadGFXFile` ends in `RTS` (not `RTL`), so this uses a `JSR`
/// trampoline rather than `run_routines`' JSL one. Entry state mirrors the
/// game's callers: 8-bit index registers (via a real `SEP #$30`, since
/// `Cpu.p` isn't public), Y = file number, `HW_VMADD` = target.
///
/// Clobbers: A/X/Y/P, direct page $00-$02/$0A/$0C, $1BB2-$1BC1
/// (`GfxBppConvertBuffer`), and the $7EAD00 decompression buffer — the same
/// scratch the game's own level load uses.
pub fn upload_gfx_file_to_vram(cpu: &mut Cpu<CheckedMem>, file: u8, vram_word_addr: u16) -> u64 {
    cpu.emulation = false;
    cpu.ill = false;
    cpu.s = 0x1FF;
    cpu.pbr = 0x00;
    cpu.dbr = 0x00;
    cpu.d = 0x0000;
    cpu.trace = false;

    cpu.y = u16::from(file);
    cpu.mem.store(0x2116, (vram_word_addr & 0xFF) as u8); // HW_VMADD
    cpu.mem.store(0x2117, (vram_word_addr >> 8) as u8);

    let target = cpu.mem.cart.resolve("UploadGFXFile").expect("no symbol: UploadGFXFile");
    assert!(target >> 16 == 0, "UploadGFXFile must live in bank 0 for the JSR trampoline");
    // $2000: SEP #$30 | JSR UploadGFXFile | (end marker at $2005)
    cpu.mem.store(0x2000, 0xE2); // SEP
    cpu.mem.store(0x2001, 0x30);
    cpu.mem.store(0x2002, 0x20); // JSR
    cpu.mem.store_u16(0x2003, (target & 0xFFFF) as u16);
    cpu.mem.store(0x2005, 0xEA); // NOP (never executed; end marker)
    cpu.pc = 0x2000;

    let end = 0x2005u16;
    let mut cy = 0u64;
    loop {
        cy += cpu.dispatch() as u64;
        if cpu.ill {
            log_illegal_instruction(cpu.pbr, cpu.pc);
            break;
        }
        if cpu.pbr == 0 && cpu.pc == end {
            break;
        }
        if cy > 20_000_000 {
            log::debug!("upload_gfx_file_to_vram exceeded cycle limit");
            break;
        }
        cpu.mem.process_dma();
    }
    cy
}

/// Lunar Magic v3.00 "Insert all GFX and ExGFX then reload" support: force
/// the game to re-upload every level graphics slot through its own routines.
///
/// The game normally skips any slot whose file number already matches the
/// `SpriteGFXFile` ($0101-$0104) / `BackgroundGFXFile` ($0105-$0108) caches
/// ("don't upload when it's not needed"); clearing both caches makes every
/// slot re-upload, exactly as on a fresh level load (where WRAM starts
/// zeroed). `CODE_00A993` re-uploads files $28-$2B to VRAM $4000 (plus file
/// $00 to $6000, which the sprite slots then overwrite), and
/// `UploadSpriteGFX` re-uploads the level's FG1-3/BG1 + SP1-4 slots from the
/// tilesets in WRAM. Mirrors `special_world::refresh_sprite_gfx`'s guard
/// against the decompression-buffer overrun into the BG tilemap ($7EB900).
/// Callers re-apply the Super GFX Bypass overrides and `fetch_anim_frame`
/// afterwards, like `decompress_sublevel`'s tail.
pub fn reload_level_graphics(cpu: &mut Cpu<CheckedMem>) {
    for i in 0..8u32 {
        cpu.mem.store_u8(0x0101 + i, 0);
    }
    let snapshot: Vec<u8> = (0x7EB900..0x7EC100).map(|a| cpu.mem.load_u8(a)).collect();
    run_routines(cpu, &["CODE_00A993", "UploadSpriteGFX"], 20_000_000);
    for (i, byte) in snapshot.into_iter().enumerate() {
        cpu.mem.store_u8(0x7EB900 + i as u32, byte);
    }
}

/// Lunar Magic v3.00 "Insert all GFX and ExGFX then reload" support for the
/// overworld editor: force the game to re-upload the overworld's graphics
/// slots. The overworld's 8 slots (4 FG/BG from its object tileset + 4 sprite
/// files, all handled inside `UploadSpriteGFX`) are re-uploaded with the
/// skip caches cleared, exactly as on a fresh `load_overworld`. Verified:
/// re-running on an overworld CPU reproduces VRAM byte-exactly and leaves
/// WRAM untouched, so unsaved overworld edits are never disturbed.
pub fn reload_overworld_graphics(cpu: &mut Cpu<CheckedMem>) {
    for i in 0..8u32 {
        cpu.mem.store_u8(0x0101 + i, 0);
    }
    run_routines(cpu, &["UploadSpriteGFX"], 20_000_000);
}

fn clear_sprite_preview_state(cpu: &mut Cpu<CheckedMem>) {
    const SLOT_COUNT: u32 = 12;
    const SPRITE_TABLE_BASES: &[u32] = &[
        0x009E, 0x00AA, 0x00B6, 0x00C2, 0x00D8, 0x00E4, 0x14C8, 0x14D4, 0x14E0, 0x14EC, 0x14F8, 0x1504, 0x1510, 0x151C,
        0x1528, 0x1534, 0x1540, 0x154C, 0x1558, 0x1564, 0x1570, 0x157C, 0x1588, 0x1594, 0x15A0, 0x15AC, 0x15B8, 0x15C4,
        0x15D0, 0x15DC, 0x15EA, 0x15F6, 0x1602, 0x160E, 0x161A, 0x1626, 0x1632, 0x163E, 0x164A, 0x1656, 0x1662, 0x166E,
        0x167A, 0x1686, 0x187B,
    ];

    for &base in SPRITE_TABLE_BASES {
        for slot in 0..SLOT_COUNT {
            cpu.mem.store(base + slot, 0);
        }
    }
}

pub fn exec_sprite_id(cpu: &mut Cpu<CheckedMem>, id: u8) -> u64 {
    clear_sprite_preview_state(cpu);
    cpu.mem.store(0x9E, id);
    cpu.mem.store(0x1A, 0x00);
    cpu.mem.store(0x1C, 0x00);
    cpu.mem.store(0xD8, 0x80);
    cpu.mem.store(0xE4, 0x80);
    cpu.mem.store(0x14D4, 0x00);
    cpu.mem.store(0x14E0, 0x00);
    // Start in "initialization" status and explicitly run the sprite's init
    // routine before stepping the normal main routine. This matches the real
    // game flow more closely than forcing status 0x08 up front.
    cpu.mem.store(0x14C8, 0x01);
    cpu.y = 0;
    cpu.x = 0;
    clear_sprite_oam(cpu);
    run_routines(cpu, &["InitSpriteTables", "CallSpriteInit", "CODE_01808C"], 10_000_000)
}

pub fn exec_sprites(cpu: &mut Cpu<CheckedMem>) -> u64 {
    run_routines(cpu, &["CODE_01808C"], 20_000_000)
}

/// One OAM tile emitted by a sprite, expressed as a pixel offset from the
/// spawn anchor (x = 0xD0, y = 0x80 as set by exec_sprite_id).
#[derive(Debug, Clone)]
pub struct SpriteOamTile {
    pub dx: i32,
    pub dy: i32,
    pub tile_word: u16,
    pub is_16x16: bool,
}

/// Run exec_sprite_id for the given ID, then tick extra frames so that sprites
/// whose draw routine fires on frame 2+ (e.g. Dragon Coin 0xA6) still produce
/// OAM. Collect ALL OAM tiles with non-zero tile words AND non-blank VRAM,
/// expressed as signed offsets from the spawn anchor (x=0x80, y=0x80).
/// Returns an empty Vec if the sprite writes no OAM.
pub fn sprite_oam_tiles(cpu: &mut Cpu<CheckedMem>, id: u8) -> Vec<SpriteOamTile> {
    const ANCHOR_X: i32 = 0x80;
    const ANCHOR_Y: i32 = 0x80;

    exec_sprite_id(cpu, id);
    let mut best_tiles = collect_sprite_oam_tiles(cpu, ANCHOR_X, ANCHOR_Y);
    // Sample a few additional clean frames and keep the strongest frame.
    for _ in 0..4 {
        clear_sprite_oam(cpu);
        exec_sprites(cpu);
        let frame_tiles = collect_sprite_oam_tiles(cpu, ANCHOR_X, ANCHOR_Y);
        if score_sprite_frame(&frame_tiles) > score_sprite_frame(&best_tiles) {
            best_tiles = frame_tiles;
        }
    }
    best_tiles
}

fn collect_sprite_oam_tiles(cpu: &mut Cpu<CheckedMem>, anchor_x: i32, anchor_y: i32) -> Vec<SpriteOamTile> {
    let mut tiles = Vec::new();
    for slot in 0..64u32 {
        let raw_x = cpu.mem.load_u8(0x300 + slot * 4) as i32;
        let raw_y = cpu.mem.load_u8(0x301 + slot * 4) as i32;
        let tile = cpu.mem.load_u16(0x302 + slot * 4);
        let size = cpu.mem.load_u8(0x460 + slot);
        if raw_y >= 0xE0 || tile == 0 {
            continue;
        }

        let has_gfx = if (size & 0x02) != 0 {
            let base = ((tile & 0x01FF) as usize) + 0x600;
            [base, base + 1, base + 16, base + 17]
                .into_iter()
                .any(|tile_idx| tile_has_nonzero_gfx(&cpu.mem.vram, tile_idx))
        } else {
            let tile_idx = ((tile & 0x01FF) as usize) + 0x600;
            tile_has_nonzero_gfx(&cpu.mem.vram, tile_idx)
        };
        if !has_gfx {
            continue;
        }

        tiles.push(SpriteOamTile {
            dx: raw_x - anchor_x,
            dy: raw_y - anchor_y,
            tile_word: tile,
            is_16x16: (size & 0x02) != 0,
        });
    }
    tiles
}

fn score_sprite_frame(tiles: &[SpriteOamTile]) -> i32 {
    let mut score = 0;
    for tile in tiles {
        score += if tile.is_16x16 { 4 } else { 1 };
    }
    score
}

fn tile_has_nonzero_gfx(vram: &[u8], tile_idx: usize) -> bool {
    let off = tile_idx * 32;
    off + 32 <= vram.len() && vram[off..off + 32].iter().any(|&b| b != 0)
}

fn clear_sprite_oam(cpu: &mut Cpu<CheckedMem>) {
    for slot in 0..64u32 {
        cpu.mem.store(0x300 + slot * 4, 0);
        cpu.mem.store(0x301 + slot * 4, 0xF0);
        cpu.mem.store(0x302 + slot * 4, 0);
        cpu.mem.store(0x303 + slot * 4, 0);
        cpu.mem.store(0x460 + slot, 0);
    }
}

/// A single OAM entry as written by the SNES sprite engine.
/// X and Y are raw screen-space pixel positions as the game set them
/// (scroll-relative: sprite at screen pos x=0xD0 when camera is at x=0).
#[derive(Debug, Clone)]
pub struct RawOamEntry {
    pub x: u8,
    pub y: u8,
    pub tile_word: u16, // [attr_byte][tile_byte] little-endian u16
    pub is_16x16: bool,
}

/// Read all non-offscreen OAM entries after sprite execution.
/// The game writes sprite OAM to $0300-$03FF (x, y, tile, attr × 64 slots)
/// and size flags to $0460-$049F (one byte per slot, bit 1 = 16×16).
pub fn read_oam_snapshot(cpu: &mut Cpu<CheckedMem>) -> Vec<RawOamEntry> {
    let mut entries = Vec::new();
    for slot in 0..64u32 {
        let x = cpu.mem.load_u8(0x300 + slot * 4);
        let y = cpu.mem.load_u8(0x301 + slot * 4);
        let tile = cpu.mem.load_u16(0x302 + slot * 4);
        let size = cpu.mem.load_u8(0x460 + slot);
        if y >= 0xE0 || tile == 0 {
            continue;
        }
        entries.push(RawOamEntry { x, y, tile_word: tile, is_16x16: (size & 0x02) != 0 });
    }
    entries
}

/// Run the real title-screen palette setup (`CODE_00ADA6` + `CODE_00922F`).
///
/// `CODE_00ADA6` (SMWDisX bank_00.asm) copies `TitleScreenColors` over the
/// upper half of CGRAM palettes 0 and 1 inside `MainPalette`; `CODE_00922F`
/// then uploads `MainPalette` to CGRAM. The real game runs both in
/// `GM04PrepTitleScreen` right after loading the title screen level, so call
/// this after [`decompress_sublevel`] with the title screen level (0xEB) to
/// reproduce the title screen's exact CGRAM state.
pub fn load_title_screen_palette(cpu: &mut Cpu<CheckedMem>) -> u64 {
    run_routines(cpu, &["CODE_00ADA6", "CODE_00922F"], 10_000_000)
}

pub fn decompress_sublevel(cpu: &mut Cpu<CheckedMem>, id: u16) -> u64 {
    let now = std::time::Instant::now();
    cpu.emulation = false;
    cpu.mem.store(0x1F11, (id >> 8) as _);
    cpu.mem.store(0x141A, 1);
    cpu.mem.store_u16(0x10B, id);
    cpu.ill = false;
    cpu.s = 0x1FF;
    cpu.pc = 0x2000;
    cpu.pbr = 0x00;
    cpu.dbr = 0x00;
    cpu.trace = false;

    let routines = [
        "CODE_00A993",
        "CODE_00B888",
        "CODE_05D796",
        "CODE_05801E",
        "UploadSpriteGFX",
        "LoadPalette",
        "CODE_00922F",
        "InitSpriteTables",
        // Upload the dynamic palette table to CGRAM - this commits any palette
        // entries (e.g. Dragon Coin gold oval) that LoadPalette queued into
        // DynPaletteTable but didn't write to CGRAM directly.
        "CODE_00A488",
    ];
    let mut addr = 0x2000u32;
    for i in routines {
        cpu.mem.store(addr, 0x22);
        cpu.mem.store_u24(addr + 1, cpu.mem.cart.resolve(i).unwrap_or_else(|| panic!("no symbol: {}", i)));
        addr += 4;
    }
    let end = addr as u16;
    let mut cy = 0u64;
    let mut bg_tilemap_snapshot: Option<Vec<u8>> = None;
    loop {
        cy += cpu.dispatch() as u64;
        if cpu.ill {
            log_illegal_instruction(cpu.pbr, cpu.pc);
            break;
        }
        if cpu.pc == 0xD8B7 && cpu.pbr == 0x05 {
            cpu.mem.store_u16(0xE, id);
        }
        // The background-image tilemap ($7EB900 lo / $7EBD00 hi) is final once
        // CODE_05801E (level data load) returns, i.e. when execution reaches the
        // next trampoline entry at $2010. The real game converts it to a VRAM
        // tilemap (CODE_05809E) before UploadSpriteGFX runs, whose GFX
        // decompression overruns the $7EAD00 buffer into $7EB900+ on ROMs with
        // Lunar-Magic-sized GFX files (harmless on hardware, fatal for us since
        // the editor renders the BG from this WRAM). Snapshot it here and
        // restore it after the remaining routines have run.
        if cpu.pbr == 0 && cpu.pc == 0x2010 && bg_tilemap_snapshot.is_none() {
            bg_tilemap_snapshot = Some((0x7EB900..0x7EC100).map(|a| cpu.mem.load_u8(a)).collect());
        }
        if cpu.pbr == 0 && cpu.pc == end {
            break;
        }
        cpu.mem.process_dma();
    }
    if let Some(snapshot) = bg_tilemap_snapshot {
        for (i, byte) in snapshot.into_iter().enumerate() {
            cpu.mem.store(0x7EB900 + i as u32, byte);
        }
    }
    // Fix dragon coin palette: copy gold colors from row 10 colors 0-7 to 8-15
    // Dragon coin tiles use color indices 9, 12, 13 which are in the upper half
    let row_10_base = 0xA0 * 2;
    for c in 0..8usize {
        let src = row_10_base + c * 2;
        let dst = row_10_base + (c + 8) * 2;
        cpu.mem.cgram[dst] = cpu.mem.cgram[src];
        cpu.mem.cgram[dst + 1] = cpu.mem.cgram[src + 1];
    }
    log::debug!("decompress_sublevel took {}µs", now.elapsed().as_micros());
    cy
}

/// "Special World Passed" view (Lunar Magic v1.10 parity).
///
/// When the player beats Special World, the game records it as bit 7 of two
/// bytes in the `OWLevelTileSettings` scratch area (SMWDisX `rammap.asm`,
/// base `0x1EA2`; the bits are set by the overworld event code in
/// `bank_04.asm` when the Special World event activates):
/// - `OWLevelTileSettings+$48` (`0x1EEA`): `CODE_00AD25` (overworld palette
///   load, `bank_00.asm`) then loads `OWSpecialColors` — the autumn overworld
///   palettes — instead of `OverworldColors`.
/// - `OWLevelTileSettings+$49` (`0x1EEB`): `UploadGFXFile` (`bank_00.asm`)
///   uploads GFX `$31` (the post-special-world koopa graphics) in place of
///   GFX `$01`; sprite load/init (`CODE_02A95B`, `bank_02.asm`) swaps koopa
///   shell sprite numbers and sprite draw code (`bank_01.asm`) applies the
///   koopa color swap.
///
/// The editor's level/overworld init paths run exactly these game routines,
/// so setting both bits beforehand reproduces precisely what the game shows
/// after Special World is beaten. The view is preview-only: nothing is ever
/// written to the ROM.
pub mod special_world {
    use super::{run_routines, CheckedMem, Cpu};

    /// WRAM address of `OWLevelTileSettings` (SMWDisX `rammap.asm`).
    pub const OW_LEVEL_TILE_SETTINGS: u32 = 0x1EA2;
    /// `OWLevelTileSettings+$48`: bit 7 = Special World beaten (checked by
    /// `CODE_00AD25` for the overworld palettes).
    pub const FLAG_OW_COLORS: u32 = OW_LEVEL_TILE_SETTINGS + 0x48;
    /// `OWLevelTileSettings+$49`: bit 7 = Special World beaten (checked by
    /// `UploadGFXFile` and the sprite init/draw code for the koopa swap).
    pub const FLAG_GFX_SWAP: u32 = OW_LEVEL_TILE_SETTINGS + 0x49;

    /// Set or clear the game's "Special World beaten" bits in WRAM.
    ///
    /// Call before the game's init routines run (`decompress_sublevel`,
    /// `load_overworld`); the routines then produce the post-Special-World
    /// graphics and palettes exactly as the game does. All other bits in
    /// both bytes are preserved.
    pub fn set_special_world_passed(cpu: &mut Cpu<CheckedMem>, passed: bool) {
        for addr in [FLAG_OW_COLORS, FLAG_GFX_SWAP] {
            let v = cpu.mem.load_u8(addr);
            cpu.mem.store_u8(addr, if passed { v | 0x80 } else { v & !0x80 });
        }
    }

    /// Re-run the game's sprite-GFX upload (`UploadSpriteGFX`, which calls
    /// `UploadGFXFile` and honors `FLAG_GFX_SWAP`) on an already-initialized
    /// CPU.
    ///
    /// This is the surgical refresh for the "Special World Passed" view
    /// toggle in the level editor: of everything the flag affects at level
    /// scope, only the sprite-GFX VRAM region changes (CGRAM, the block map,
    /// and all edit state are untouched), so toggling the view never
    /// disturbs unsaved edits. Mirrors `decompress_sublevel`'s guard against
    /// `UploadSpriteGFX`'s decompression-buffer overrun into the BG tilemap
    /// (`$7EB900`).
    pub fn refresh_sprite_gfx(cpu: &mut Cpu<CheckedMem>) {
        // UploadSpriteGFX skips any slot whose file number already matches
        // SpriteGFXFile ($0101-$0104, "don't upload when it's not needed").
        // Clear it so every slot re-uploads through UploadGFXFile, exactly
        // as on a fresh level load (where WRAM starts zeroed).
        for i in 0..4u32 {
            cpu.mem.store_u8(0x0101 + i, 0);
        }
        let snapshot: Vec<u8> = (0x7EB900..0x7EC100).map(|a| cpu.mem.load_u8(a)).collect();
        run_routines(cpu, &["UploadSpriteGFX"], 20_000_000);
        for (i, byte) in snapshot.into_iter().enumerate() {
            cpu.mem.store_u8(0x7EB900 + i as u32, byte);
        }
    }

    /// Re-run the overworld routines affected by the flag (`UploadSpriteGFX`
    /// for the koopa graphics, `CODE_00AD25` to rebuild the palette buffer,
    /// `CODE_00922F` to DMA it to CGRAM) on an already-initialized CPU.
    ///
    /// Surgical refresh for the world-editor toggle: only VRAM's sprite-GFX
    /// region and CGRAM change, so the overworld tilemap, event preview, and
    /// unsaved edits are untouched. `SpriteGFXFile` is cleared first for the
    /// same "don't upload when it's not needed" reason as
    /// [`refresh_sprite_gfx`].
    pub fn refresh_overworld_special_world(cpu: &mut Cpu<CheckedMem>) {
        for i in 0..4u32 {
            cpu.mem.store_u8(0x0101 + i, 0);
        }
        run_routines(cpu, &["UploadSpriteGFX", "CODE_00AD25", "CODE_00922F"], 20_000_000);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn test_cpu() -> Cpu<CheckedMem> {
            let rom = crate::rom::Rom::new(vec![0u8; 0x8000]);
            Cpu::new(CheckedMem::new(std::sync::Arc::new(rom)))
        }

        #[test]
        fn set_and_clear_preserves_other_bits() {
            let mut cpu = test_cpu();
            cpu.mem.store_u8(FLAG_OW_COLORS, 0x07);
            cpu.mem.store_u8(FLAG_GFX_SWAP, 0x42);
            set_special_world_passed(&mut cpu, true);
            assert_eq!(cpu.mem.load_u8(FLAG_OW_COLORS), 0x87);
            assert_eq!(cpu.mem.load_u8(FLAG_GFX_SWAP), 0xC2);
            set_special_world_passed(&mut cpu, false);
            assert_eq!(cpu.mem.load_u8(FLAG_OW_COLORS), 0x07);
            assert_eq!(cpu.mem.load_u8(FLAG_GFX_SWAP), 0x42);
        }

        #[test]
        fn flag_addresses_match_disassembly() {
            // OWLevelTileSettings = 0x1EA2 per SMWDisX rammap.asm and
            // symbols/SMW_U.sym; the game checks +$48 (bank_00.asm:5739) and
            // +$49 (bank_00.asm:5405).
            assert_eq!(OW_LEVEL_TILE_SETTINGS, 0x1EA2);
            assert_eq!(FLAG_OW_COLORS, 0x1EEA);
            assert_eq!(FLAG_GFX_SWAP, 0x1EEB);
        }

        fn real_rom_cpu() -> Option<Cpu<CheckedMem>> {
            let rom_path = std::env::var("ROM_PATH").ok()?;
            let raw = std::fs::read(&rom_path).ok()?;
            let bytes = if raw.len() % 0x400 == 0x200 { raw[0x200..].to_vec() } else { raw };
            let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
            let sym = std::fs::read_to_string(root.join("symbols/SMW_U.sym")).ok()?;
            let mut rom = crate::rom::Rom::new(bytes);
            rom.load_symbols(&sym);
            Some(Cpu::new(CheckedMem::new(std::sync::Arc::new(rom))))
        }

        /// The flag changes what the real game init produces: GFX $31 is
        /// uploaded instead of GFX $01 (VRAM sprite tiles differ) and the
        /// overworld gets the OWSpecialColors palettes (CGRAM differs).
        /// Requires ROM_PATH. Ignored in normal runs.
        #[test]
        #[ignore]
        fn flag_changes_real_init_output() {
            let mut plain = real_rom_cpu().expect("ROM_PATH must be set");
            super::super::decompress_sublevel(&mut plain, 0x105);
            let mut passed = real_rom_cpu().expect("ROM_PATH must be set");
            set_special_world_passed(&mut passed, true);
            super::super::decompress_sublevel(&mut passed, 0x105);
            let vram_diff = plain.mem.vram.iter().zip(passed.mem.vram.iter()).filter(|(a, b)| a != b).count();
            assert!(vram_diff > 0, "expected VRAM to differ with the flag set");

            let mut ow_plain = real_rom_cpu().expect("ROM_PATH must be set");
            super::super::load_overworld(&mut ow_plain, 0);
            let mut ow_passed = real_rom_cpu().expect("ROM_PATH must be set");
            set_special_world_passed(&mut ow_passed, true);
            super::super::load_overworld(&mut ow_passed, 0);
            let cgram_diff = ow_plain.mem.cgram.iter().zip(ow_passed.mem.cgram.iter()).filter(|(a, b)| a != b).count();
            assert!(cgram_diff > 0, "expected overworld CGRAM to differ with the flag set");
        }
    }
}

/// Snapshot of emulator state after [`render_message`] ran the real message
/// routine: the raw dynamic-stripe-image bytes the game appends to its WRAM
/// stripe buffer. See [`render_message`] for the command format.
#[derive(Debug, Clone)]
pub struct MessageStripe {
    /// Raw stripe commands appended to `DynamicStripeImage` ($7F837D): 8 rows
    /// × [VRAM-dest word (big-endian), flags/length word (big-endian), 18
    /// tile words (little-endian `$39TT`)]. The game's $FF sentinel is written
    /// after these bytes and is NOT included here. See `LoadStripeImage` in
    /// SMWDisX bank_00.asm: the header words are stored high-byte-first.
    pub stripe: Vec<u8>,
    /// CPU cycles executed.
    pub cycles: u64,
}

/// One parsed dynamic-stripe-image command from a [`MessageStripe`].
#[derive(Debug, Clone)]
pub struct StripeCommand {
    /// VRAM destination word (big-endian in the stripe).
    pub vram_dest: u16,
    /// Flags/length word (big-endian in the stripe).
    pub flags_len: u16,
    /// Tile words, each little-endian `$39TT` (tile index `$100 | TT`,
    /// palette 6, priority 1).
    pub tiles: Vec<u16>,
}

/// Parse the raw stripe bytes from [`render_message`] into commands.
///
/// The header words (VRAM dest, flags/length) are big-endian (high byte
/// first), matching `LoadStripeImage` in SMWDisX bank_00.asm. The tile words
/// themselves are little-endian (`$39TT`: low tile byte, high `$39`).
/// The flags/length word holds `(byte_count - 1)` in bits 0-13 (bit 14 = RLE,
/// bit 15 = direction). Returns an error (not a panic) on truncated input.
pub fn parse_stripe_commands(stripe: &[u8]) -> Result<Vec<StripeCommand>, String> {
    let mut cmds = Vec::new();
    let mut i = 0usize;
    while i < stripe.len() {
        if stripe.len() - i < 4 {
            return Err(format!("truncated stripe header at offset {i:#06X}"));
        }
        let vram_dest = u16::from_be_bytes([stripe[i], stripe[i + 1]]);
        let flags_len = u16::from_be_bytes([stripe[i + 2], stripe[i + 3]]);
        // Bits 0-13: (payload byte count - 1). Bit 14: RLE. Bit 15: direction.
        let nbytes = ((flags_len & 0x3FFF) + 1) as usize;
        if flags_len & 0x4000 != 0 {
            return Err(format!("RLE stripe commands not supported (offset {i:#06X})"));
        }
        if nbytes % 2 != 0 {
            return Err(format!("odd stripe payload byte count {nbytes} at offset {i:#06X}"));
        }
        let payload_start = i + 4;
        let payload_end = payload_start + nbytes;
        if payload_end > stripe.len() {
            return Err(format!("truncated stripe payload at offset {i:#06X}"));
        }
        let tiles =
            stripe[payload_start..payload_end].chunks_exact(2).map(|w| u16::from_le_bytes([w[0], w[1]])).collect();
        cmds.push(StripeCommand { vram_dest, flags_len, tiles });
        i = payload_end;
    }
    Ok(cmds)
}

/// Render a message box through the REAL game routine (`CODE_05B1BC`).
///
/// What the routine actually does — verified in SMWDisX `bank_05.asm`
/// (`CODE_05B1BC`, `CODE_05B208`), not guessed:
/// - It does NOT upload font tile graphics to VRAM. It appends 8 rows of
///   tilemap data (18 tiles each) to the WRAM dynamic-stripe-image buffer
///   (`DynamicStripeImage` at $7F837D; write offset at `DynStripeImgSize`
///   $7F837B, from `rammap.asm`).
/// - Each tile word is `$39TT`, where TT is the message byte with bit 7
///   stripped (`AND #$7F`): tiles $100-$17F, palette 6, priority 1, no flip.
///   The font graphics must already be in VRAM (the game's normal GFX upload;
///   the routine never touches VRAM itself).
/// - Each row is one stripe command — `[VRAM-dest word][flags/length word][18
///   tile words]` — terminated by a $FF sentinel byte. The NMI uploader
///   (`LoadStripeImage`, bank_00.asm) later DMAs each command's payload to its
///   VRAM address: flags/length word bit 15 = vertical, bit 14 = RLE, low 14
///   bits = payload length in bytes minus 1.
/// - The routine falls through into the message-box window/HDMA setup
///   (`CODE_05B250`) and returns via RTL; it also writes WRAM-only state
///   (Layer 3 scroll/pos, WindowTable, MessageBoxTimer). For message types
///   0-3 (switch palaces) it JSRs to `CODE_05B2EB`, which writes OAM tiles —
///   also not VRAM.
///
/// `msg_type` is the 0-24 message-type index into `DATA_05A5A7` (the 25-entry
/// pointer table), matching `LDA.W DATA_05A5A7,X` in `CODE_05B1BC` — use
/// `smwe_rom::message_boxes::pointer_slot_for_message` to convert a message
/// number (0-21).
///
/// Setup: `DynStripeImgSize` is zeroed before the call. That matches hardware
/// state when a message triggers in-game: the game zeroes it at level init
/// (bank_00.asm, "Initialize the stripe image and palette upload tables") and
/// the NMI uploader resets it after every upload, so a message always starts
/// appending at offset 0.
///
/// VERIFIED WITH REAL ROM (2026-09-10): runs `CODE_05B1BC` via JSL trampoline,
/// produces 8 stripe commands (8 rows × 18 tile words) in WRAM. DBR must be
/// 0x05 for the routine's `LDA.W MessageBoxes,Y` to read bank 0x05 data.
/// The font graphics are GFX2A ("Message Box Letters", SNES $0BCB7B, 2bpp);
/// rasterize tiles $100-$17F with those graphics and palette 6 to preview.
pub fn render_message(cpu: &mut Cpu<CheckedMem>, msg_type: u8) -> MessageStripe {
    // WRAM stripe-buffer addresses from SMWDisX rammap.asm.
    const DYN_STRIPE_IMG_SIZE: u32 = 0x7F837B;
    const DYNAMIC_STRIPE_IMAGE: u32 = 0x7F837D;

    cpu.emulation = false;
    cpu.ill = false;
    cpu.s = 0x1FF;
    cpu.pc = 0x2000;
    cpu.pbr = 0x00;
    // CODE_05B1BC uses 16-bit absolute addressing (LDA.W MessageBoxes,Y,
    // LDA.W DATA_05A5A7,X) for bank 0x05 data, so DBR must be 0x05.
    // Verified against real ROM 2026-09-10: DBR=0x00 reads zeros.
    cpu.dbr = 0x05;
    cpu.trace = false;
    cpu.x = msg_type as u16;

    cpu.mem.store_u16(DYN_STRIPE_IMG_SIZE, 0);

    cpu.mem.store(0x2000, 0x22); // JSL
    cpu.mem.store_u24(0x2001, cpu.mem.cart.resolve("CODE_05B1BC").unwrap_or_else(|| panic!("no symbol: CODE_05B1BC")));
    let end = 0x2004u16;

    let mut cy = 0u64;
    loop {
        cy += cpu.dispatch() as u64;
        if cpu.ill {
            log_illegal_instruction(cpu.pbr, cpu.pc);
            break;
        }
        if cpu.pbr == 0 && cpu.pc == end {
            break;
        }
        cpu.mem.process_dma();
    }

    let len = cpu.mem.load_u16(DYN_STRIPE_IMG_SIZE) as usize;
    let stripe = (0..len).map(|i| cpu.mem.load_u8(DYNAMIC_STRIPE_IMAGE + i as u32)).collect::<Vec<_>>();
    MessageStripe { stripe, cycles: cy }
}

pub fn decompress_extram(cpu: &mut Cpu<CheckedMem>, id: u16) -> u64 {
    let now = std::time::Instant::now();
    cpu.emulation = false;
    cpu.mem.store(0x1F11, (id >> 8) as _);
    cpu.mem.store(0x141A, 1);
    cpu.ill = false;
    cpu.s = 0x1FF;
    cpu.pc = 0x2000;
    cpu.pbr = 0x00;
    cpu.dbr = 0x00;
    cpu.trace = false;

    let routines =
        ["CODE_00A993", "CODE_00B888", "CODE_05D796", "CODE_05801E", "UploadSpriteGFX", "LoadPalette", "CODE_00922F"];
    let mut addr = 0x2000u32;
    for i in routines {
        cpu.mem.store(addr, 0x22);
        cpu.mem.store_u24(addr + 1, cpu.mem.cart.resolve(i).unwrap_or_else(|| panic!("no symbol: {}", i)));
        addr += 4;
    }
    let end = addr as u16;
    let layer1_data_ptr = cpu.mem.cart.resolve("Layer1DataPtr").unwrap();
    let mut cy = 0u64;
    let mut bg_tilemap_snapshot: Option<Vec<u8>> = None;
    loop {
        cy += cpu.dispatch() as u64;
        if cpu.ill {
            log_illegal_instruction(cpu.pbr, cpu.pc);
            break;
        }
        if cpu.pc == 0xD8B7 && cpu.pbr == 0x05 {
            cpu.mem.store_u16(0xE, id);
        }
        // See decompress_sublevel: preserve the BG-image tilemap against
        // UploadSpriteGFX's decompression-buffer overrun on LM ROMs.
        if cpu.pbr == 0 && cpu.pc == 0x2010 && bg_tilemap_snapshot.is_none() {
            bg_tilemap_snapshot = Some((0x7EB900..0x7EC100).map(|a| cpu.mem.load_u8(a)).collect());
        }
        if cpu.pbr == 0 && cpu.pc == end {
            break;
        }
        if cpu.pc == 0x200C {
            cpu.mem.store_u24(layer1_data_ptr, 0x600000);
        }
        cpu.mem.process_dma();
    }
    if let Some(snapshot) = bg_tilemap_snapshot {
        for (i, byte) in snapshot.into_iter().enumerate() {
            cpu.mem.store(0x7EB900 + i as u32, byte);
        }
    }
    log::debug!("decompress_extram took {}µs", now.elapsed().as_micros());
    cy
}

pub fn load_overworld(cpu: &mut Cpu<CheckedMem>, submap: u8) -> u64 {
    let now = std::time::Instant::now();
    cpu.emulation = false;
    const OW_VIEW_X: [u16; 7] = [0x0000, 0xFFEF, 0xFFEF, 0xFFEF, 0x00F0, 0x00F0, 0x00F0];
    const OW_VIEW_Y: [u16; 7] = [0x0000, 0xFFD8, 0x0080, 0x0128, 0xFFD8, 0x0080, 0x0128];

    cpu.mem.store(0x0DB3, 0x00);
    cpu.mem.store(0x0DD6, 0x00);
    cpu.mem.store(0x1F11, submap);
    cpu.mem.store(0x1F12, submap);
    let idx = submap as usize;
    let view_x = *OW_VIEW_X.get(idx).unwrap_or(&OW_VIEW_X[0]);
    let view_y = *OW_VIEW_Y.get(idx).unwrap_or(&OW_VIEW_Y[0]);
    cpu.mem.store_u16(0x001A, view_x);
    cpu.mem.store_u16(0x001C, view_y);
    cpu.mem.store_u16(0x001E, view_x);
    cpu.mem.store_u16(0x0020, view_y);
    cpu.mem.store_u16(0x1462, view_x);
    cpu.mem.store_u16(0x1464, view_y);
    cpu.mem.store_u16(0x1466, view_x);
    cpu.mem.store_u16(0x1468, view_y);
    cpu.mem.store(0x141A, 1);

    cpu.ill = false;
    cpu.s = 0x1FF;
    cpu.pc = 0x2000;
    cpu.pbr = 0x00;
    cpu.dbr = 0x00;
    cpu.trace = false;

    let mut addr = 0x2000u32;
    for symbol in ["CODE_04DC09", "DecompressOverworldL2", "UploadSpriteGFX"] {
        cpu.mem.store(addr, 0x22);
        cpu.mem.store_u24(addr + 1, cpu.mem.cart.resolve(symbol).unwrap_or_else(|| panic!("no symbol: {symbol}")));
        addr += 4;
    }
    cpu.mem.store(addr, 0xA0);
    cpu.mem.store(addr + 1, 0x14);
    addr += 2;
    for symbol in ["PrepareGraphicsFile", "CODE_00AD25", "CODE_00922F", "CODE_04D6E9"] {
        cpu.mem.store(addr, 0x22);
        cpu.mem.store_u24(addr + 1, cpu.mem.cart.resolve(symbol).unwrap_or_else(|| panic!("no symbol: {symbol}")));
        addr += 4;
    }

    let end = addr as u16;
    let mut cy = 0u64;
    loop {
        cy += cpu.dispatch() as u64;
        if cpu.ill {
            log_illegal_instruction(cpu.pbr, cpu.pc);
            break;
        }
        if cpu.pbr == 0 && cpu.pc == end {
            break;
        }
        if cy > 50_000_000 {
            log::debug!("exceeded cycle limit");
            break;
        }
        cpu.mem.process_dma();
    }
    log::debug!("load_overworld(submap={submap}) took {}µs", now.elapsed().as_micros());
    // Initialize the overworld animated-tile buffer ($7E0AF6) from the
    // decompressed GFX14 data, as the real game does on overworld entry
    // (bank_04.asm CODE_048EE1: JSR CODE_048086, then OW_Tile_Animation).
    // This runs as a separate step (not in the JSL chain above) because the
    // chain aborts early if an earlier routine hits an unemulated opcode,
    // which would silently skip the init and leave the buffer zeroed.
    // Initialize the overworld animated-tile water buffer ($7E0AF6) from the
    // decompressed GFX14 data, as the real game does on overworld entry
    // (bank_04.asm CODE_048EE1: JSR CODE_048086, then OW_Tile_Animation).
    init_ow_anim_water(cpu);
    cy
}

#[cfg(test)]
mod lm_map16_tests {
    use std::{path::PathBuf, sync::Arc};

    use wdc65816::Cpu;

    use super::{decompress_sublevel, lm_bg_map16_base, lm_ext_map16_data_addr, CheckedMem};
    use crate::rom::Rom;

    /// Load a Lunar Magic hack ROM into a fresh CPU, or return None so the test
    /// can be skipped when no ROM is available (e.g. in CI).
    ///
    /// The path comes from ROM_PATH, like every other real-ROM test here. Nothing
    /// in the source names a particular ROM: these tests need a hack with Lunar
    /// Magic's relocations, and which hack you point them at is not the repo's
    /// business.
    fn load_cpu() -> Option<Cpu<CheckedMem>> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let rom_path = std::env::var("ROM_PATH").map(PathBuf::from)
            .unwrap_or_else(|_| root.join("hack.smc"));
        let raw = std::fs::read(&rom_path).ok()?;
        let bytes = if raw.len() % 0x400 == 0x200 { raw[0x200..].to_vec() } else { raw };
        let sym = std::fs::read_to_string(root.join("symbols/SMW_U.sym")).ok()?;
        let mut rom = Rom::new(bytes);
        rom.load_symbols(&sym);
        Some(Cpu::new(CheckedMem::new(Arc::new(rom))))
    }

    /// Load a vanilla SMW ROM. Separate from load_cpu because these tests assert
    /// what vanilla does NOT have, so pointing them at a hack would pass for the
    /// wrong reason.
    fn load_vanilla_cpu() -> Option<Cpu<CheckedMem>> {
        let path = std::env::var("VANILLA_ROM_PATH")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join("smw.smc"));
        let raw = std::fs::read(&path).ok()?;
        let bytes = if raw.len() % 0x400 == 0x200 { raw[0x200..].to_vec() } else { raw };
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let sym = std::fs::read_to_string(root.join("symbols/SMW_U.sym")).ok()?;
        let mut rom = Rom::new(bytes);
        rom.load_symbols(&sym);
        Some(Cpu::new(CheckedMem::new(Arc::new(rom))))
    }

    fn words(cpu: &mut Cpu<CheckedMem>, base: u32) -> [u16; 4] {
        [cpu.mem.load_u16(base), cpu.mem.load_u16(base + 2), cpu.mem.load_u16(base + 4), cpu.mem.load_u16(base + 6)]
    }

    /// Vanilla SMW has no Lunar Magic resolvers, so both helpers must return None
    /// (callers then fall back to the static vanilla tables). Guards against a
    /// stray byte-pattern match that would run garbage on a vanilla ROM.
    #[test]
    fn vanilla_has_no_lm_resolvers() {
        let Some(mut cpu) = load_vanilla_cpu() else {
            eprintln!("skipping: no vanilla ROM at $VANILLA_ROM_PATH");
            return;
        };
        decompress_sublevel(&mut cpu, 0x105);
        let mut scratch = cpu.clone();
        assert_eq!(lm_bg_map16_base(&mut scratch), None, "vanilla must have no BG-map16 hijack");
        assert_eq!(lm_ext_map16_data_addr(&mut scratch, 0x300), None, "vanilla must have no extended-Map16 resolver");
    }

    /// On a Lunar Magic ROM, the relocated BG Map16 table must reproduce the
    /// vanilla page-0 background block data byte-for-byte (LM copies the
    /// original blocks into its expanded table), proving the resolved base and
    /// the `base + id*8` addressing are correct. The reference hack uses a
    /// relocated background.
    #[test]
    fn lm_bg_base_reproduces_vanilla_page0() {
        let Some(mut cpu) = load_cpu() else {
            eprintln!("skipping: no ROM at $ROM_PATH");
            return;
        };
        decompress_sublevel(&mut cpu, 0x106);
        let vanilla_bg = cpu.mem.cart.resolve("Map16BGTiles").unwrap();
        let mut scratch = cpu.clone();
        let base = lm_bg_map16_base(&mut scratch).expect("the hack ROM must have a BG-map16 resolver");
        assert_ne!(base, vanilla_bg, "LM base should be relocated away from the vanilla table");
        // Block 0x025 is a vanilla page-0 background block; its 4 tile words in
        // the relocated table must equal those in the vanilla table.
        let van = words(&mut cpu, vanilla_bg + 0x25 * 8);
        let reloc = words(&mut scratch, base + 0x25 * 8);
        assert_eq!(reloc, van, "relocated page-0 BG block must match vanilla");
    }

    /// LM's $06F540 GetMap16 resolver, run for a vanilla-range id (< 0x200),
    /// must return the same data address as the in-RAM $0FBE pointer table the
    /// game itself uses — the calibration that proves we are driving the
    /// resolver correctly (right input scaling, right result registers).
    #[test]
    fn lm_ext_resolver_matches_0fbe_for_vanilla_ids() {
        let Some(mut cpu) = load_cpu() else {
            eprintln!("skipping: no ROM at $ROM_PATH");
            return;
        };
        decompress_sublevel(&mut cpu, 0x105);
        let map16_bank = cpu.mem.cart.resolve("Map16Common").unwrap() & 0xFF0000;
        let mut scratch = cpu.clone();
        for id in [0x0A0u16, 0x100, 0x1FE] {
            let expected = cpu.mem.load_u16(0x0FBE + id as u32 * 2) as u32 + map16_bank;
            let got = lm_ext_map16_data_addr(&mut scratch, id).expect("resolver should run on LM ROM");
            assert_eq!(got, expected, "GetMap16 mismatch for id {id:#05X}");
        }
    }

    /// The resolvers mutate CPU/WRAM state, so the editor runs them on a clone.
    /// This verifies that contract holds: running them on a clone leaves the
    /// original CPU's WRAM, VRAM, CGRAM and registers byte-identical.
    #[test]
    fn resolvers_do_not_disturb_original_cpu() {
        let Some(mut cpu) = load_cpu() else {
            eprintln!("skipping: no ROM at $ROM_PATH");
            return;
        };
        decompress_sublevel(&mut cpu, 0x106);
        let wram = cpu.mem.wram.clone();
        let vram = cpu.mem.vram.clone();
        let cgram = cpu.mem.cgram.clone();
        let regs = (cpu.a, cpu.x, cpu.y, cpu.s, cpu.d, cpu.pbr, cpu.dbr, cpu.pc);

        let mut scratch = cpu.clone();
        let _ = lm_bg_map16_base(&mut scratch);
        let _ = lm_ext_map16_data_addr(&mut scratch, 0x300);

        assert!(cpu.mem.wram == wram, "WRAM disturbed");
        assert!(cpu.mem.vram == vram, "VRAM disturbed");
        assert!(cpu.mem.cgram == cgram, "CGRAM disturbed");
        assert_eq!((cpu.a, cpu.x, cpu.y, cpu.s, cpu.d, cpu.pbr, cpu.dbr, cpu.pc), regs, "registers disturbed");
    }

    /// Overworld animated tiles: init fills the buffer from GFX14, tick rotates
    /// bits, and VRAM tile 117 changes. Requires ROM_PATH.
    #[test]
    #[ignore]
    fn ow_anim_init_and_tick() {
        let rom_path = std::env::var("ROM_PATH").expect("ROM_PATH must be set");
        let raw = std::fs::read(&rom_path).expect("read rom");
        let bytes = if raw.len() % 0x400 == 0x200 { raw[0x200..].to_vec() } else { raw };
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let sym = std::fs::read_to_string(root.join("symbols/SMW_U.sym")).expect("symbols");
        let mut rom = Rom::new(bytes);
        rom.load_symbols(&sym);
        let mut cpu = Cpu::new(CheckedMem::new(Arc::new(rom)));

        super::load_overworld(&mut cpu, 0);

        // Buffer should be non-zero after init (water data from GFX14).
        let buf: Vec<u8> = (0..0x60u32).map(|i| cpu.mem.load_u8(0x7E0AF6 + i)).collect();
        assert!(buf.iter().any(|&b| b != 0), "OW anim buffer is zero after init");

        // VRAM tile 117 (word $0750) should have data.
        let tile0: Vec<u8> = (0..32usize).map(|i| cpu.mem.vram[0x0EA0 + i]).collect();
        assert!(tile0.iter().any(|&b| b != 0), "VRAM tile 117 is zero");

        // Tick should change the buffer (bit rotation) and VRAM.
        super::advance_ow_anim_frame(&mut cpu);
        let buf1: Vec<u8> = (0..0x60u32).map(|i| cpu.mem.load_u8(0x7E0AF6 + i)).collect();
        assert_ne!(buf, buf1, "OW anim buffer did not change after tick");

        let tile1: Vec<u8> = (0..32usize).map(|i| cpu.mem.vram[0x0EA0 + i]).collect();
        assert_ne!(tile0, tile1, "VRAM tile 117 did not change after tick");

        // TrueFrame ($13) should have advanced by 8.
        assert_eq!(cpu.mem.load_u8(0x0013) & 7, 0, "TrueFrame not multiple of 8");
    }
}

#[cfg(test)]
mod reload_graphics_tests {
    use std::sync::Arc;

    use super::{reload_level_graphics, reload_overworld_graphics, CheckedMem, Cpu};
    use crate::rom::Rom;

    /// Fresh CPU on the real ROM (ROM_PATH), or None to skip when absent.
    fn real_rom_cpu() -> Option<Cpu<CheckedMem>> {
        let rom_path = std::env::var("ROM_PATH").ok()?;
        let raw = std::fs::read(&rom_path).ok()?;
        let bytes = if raw.len() % 0x400 == 0x200 { raw[0x200..].to_vec() } else { raw };
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let sym = std::fs::read_to_string(root.join("symbols/SMW_U.sym")).ok()?;
        let mut rom = Rom::new(bytes);
        rom.load_symbols(&sym);
        Some(Cpu::new(CheckedMem::new(Arc::new(rom))))
    }

    /// LM v3.00 reload: re-running the level graphics upload on a freshly
    /// loaded level must reproduce VRAM byte-exactly.
    #[test]
    #[ignore]
    fn reload_level_graphics_matches_fresh_load() {
        let Some(mut cpu) = real_rom_cpu() else {
            eprintln!("skipping: ROM_PATH not set");
            return;
        };
        super::decompress_sublevel(&mut cpu, 0x105);
        let fresh_vram = cpu.mem.vram.clone();
        reload_level_graphics(&mut cpu);
        assert_eq!(cpu.mem.vram, fresh_vram, "reload changed VRAM vs fresh level load");
    }

    /// The reload forces every slot to re-upload even when the game's
    /// skip caches claim the files are already loaded and VRAM was
    /// corrupted in the meantime.
    #[test]
    #[ignore]
    fn reload_level_graphics_forces_reupload_despite_caches() {
        let Some(mut cpu) = real_rom_cpu() else {
            eprintln!("skipping: ROM_PATH not set");
            return;
        };
        super::decompress_sublevel(&mut cpu, 0x105);
        let fresh_vram = cpu.mem.vram.clone();
        // Corrupt the FG/BG VRAM region and lie in the skip caches.
        for b in cpu.mem.vram[0..0x2000].iter_mut() {
            *b = 0;
        }
        for i in 0..8u32 {
            cpu.mem.store_u8(0x0101 + i, 0xFF);
        }
        reload_level_graphics(&mut cpu);
        assert_eq!(cpu.mem.vram, fresh_vram, "reload did not restore corrupted VRAM");
    }

    /// Same byte-exactness guarantee for the overworld editor's reload.
    #[test]
    #[ignore]
    fn reload_overworld_graphics_matches_fresh_load() {
        let Some(mut cpu) = real_rom_cpu() else {
            eprintln!("skipping: ROM_PATH not set");
            return;
        };
        super::load_overworld(&mut cpu, 0);
        let fresh_vram = cpu.mem.vram.clone();
        reload_overworld_graphics(&mut cpu);
        assert_eq!(cpu.mem.vram, fresh_vram, "reload changed VRAM vs fresh overworld load");
    }

    /// The reload reads graphics from the NEW cart after a swap: repoint
    /// GFX file $14 at file $15's data (both valid LC_LZ2 streams), swap,
    /// reload, and the FG1 VRAM region must become file $15's tiles.
    #[test]
    #[ignore]
    fn reload_level_graphics_reads_new_cart() {
        let Some(mut cpu) = real_rom_cpu() else {
            eprintln!("skipping: ROM_PATH not set");
            return;
        };
        super::decompress_sublevel(&mut cpu, 0x105);
        let before = cpu.mem.vram[0..0x1000].to_vec();

        // GFX pointer table (LoROM bank 0): low/high/bank byte PCs.
        let rom_path = std::env::var("ROM_PATH").unwrap();
        let raw = std::fs::read(&rom_path).unwrap();
        let mut bytes = if raw.len() % 0x400 == 0x200 { raw[0x200..].to_vec() } else { raw };
        let ptr = |bytes: &[u8], file: usize| -> [u8; 3] {
            [bytes[0x3992 + file], bytes[0x39C4 + file], bytes[0x39F6 + file]]
        };
        let p15 = ptr(&bytes, 0x15);
        bytes[0x3992 + 0x14] = p15[0];
        bytes[0x39C4 + 0x14] = p15[1];
        bytes[0x39F6 + 0x14] = p15[2];

        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let sym = std::fs::read_to_string(root.join("symbols/SMW_U.sym")).unwrap();
        let mut new_rom = Rom::new(bytes);
        new_rom.load_symbols(&sym);
        cpu.mem.cart = Arc::new(new_rom);

        reload_level_graphics(&mut cpu);
        let after = cpu.mem.vram[0..0x1000].to_vec();
        // Level 0x105's FG1 slot is GFX file $14 (tileset 7); after the
        // repoint it must show file $15's tiles instead.
        assert_ne!(before, after, "reload did not pick up the swapped cart's GFX data");
    }
}
