# Third-party notices

The source code of `disk_usage` is licensed under the [MIT License](LICENSE).
The compiled binary also contains the material below, which keeps its own license.

## Embedded fonts

The build takes four fonts from the
[`epaint_default_fonts`](https://github.com/emilk/egui/tree/main/crates/epaint_default_fonts)
crate (0.34.3), compresses them without changing their contents, and embeds them in the binary.
The font files are not stored in this repository.

| Font | Copyright | License |
| --- | --- | --- |
| [Ubuntu Light](https://design.ubuntu.com/font) 0.83 | Copyright 2011 Canonical Ltd. Ubuntu and Canonical are registered trademarks of Canonical Ltd. | [Ubuntu Font Licence 1.0](licenses/Ubuntu-Light-UFL-1.0.txt) |
| [Hack Regular](https://github.com/source-foundry/Hack) 3.003 | Copyright (c) 2018 Source Foundry Authors. Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved. | [MIT and Bitstream Vera License](licenses/Hack-LICENSE.md) |
| [Noto Emoji](https://github.com/googlefonts/noto-emoji) 1.05 | Copyright 2013 Google Inc. All Rights Reserved. Noto is a trademark of Google Inc. | [SIL Open Font License 1.1](licenses/NotoEmoji-OFL-1.1.txt) |
| [emoji-icon-font](https://github.com/jslegers/emoji-icon-font) 1.1 | Copyright (c) 2014 John Slegers | [MIT](licenses/emoji-icon-font-MIT.txt) |

The Ubuntu Light and emoji-icon-font texts are copies of the files in the `epaint_default_fonts` crate
and were checked against the original projects. The Hack text comes from the Hack repository, and the Noto
Emoji text from [Google Fonts](https://github.com/google/fonts/tree/main/ofl/notoemoji), where the copyright
line (Google LLC) differs from the one inside the font (Google Inc.).

The Korean font used for Hangul names is read from the system at run time and is not embedded.

## Rust crates

The binary statically links the crates listed in [`Cargo.lock`](Cargo.lock). Each crate declares its
license in its own `Cargo.toml`. On Linux they are all under permissive terms (MIT, Apache-2.0,
BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD, Unlicense or Unicode-3.0, often as a choice of several).
Their license texts are not collected in this repository. Anyone who distributes a compiled binary
needs to include them along with this file and the `licenses/` directory.

To list the crates and their licenses:

```bash
cargo tree --locked -e normal --prefix none --format '{p} {l}' | sort -u
```
