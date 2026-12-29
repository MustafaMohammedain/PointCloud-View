<p align="center">
  <img src="assets/icon-animated.svg" width="92" height="92" alt="PointCloud View logo">
</p>

<h1 align="center">PointCloud View</h1>

<p align="center">
  Desktop viewer for point clouds, written in Rust with <code>eframe</code>/<code>egui</code>,
  <code>wgpu</code>, <code>laz</code>, <code>brotli</code>, <code>glam</code>, <code>bytemuck</code> and <code>rayon</code>.
</p>

<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="#supported-formats">Supported formats</a> ·
  <a href="#why-it-is-fast">Why it is fast</a> ·
  <a href="#tools">Tools</a> ·
  <a href="#keys">Keys</a> ·
  <a href="THIRD_PARTY_NOTICES.md">Third-party notices</a> ·
  <a href="LICENSE">License</a>
</p>

![PointCloud View streaming the 10.7M-point Autzen Stadium COPC dataset in dark mode](docs/images/preview.png)

## Get started

**Windows 10 / 11 (64-bit):**

1. Download **`PointCloud-View-0.3.0-Windows.zip`** from **[Releases](https://github.com/MustafaMohammedain/PointCloud-View/releases/latest)** and extract it.
2. Run **`PointCloud View.exe`** (optionally run `Create Desktop & Start Menu Shortcut.cmd` to add shortcuts).
3. Requires a graphics card with a Vulkan driver (included in current NVIDIA, AMD, and Intel drivers).

No Python, Conda, or extra runtime DLLs are needed.

## Supported formats
| Format | How it opens |
|---|---|
| **COPC** (`.copc.laz`) | At once, whatever its size. Points are read while you look at them. |
| **Potree 2.0** (folder, or its `metadata.json`) | At once. `DEFAULT`, `UNCOMPRESSED` and `BROTLI`. |
| **LAS / LAZ** 1.0 to 1.4 | Read completely, with all points if they fit into the free memory. Otherwise 1 of N, and the window says so. |
| **E57** | All scans, put in place by their poses. |
| **PLY** | Text and binary, Gaussian splats too (as points). |
| **PCD** | `ascii`, `binary` and `binary_compressed`. |
| **PTS, PTX, XYZ, TXT, CSV, ASC** | Columns are found by their names, or by their values. |

**Links:** COPC files and Potree 2.0 clouds open straight from `https://` or `s3://` addresses, signed S3 and Azure links included. Only the parts that you look at are downloaded.

## Why it is fast
1. **Streaming octree.** Only the header and the first page of the octree are read before the window shows something. Nodes are decoded by background threads, the most important ones first (`src/stream.rs`, `src/lod.rs`).
2. **Small, exact points.** A point takes 16 bytes on the graphics card. Its position is stored in 21 bits per axis inside its node, so there is no jitter with UTM coordinates (`src/packed.rs`).
3. **Level of detail.** Nodes are refined until the points are 1.2 pixels apart, within a limit for points and memory. While the view moves, slower graphics cards get fewer points (`src/cloud.rs`).
4. **Closed surfaces.** Every point is as large as the space around it, small gaps are closed, and eye-dome lighting makes shapes stand out (`src/renderer/`).
5. **Nothing is drawn twice.** At rest the last picture is reused. Colours, classes, the height slice and the clipping box are applied by the graphics card.

## Tools
- **Values of a point (`P`):** exact coordinates and all attributes, read from the file again.
- **Findings:** points (`A`) and boxes along a section (`B`) with category, severity, title and notes. They are saved by themselves in `<name>.inspection.json` next to the cloud, the format of Point Cloud Viewer 2.2. Where that is not possible (links, read-only folders), they go to `Documents\PointCloud View`.
- **Measure (`D`)** distances in 3D, across and up.
- **Profile (`H`)** between two points, with every point of the strip.
- **Height slice (`Z`):** a slider with two handles beside the view, to look at the ground, the canopy or one floor.
- **Clipping box (`C`)**, also to show what is outside of it.
- **Picks at full density:** with a tool in hand, the finest points under the cursor are read first, also when you are far away.
- **Picture (`Ctrl+S`):** the view as a PNG file with twice the resolution of the screen.

## Keys
| Key | Action |
|---|---|
| Drag / right drag / wheel | Turn around the point under the cursor / move / zoom to the cursor |
| Double-click | Put a point in the middle |
| `V` `P` `D` `H` `A` `B` | Navigate, values, measure, profile, point finding, box finding |
| `Z` / `C` | Height slice / clipping box |
| `F` / `1` `2` `3` / `O` | Whole cloud / plan, front, side / parallel view |
| `Del` / `Ctrl+Z` | Delete the chosen finding / take it back |
| `Ctrl+O` / `Ctrl+Shift+O` / `Ctrl+L` | Open a file / a Potree folder / a link |
| `Ctrl+S` | Save a picture |
| `\` / `F1` / `Esc` | Panel on or off / all keys / step back |

## Build and command line
- **Build from source:** `cargo build --release` (or double-click `Rebuild Release.cmd` for offline rebuilds with Rust and the Visual Studio C++ Build Tools).
- **Tests:** `cargo test --release --offline`
- **Shortcuts:** `Create Desktop & Start Menu Shortcut.cmd`
- **Describe a cloud:** `"PointCloud View.exe" --info <file, folder or link>`
- The program needs a graphics card with a Vulkan driver. The current drivers from NVIDIA, AMD and Intel contain it.
- Settings and the list of recent clouds are in `%APPDATA%\PointCloudView`.

## License and warranty

PointCloud View is free software licensed under the **GNU General Public License v3.0 or later** —
see [LICENSE](LICENSE).

This program is distributed in the hope that it will be useful, **but without any warranty**;
without even the implied warranty of merchantability or fitness for a particular purpose. See
Sections 15–16 of [LICENSE](LICENSE) for full details. Third-party notices and bundled font
licenses are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [`assets/fonts/OFL.txt`](assets/fonts/OFL.txt).

Screenshot preview depicts the Autzen Stadium COPC dataset from Hobu/PDAL public test data (BSD license; not redistributed in this repository).
