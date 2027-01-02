<p align="center">
  <img src="assets/icon-animated.svg" width="92" height="92" alt="PointCloud View logo">
</p>

<h1 align="center">PointCloud View</h1>

<p align="center">
  Desktop viewer for point clouds, written in Rust with <code>eframe</code>/<code>egui</code>,
  <code>wgpu</code>, <code>laz</code>, <code>brotli</code>, <code>glam</code>, <code>bytemuck</code> and <code>rayon</code>.
</p>

<p align="center">
  <a href="https://mustafamohammedain.github.io/PointCloud-View/">Website</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#supported-formats">Supported formats</a> ·
  <a href="#the-window">The window</a> ·
  <a href="#colours-and-look">Colours</a> ·
  <a href="#tools">Tools</a> ·
  <a href="#keys">Keys</a> ·
  <a href="#why-it-is-fast">Why it is fast</a> ·
  <a href="THIRD_PARTY_NOTICES.md">Third-party notices</a> ·
  <a href="LICENSE">License</a>
</p>

[![PointCloud View displaying the 16.4M-point Ljubljana Castle & Old Town COPC dataset in true colour](docs/images/preview.png)](https://mustafamohammedain.github.io/PointCloud-View/)

<p align="center">
  <strong><a href="https://mustafamohammedain.github.io/PointCloud-View/">Interactive showcase ↗</a></strong> ·
  <a href="https://mustafamohammedain.github.io/PointCloud-View/#start">3D octree &amp; OKLab demo</a> ·
  <a href="https://mustafamohammedain.github.io/PointCloud-View/#preview">Workspace tour</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="https://mustafamohammedain.github.io/PointCloud-View/#palettes">19 colour palettes</a> ·
  <a href="https://github.com/MustafaMohammedain/PointCloud-View/releases/latest/download/PointCloud-View.exe">Download for Windows ↓</a>
</p>

## Get started

**Windows 10 / 11 (64-bit):**

1. Download **`PointCloud-View.exe`** directly from **[Releases](https://github.com/MustafaMohammedain/PointCloud-View/releases/latest/download/PointCloud-View.exe)** — no installer or extraction needed.
2. Double-click to run (requires a graphics card with a Vulkan driver, included in current NVIDIA, AMD, and Intel drivers).

No Python, Conda, or extra runtime DLLs are needed. Prefer the optional `Create Desktop & Start Menu Shortcut.cmd` script and bundled docs? Grab **`PointCloud-View-<version>-Windows.zip`** from [Releases](https://github.com/MustafaMohammedain/PointCloud-View/releases/latest).

> **Took "Code → Download ZIP" instead?** That is the source code, without the program. Get the file from [Releases](https://github.com/MustafaMohammedain/PointCloud-View/releases/latest), or double-click `Rebuild Release.cmd`: on a computer without Rust, it offers to download the finished program.

<a id="benchmarks"></a>
## Performance vs CloudCompare

[![Side-by-side real-time comparison: PointCloud View vs CloudCompare opening 16.4M-point Ljubljana RGB COPC](docs/images/comparison-poster.jpg)](https://mustafamohammedain.github.io/PointCloud-View/#benchmarks)

<p align="center"><em>▶ <a href="https://mustafamohammedain.github.io/PointCloud-View/#benchmarks">Watch the real-time 1× side-by-side videos (COPC, plain LAZ &amp; plain LAS) on the live showcase ↗</a></em></p>

Time to first interactive frame and peak RAM measured on warm OS cache (**PointCloud View 0.4.8** vs **CloudCompare 2.14.beta (11-15-2026)**):

| Dataset | Format | PointCloud View open | CloudCompare open | Speedup | PointCloud View peak RAM | CloudCompare peak RAM |
|---|---|---:|---:|---:|---:|---:|
| **Netherlands AHN4** (`C_01CZ1`, 90.1M pts, 474.9 MB) | COPC | **1.12 s** | 47.83 s | **42.7×** | **384.4 MB** | 5,659.9 MB (−93.2%) |
| **Ljubljana RGB** (`GKOT_462_100`, 16.4M pts, 154.3 MB) | COPC | **1.19 s** | 11.13 s | **9.4×** | **622.3 MB** | 973.4 MB (−36.1%) |
| **Ljubljana RGB** (16.4M pts, 148.9 MB) | Plain LAZ | **2.41 s** | 10.26 s | **4.3×** | 1,119.1 MB | 970.1 MB |
| **Ljubljana RGB** (16.4M pts, 593.8 MB) | Plain LAS | **0.74 s** | 3.75 s | **5.1×** | 1,108.8 MB | 968.7 MB |
| **Colorado I-70A** (1.64B pts, remote HTTPS) | COPC | **0.78 s** | N/A (full file) | — | **255.5 MB** | — |

*Hardware: Intel Core i7-11800H · NVIDIA GeForce RTX 3080 Laptop 8 GB · 32 GB RAM · Windows 11. CloudCompare timed with `-SILENT -O -GLOBAL_SHIFT AUTO` (excludes dialog clicks and GL upload). Public test files: [AHN4](https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/NL/AHN/AHN4_2020-2022/copc/C_01CZ1.copc.laz), [Ljubljana](https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/SI/GURS/CLSS_2023/copc/GKOT_462_100.copc.laz), [I-70A](https://arpa-i-insights.s3.us-west-2.amazonaws.com/lidar/v1/data/I70A/Dissemination/L3_unified_copc/I70A.copc.laz).*

## Supported formats
| Format | How it opens |
|---|---|
| **COPC** (`.copc.laz`) | At once, whatever its size. Points are read while you look at them. |
| **Potree 2.0** (folder, or its `metadata.json`) | At once. `DEFAULT`, `UNCOMPRESSED` and `BROTLI`. |
| **Tiles** (a folder with clouds, or a `.vpc` file from QGIS or PDAL) | All tiles together as one scene. Thousands of COPC tiles are fine: far away, only some points of each are drawn. Ordinary LAS and LAZ tiles are read completely. If they are too much for the memory, the program asks first, and can open the ones in the middle or some points of all. |
| **LAS / LAZ** 1.0 to 1.4 | Read completely, with all points if they fit into the free memory. Otherwise 1 of N, and the window says so. |
| **E57** | All scans, put in place by their poses. |
| **PLY** | Text and binary, Gaussian splats too (as points). |
| **PCD** | `ascii`, `binary` and `binary_compressed`. |
| **PTS, PTX, XYZ, TXT, CSV, ASC** | Columns are found by their names, or by their values. |

**Large files that are not COPC** take a while, because all of their points are read before anything can be shown. The program says so and points to [COPC Converter](https://github.com/MustafaMohammedain/COPC-Converter), which turns LAS and LAZ into COPC. After that they open at once. The hint can be switched off (Advanced, "Suggest COPC").

**Links:** COPC files, `.vpc` files and Potree 2.0 clouds open straight from `https://` or `s3://` addresses, signed S3 and Azure links included. Only the parts that you look at are downloaded. Other files have to be downloaded completely, and above 1 GB the program asks first.

## Updates
The **ⓘ** button at the top right opens the About window. **Check for updates** asks GitHub for the latest release. If there is a newer one, **Update now** downloads it, compares it with the checksum that GitHub shows, and puts it in the place of the old program. After the restart the open clouds come back as they were.

The program doesn't do this by itself. With **Look for updates once a day** it asks GitHub once a day when it starts, and tells you if there is something new. Apart from that, it only goes online for links that you open.

## The window
- **Left: what you do.** A rail with the tools. The settings and results of a tool open on a card right beside its button.
- **Right: what you see.** One panel: datasets, colour, look, classes, detail. What is rarely needed is folded under Advanced.
- **On the point itself:** a right click offers to measure, start a profile, add a note, clip, slice or hide the class from there.
- **Top right in the view:** Fit, Plan, Front, Side, parallel view, and only the view without anything around it.
- **Start page (`Home`):** the scenes opened last with a small picture. A card brings its scene back as you left it: view, colours, hidden classes, clipping, measurements and profile.

## Several datasets
**Add** (or drop files on the window) shows another cloud together with the first one. Each has a row in the panel: show or hide it (with `Alt`: only this one), facts behind the `i`, fly to it, take it out. Colour by **Dataset** tells them apart, and **Compare** puts two of them on the two sides of a line that you can drag. Clouds are shown at the coordinates in their files. If their coordinate systems differ, the window says so.

## Colours and look
- **Colour by** true colour, height, height and intensity, intensity, class, return, dataset, and for clouds without colours flight line and scan angle.
- **Palettes:** Aurora, Neon, Hologram, Sunset, Lava, Ice and fire, Deep sea, Prism, Dunes, Emerald, Thermal, Candy. The classic ones (Turbo, Viridis and others) are folded below them. Each can be reversed, cut into even steps, or repeated to show small differences in height.
- **Depth shading** makes edges stand out, **relief light** shows the shape of the ground, **contour lines** follow the heights.
- **Hide lonely points** leaves out dust, birds, fog and noise: single points far from any surface, clumps that hang in the air (or below the ground) and touch nothing within about 10 metres, and classes 7 and 18.

## Detail
| Setting | What it does |
|---|---|
| **Automatic** | A point for every pixel. The limits for points and memory follow from the graphics card, the memory of the computer, the number of points, and whether the data comes from a disk, over a network or is in memory anyway. |
| **Highest** | Finer than the screen, for pictures. Movement can be slower. |
| **My own** | Your numbers under Advanced: points at once, finest spacing, memory. |

The program measures how long the card needs. While the view moves, it draws as many points as the card can take without a jerk, but never so few that small things get lost. A still picture has a point for every pixel; if that takes long, it is made in steps and the window stays quick. Pictures follow the beat of the screen. The status at the bottom right says **Full detail**, or **Simplified** when some points had to be left out.

There are no fixed limits: points, memory, reading threads (all processors but one, at a lower priority than the window), the ends of the sliders and the size of saved pictures follow from the computer. Only a web server never gets more than 32 requests at a time.

## Tools
- **Move (`V`):** a click shows all values of a point, read from the file again.
- **Measure (`M`):** distance (with the way across and up, and the slope), path, area (on the map, and in its own plane for a wall or a roof) and circle through three points, for the diameter of a pipe or tank. Results can be copied into a spreadsheet.
- **Profile (`P`)** between two points, or along a measured path, also around bends. A click in the chart goes to that place.
- **Fly along** a measured line, with speed and position. The chart of its profile shows where you are.
- **Notes (`N`):** a place with a title, a text and, if you like, a view. They are saved by themselves in `<name>.inspection.json` next to the cloud. Findings from older versions appear as notes and keep all their fields. Where that is not possible (links, read-only folders), they go to `Documents\PointCloud View`.
- **Height slice (`H`)**, **clipping box (`C`)**, and **look through (`X`)**, which hides what is between you and the place that you look at.
- **Go to coordinates (`G`):** copied text works as it is.
- **Picture (`Ctrl+S`):** the view as a PNG file with twice the resolution of the screen.

## Keys
| Key | Action |
|---|---|
| Drag / right drag / wheel | Turn around the point under the cursor / move / zoom to the cursor |
| Click / right click | Values of a point / what to do with it |
| Double-click | Put a point in the middle |
| `W` `A` `S` `D`, `Q` `E` | Walk, down and up (faster with `Shift`) |
| `V` `M` `P` `N` | Move around, measure, profile, note |
| `H` / `C` / `X` / `G` | Height slice / clipping box / look through / go to coordinates |
| `F` / `1` `2` `3` / `O` | Everything / plan, front, side / parallel view |
| `Space` / `F11` | Only the view, on the whole screen / the window fills the screen |
| `Ctrl+O` / `Ctrl+Shift+O` / `Ctrl+L` | Open files / add files to the scene / open a link |
| `Ctrl+S` / `Ctrl+Z` | Save a picture / take back a removal |
| `Home` / `\` / `F1` / `Esc` | Start page / panel on or off / all keys / step back |

## Why it is fast
1. **Streaming octree.** Only the header and the first page of the octree are read before the window shows something. Nodes are decoded by background threads, the most important ones first (`src/stream.rs`, `src/lod.rs`).
2. **Small, exact points.** A point takes 16 bytes on the graphics card. Its position is stored in 21 bits per axis inside its node, so there is no jitter with UTM coordinates (`src/packed.rs`).
3. **Dots before discs.** Where points are not farther apart than a pixel, they are drawn as plain dots, which cards do several times faster (`src/renderer/`).
4. **One budget for all clouds.** Nodes of all datasets compete for the same number of points, so the detail goes where you look (`src/world.rs`).
5. **Nothing is drawn twice.** At rest the last picture is reused. Colours, classes, the height slice and the clipping box are applied by the graphics card.

## Build and command line
- **Build from source:** `cargo build --release` (or double-click `Rebuild Release.cmd`). It needs Rust and the Visual Studio C++ Build Tools. Only the first build needs the internet.
- **Tests:** `cargo test --release --offline`
- **Shortcuts:** `Create Desktop & Start Menu Shortcut.cmd`
- **Open from the command line:** `"PointCloud View.exe" <files, folders or links>` shows all of them together.
- **Describe a cloud:** `"PointCloud View.exe" --info <file, folder or link>`
- The program needs a graphics card with a Vulkan driver. The current drivers from NVIDIA, AMD and Intel contain it.
- Settings, the list of recent scenes and their pictures are in `%APPDATA%\PointCloudView`.

## License and warranty

Copyright © 2026 Mustafa Mohammedain

PointCloud View is free software licensed under the **GNU General Public License v3.0 or later** —
see [LICENSE](LICENSE).

This program is distributed in the hope that it will be useful, **but without any warranty**;
without even the implied warranty of merchantability or fitness for a particular purpose. See
Sections 15–16 of [LICENSE](LICENSE) for full details. Third-party notices and bundled font
licenses are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [`assets/fonts/OFL.txt`](assets/fonts/OFL.txt).

Screenshot preview depicts a 16.4M-point true-color RGB COPC tile of Ljubljana, Slovenia (`GKOT_462_100.copc.laz`) from Slovenia GURS 2023 national open LiDAR via Flai Open LiDAR Hub on AWS Open Data (not redistributed in this repository).
