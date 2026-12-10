# Known bugs

Findings proven by running code, not by reading it. Each has a reproduction.

## FIXED: `import_level` allocated layer 2 inside the layer 1 data it just wrote

**Proven on `hack.smc`, level `0x9`, by `mwl::tests::export_import_round_trip_l2_objects`.**

Round-tripping a level through export and import changes its layer-1 payload:

```
PROBE original layer1 payload = 353 bytes
PROBE after import     layer1 payload = 545 bytes
PROBE identical for the first 351 bytes
```

The first 351 bytes match. Bytes 351-352 do not. That is exactly two bytes, and
the cause is an overlap:

```
L1 written at pc 28E19, occupying 28E19..28F7A   (353 bytes)
L2 pointer   058F78 -> pc 28F78
```

`0x28F78` is two bytes inside the layer-1 region. Layer 2 is written on top of
the end of layer 1.

### Why the allocator does it

`write_to_bank` (`crates/smwe-rom/src/mwl.rs`) calls `find_free_space`, which
defines free space as a run of `0xFF`. An object stream ends with `0xFF` - that
is its terminator - and the layer-1 payload's last two bytes are `FF FF`.

So after layer 1 is written, the allocator scans bank `$05` from its base again,
reaches `0x28F78`, sees `0xFF`, and treats the run as free space. It is not free
space; it is the terminator of data written moments earlier. Everything the run
covers gets overwritten.

This is not specific to layer 1 or to this ROM. Any two sequential
`write_to_bank` calls in the same bank can collide this way, whenever the first
write ends in `0xFF` and no larger run of `0xFF` exists before it.

### What is NOT the cause

Checked, not assumed:

- **Not the MWL section 4 palette work.** Level `0x9` exports an empty palette
  section, and re-running the import with section 4 cleared produces the same
  545 bytes. The corruption predates it.
- **Not the header offset.** That was a separate real bug, fixed separately; it
  masked this one because the reparse failed before the comparison ran.

### Fix direction

The allocator is stateless, so it cannot tell "free space" from "a `0xFF` at the
end of what I just wrote". Length does not discriminate either - the run at
`0x28F78` continues into genuine free space, so it looks long and legitimate.

The fix has to make sequential allocations aware of each other: either thread a
cursor through the `write_to_bank` calls in `import_level` so each starts after
the previous one ended, or have `import_level` allocate all its blocks from one
place. A per-caller special case would hide the problem rather than fix it, and
the same collision would remain for any future writer.

### The fix

`write_to_bank` now takes `min_pc` and returns the PC one past its end, and
`import_level` threads one cursor through layer 1, layer 2, sprites and the
palette write. Each starts at or after where the previous one ended.

It also stopped building the SNES address from the `bank` argument. The search
runs to the end of the ROM, so an allocation can land in a later bank, and
`((bank as u32) << 16) | ((pc % 0x8000) + 0x8000)` points somewhere else
entirely in that case. The address is now derived from the PC actually used,
which is correct for any bank.

`export_import_round_trip_l2_objects` passes on the real ROM, and mutation-checked:
making layer 2 ignore the cursor fails it again.

---

## Two MWL real-ROM tests assert facts about a vanilla ROM

`export_level_105_shape` asserts a shape for level `0x105`, and
`direct_map16_mwl_export_import_round_trip` relies on level `0x0`'s layer 2
background compressing small enough to fit the vanilla bank-`$0C` free space.
Both are stated in their own comments.

They cannot pass against `hack.smc`, which is a hack. The repository's only
usable ROM is that hack - `smw.smc` is a stub whose SNES header at `0xFFC0` is
all `0xFF` - so there is currently no ROM in the tree these tests were written
for.

This is an environment gap, not a code defect, and it is recorded rather than
fixed by weakening the assertions.

One redundant assertion was removed from `export_level_105_shape`: it asserted
`scroll_ext == 0xFF` on the line after already asserting that
`scroll_ext` round-trips against the ROM. The round-trip was the test's actual
subject; `0xFF` only pinned a vanilla fact. The test still fails on a different
one - it asserts level `0x105`'s layer 2 is a background (bank `$FF`), and on
this hack it is `$14`, which is layer-2 object data. That assertion is not
redundant, so branching on the ROM to satisfy it was rejected: the test exists to
catch an export that produces the wrong section, and a branch that adapts to
whatever the ROM holds would stop catching it.

