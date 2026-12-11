# Lunar Magic MWL sections 4 and 5 - reference

Captured 2026-09-16 so this does not have to be re-fetched. Two independent
community sources; both are reverse-engineered, neither is from FuSoYa.

Sources:

- SMW Speedruns wiki, "Level Data Format" (states LM 3.70 accuracy) -
  https://smwspeedruns.com/Level_Data_Format
- `Ankouno/SMW-Data`, "MWL File Format" (states LM 3.63 accuracy) -
  https://github.com/Ankouno/SMW-Data/blob/master/Misc/MWL%20File%20Format.md

The bit layout both give for SNES colour, `-BBBBBGGGGGRRRRR`, matches
`Abgr1555` in `crates/smwe-render/src/color.rs` exactly, including bit 15 as the
transparent flag. That is one independent confirmation of the colour encoding.

## What is settled

Section 5, secondary entrances: the 8-byte record layout. Both sources agree,
and neither contradicts the other here.

| Bytes | Meaning |
|---|---|
| 0-1 | Entrance ID, 16-bit little endian |
| 2 | value for the `$05FA00` lane (`bbffyyyy`) |
| 3 | value for the `$05FC00` lane (`xxxSSSSS`) |
| 4 | value for the `$05FE00` lane |
| 5 | value for the table at `read3($05DC86)` |
| 6 | value for the table at `read3($05DC8B)` |
| 7 | unused |

The `$05F800` lane (`dddddddd`, destination level) is what Ankouno calls "implied
by the level ID". See the second problem below.

The lane bit layouts both sources give match what this repo already decodes in
`crates/smwe-rom/src/level/secondary_entrance.rs` (`destination_level`,
`bg_initial_pos`, `fg_initial_pos`, `entrance_xy_pos`, `screen_number`), which is
an independent confirmation that the lane meanings are right.

## Three things that still block implementation

**1. Section 4 is not the same thing as this repo's custom-palette feature.**

Two more facts about Lunar Magic's side, neither of which this repo models and
both of which whoever implements section 4 will need:

- Lunar Magic decides per level whether to use the custom palette through a
  24-bit pointer table at **`$0EF600`**. A level whose pointer is `$000000` uses
  SMW's shared palette system; otherwise the pointer addresses the palette data.
  Nothing in this repo references `$0EF600` (verified by grep), so storing a
  custom palette the way Lunar Magic does would mean adding that table too.
- The custom palette holds **257** colours - essentially a CGRAM-sized dump -
  while this repo's `CustomPalette` holds 36. So this is not the repo storing a
  subset of Lunar Magic's data somewhere else; the sizes differ.

They are easy to conflate and are not the same data.

- Lunar Magic v3.30 "Enable Custom Palette" gives a level private copies of the
  BG/FG/sprite palettes. This repo models exactly that: `CustomPalette` in
  `crates/smwe-rom/src/level/custom_palette.rs` is `bg: [u16; 12]`,
  `fg: [u16; 12]`, `sprite: [u16; 12]` - 36 colours.
- The MWL palette section is described as holding "all 257 colors the level
  uses" (Speedruns) / "all of the colors... regardless of whether a custom
  palette is in use" (Ankouno). That is a palette dump of the level, present
  even for a level using the shared tables.

So section 4 needs a new model, not a mapping onto `CustomPalette`. Whoever
implements it should not reach for the v3.30 code first.

**2. Which end of that dump holds the back area colour.**

## Unresolved: which end of the dump holds the back area colour

> **Settled elsewhere.** The answer is the FIRST word. Lunar Magic's own ROM
> writes put "word 0 = back-area colour, then 256 BGR555 words" behind a RATS
> tag whose size field reads 513, so SMW Speedruns was right and Ankouno was
> wrong. See `lm_pipedream_contract.md`, and the implementation in
> `crates/smwe-rom/src/mwl.rs`. The analysis below is kept because the reasoning
> about two sources documenting two artifacts was correct, and it is what
> prompted looking for a measured source instead.

The two sources say different things:

- SMW Speedruns: "Custom palettes contain all 257 colors the level uses, with
  the **first** color being the back area color."
- Ankouno/SMW-Data: "The **final** color is the back area color."

**An earlier revision of this file called that a contradiction between two
sources. That framing was wrong, and it matters** - it implied one of them had
to be incorrect, when they may both be correct about different things.

