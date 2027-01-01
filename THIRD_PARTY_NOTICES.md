# Third-party notices

PointCloud View uses only permissive open-source dependencies and bundles no proprietary or copyleft
runtime libraries or DLLs.

## Bundled fonts (`assets/fonts/`)

| Files | Typeface | Copyright | License |
| --- | --- | --- | --- |
| `Outfit-Light.ttf`, `Outfit-Medium.ttf`, `Outfit-Regular.ttf`, `Outfit-SemiBold.ttf` | Outfit (subsetted single weights) | 2021 The Outfit Project Authors ([Outfit-Fonts](https://github.com/Outfitio/Outfit-Fonts)) | SIL Open Font License 1.1 |

The full license text is included in [`assets/fonts/OFL.txt`](assets/fonts/OFL.txt).

## Direct Rust dependencies (`Cargo.toml`)

| Crate | License | Purpose |
| --- | --- | --- |
| `eframe` / `egui` / `wgpu` | MIT OR Apache-2.0 | Native window, UI, and Vulkan rendering |
| `epaint_default_fonts` | (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 | Default fallback fonts |
| `laz` | Apache-2.0 | LAZ point cloud decompression. A copy of version 0.9.3 with corrections for damaged files is in [`vendor/laz`](vendor/laz/README-CHANGES.md) |
| `rayon` | MIT OR Apache-2.0 | Parallel decoding and octree work |
| `glam` | MIT OR Apache-2.0 | Vector and matrix math |
| `bytemuck` | Zlib OR Apache-2.0 OR MIT | Zero-copy GPU buffer casting |
| `rfd` | MIT | Native file and message dialogs |
| `anyhow` | MIT OR Apache-2.0 | Error handling |
| `serde` / `serde_json` | MIT OR Apache-2.0 | Settings, Potree metadata, and findings JSON |
| `brotli` | BSD-3-Clause AND MIT | Potree 2.0 BROTLI decoding |
| `flate2` | MIT OR Apache-2.0 | Unpacking of updates |
| `image` | MIT OR Apache-2.0 | PNG screenshot saving |

All transitive dependencies locked in [`Cargo.lock`](Cargo.lock) use permissive licenses (MIT,
Apache-2.0, BSD-2/3-Clause, Zlib, ISC, BSL-1.0, Unicode-3.0, CC0-1.0, 0BSD, Unlicense), with zero
GPL or required LGPL dependencies.

## Screenshot preview

- `docs/images/preview.png` depicts a 16.4M-point true-color RGB COPC tile of **Ljubljana, Slovenia**
  (`GKOT_462_100.copc.laz`) from Slovenia GURS 2023 national open LiDAR, streamed from Flai Open
  LiDAR Hub on AWS Open Data (not redistributed in this repository).
