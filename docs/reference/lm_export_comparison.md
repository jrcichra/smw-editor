# Where this editor's `.mwl` export differs from Lunar Magic's

Measured by running Lunar Magic 3.71 headlessly and comparing its output against
this editor's, section by section, across twelve levels of `hack.smc`:

```
Lunar Magic.exe -ExportLevel rom.smc out.mwl <level>
```

Levels compared: `0x000`–`0x006`, `0x009`, `0x018`, `0x066`, `0x105`, `0x12d`.

Section 4 (palette) and section 5 (secondary entrances) now match byte for byte
where this editor produces anything at all. Three differences remain, all in
"what gets written when there is nothing to write" or "what gets written for a
level with no custom palette".

## 1. Section 4 is always 522 bytes; here it is empty without a custom palette

Lunar Magic writes a 514-byte payload for **every** level, including ones with no
custom palette:

| level | `$0EF600` source | payload | non-zero words |
|---|---|---|---|
| `0x001` | `0x14B834` (custom) | 514 B | 179/257 |
| `0x018` | `0x000000` (shared) | 514 B | 155/257 |
| `0x12d` | `0x000000` (shared) | 514 B | 157/257 |
| `0x009` | `0x000000` (shared) | 514 B | 154/257 |

A level using the shared palette system still gets a full 257-colour dump, with
over 150 non-zero words. That matches the Ankouno spec, which says the section
holds "all of the colors... regardless of whether a custom palette is in use" -
as against Speedruns' description of a *custom* palette's contents.

**This editor exports section 4 only for levels with a custom palette**, so a
`.mwl` made here carries no palette for the other levels. Lunar Magic composes
those 257 colours from the shared tables, which this repo does not model: the
layout is documented in `lm_pipedream_contract.md` (back-area table `$00B0A0`,
BG `$00B0B0`, FG `$00B190`, sprite `$00B318`, layer 3 `$00B170`, shared colours
9-F at `$00B674`, selected by the header's `$1930`/`$192D`/`$192E`/`$192F`
indices) but nothing here reads it.

This is the largest remaining difference and the hardest: it is a composition
rule, not a copy.

## 2. Section 6 is always 8 bytes; here it is empty when there is no animation

Lunar Magic writes the 8-byte header even for a level with no ExAnimation. This
editor writes nothing. Behaviourally equivalent on import - both decode to no
animation - but not byte-compatible.

## 3. Section 7 is always 32 bytes; here it is 11

Lunar Magic writes the full 16-word GFX bypass record. The last four words are
`0x2B, 0x2A, 0x29, 0x28` on every level sampled, which matches the contract's
description of words 12-15 as the vanilla layer-3 set. This editor writes a
smaller encoding.

## What is NOT a difference

Section 5 export matches Lunar Magic exactly for the levels checked, including
the entrance IDs and the three lane bytes. Section 4 matches exactly for levels
that do have a custom palette, including the one-word rotation and the
source-address field.

## Why this file exists

Every one of these was invisible until Lunar Magic's own output was available to
diff against. Specs and disassembly produced formats that decoded cleanly and
round-tripped correctly while still being wrong - the palette rotation is the
clearest case, where an unrotated copy produces 522 well-formed bytes that put the
wrong colour in the backdrop.

Fixing these needs the shared-palette composition rule (1), and a decision about
whether byte-compatibility with Lunar Magic matters for sections 6 and 7 (2 and
3), where the data is equivalent either way.
## The 257-word layout, measured

Reading twelve exports as 16 rows of 16 colours plus one extra word shows the
structure directly:

- **Words 0-255 are 16 rows of 16.** Column 0 of every row is `0x0000` in all
  twelve levels without exception, which is the "row colour 0 is the shared
  transparent slot, stored as zero" the contract describes.
- **Word 256 is the back area colour**, and in the `.mwl` it is last. For the six
  levels with a custom palette it equals the ROM's word 0 after the one-word
  rotation: `0x7b4b` for level 1, `0x62ab` for level 2, `0x76d5` for level 3,
  `0x4f07` for level 6.

```
row  0 (13 nz): 0000 7fdd 50c8 59cc 526d 58eb 654c 5ad0 7393 0000 7aab 2feb 7393 0000 7fdd 2d7f
row  8 (14 nz): 0000 7fff 0000 0d71 1e9b 3b7f 4f3f 581d 1140 3fe0 7ca5 7d6b 7e10 2f00 165f 03ff
```

(level `0x18`, which has no custom palette - the rows come from the shared tables)

## Attempt at the row-to-table mapping, and why it stopped

Two attempts, both inconclusive, and the first produced a claim that did not
survive more data.

**First attempt** used the six shared-palette levels available at the time and
reported that rows 4-13 were constant while rows 0-3 varied, which looked like the
four header indices selecting four rows.

**That was an artifact of sample size.** With six levels whose `bg` indices were
all distinct, grouping by `bg` produced six singleton groups, and "constant within
every group" is then trivially true for ANY row. The correlation carried no
information.

Exported 36 more levels to get repeated groups. Across **45 shared-palette
levels**, every row varies:

```
row  0: 11 distinct      row  9:  2 distinct
row  1:  8 distinct      row 10:  2 distinct
row  2:  8 distinct      row 11:  2 distinct
row  3:  8 distinct      row 12:  2 distinct
row  4:  3 distinct      row 13:  2 distinct
...                      row 16: 10 distinct
```

No row is constant, so "rows 4-13 are fixed" was wrong. And testing each header
index properly - requiring constant-within-groups, variation-across-groups, and a
group with more than one member - finds **no row driven by any single index**.

So the palette is not a selection of shared-table rows by the four header indices.
It depends on something those indices do not capture alone.

### What is actually known

- The **layout**: 257 words, 16 rows of 16, column 0 of every row zeroed, back
  area colour last in the file and first in the ROM.
- The **rotation** between ROM and file, verified byte for byte.
- The **header indices**, already parsed here as `LevelHeader::palette_bg`,
  `palette_fg`, `palette_sprite` and `back_area_color`.

What is unknown is the **composition rule** - how a level's colours are assembled
from the shared tables. Closing it needs the mapping read off a set of levels whose
indices differ in a controlled way, not inferred from one level or from a sample
small enough to produce a false correlation.

Implementing it on a guess would write wrong colours into a ROM, which is the
failure this section exists to avoid.