They document different artifacts:

- The Speedruns page is "Level Data Format" and covers the ROM. It never
  mentions MWL (zero occurrences). Its palette section describes the level's
  custom palette in ROM, the data `$0EF600` points at.
- The Ankouno page is "MWL File Format". Its palette section describes the
  section 4 payload inside the `.mwl` file.

A second, independent implementation has since been found
(`mwl_second_implementation.md`) which claims Lunar Magic rotates the payload when
writing the `.mwl`, i.e. possibility 2 below. It is recorded there and not acted
on, because the same source contradicts itself and it disagrees with a direct
measurement of this repo's ROM. The question is now narrower than it was.

So there are three possibilities, and this file cannot distinguish them:

1. The `.mwl` payload is a byte-for-byte copy of the ROM palette, in which case
   the two statements really do conflict and one is wrong.
2. The `.mwl` payload is arranged differently from the ROM data, in which case
   both are right and each describes its own artifact.
3. One author described the wrong artifact entirely.

Writing the palette the wrong way round recolors the level's backdrop, so this
still needs a real Lunar Magic export. What changes is what to expect from that
export: compare the payload against the ROM palette for the same level, rather
than just looking for a black entry at either end.

**3. Where the destination level comes from (section 5).**

Ankouno says the `$05F800` lane is "implied by the level ID", which read
literally means every secondary exit in the exported level points back at the
level the file was exported from. That contradicts how SMW secondary exits
actually work: the destination is a level number the hacker types in
(see the SMW Central "Secondary Entrances" help thread - "Find level 30 in the
list, type your level number in the destination").

So either Ankouno is imprecise, or Lunar Magic really does drop the destination
when exporting. Both readings are possible and they imply different code: one
writes a destination byte, the other leaves the lane untouched.

No third source settles it. The SMW Central wiki page for the MWL format returns
403 to automated fetches, and SnesLab's "SMW level data format" says secondary
entrances are "(Not yet documented.)".

A real `.mwl` from Lunar Magic settles both problems at once: one export of a
level that has secondary exits, opened as hex, shows whether the destination
appears and which palette entry is the backdrop.

---

## Secondary Entrances
Secondary entrance data consists of four bytes, spread across four seperate 512-byte tables with one byte per secondary exit ID.

Format

LM Version

$05F800
$05FA00
$05FC00
$05FE00
read3($05DC86)
read3($05DC8B)

< 3.00

dddddddd
bbffyyyy
xxxSSSSS
IPYXDAAA

3.00+

dddddddd
bbffyyyy
xxxSSSSS
IPXXDAAA
EFYYYYYY
RLW-----

Ddddddddd
Destination level

bb
BG initial position, if R bit is clear

ff
FG initial position, if R bit is clear

Fbbff
Main entrance FG/BG offset, if R bit is set

(YYYYYY)yyyy
Entrance Y position 2

(XX)xxx
Entrance X position 2

SSSSS
Entrance screen number

I
Slippery level flag 1

P
Uses X/Y position method 2 1

AAA
Mario entrance action. 1

E
"Exit to Overworld" flag; see below. 1

R
Set main entrance FG/BG setting relative to player 1

L
Face entrance left 1

W
Water level flag 1

Prior to v3.00 of Lunar Magic, the X and Y position values are swapped in vertical levels. In 3.00 onward, they are not.

1 Added by Lunar Magic; not used in the original game.

2 The capitalized Y and X bits are added by Lunar Magic when using X/Y position method 2, but are unused otherwise.

In Lunar Magic v3.00 onward, if the E bit (exit to overworld) is set, then a different format is used:

Format

$05F800
$05FA00
$05FC00
$05FE00
read3($05DC86)
read3($05DC8B)

dddddddd
LLLLLLLL
BBBBBBBB
--ETDAAA
1-------
--------

Ddddddddd
Destination level. Unused, but still modified by LM.

LLLLLLLL
Location index to use, if T bit is set

BBBBBBBB
Base event to use, if E bit is is set

E
"Use a different base event" flag

T
"Teleport to location index" flag

AAA
Overworld entrance action.

As of Lunar Magic v2.50, the first four secondary entrance tables may also be dynamically allocated to expand their size. They can be found at:

$05F800

read3($0DE191)

$05FA00

read3($0DE198)

$05FC00

read3($0DE19F)

$05FE00

read3($05DC81)



---

### Resolved: the trailing bytes are a version difference, not a conflict

`lm_pipedream_contract.md` recorded an apparent disagreement about section 5's
last three bytes: this file reads bytes 5 and 6 as values for two dynamically
allocated tables, while the `sugar700` wiki describes "3 empty bytes padding".

They are describing **different Lunar Magic versions**, and both are right.

The spec table above has six columns - `$05F800`, `$05FA00`, `$05FC00`,
`$05FE00`, `read3($05DC86)`, `read3($05DC8B)` - but its two rows do not both
fill them:

- the `< 3.00` row gives **four** bit-fields (`dddddddd`, `bbffyyyy`,
  `xxxSSSSS`, `IPYXDAAA`), leaving the last two columns with nothing
- the `3.00+` row gives **six** (`dddddddd`, `bbffyyyy`, `xxxSSSSS`, `IPYXDAAA`,
  `EFYYYYYY`, `RLW-----`)

`sugar700` documents Lunar Magic **2.52**, which is `< 3.00`, so padding is what
it should see. This file's reading is the `3.00+` one. The PipeDream sample was
measured on **3.40** and shows `CB 01 A9 08 0E 00 00 00` - bytes 5-7 zero - which
fits both readings, since that level's entrances simply do not use the dynamic
tables.

So this repo's `dyn_86`/`dyn_8b` fields are correct for 3.00 and later, and
refusing to import when either is non-zero remains the right behaviour: the
tables are dynamically allocated, their base addresses are baked per ROM, and
this repo does not locate them.

A caution found while checking this: on a hack ROM the bytes at `$05DC86`
decode to `a9 07 85`, which is 65816 code (`LDA #$07` / `STA $D0`), not a
pointer. The address in the spec is not reliably where a given ROM keeps it, so
nothing here should try to read those tables directly.

---

## Palette Data

Palette data is normally handled by the primary level header . More information on parsing the data there can be found here (http://smwc.me/1314089) .

Lunar Magic determines whether a level uses SMW's original palette system or a custom palette by a 24-bit table at $0EF600. If a level's pointer is $000000, it does not use a custom palette, else the value is used as a pointer to the palette data. Custom palettes contain all 257 colors the level uses, with the first color being the back area color.

All palette data is stored as 16-bit SNES RGB values:

Format

-BBBBBGG
GGGRRRRR

BBBBB
Blue component

GGGGG
Green component

RRRRR
Red component

It's worth noting that for proper conversion for these values to 24-bit RGB values, they should not only be multiplied by 8, but also scaled by a factor of 33/32 in order to span the full color space.


---

## Survey: four implementations, and what they agree on

Four independent readers of the section-5 record were found. Tabulating them
separates the settled parts from the contested ones.

| | header | id | bytes 2-6 | byte 7 |
|---|---|---|---|---|
| SMW Speedruns + Ankouno (this file) | 8 | LE u16 | 3 lanes + 2 dyn tables | unused |
| `sugar700` wiki (LM 2.52) | 8 | LE u16 | 3 lanes | padding |
| `YungRaj/lunar-magic` | 8 | LE u16 | 5 named fields | reserved |
| `trillllian/mwl-inserter` | 8 | LE u16 | 5 opaque bytes | not read |

**The structure is not in doubt.** All four use an 8-byte section prefix, an
8-byte record, and a little-endian 16-bit entrance id at bytes 0-1. That is what
`decode_section` and `decode_secondary_entrances` in this repo do.

**The semantics are.** Bytes 2-6 are five bytes in every reading, but three
sources give three different meanings: three lane values plus two dynamically
allocated tables, five named bit fields, or five opaque bytes. And two designs
disagree on the destination - one leaves `$05F800` alone, one writes it from the
target level.

So the practical position is stronger than it looked: this repo's record handling
is corroborated on every structural point by sources that never saw it, and only
the interpretation of five bytes is open. That interpretation decides which ROM
addresses an import writes to, which is why it cannot be guessed.

`trillllian/mwl-inserter` is a partial tool by its own README - "Currently, only
L1/L2/Sprite/secondary entrances are handled at all" - so it corroborates the
parsing shape, not the writing.