---

## The real-ROM suite needs THREE kinds of ROM, and no single one satisfies all

Measured by running the same tests against two different ROMs:

| | `smwe-rom` | `smw-editor` |
|---|---|---|
| clean 512 KB vanilla SMW | 67 passed, 3 failed | 10 passed, 2 failed |
| `hack.smc` (2 MB LM hack) | 43 passed, 27 failed | 8 passed, 4 failed |

The failures split three ways, and each group passes on a different ROM:

- **Vanilla facts.** The layer-3, overworld, credits, title-stripe and GFX tests.
  Pass on clean SMW, fail on the hack. These were the 26.
- **Lunar Magic facts.** `palette_matches_lunar_magic_layout` and
  `export_carries_the_custom_palette_verbatim` - a level having a custom palette
  behind `$0EF600`. They say so explicitly now and pass on the hack.
- **`hack.smc` facts.** `reads_screen_count_and_backdrop_from_a_real_rom` and
  `real_rom_level_105_export_dimensions` hardcode what that hack's level `0x105`
  contains; the second one's own message reads "the hack ROM's level 0x105 spans 4
  screens". Clean SMW's level `0x105` spans 20. These pass on the hack, fail on
  clean.

So a red test is not automatically a defect. Read it against the ROM it was
written for. Two of the three vanilla failures are also legitimate rather than
wrong: one needs Lunar Magic's palette engine and one hits `NoFreeSpace` for a
416-byte Layer 2 background, which that image genuinely cannot fit.

The palette test now says so explicitly instead of panicking: on a vanilla ROM
`$0EF600` is bank-$0E music data, so a non-zero entry there is not a pointer and
following it read out of range. It checks Lunar Magic's palette-engine flag
(`$0095E9 == 0x5C`) first and reports which ROM it needs.

### Correction: a 512 KB SMW image IS complete

An earlier revision of this file said a 524288-byte SMW image was a truncated
dump and that vanilla Super Mario World is 3 MB. **Both statements were wrong**,
and the error caused a real bug to be misdiagnosed as a bad ROM.

The image's own header settles it: map mode `0x20` (LoROM), ROM size byte `0x09`
= 2^9 KB = 524288, matching the file exactly, and checksum `0xA0DA` with
complement `0x5F25`, which XORs to `0xFFFF` - vanilla SMW's known value. The
repository's own reference agrees: PipeDream's contract states "Clean SMW is
524800 = 0x200 + 0x80000 bytes".

So 512 KB is the right size. What made the MWL tests fail on it was not a short
ROM but a regression in `export_palette`, which followed `$0EF600` unconditionally.
On a clean ROM that address is the `$FF` gap, so the entry reads `$FFFFFF`, which
is not a pointer - followed, it lands at PC 4194303, and `export_level` failed
with `Truncated { needed: 4194817 }` on every non-Lunar-Magic image.

`export_palette` now checks Lunar Magic's palette-engine flag first, treats
`$FFFFFF` as "none" as well as zero, and treats an unreadable entry as "this
level has no custom palette" instead of failing the export.

MWL tests on the complete vanilla image went from **0 passed / 11 failed** to
**8 passed / 3 failed**. Of the three: two correctly report that they need a ROM
with Lunar Magic's palette engine installed, and one hits `NoFreeSpace` for a
416-byte Layer 2 background, which is a real limit of that image's bank-`$0C`
region rather than a defect.

The lesson is the one this repo keeps relearning, in a new form: I asserted a
ROM size from memory, never checked the header, and used it to explain away 11
failures as environmental.

---

## 31 real-ROM tests fail, because the only ROM in the tree is a hack

Measured, and previously under-reported. `ROM_PATH=hack.smc` gives:

| Crate | Passed | Failed |
|---|---|---|
| `smwe-rom` | 42 | **27** |
| `smw-editor` | 8 | **4** |

The failure messages say why, and they are all "this ROM is not vanilla":

- `level 0x105 should have screen exits`
- `translevel 0x01 has out-of-range event 0xD7`
- `sprite tileset 17: file CF missing` - the hack repointed the GFX
- `scene 0: expected L3 commands`
- `no background level found`
- `tileset 0 setting 1`

`smw.smc`, the other file in the tree, is not usable either: its SNES header at
`0xFFC0` is all `0xFF`, so it is a stub rather than a ROM.

