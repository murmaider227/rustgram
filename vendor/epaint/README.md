# epaint 0.37.0 with right-to-left text and joined letters

The source of [epaint](https://github.com/emilk/egui/tree/0.37.0/crates/epaint) 0.37.0 as published on crates.io (MIT or
Apache-2.0, see `LICENSE-MIT` and `LICENSE-APACHE`), without its benches and lint settings.

**Why it is here.** epaint shapes text with `harfrust`, but it does not know the Unicode bidirectional algorithm: Arabic,
Persian and Hebrew words stood in the wrong order, and the glyphs of a right-to-left run did not match the chars of the text,
so the cursor and selections went wrong. Upstream has no support in 0.38.1 either
([emilk/egui#1016](https://github.com/emilk/egui/issues/1016)). It cannot be added from outside: glyphs get into the font
atlas and into a `Galley` only through private functions, and `egui::TextEdit` moves the cursor with methods of `Galley`.

**What is changed.** Text without a char of such a script takes the code of upstream (`needs_complex_layout`), but for the two
faults below.

- `src/text/bidi.rs` is new: levels, runs, clusters, visual order, places of the cursor. Its head explains the steps. Fonts with
  Arabic letters but without rules for joining them (GNU Unifont) get the presentation forms of Unicode, which `harfrust` leaves out.
- `src/text/text_layout.rs`: calls it; a line never breaks inside a cluster; backgrounds and lines under and through the text go
  through the glyphs from left to right.
- Two faults of upstream in `src/text/text_layout.rs`, for all text: where a font has more images than the text has chars (a
  lone mark on a dotted circle), every later char had a wrong number, so such text goes through `bidi.rs` too; and
  `LayoutSection::leading_space` moved later rows of the paragraph to the left or put an empty row between them.
- `src/text/text_layout_types.rs`: `Row::rtl`, `Row::complex`, `Row::extra_glyphs`, `Glyph::rtl`, `Glyph::cluster_tail`; the cursor
  methods of `Row` and `Galley` ask `bidi.rs` in such rows.
- `src/batch.rs` is new, called from `src/tessellator.rs`: shapes that touch nothing painted in between go into an earlier
  mesh with their texture, so a chat of thirty rows is a few draw calls instead of a hundred. The pixels are the same; the
  tests are `crates/tg-ui/src/draw_call_tests.rs`.
- `src/shapes/text_shape.rs`, `src/text/mod.rs`, `Cargo.toml`: the new fields, the module, and `unicode-bidi` and `unicode-script`,
  which the program contained before.

Changed places are marked with `Rustgram:`. The tests are `crates/tg-ui/src/bidi_tests.rs`.

**With a new egui.** The version must be the one egui asks for, else Cargo does not use this folder. Copy the new source here,
apply the difference to the old one again and run the tests.

**When it goes.** As soon as egui lays out right-to-left text itself: remove this folder and the `epaint` line of
`[patch.crates-io]` in `Cargo.toml`.
