# PipeDream's Lunar Magic contract — captured reference

Source: <https://pipedream.nexus/bank/lm-contract.html> and
<https://pipedream.nexus/bank/lm-file-formats.html> (PipeDream, the SMWDisC
decomp project). Captured 2026-12-10 because it settles two questions this
repository had recorded as blocked.

## Why this source is different from the ones already captured

`lm_mwl_sections_4_5.md` holds two community *specifications* written by hand.
This is a **decomp project's byte-level contract**, and its stated method is a
controlled diff: save the same ROM in Lunar Magic twice with exactly one known
change between them, and diff. It tags every claim with how it was established —
`[CONFIRMED]` against the disassembly and real ROMs, `[MEASURED]` from a
controlled LM save, `[INFERRED]`/`[PARTIAL]` where it is not sure.

That matters here because the two earlier sources *disagreed*, and this one
resolves the disagreement with a measurement rather than a third opinion.

---

## 1. MWL section 4 (custom palette) — was blocked, now settled

### The open question this closes

`lm_mwl_sections_4_5.md` recorded: SMW Speedruns says the **first** colour of the
257-colour dump is the back area colour, Ankouno says the **final** colour is,
and nothing available here could say which was right. Writing it the wrong way
round silently recolors a level's backdrop.

### What this source says

Two independent measurements agree, and they are about the ROM, which is the
artifact the `.mwl` payload is copied from:

- **§7e** — each `$0EF600` entry leads to a RATS `STAR` tag plus **`0x202` bytes
  of data: word 0 = back-area colour, then 256 BGR555 words**, a complete CGRAM
  image. Tagged `[CONFIRMED via .pal cross-check, 3 hacks]`.
- **`.mwl` section 4** is `8 + 0x202`, described as "**the same `0x202` shape as
  CONTRACT §7e**".

`0x202` = 514 bytes = 257 × 2, which independently confirms the 257-colour
count from a second direction.

So **SMW Speedruns is right and Ankouno is wrong** on ordering: the back area
colour is the **first** word. The `.mwl` payload has the same shape as the ROM
blob, which also answers the "is the payload a copy or a separate arrangement"
question — it is the same shape.

### The ROM side, in full

- Pointer table at fixed **`$0EF600`**: **3 bytes per level, `0x200` entries**.
  The bank-`$0E` twin of the ExGFX table at `$0FF600`.
- A **zero** entry means no custom palette. `0xFFFFFF` is also seen as "none",
  but LM's own apply routine at `$0EF583` treats only a **zero** pointer as none.
- Colour encoding is BGR555 little-endian words (`0bbbbbgg gggrrrrr`), as
  everywhere else in LM.

### Two details that affect round-tripping

- **Each row's colour 0 is stored as 0** in the ROM (transparent in-engine).
- Cross-checked against LM's own `.pal` exports (RGB888, `0x300` bytes): ROM
  words equal `(b>>3)<<10 | (g>>3)<<5 | (r>>3)` of the `.pal` triplets for every
  colour **except the 16 row-0 slots, which are zeroed in the ROM**.

So a byte-exact `.mwl` → ROM copy is not the same as a byte-exact `.mwl` →
`.mwl` copy: those 16 slots differ between the two artifacts. An importer has
to decide whether to preserve or zero them.

### Two runtime facts an importer does not need but a renderer does

- LM leaves `LoadPalette` (`$00ABED`) and all vanilla colour tables untouched and
  hooks the **caller** instead. Vanilla `$0095E9` `JSR UploadSpriteGFX : JSR
  LoadPalette` becomes `JML $0EFC50`, so **`$0095E9 == 0x5C`** is the
  palette-engine-installed detector.
- There is a **second hook site**: the fade-in mode step at `$00A5B9` re-runs
  the same pair and would wipe the custom palette. Every LM palette-engine ROM
  repoints `$00A5B9` at `JSL $0EF570`. An installer hooking only `$0095E9` shows
  the palette in stills and loses it on fade-in.
- The back-area colour is **not** CGRAM colour 0. Its runtime path is the
  staging word at `$0701` feeding `COLDATA $2132` every frame.

---

## 2. Band objects (rows past 31) — was "unverified whether this is a gap", now confirmed

This repository had recorded that nothing established whether Lunar Magic can
place an object below row 31, because the claim traced to an unsourced commit
whose stated mechanism was disproven. **It can, and here is the mechanism.**

From the contract's level-height section:

> Objects reach rows past 31 through LM's **32-row BANDS**: extended object 01
> carries a band in its **X nibble** and extended object 03 a band in **Y**. The
> loader adds **band × 0x200** to every plane pointer, and a parser has to track
> the band and re-derive these jumps on save the same way it does screen jumps.

And the sprite list carries the same idea (`[CONFIRMED on three levels of one
hack]`):

