# A second MWL implementation, and what it corroborates

Source: <https://github.com/YungRaj/lunar-magic>, `crates/lm-level/src/mwl/palette.rs`
and `crates/lm-app/src/native_level_assets_controller/mwl_export.rs`.

## What this source is, and how far to trust it

A Rust project calling itself a clean-room Lunar Magic reimplementation. It is
recent (created 2026-07-24), has one star, one fork, and roughly 55 commits a day
across its first month. That combination warrants scepticism about its byte
layouts, and nothing here is adopted on its authority.

What makes it worth reading at all: it is a **second, independent implementation**
that made the same structural choices this repo made from measurement, and it says
one thing out loud that this repo assumed. Its tests also run Lunar Magic under
Wine (`crates/lm-app/tests/mwl_native_export_wine.rs`), which if genuine means its
layouts were compared against the real tool rather than guessed.

## What it corroborates

Three things this repo derived by measuring Lunar Magic's own ROM writes in
a hack ROM, arrived at independently:

| This repo | Their code |
|---|---|
| section is 8-byte header + 514-byte payload = **522** | `ENCODED_LEN = METADATA_LEN + 2 + COLOR_COUNT * 2` = `8 + 2 + 512` = **522** |
| the payload's **first word is the back area colour** | the `backdrop` field is encoded **first**, before the 256 colours |
| a wrong length is rejected, not padded | `exact_shape_rejects_truncation_and_trailing_data` asserts every length except 522 fails to decode |

So the container shape and the backdrop position are no longer single-source.

## What it claims that this repo does not do

The export path carries this comment:

```rust
// Lunar Magic rotates the installed 257-word payload left by one word when
// populating its 0x202-byte MWL working buffer.
palette.colors.rotate_left(1);
```

That would mean the `.mwl` payload is **not** the ROM payload verbatim - the 256
colours after the backdrop sit in a rotated order - and this repo's
`export_palette`, which copies verbatim, would be writing the wrong order.

It would also explain the disagreement recorded in `lm_mwl_sections_4_5.md`: SMW
Speedruns describes the ROM, where the back area colour is first, and Ankouno
describes the `.mwl`, where it is last. Both right about different artifacts. That
was listed there as "possibility 2" and could not be confirmed.

## Why it is not acted on

The same file argues against its own export comment:

- `from_stored_order` is documented as "Builds a section from the exact
  backdrop-plus-rotated order used by the **native ROM payload**" - i.e. the ROM is
  already in stored order, so rotating on the way out would be wrong.
- The rotation is described elsewhere as being between "stored order" and
  "TPL/display order", which is how palette *editors* present colours. That is a
  display concern and does not obviously belong in a file round trip.
- Their section metadata is `[u32; 2]` with test values `[7, 0x108031]`, while this
  repo writes descriptor 0 and source address 0. Neither source establishes which
  Lunar Magic actually writes.

So the claim is specific but internally inconsistent, from a source of unknown
reliability, and it contradicts a measurement this repo made directly.

## What would settle it

One `.mwl` export from Lunar Magic, opened as hex, compared against the same
level's ROM palette. The question is now narrow: is the 514-byte payload identical
to the ROM's, or is it the ROM's 256 post-backdrop colours rotated by one?

That single comparison would confirm or refute the rotation, confirm the metadata
words, and close the section-4 ordering question for good. It is the same file
that was asked for earlier, and the question it would answer is now much smaller.
---

## Section 5: the same source disagrees with the specs on the record

`crates/lm-level/src/entrance/mwl.rs` decodes the 8-byte record as:

```rust
index:                  u16::from_le_bytes([bytes[0], bytes[1]]),
position_and_method:    bytes[2],
y << 5 | screen:        bytes[3],
destination_flags:      bytes[4] & !8,
x_and_overworld_flags:  bytes[5] & 0xf0,
x:                      bytes[5] & 0x0f,
additional_flags:       bytes[6],
reserved:               bytes[7],
```

That is a **decomposition into named fields**, not the three lane bytes this repo
reads. `lm_mwl_sections_4_5.md` records two independent specs agreeing on the lane
layout byte for byte - bytes 2, 3 and 4 are `$05FA00`, `$05FC00` and `$05FE00` -
and `sugar700` agrees on those three while calling bytes 5-7 padding. This source
agrees with neither on the middle bytes.

So section 5's record now has three readings and no way to choose between them
from here.

### The destination

The more interesting difference. Their decode does:

```rust
destination_level: target_level,
```

The destination is **not read from the record at all** - it is supplied by the
level being imported into. That is exactly what `lm_mwl_sections_4_5.md` calls
"implied by the level ID", the reading this repo examined and rejected: taken
literally it means a secondary exit exported from level A and imported into level
B points back at B, which contradicts how SMW destinations work.

This repo's `import_level` therefore leaves the `$05F800` lane untouched rather
than writing a byte it cannot resolve. This source writes it, from the target.

Both are defensible and they produce different ROMs. Settling it needs the same
artifact: one `.mwl` with a secondary exit, opened as hex. If the record's bytes
2-6 look like three lane values, the specs are right and this source's
decomposition is not. If they look like the fields above, the reverse.
