# PointCloud View: roadmap

State: version 0.4.2, 30 December 2026. `[ ]` is open, `[x]` is done.

## 1. Before the next release
- [ ] Publish 0.4.2 as a release.
- [ ] Remove two files that are no longer used: `src/cloud.rs` and `src/renderer/edl.wgsl`.
- [ ] Run `Rebuild Release.cmd` once and compare the result with the delivered program. So far, the Visual Studio build was only checked, not run.

## 2. Open issues
| # | Issue | Next step |
|---|---|---|
| 1 | **Many ordinary LAZ tiles** are each read completely into memory. Since 0.4.2 the program asks first and can open a part of them. | Show such tiles by their outlines and read only those near the camera. |
| 2 | **Black patches on steep slopes** remain in a 2.6 billion point cloud from photos, even at full detail. | Check in the file whether there are points. If not, it is a gap in the data and no fault. |
| 3 | **Small holes** remain close up at a point size around 30 %. | Let the closing of gaps reach farther for very small points, without filling trees. |
| 4 | **Files with points outside their octree nodes** may not follow the new rule for point sizes while moving: their points can be drawn at 100 %. Found by reading the code, not seen yet. | Make such a file and test it. |
| 5 | **Clumps of noise at the edge of the picture** can stay although lonely points are hidden, until the view shows what is around them. The same goes for clumps closer than about 10 metres to the ground. | Read the neighbourhood of such clumps, too. |

## 3. To be tested
Tested with 0.4.1 on an RTX 3080 Laptop: four large clouds of 45 million to 2.6 billion points, COPC and Potree. With 0.4.2: COPC clouds of 1.6 and 54.6 billion points straight from a link, and a `.vpc` link with 5,553 LAZ tiles up to the question whether to open them. Tested on software graphics only: public and generated COPC and LAS clouds.

**Formats, on screen**
- [ ] E57 with several scans
- [ ] PLY, and a PLY with Gaussian splats
- [ ] PCD
- [ ] PTS, PTX, XYZ, TXT and CSV
- [ ] LAS and LAZ of more than 100 million points
- [x] COPC from a public server, 1.6 and 54.6 billion points
- [x] A `.vpc` with thousands of LAZ tiles from a public server: the program asks before it reads them
- [ ] Potree 2.0, and a `.vpc` with COPC tiles, from a public server

**Computers**
- [ ] The Intel graphics of the same laptop, and an AMD card
- [ ] A computer with 8 GB of memory
- [ ] Windows 10
- [ ] A 4K screen at 150 % and 200 %, and a second screen with another scaling
- [ ] Remote desktop
- [ ] First start without any settings (point size 50 %)

**Size and time**
- [ ] Two clouds of more than a billion points in one scene, with **Compare**
- [ ] A folder with more than 5,000 COPC tiles (tried so far: 1,600)
- [x] One cloud of more than 10 billion points
- [ ] A scene of many tiles with more than 10 billion points
- [ ] An hour of work with scenes opened and closed: memory must not grow

**Tools, on large clouds**
- [ ] Measure: distance, area and circle against known sizes, for example a pipe with a known diameter
- [ ] Profile along a path of several kilometres
- [ ] Saved pictures at small point sizes
- [ ] Notes, height slice, clipping box, look through and flight

### Public data for these tests
| Data | Size | Good for |
|---|---|---|
| [USGS 3DEP, northern San Diego County](https://rockyweb.usgs.gov/vdelivery/Datasets/Staged/Elevation/LPC/Projects/CA_SanDiegoCo_D24/CA_SanDiegoCo_1_D24/) (`CA_SanDiegoCo_1_D24`) | 5,409 LAZ tiles, about 114 billion points | The largest test. Convert some tiles to COPC first, then more. |
| [USGS 3DEP, Hawaii](https://rockyweb.usgs.gov/vdelivery/Datasets/Staged/Elevation/LPC/Projects/HI_NOAAMauiOahu_2020_B20/) (`HI_NOAAMauiOahu_2020_B20`) | Lāna'i alone: 1,569 LAZ tiles, 13 billion points | More than 10 billion points |
| [ARPA-I INSIGHTS](https://registry.opendata.aws/arpa-i-insights/), Denver and Salt Lake City, CC BY 4.0 | More than 140 billion points | COPC straight from a link: [I-70, 1.6 billion points](https://arpa-i-insights.s3.us-west-2.amazonaws.com/lidar/v1/data/I70A/Dissemination/L3_unified_copc/I70A.copc.laz), [Denver, 54.6 billion points](https://arpa-i-insights.s3.us-west-2.amazonaws.com/lidar/v1/data/DRCOG/Dissemination/L3_unified_copc/DRCOG.copc.laz) |

## 4. Planned
- [ ] First view of a large LAS or LAZ file while it is still being read, and a cache on the disk for the next time
- [ ] EPT, the tiled format of the public USGS clouds, straight from its link
- [ ] Lines and outlines over the cloud: GeoJSON, DXF, SHP
- [ ] An orthophoto over the cloud
- [ ] The difference between two surveys as colours
- [ ] A video of a flight

## 5. Decided against
- Reports, findings and data exports: this is a viewer.
- A compute shader renderer: measured on two cards, and it was not faster on either.
- An own LAZ decoder: not worth the effort.

## 6. Done in 0.4.2
- [x] A question before too many ordinary LAS and LAZ tiles are read, or more than 1 GB is downloaded
- [x] Clumps of points in the air are hidden together with lonely points
- [x] Files with empty colour fields are shown by height, not black
- [x] Clouds from the web load about twice as fast, and long lists of tiles come in pieces with their progress

## 7. Done in 0.4.1
- [x] Coarse picture and large balls while panning and zooming
- [x] Balloons in strings of points in the air
- [x] Dark, patchy picture while moving at small point sizes
- [x] "Close small gaps" works at every point size
- [x] Height colours follow the ground, not a few points in the air
- [x] A maximized window fills the screen after a restart