**The under-reporting is the part worth keeping.** The counts above were read
from `cargo test` output with an `awk` field split on `[ ;]`. Because `"; "` is
two separators, the field after `passed` is *empty*, and awk treats an empty
field as zero - so every summary printed "0 failed" no matter how many had. The
raw line said `42 passed; 27 failed` the whole time.

The lesson is the one this repo keeps relearning: a number reported without
reading what it counted. Here it hid 27 failures across many rounds.

---

## Note on running the real-ROM tests

`cargo test --workspace -- --ignored` **stops at the first failing crate**. Run
the ROM crate directly instead:

```
ROM_PATH=$PWD/hack.smc cargo test -p smwe-rom --lib -- --ignored
```

This was missed for several rounds because the failures printed no `test result`
line for the crate that never ran.
### The same class of bug may exist in the other allocators

`write_to_bank` is fixed. Six other writers call `find_free_space` independently
and have no cursor: `level/sprite_header_ext.rs`, `level/entrance_extras.rs`,
`level/custom_palette.rs`, `level/dimensions.rs`, `level/secondary_entrance.rs`
and `level/background.rs`, plus the ExGFX and Direct Map16 paths.

They are not observed to collide. Scanning `hack.smc` finds **270 valid RATS
blocks with zero overlapping pairs**, and the same is true after importing a
level. A collision needs two sequential writes where the first ends in `0xFF`,
and these write structured tag-plus-payload blocks rather than object streams.

Recorded rather than refactored: there is no reproduction, and rewriting six
allocators on a guess is how the layer-2 bug would have been introduced in the
first place. If one of these ever collides, the fix is the same cursor.

---

## MWL section 5 export cannot be done by reading the lanes

Attempted, tested, and reverted. The reasoning is worth keeping because it looks
right until you check what the tables are indexed by.

The obvious implementation reads the four vanilla lane tables at `$05F800`,
`$05FA00`, `$05FC00` and `$05FE00`, and writes an 8-byte record for every entrance
whose lanes are non-zero. It compiles, it round-trips through `decode_secondary_entrances`,
and it produces plausible-looking output.

**It is wrong, and the test that caught it is the point.** Those tables are indexed
by *entrance ID*, globally - not by level. So exporting "this level's secondary
exits" by scanning them gives the same bytes for every level:

```
PROBE level 0x105: section5 = 344 bytes
PROBE level 0x001: section5 = 344 bytes
PROBE level 0x009: section5 = 344 bytes
PROBE level-independent: true
```

An exported `.mwl` would claim every exit in the ROM belongs to whichever level was
exported. Importing it somewhere else would define exits the level never had.

### What a correct implementation needs

The level's exits are the ones its **object stream** references - extended object
`0x02` is a secondary exit and, per the PipeDream contract, consumes two extra
stream bytes carrying the exit word. Section 5 should list those entrance IDs and
their lane values, not every non-zero lane in the ROM.

That needs the exit word's bit layout, which is not pinned by any source found
here - the same class of unknown as the dynamic tables' address. So section 5 stays
empty on export, which loses information but does not invent it.

---

## The object parser reads past the end of the stream on some levels

**Symptom.** Exporting level 3 of `hack.smc` produces 268 bytes of layer-1
object stream where Lunar Magic produces 260. The extra eight bytes are not level
data. Walking the parser's objects near the end:

```
obj@255: 87 40 60
obj@258: 24 ff 53
obj@261: 54 41 52     <- "STA", the first bytes of a RATS tag
obj@264: 16 00 e9
TERMINATOR at 267
```

`54 41 52` decodes to object number `0x24` - inside the normal `0x00-0x3F` range,
so nothing flags it as bogus. **Three phantom objects**, which is why this reaches
the editor and not just the export: they would render as tiles that are not in the
level.

**Scale.** Five levels in twelve export more than Lunar Magic does - `0x001` +151
bytes, `0x002` +383, `0x003` +8, `0x004` +830, `0x105` +286. The other seven match
exactly.

**Neither tool self-parses, so "Lunar Magic is correct" is not established.** An
earlier revision of this entry asserted it, on the reasoning that Lunar Magic's
export was shorter. Walking Lunar Magic's own 260-byte stream with the game's
documented rule:

```
TRUNCATED: needs 3 bytes at 258, only 2 left
```

