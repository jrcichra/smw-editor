# Where this editor's `.mwl` export differs from Lunar Magic's

Measured by running Lunar Magic 3.71 headlessly and comparing its output against
this editor's, section by section, across twelve levels of a hack ROM:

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

## Round-tripping my own export back through Lunar Magic

Tested, and it works: Lunar Magic accepted a file this editor produced.

```
lm.exe -ImportLevel rom.smc mine1.mwl 2
Level 2 imported from C:\Users\Justin\lmtest\mine1.mwl
```

So the shorter sections 6 and 7 described above are **accepted**, not merely
equivalent. That answers whether those differences matter for interoperability:
they do not block an import.

Two caveats found while doing it.

**`-ImportLevel` needs a vanilla ROM.** On a hack ROM - a real Lunar Magic hack
- it opens a GUI file picker and times out, exactly as `lm_pipedream_contract.md`
documents. The import test above ran against a clean 512 KB image.

**The layer-1 stream is not the same length.** Lunar Magic exports 2649 bytes of
object stream for level 1; this editor exports 2800. They agree for the first
2646 bytes, then diverge:

```
LM   at 2646: 02 05 00 3f 40 60 21 ff
mine at 2646: 1f 00 01 02 05 00 3f 40 60 21 ff 53 54 41 52 21 01 de fe ff
```

In the ROM the object stream's first `0xFF` sits at stream offset 2651, and the
bytes after `21 ff` include a run that spells `STAR` but is not a valid RATS tag
(its size/complement pair does not check). So the two tools disagree about where
level 1's object stream ends, and this editor reads roughly 150 bytes past the
terminator into following data.

That is pre-existing behaviour, not something the MWL work introduced.

## The layer-1 length difference is wider than one level

Comparing all twelve exported levels:

| level | Lunar Magic | here | delta |
|---|---|---|---|
| `0x001` | 2662 | 2813 | +151 |
| `0x002` | 688 | 1071 | +383 |
| `0x003` | 273 | 281 | +8 |
| `0x004` | 426 | 1256 | +830 |
| `0x105` | 328 | 614 | +286 |
| the other seven | | | 0 |

Five of twelve differ, always with this editor longer. Level 3 is the clearest:
the two agree for all 265 bytes and then this editor has eight more, which are

```
53 54 41 52 16 00 e9 ff
```

`0x0016 ^ 0xFFE9 == 0xFFFF`, so those eight bytes are a **valid RATS tag** -
another data block read as part of the object stream.

## Two hypotheses tested, both wrong

- *Variable-length LM objects (`0x22`/`0x27`)* - only levels 1 and 4 have those,
  but 2, 3 and `0x105` differ too.
- *`parse_object` consuming the terminator before `many_till` checks it* - levels
  5, 6, `0x18` and `0x12d` have the same `STAR` bytes following their terminator
  and still match, so the trailing bytes alone do not explain the split.

**The mechanism is not established.** What is established is the measurement: five
levels export more layer-1 bytes than Lunar Magic does, and at least one of those
extra bytes is a valid RATS tag belonging to a different data block.

### The parser's terminator handling is not the cause

SMWDisX `bank_05.asm:793` gives the game's rule - check the byte at the pointer,
stop if it is `0xFF`, otherwise load another object:

```text
LDA.B [Layer1DataPtr],Y
CMP.B #$FF      ; If the next byte is xFF, return
BEQ +
JMP LoadLevelData
+ RTS
```

Tested that rule directly against `ObjectLayer::parse`, using level 3's actual
overflow bytes (`53 54 41 52 16 00 e9 ff`) placed after a terminator. The parser
stops correctly in both cases and is now pinned by
`object_layer::terminator_tests`.

So the parser is not over-reading a terminator followed by plausible object data.

**The cause remains unknown.** What is ruled out:

- variable-length LM objects - levels 2, 3 and `0x105` lack them
- the parser consuming the terminator - it does not, and its behaviour matches the
  game's documented rule

### What the bytes actually look like, for level 3

From the ROM, at stream offset 255:

```
87 40 60 24 ff | 53 54 41 52 16 00 e9 ff | 80 41 b0 15 80 c0 15
               ^                          ^
      Lunar Magic stops here    this repo continues, into a RATS tag
```

Lunar Magic ends its export at `... 40 60 24 ff`. This repo's ends at
`... 16 00 e9 ff`, eight bytes later, having read the following data block's tag.

Parsing the same bytes record by record with the game's documented rule - check the
byte at the pointer, stop on `0xFF`, otherwise read an object - puts the terminator
at 267, which is this repo's answer, not Lunar Magic's. So the two disagree about
whether an `0xFF` landing mid-object ends the stream or is consumed by it.

