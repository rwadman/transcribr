# License and credits

transcribr, Copyright (C) 2026 Rikard Wadman and contributors.

This program is free software: you can redistribute it and/or modify it under
the terms of the GNU Affero General Public License as published by the Free
Software Foundation, either version 3 of the License, or (at your option) any
later version. It is distributed in the hope that it will be useful, but
WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
FITNESS FOR A PARTICULAR PURPOSE. The full text is in [LICENSE](LICENSE).

The scores you make with transcribr are yours: the license doesn't cover its
output.

The trained symbol detector and text reader (`detector.onnx` and `text.onnx`,
the models the installers bring along) are part of transcribr and are licensed
on the same terms. The models that read titles and names (`ocr-find.onnx` and
`ocr-read.onnx`) are PaddleOCR's, unchanged; see the table below.

## Additional permission

As an additional permission under section 7 of the GNU Affero General Public
License, version 3, you may convey transcribr, or a work based on it, combined
with or together with the Microsoft Visual C++ runtime libraries in object code
form, as Microsoft allows them to be redistributed. You don't have to provide
their source code as part of the Corresponding Source. (The Windows installer
brings these libraries along.)

## Contributions

By contributing, you license your contribution under the same terms, including
the additional permission.

## What transcribr contains

| Component | License | Text |
|---|---|---|
| Rust crates | Permissive licenses and MPL-2.0, per crate | [rust-crates.txt](licenses/rust-crates.txt) |
| [Verovio](https://www.verovio.org), which draws the notation in the app | LGPL-3.0-or-later | [verovio.txt](licenses/verovio.txt), [LGPL-3.0.txt](licenses/LGPL-3.0.txt), [GPL-3.0.txt](licenses/GPL-3.0.txt) |
| [ONNX Runtime](https://onnxruntime.ai) 1.31, which runs the symbol detector and the text reader | MIT | [onnxruntime.txt](licenses/onnxruntime.txt), [onnxruntime-third-party.txt](licenses/onnxruntime-third-party.txt) |
| [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)'s models PP-OCRv5_mobile_det and latin_PP-OCRv5_mobile_rec, which read titles and names on scans, and the latter's list of characters. Copyright (c) PaddlePaddle Authors | Apache-2.0 | [Apache-2.0.txt](licenses/Apache-2.0.txt) |

The templates transcribr recognizes digits, clefs and accidentals by
(`signature_templates.txt` and `digit_templates.txt` in
`crates/transcribr-omr/src/`) are small bitmaps of symbols that
[MuseScore Studio](https://musescore.org) rendered in these fonts:

- Leland, Bravura, Petaluma, MuseJazz and Gonville (MuseScore's Gootville
  version), under the SIL Open Font License 1.1
  ([OFL-1.1.txt](licenses/OFL-1.1.txt));
- Emmentaler (MuseScore's MScore version), from
  [GNU LilyPond](https://lilypond.org), under the GPL version 3 or later with a
  font exception ([GPL-3.0.txt](licenses/GPL-3.0.txt)).

`cargo xtask licenses` regenerates `rust-crates.txt` after a change of
dependencies. After updating Verovio or ONNX Runtime, update their files by hand.