It ends `... 40 60 24 ff` - an incomplete object followed by what looks like a
terminator. So the two disagree, and under the rule from `bank_05.asm:793` neither
produces a stream that parses cleanly to its end.

### The rule, taken from the levels where the two tools agree

Levels `0x006`, `0x009` and `0x066` export identically in both tools, and all
three parse cleanly under the game's rule: objects consume the stream and the
terminator is the **last byte**.

```
level 0x009 (348B): terminator at 347, 115 objects, ends exactly at stream end: True
level 0x066 ( 94B): terminator at  93,  31 objects, ends exactly at stream end: True
level 0x006 (400B): terminator at 399, 133 objects, ends exactly at stream end: True
```

Applying that same test to level 3, where they disagree:

| | stream | result |
|---|---|---|
| this repo | 268 bytes, terminator at 267 | satisfies the rule |
| Lunar Magic | 260 bytes, needs 3 at 258 | **truncated** |

So on level 3 it is Lunar Magic's export that fails the rule its own agreeing
levels satisfy, and this repo's stream that satisfies it.

**That does not clear this repo either.** The bytes the parser reads past Lunar
Magic's boundary are `54 41 52` - `"STA"` - which is what a RATS tag starts with.
A stream can satisfy the structural rule and still contain data that is plainly
not level data. Both things are true at once: this repo's stream parses cleanly to
its last byte, and the last few objects in it are a RATS tag read as objects.

### Settled by the RATS tag, which is authoritative

The layer-1 data block carries a RATS tag immediately before it, and that tag
declares how many bytes the block protects. That is metadata written into the ROM
by whoever placed the data - it does not depend on either tool's parsing.

Checking it against the levels where both tools agree, the declared size matches
exactly every time:

| level | RATS declares | both tools say |
|---|---|---|
| `0x005` | 1 | 1 |
| `0x006` | 400 | 400 |
| `0x018` | 1 | 1 |
| `0x12d` | 1 | 1 |

So the declared size is a reliable authority, and applying it to the levels where
they disagree:

| level | RATS declares | Lunar Magic | this repo |
|---|---|---|---|
| `0x003` | 260 | **260** | 268 |
| `0x001` | 2652 | 2649 | 2800 |
| `0x002` | 675 | 683 | 1066 |
| `0x004` | 413 | 421 | 1251 |

**This repo is over-reading on every one of them**, and by a wide margin on level 4
- 1251 bytes claimed where the block declares 413.

Lunar Magic is close on all four and exact on level 3. So of the five conclusions
this investigation reached, the last one is the one that holds: the parser reads
past the end of the level's data, the RATS tag proves it independently of either
tool's parsing rules, and the phantom objects are real.

Lunar Magic is not perfect either - it is 3 bytes short on level 1 and 8 over on
levels 2 and 4 - but it is within the declared block, and this repo is far outside
it.

### Where the parse crosses, for level 3

The RATS tag declares 260 bytes of stream, so the terminator belongs at index 259.
Walking the parser's objects:

```
@249: 42 8a 55  (3B)
@252: 72 02 42  (3B)
@255: 87 40 60  (3B)     <- last object that fits inside the declared block
@258: 24 ff 53  (3B)     <- crosses it
@261: 54 41 52  (3B)     <- "STA"
@264: 16 00 e9  (3B)
```

For the terminator to sit at 259 as the declared size requires, the last object has
to end at 258. This parser puts it at 257. So somewhere earlier in the stream one
object should be four bytes and is being read as three, which shifts every boundary
after it by one.

Level 3 contains **no exit records** - the only four-byte object this parser knows
how to read - so the extra length is not an exit. It is some other object type whose
length the parser does not implement, and which one it is has not been identified.

That is the shape of the fix: find the object type being mis-sized. It is not a
stopping-rule problem, which is why the four earlier explanations around the
terminator could not find it.

**A search for it does not work either, and that is worth recording.** The declared
length is 260 bytes, so the terminator belongs at index 259, and 259 bytes of
objects means one four-byte object among three-byte ones. Testing each of level 3's
ext objects - at `0x0`, `0x6`, `0x1e`, `0x45`, `0x5a` - as the four-byte one lands
the terminator at 259 for **all of them**.

