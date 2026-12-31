# PointCloud View: roadmap

State: version 0.4.7, 31 December 2026. `[ ]` is open, `[x]` is done.

## 1. Before the next release
- [ ] Publish 0.4.7 as a release. The update check in the program finds only published releases with a ZIP file.
- [ ] Run `Rebuild Release.cmd` once and compare the result with the delivered program. So far, the Visual Studio build was only checked, not run.

## 2. Open issues
| # | Issue | Next step |
|---|---|---|
| 1 | **Many ordinary LAZ tiles** are each read completely into memory. Since 0.4.2 the program asks first and can open a part of them. | Show such tiles by their outlines and read only those near the camera. |
| 2 | **Black patches on steep slopes** remained in a 2.6 billion point cloud from photos, even at full detail. | Look at them again with 0.4.6, which fixes a fault that looks like this. If they are still there, check in the file whether there are points. |
| 3 | **Small holes** remain close up at a point size around 30 %. | Let the closing of gaps reach farther for very small points, without filling trees. |
| 4 | **Files with points outside their octree nodes** may not follow the new rule for point sizes while moving: their points can be drawn at 100 %. Found by reading the code, not seen yet. | Make such a file and test it. |
| 5 | **Clumps of noise at the edge of the picture** can stay although lonely points are hidden, until the view shows what is around them. The same goes for clumps closer than about 10 metres to the ground. | Read the neighbourhood of such clumps, too. |
| 6 | **The scale bar jumps** when a drag begins on something much nearer or farther than before. It is right for the place that was taken, but it looks like a jump. | Let it follow the middle of the picture. |

## 3. To be tested
Tested with 0.4.1 on an RTX 3080 Laptop: four large clouds of 45 million to 2.6 billion points, COPC and Potree. With 0.4.2: COPC clouds of 1.6 and 54.6 billion points straight from a link, and a `.vpc` link with 5,553 LAZ tiles up to the question whether to open them. With 0.4.3 on an RTX 5000 Ada: a COPC cloud of 2.75 billion points from a local disk and from a network drive with 100 Mbit/s. Tested on software graphics only: public and generated COPC and LAS clouds.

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

## 6. Done in 0.4.7
- [x] Dark patches with straight edges on thin ground while the view moves. Only every 2nd to 16th point of a block is drawn then. The others now cover as much as all of them would, also where the ground is too thin to be closed. A moving picture looks like the one at rest, only coarser

## 7. Done in 0.4.6
- [x] Black blocks on thin ground beside something dense, while moving and at rest, although the program said "Full detail". It believed the distance between points that the COPC format promises. Files whose coarse nodes are a random sample of the cloud don't keep that promise. The distances are now measured on the ground of each octant. On generated clouds, up to 46 % of the ground was missing in a view, now at most 0.5 %; even clouds need as many points as before
- [x] A black square around a place where the scanner stood still for a while. All points of the coarse nodes there can lie on half a metre, as if nothing were around it. The program now compares them with the list of nodes in the file, which says where finer points are
- [x] Even times between pictures on fast screens: all pictures of a movement get the same number of refreshes, and the program's own work counts as well

## 8. Done in 0.4.5
- [x] The first start fills the screen, and a smaller window never reaches below the edge of the screen
- [x] About window: version, copyright, licence, and the people whose work is in the program
- [x] Updates: check on GitHub, download, compare with the published checksum, replace, and start again with the same clouds. Only when asked, or once a day if that is switched on
- [x] Closing a very large file no longer freezes the window: the memory is given back in the background, and the next file waits for it

## 9. Done in 0.4.4
- [x] A hint for large LAS, LAZ, E57, PLY and text files: converted to COPC they open at once, with a link to [COPC Converter](https://github.com/MustafaMohammedain/COPC-Converter)
- [x] Damaged files can no longer end the program. Three faults were found with many thousands of files that were damaged on purpose, in all formats: an endless loop and huge memory requests in the LAZ library, and impossible point distances in COPC files. The corrected library is in `vendor/laz`

## 10. Done in 0.4.3
- [x] Even movement: the program keeps the beat of the screen. Before, some drivers took three pictures at once and then none for 50 ms
- [x] Only as many points as the picture can show, worked out from their real distance: two to four times fewer to read, with nearly the same look
- [x] Network drives are read with several requests at once, and slow lines are not crowded, so that a new view begins to load sooner
- [x] The time for closing gaps and for the light counts, too, when the points of a movement are chosen
- [x] Less memory of the graphics card is taken in reserve
- [x] The speed of loading in the statistics, and a hint when the camera looks past the cloud

## 11. Done in 0.4.2
- [x] A question before too many ordinary LAS and LAZ tiles are read, or more than 1 GB is downloaded
- [x] Clumps of points in the air are hidden together with lonely points
- [x] Files with empty colour fields are shown by height, not black
- [x] Clouds from the web load about twice as fast, and long lists of tiles come in pieces with their progress

## 12. Done in 0.4.1
- [x] Coarse picture and large balls while panning and zooming
- [x] Balloons in strings of points in the air
- [x] Dark, patchy picture while moving at small point sizes
- [x] "Close small gaps" works at every point size
- [x] Height colours follow the ground, not a few points in the air
- [x] A maximized window fills the screen after a restart