**That is the open question**, and it is narrow: not "where does the parser stop"
in general - that is tested and matches the documented rule - but whether an `0xFF`
inside a multi-byte record terminates the stream. Lunar Magic, the tool everyone
imports into, says no such thing survives; this repo says it is object data.

### The repo is the one that is wrong here, and the cause is still unknown

Earlier in this section I allowed that the repo's 268 might be correct and Lunar
Magic's 260 the outlier. **It is not.** Printing the objects the parser actually
produced, around the end of level 3's stream:

```
obj@255: 87 40 60
obj@258: 24 ff 53
obj@261: 54 41 52     <- "STA", ASCII
obj@264: 16 00 e9 (ext e9)
TERMINATOR at 267
```

`54 41 52` is `"STA"` - the first three bytes of the `STAR` tag that follows. The
parser is reading a RATS tag as objects, which no valid level data looks like. So
Lunar Magic's shorter export is the correct one and this repo over-reads.

**Four explanations tried, all wrong:**

1. Variable-length LM objects (`0x22`/`0x27`) - level 3 has none.
2. `parse_object` consuming the terminator before `many_till` checks it - it does
   not, and `terminator_tests` pins that it does not.
3. An `0xFF` mid-record ending the stream - Lunar Magic's behaviour, but the repo's
   parser does not implement it and the synthetic tests pass either way.
4. Ext objects `0x59`/`0x77`/`0x78` consuming four bytes instead of three - those
   are what level 3 actually uses. Testing it moves the end from 267 to 290 and the
   tail becomes `51 41 16 | 31 92 c2 | 51 e2 c2`, which is not better.

So the parse goes out of sync somewhere earlier in the stream and the last few
objects are garbage. Where it desynchronises is not identified.

This is worth more than a fix would be: the exported `.mwl` carries bytes that are
not level data on five levels in twelve, and the editor's own object view of those
levels is reading past the end. Lunar Magic tolerates the file on import, so nothing
breaks today, but the parser is wrong and that is now on the record.

## The palette IS a function of the header indices - my earlier test asked the wrong question

Levels sharing identical header indices export **byte-identical** palettes:

```
(0,0,0,0): 21 levels -> IDENTICAL output
(7,0,0,0):  3 levels -> IDENTICAL output
```

Across the shared-palette levels sampled, no group with the same indices produced
different bytes. So the four indices do determine the output.

That reframes an earlier negative result. This file reported "no row driven by any
single index", and it was read as evidence the indices might not matter. It does not
show that. Testing whether one index drives one row is a question about whether the
composition is separable - and finding it is not separable says nothing about
whether the indices are the input. They are.

So the shape of the problem is narrower than it was: the palette is a function of
`(bg, fg, spr, back)`, not a function of the indices plus unknown factors. What is
unknown is the function, and two observed groups is not enough to derive it.

What would help is more *distinct* index combinations with their exports - the 21
levels sharing `(0,0,0,0)` add one data point between them, while 21 different
combinations would add 21.

## 84 index combinations produce 15 palettes, and nothing groups them cleanly

Collected one export per distinct header-index combination: **84 combinations**
across the 498 shared-palette levels of a hack ROM.

They produce only **15 distinct palettes**. So the indices are far from a basis for
the output - most combinations share one.

Testing whether any subset explains it:

| grouping | groups | largest group holds |
|---|---|---|
| `bg` alone | 8 | 6 distinct palettes |
| `fg` alone | 8 | 7 |
| `spr` alone | 6 | 8 |
| `back` alone | 8 | 7 |
| any pair | 28-41 | 4-5 |

A grouping explains the output only if every palette lands entirely inside one
group. None does, for any single index or any pair.

The largest palette covers **50 levels**, spanning combinations that agree on `bg`
and differ on everything else:

```
(0,0,0,5) (0,0,0,6) (0,1,0,1) (0,1,2,7) (0,1,3,2) (0,4,5,7) ...
```

while `(0,0,0,0)` alone gets a palette of its own. So `bg` correlates with the
largest group without determining it.

### What this does and does not settle

It does not settle the composition rule, and it corrects the previous section's
enthusiasm. "Identical indices give identical output" is true and was worth
knowing, but it is equally true of any deterministic function of *something else*
that happens to correlate with the indices. With 84 combinations mapping onto 15
palettes and no separable grouping, the header indices are not the whole story.

What the sample does give: the output space is 15 values, not 84, which rules out
any rule needing the full index tuple. Finding the actual inputs needs levels whose
headers differ in one place while the rest of the level is held constant - which
this ROM does not contain, since no two levels differ in exactly one index.