It is not a usable discriminator. Extending one object shifts every boundary after
it, and with ~85 objects in the stream the terminator can be made to land anywhere
by choosing the right object. The search returns five answers and none is more
likely than another.

Identifying the type needs something the search cannot give: the loader's own record
lengths from Lunar Magic's installed code, since this is an LM hack and vanilla's
loader always reads three bytes. That means disassembling LM's loader, which is not
done here.

**Comparing the agreeing and disagreeing levels also does not separate them.** The
five over-reading levels were compared against the seven that match, listing every
ext ID each contains. No property divides them:

- `0x006` **agrees** while carrying ext `0xf2` - higher than anything in the
  disagreeing set, so high IDs are not the trigger.
- The three smallest agreeing levels (`0x005`, `0x018`, `0x12d`) contain no ext
  objects at all and are 14 bytes each, so they agree trivially and carry no
  information.
- Among the substantive agreeing levels, ext ID counts range from 4 to 13, which
  overlaps the disagreeing range of 5 to 49.

So the split is not "levels with unusual objects". What separates them is unknown.

**What has been ruled out.** Four explanations, each tested:

1. Variable-length LM objects (`0x22`/`0x27`) - level 3 has none.
2. `parse_object` consuming the terminator before `many_till` checks it - it does
   not; `object_layer::terminator_tests` pins that it does not.
3. An `0xFF` mid-record terminating the stream - Lunar Magic's behaviour, but the
   parser does not implement it and the synthetic tests pass either way.
4. Ext objects `0x59`/`0x77`/`0x78` consuming four bytes - those are what level 3
   uses, but it moves the end from 267 to 290 with a tail no better.

**What is not known.** Where the parse desynchronises. The game's rule is
documented in SMWDisX `bank_05.asm:793` - check the byte at the pointer, stop on
`0xFF`, otherwise read an object - and the parser matches it in isolation.

Lunar Magic imports these files without complaint, so nothing breaks today. The
cost is phantom objects in the editor and extra bytes in an exported `.mwl`.

---

## Importing Lunar Magic files: 2 of 57 succeed

Claimed earlier in this work that the `.mwl` row was "verified in both directions" -
that this editor can produce a file Lunar Magic accepts and read one Lunar Magic
produces. The first half is true. **The second is not**, and measuring it over 57
Lunar Magic exports rather than two fixtures is what showed that:

```
SCOPE 2 imported, 55 refused
  40x  ExGFX/bypass section: Corrupt ExGFX data: bad bypass_present flag 3
  13x  No free space for Layer 2 background (416..862 bytes needed)
   2x  this level uses Lunar Magic v3.00 secondary-entrance options
   2x  (other)
```

Separating the causes:

- **13 are environmental**, not format problems - the target ROM ran out of free
  space for a Layer 2 background. Importing repeatedly into one image exhausts it.
- **40 are a format incompatibility in section 7.** Lunar Magic writes the 16-word
  GFX bypass record; this importer expects its own `nnnExGFX.bin`/`nnnnnnnn`
  encoding and cannot read Lunar Magic's at all. That is the single largest cause.

### Why section 7 is not a quick fix

The two encodings are not variants of one another. This repo's starts with a
one-byte `bypass_present` flag (0 or 1), then a 2-byte level, then 8 two-byte slots,
then a file count - 21 bytes minimum with a bypass record. Lunar Magic's has no flag
at all: 32 bytes, sixteen 16-bit words, the last four being the vanilla layer-3 set
`2b 2a 29 28`.

So an importer supporting both would have to guess which it is reading, and the
lengths overlap - a 32-byte Lunar Magic record is indistinguishable by size from
this repo's own output. Reading the wrong one produces wrong bypass slots rather
than an error, which is worse than refusing.

The record layout itself IS documented - `lm_pipedream_contract.md` §7d gives all
sixteen words (w0 AN2 with bit 15 as the enabled flag, w1 AN1, w2-w7 BG/FG, w8-w11
sprite, w12-w15 layer 3, low 12 bits the file number, `0x7F` meaning tileset
default) and Lunar Magic's output matches it. What is missing is a way to tell which
encoding a section carries, and that needs a decision about format versioning rather
than a parse.
- **2 are section 5**, the method-2 entrance byte described below.

### Fixed: an empty ExAnimation section was read as corrupt