> LM's loader reads `FF nn` as "the 32-row BAND for the entries that follow"
> (`nn < $FE`; Y high byte = `band×2 | Y bit 4`, so **row = band × 32 + Y**,
> exactly the object stream's ext 01/03 bands). `FF FE` (or `FF FF`) ends the
> list.

### Why this does not contradict the earlier correction

An earlier commit in this repo established that extended objects **0x01 and
0x03** are Screen Jump / Alternative Screen Jump, sharing the same 3-byte
layout, and corrected a claim that had described them as something else. That
correction stands. Both things are true: ext 01/03 *are* screen jumps, and they
*also* carry the band. The vanilla object entry still gives Y only 5 bits
(`bits4-0 = Y position 0..0x1F`), which is why a band is needed at all — it is
the high bits, carried out-of-band rather than in the entry.

### What implementing it needs

- Track the band while parsing the object stream; re-derive the jumps on save,
  "the same way it does screen jumps".
- The band multiplies a plane pointer by `0x200`, so it is a tilemap-plane
  offset, not a row offset in the object entry.
- Screen sequences using ext 01/03 are already known to be **non-monotonic** in
  this repo's terms, so band tracking cannot assume monotonic screen order.

### What this repo does today, and why that may be right

Proved by running it. A stream of
`[00 03 01] [10 21 00] [10 22 00] FF` - an ext 01 carrying screen 0 and a
non-zero X nibble, then two ordinary objects - goes through
`EditableObjectLayer::from_object_layer` and `serialize_layer1_bytes` as:

```
in : [00, 03, 01, 10, 21, 00, 10, 22, 00, ff]
out: [10, 21, 00, 10, 22, 00, ff]
```

The ext 01 is gone. `from_object_layer` uses it only to update `current_screen`
and then discards it, and nothing re-emits the X nibble.

**Whether that loses anything depends on a question this repo cannot answer,
and the evidence does not favour the band reading.** Scanning a hack ROM
properly - skipping the 59 unused all-zero level slots and treating ext 0 as
the 4-byte exit record it is.

**The figure was wrong and is corrected here.** An earlier revision said 28
instances across levels `0x66`, `0x6d`, `0x110`, `0x12d`, `0x137` and `0x15e`.
That scan added the SMC header offset twice - it indexed the layer-1 pointer table
at `0x2E200`, which already includes the `0x200`, and then added `0x200` again -
so it read pointers from `0x200` past the table and decoded garbage. Every level
it named was wrong.

The corrected count comes from the editor's own parser rather than a throwaway
script: **7 band candidates, in levels `0x01` (5) and `0x02` (2)**. That is
`band_carrying_instances` in `level_editor/object_layer.rs`, asserted against
a hack ROM by `band_real_rom_tests::counts_bands_on_a_real_level`.

The values themselves are weak evidence for the band reading:

```
level 0x01: ext01 screen=0 band=2  (x4, identical)
            ext03 b1=0x10 (Y field 16) b2=0x00
level 0x02: ext01 screen=1 band=4
            ext01 screen=3 band=4
```

Four identical `screen=0` screen jumps in one level is not what a screen-jump
sequence looks like, and two of level 2's are `band=4` on adjacent screens. If
these were a descent through bands you would expect them to increase monotonically
as the level progresses, which they do not.

If the X nibble were a band, those would be real geometry below row 31.

**Whether they are is genuinely unknown, and an earlier revision of this file
overclaimed.** It listed two things "arguing against" the band reading. Neither
holds up:

- *"The bands are not monotonic"* - level `0x66`'s ext 01s run
  `(screen 6, nibble 3)`, `(2, 15)`, `(31, 0)`, `(16, 4)`, `(1, 9)`. An object
  stream is written in **placement order**, not row order, so a level using
  bands could easily produce that sequence. It is not evidence.
- *"Levels `0x66` and `0x110` share the same tail"* - `(2,15)`, `(31,0)`,
  `(16,4)`, `(1,9)`, with `0x66` carrying one extra entry. A copied or derived
  level would share entries by definition. Also not evidence.

What the ROM does not settle either way: whether those levels are tall at all.
Lunar Magic keeps the height in its own per-level byte, and nothing here can read
it, so "a band-13 object means row 416" cannot be checked against the level's
actual height.

So the likeliest reading is unresolved. What this repo assumes - ext 01 is a
plain screen jump whose X nibble goes unused - is an assumption, not a finding.

### Why band objects are not implemented

There are **two different operations** here, and an earlier revision of this file
ran them together. Telling them apart matters, because they have opposite risk
profiles:

**Authoring** - placing a new object below row 31, which means writing a band
marker into the stream. This is the unsafe one. If the nibble turns out not to be
a band, every marker written is a band marker Lunar Magic never intended, and the
level breaks. It stays clamped.

**Preservation** - reading an existing ext 01 and writing its nibble back
unchanged. This is safe *either way*: if the nibble is a band it is preserved,
and if it is not, it is written back exactly as it was found. It cannot corrupt a
level that is fine today.

So the honest position is narrower than "not implemented":

- Authoring below row 31 is out. It needs the encoding pinned, and it is not.
- Preservation is also out, but for a different reason - not risk, but that it is
  not separable from authoring in this codebase. `from_object_layer` consumes ext
  01 to update `current_screen` and discards it, and `serialize_layer1_bytes`
  rebuilds the stream from object positions, re-deriving screen jumps. Keeping ext
  01 verbatim would mean emitting it at its original stream position *and*
  re-deriving jumps from positions, which can produce two markers for one
  transition. That needs a real design, not a patch.

Note the risk asymmetry, though: preservation has no downside, so if someone
wants band support and cannot wait for the encoding to be pinned, preservation is
the half worth doing first. It is the half that cannot make things worse.

Note this is a decision under uncertainty, not a conclusion that bands are
absent. They may well be present in those instances. What decides it is that
one branch of the coin flip writes corruption into a ROM that is fine today.

There is also an independent reason the feature is incomplete regardless of the
above: ext 03's encoding cannot be pinned at all, and a band mechanism that
handles one of its two carriers is not the mechanism.

What would settle it: one Lunar Magic export of a level known to be tall, or a
look at a tall hack's object stream. Until then this is recorded, not fixed.

### What is still not settled

The contract says ext 01 carries its band in the **X nibble** and ext 03 in
**Y**, but it does not say which bits. For ext 01 the reading is unambiguous,
because section 9c already pins `screen := b1 & 0x1F`, which leaves the X nibble
`b2 & 0x0F` free. For ext 03 it does not: section 9c says `screen := b2`, so Y
would be `b1`'s field, but then it never says where that object's own position
comes from. The hack ROM has 35 ext 03 instances and nothing in them
disambiguates it.

So ext 01 band tracking can be written from what is known. ext 03 cannot, and
writing it would mean guessing bits that land in a user's ROM.

---

## 3. Other findings from the same source worth keeping

Not blockers, but corrections or new facts about things this repo already does.

- **The vanilla 3-byte object entry, pinned from the decode at `$058601`:**
  `byte1` bit7 = new-screen flag, bits6-5 = obj# high 2 bits, **bits4-0 = Y
  position 0..0x1F** (bit4 is the Y-high/page bit); `byte2` bits7-4 = obj# low 4
  bits, bits3-0 = X position 0..0xF; `byte3` = settings, or the ext-object id
  when obj# == 0. This is the same 5-bit-Y limit this repo's raw-format tests
  pin independently.
- **`obj#` range is `0x00-0x3F`**, not 0-63 in the naive sense: it is assembled
  from two nibbles across two bytes.
- **Extended object `0x02` is a secondary exit and consumes 2 EXTRA stream
  bytes** (the exit word). Parse lengths must match exactly or the object stream
  desyncs.
- **LM reserved objects `0x22/0x23/0x26/0x27/0x28/0x29`** with their handlers,
  byte forms and the variable-length `0x27`/`0x29` forms, including the bit-7
  "run byte" being a stamp descriptor rather than inert padding.
- **`$0DF100` is LM's level-access flag** — anything other than `$FF` makes every
  LM operation fail with "Access Denied". Found by bisecting, undocumented in
  LM's help. It sits inside vanilla's `$FF` gap in bank `$0D`, where this repo's
  free-space work also lives.
- **LM's checksum wording is diagnostic.** "The ROM's checksum is incorrect" means
  stored ≠ computed. "has been tampered with" means stored *equals* computed but
  is not vanilla's value — i.e. honestly recomputing the checksum is what
  triggers it. Adding data and steering the sum back to `$A0DA` with a RATS-tagged
  balancing block avoids the warning.
- **`-ImportLevel` headless writes only work on ROMs LM does not consider its
  own.** On LM's own saves and on other tools' patches it opens a GUI file picker
  and times out. Reading through the CLI works on every ROM tried.
- **LM wipes foreign code it overlaps** rather than preserving it, and treats
  space it considers free as free — the earlier entrance-position mechanism at
  `$05DC90` was wiped while `$05D9FE` still jumped into it.

---

## Provenance and confidence

Both pages are from one project (PipeDream / SMWDisC). Its claims are tagged by
method, and the two facts that unblock this repo are `[CONFIRMED]` and
`[MEASURED]`, not `[INFERRED]`.

One caution: the `.mwl` section list in `lm-file-formats.html` was measured on
**LM 3.40** and describes **8 sections**, where this repo implements 9 (its own
native ninth). Sections 5, 6 and 7 were unidentified in that measurement —
section 5 there is `8 + 8` bytes for level `$105`, whose payload
`CB 01 A9 08 0E 00 00 00` decodes as id `0x01CB`, then `A9`/`08`/`0E` for the
three ROM lanes, then **three zero bytes** — which matches `sugar700`'s separate
description of "3 empty bytes padding" after the four record bytes, and not this
repo's reading of bytes 5-6 as two dynamically-allocated table values. That
disagreement is unresolved and should be checked before trusting either.