## The palette does not come from the header alone

Tested the rest of the 5-byte level header as a predictor, on the same 84 exports.
A predictor would put each palette entirely inside one group, so the useful figure
is the largest group:

| candidate input | groups | largest group |
|---|---|---|
| `sprite_gfx` (byte 2 low nibble) | 13 | 6 palettes |
| byte 2 high nibble | 11 | 6 |
| full byte 2 | 30 | 5 |
| byte 4 | 39 | 4 |

None reaches 1. Combined with the palette-index results above - 84 combinations onto
15 palettes, no single index or pair separable - the header is not where the
composition comes from.

What is left is that the palette depends on something about the level beyond its
header: the tileset, the graphics, or the content itself. None of those has been
tested because each needs a comparison this ROM cannot supply - two levels differing
in one property while sharing all the others.

Recorded so the next person does not re-run these groupings.

## "Byte-identical to Lunar Magic" holds for 5 of 13 levels, not all of them

The section-4 export was reported as byte-identical to Lunar Magic's. That was
checked against two fixture levels. Checked against all **13** levels of
a hack ROM that have a non-zero `$0EF600` entry:

```
compared=13  identical=5  differ=8
```

The five that match are levels 1, 2, 3, 4 and 6. The eight that do not are 37, 41,
58, 199, 260, 261, 262 and 319.

What separates them is visible in the payloads:

| level | ROM word 0 | Lunar Magic's last word | rotation holds |
|---|---|---|---|
| 1 | `0x7b4b` | `0x7b4b` | yes |
| 2 | `0x62ab` | `0x62ab` | yes |
| 6 | `0x4f07` | `0x4f07` | yes |
| 37 | `0x76d5` | `0x5b9f` | **no** |
| 41 | `0x26c9` | `0x5b9f` | **no** |
| 199 | `0x7b4b` | `0x5b9f` | **no** |
| 260 | `0x7b4b` | `0x7393` | **no** |
| 319 | `0x0000` | `0x7393` | **no** |

For the eight, Lunar Magic's export does not correspond to the blob at the level's
`$0EF600` entry at all. `0x5b9f` and `0x7393` are values from the shared palette
tables, not from those levels' custom blobs.

### The entries are not stale; the mismatch is something else

First hypothesis was that those `$0EF600` entries were left over from levels that
once had a custom palette. **Ruled out.** All thirteen entries point at a valid RATS
blob of exactly 514 bytes:

```
level   pointer     valid RATS   size
   1    $14B834     yes          514
  37    $12EAAA     yes          514
 199    $14A628     yes          514
 262    $12FCA1     yes          514
```

So the data is there and well-formed. What Lunar Magic writes for those eight
matches **neither** the ROM blob verbatim **nor** rotated by one word:

| level | ROM rot-left-1 == LM | ROM verbatim == LM |
|---|---|---|
| 1, 2, 3, 4, 6 | yes | no |
| 37, 41, 58, 199, 260, 261, 262, 319 | no | no |

For the five that agree, one rotation explains it completely. For the other eight,
Lunar Magic's payload is something this importer does not reproduce and cannot
currently explain. The values it ends with - `0x5b9f`, `0x7393` - come from the
shared palette tables rather than from those levels' custom blobs, which suggests
Lunar Magic is exporting what the level actually *displays* rather than what the
`$0EF600` entry holds.

That would make the eight cases levels whose custom palette is present in the ROM but
not in use. Unconfirmed, and it is the shape of a question rather than an answer.

### The level headers do not separate them either

If "custom palette not in use" were the difference, something in the 5-byte primary
header should show it. It does not:

```
MATCH  level   1   f5 20 00 86 10   bg=7 fg=6 spr=0 back=1
DIFFER level 199  e0 20 00 86 00   bg=7 fg=6 spr=0 back=1   <- same indices
DIFFER level 260  e2 20 00 06 10   bg=7 fg=6 spr=0 back=1   <- same indices
```

Level 1 and level 199 carry the same three palette indices, and one of them agrees
with Lunar Magic while the other does not. So the distinction is not visible in the
header, and it is not a palette-index question.

Where that leaves it: the mismatch is real, the data is well-formed, the header does
not explain it, and nothing here identifies it. That is four observations and no
explanation, which is worth more than a guess but is not progress toward a fix.

The claim that stands is narrower: **the rotation is correct for the levels where
both agree, and the export matches on 5 of 13.** Stating it as byte-identical across
the board was wrong, and it was wrong because two fixtures were enough to look
confirmed.
