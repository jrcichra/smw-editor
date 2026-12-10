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