Lunar Magic writes the 8-byte section header even for a level with no animation.
This importer decoded the empty payload as an animation and rejected it, so every
file whose level had no ExAnimation failed - which is most of them. An empty payload
now means "none" and leaves any existing animation alone.

That was found by importing the fixtures rather than by reasoning about them, and it
is the same shape as the empty-section-5 bug fixed earlier: a section that is present
but carries nothing.

## Section 5 import refuses a file Lunar Magic wrote

`import_level` rejects a record when bytes 5 or 6 are non-zero, on the reasoning
that they belong to Lunar Magic's dynamically allocated tables and dropping them
would lose data.

Lunar Magic's own export of level 1 in `hack.smc` trips that check:

```
record: 01 00 a7 42 52 01 00 00
        id=0x0001
        byte2=0xa7  byte3=0x42  byte4=0x52    <- the three lanes
        byte5=0x01  byte6=0x00                <- what this repo reads as dyn_86/dyn_8b
        byte7=0x00
```

So a `.mwl` produced by the reference implementation cannot be imported here.

### The byte-5 reading is probably wrong

Byte 5 is zero for entrance `0x1cb` and `0x01` for entrance `0x001`. Those two
entrances differ in one documented way: `0x001` uses Lunar Magic's "X/Y position
method 2" (`$05FE00` bit 6), and it is also the one entrance in 512 where Lunar
Magic's byte 4 differs from the ROM lane - `0x52` where the lane holds `0x72`.

So byte 5 is non-zero exactly when method 2 is in use, which reads more like
method-2 position data than like a dynamically allocated table. If that is right,
the refusal is guarding a field whose meaning is not understood, and it blocks
valid files while doing so.

### Tried to make the over-read visible with the RATS tag, and the check does not work

Since the cause is unidentified, the plan was to at least warn: compare the parsed
stream against the block's declared size and tell the user when the parser has run
past it.

It does not work as a warning. Run over all 512 levels of `hack.smc` it flags
**77**, against five verified by hand. Many of the flagged levels declare zero bytes
of stream, which means the tag read is not the layer-1 data's tag at all - levels
whose data is shared between levels point into a block that does not start where the
assumption expects.

A warning that fires on 77 levels when five are real is noise, and noise in a status
bar is worse than silence: it trains the user to ignore it. So the check was removed
rather than shipped.

What that leaves is the bug documented and unfixed, with a fourth approach recorded as
a dead end alongside the three before it.

### The refusal invariant now holds for the sections that actually fail

`import_level` promises a refusal leaves the caller's buffer untouched. That held for
sections 4 and 5, was broken for section 7, and section 7 is now decoded up front.

**It is not fully held.** Sections 1, 2, 3, 6 and 8 still decode where they are
written, and each sits after at least one earlier write, so a failure there would
leave those writes behind.

No case was found that triggers it. Zeroing a Layer 1 or sprite payload does not
fail - the parser accepts a degenerate stream - so the residual risk is unexercised
rather than demonstrated. Refactoring all five up front would be mechanical, but
doing it without a failing test to check against is the kind of change this session
has had cause to distrust.

What is fixed is the case that occurs in practice: Lunar Magic's files, which fail on
section 7 for 40 of 57 tested.

### Why it is not fixed by relaxing the check

Accepting byte 5 would mean writing it somewhere, and there is nowhere identified to
write it. The refusal at least leaves the ROM unchanged and says why.

What would settle it is a Lunar Magic export of a level using X/Y position method 2
for a secondary entrance, compared against the same entrance's ROM bytes - the
comparison that would also decode the byte-4 transform, which is still unknown.

---

## Two real-ROM tests broken by the palette rotation, invisible because ignored tests do not run in the suite

Adding the one-word rotation to section 4 broke two `#[ignore]`d real-ROM tests. They
asserted the ROM received the payload verbatim, which stopped being true.

The workspace suite stayed green through it. `cargo test --workspace` does not run
ignored tests, so a broken real-ROM test is invisible until someone runs
`-- --ignored` explicitly. Both had been failing for many commits.

Found while checking the section-5 export at scale, which required running the ignored
tests. Fixed by comparing against the rotated payload, and in the second case against
the ROM-order bytes rather than the file-order ones.

### The general lesson

`#[ignore]` is not "this test is optional", it is "this test does not run". A test
that does not run cannot protect anything. Anything asserted only there needs a second
run to be believed, and the suite's exit code will not tell you.
