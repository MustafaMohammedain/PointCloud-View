'use strict';
const el = id => document.getElementById(id);
const all = s => Array.from(document.querySelectorAll(s));
const esc = t => String(t).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const reducedMotion = () => window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;

/* --------------------------------------------------------------------------
 * Exact OKLab colour ramps from src/colour.rs
 * -------------------------------------------------------------------------- */
const RAMPS = [
  { id: 'aurora', name: 'Aurora', group: 'own', stops: [0x2B3A8C, 0x1F6FA8, 0x12A5A0, 0x2BD98A, 0xA6F59A, 0xF2F7C4, 0xE9A8E8, 0xB45CF0] },
  { id: 'neon', name: 'Neon', group: 'own', stops: [0x3A1FB8, 0x7A20F0, 0xD61FE0, 0xFF2E97, 0xFF6B4A, 0xFFC02E, 0xF9FF7A] },
  { id: 'hologram', name: 'Hologram', group: 'own', stops: [0x0B4A5E, 0x0A7F96, 0x12B8CC, 0x43E8F0, 0xA9FBFF, 0xF4FFFF] },
  { id: 'sunset', name: 'Sunset', group: 'own', stops: [0x3B2A78, 0x7A2F94, 0xC23A8A, 0xF0596B, 0xFF9150, 0xFFCB62, 0xFFF3B8] },
  { id: 'lava', name: 'Lava', group: 'own', stops: [0x4A0F1E, 0x8E1220, 0xD3271B, 0xFA5B14, 0xFF9C1A, 0xFFD84F, 0xFFFBD6] },
  { id: 'ice_and_fire', name: 'Ice and fire', group: 'own', stops: [0xBDF6FF, 0x4CC9F5, 0x2A78D8, 0x3A3F78, 0x8E2A4E, 0xE0452F, 0xFF9A2E, 0xFFE98A] },
  { id: 'deep_sea', name: 'Deep sea', group: 'own', stops: [0x1B2A6B, 0x1D4FA3, 0x1580C4, 0x1FB4D2, 0x5FE0D0, 0xB5F7DC, 0xF3FFF2] },
  { id: 'prism', name: 'Prism', group: 'own', stops: [0x5B5BF0, 0x2E9BF5, 0x16C8C0, 0x3BD968, 0xB5DC32, 0xFFC62E, 0xFF7E45, 0xF4508E, 0xC055F0] },
  { id: 'dunes', name: 'Dunes', group: 'own', stops: [0x5A2E2A, 0x8C4630, 0xBE6A3A, 0xDD9550, 0xEDBE78, 0xF6DEA8, 0xFFF6DF] },
  { id: 'emerald', name: 'Emerald', group: 'own', stops: [0x0E4B45, 0x0F7358, 0x1A9E62, 0x5CC65F, 0xABE05E, 0xE8F28A, 0xFFFFDC] },
  { id: 'thermal', name: 'Thermal', group: 'own', stops: [0x2A1A6E, 0x6A1B9A, 0xB02A8A, 0xE4485A, 0xF97F2C, 0xFDBB2D, 0xFFF08A, 0xFFFFFF] },
  { id: 'candy', name: 'Candy', group: 'own', stops: [0x7F7BFF, 0x5CC3FF, 0x6BF0D8, 0xC9F7A5, 0xFFE59A, 0xFFB3A7, 0xFF8CC6] },
  { id: 'turbo', name: 'Turbo', group: 'classic', stops: [0x3B4CC0, 0x3B8BF5, 0x1FC9D8, 0x2FE58E, 0x9BF248, 0xE8D62F, 0xFB9A24, 0xEA4B12, 0xA81A08] },
  { id: 'viridis', name: 'Viridis', group: 'classic', stops: [0x440154, 0x46327E, 0x365C8D, 0x277F8E, 0x1FA187, 0x4AC16D, 0xA0DA39, 0xFDE725] },
  { id: 'plasma', name: 'Plasma', group: 'classic', stops: [0x0D0887, 0x5302A3, 0x8B0AA5, 0xB83289, 0xDB5C68, 0xF48849, 0xFEBD2A, 0xF0F921] },
  { id: 'cividis', name: 'Cividis', group: 'classic', stops: [0x00224E, 0x2A3F6D, 0x575D6D, 0x7D7C78, 0xA59C74, 0xD2C060, 0xFEE838] },
  { id: 'spectral', name: 'Spectral', group: 'classic', stops: [0x3288BD, 0x66C2A5, 0xABDDA4, 0xE6F598, 0xFFFFBF, 0xFEE08B, 0xFDAE61, 0xF46D43, 0xD53E4F] },
  { id: 'terrain', name: 'Terrain', group: 'classic', stops: [0x3359AD, 0x3DAD6B, 0xE0D675, 0x946B47, 0xF5F5F5] },
  { id: 'grey', name: 'Grey', group: 'classic', stops: [0x2A2A2A, 0xFFFFFF] }
];

function srgbToLinear(v) {
  v /= 255;
  return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
}
function hexToOklab(c) {
  const r = srgbToLinear((c >> 16) & 255);
  const g = srgbToLinear((c >> 8) & 255);
  const b = srgbToLinear(c & 255);
  const l = Math.cbrt(0.41222146 * r + 0.53633255 * g + 0.051445995 * b);
  const m = Math.cbrt(0.2119035 * r + 0.6806995 * g + 0.10739696 * b);
  const s = Math.cbrt(0.08830246 * r + 0.28171885 * g + 0.6299787 * b);
  return [
    0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
    1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
    0.025904037 * l + 0.78277177 * m - 0.80867577 * s
  ];
}
function linearToByte(v) {
  const s = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
  return Math.round(Math.max(0, Math.min(1, s)) * 255);
}
function oklabToRgb(L, a, b) {
  const l = Math.pow(L + 0.39633778 * a + 0.21580376 * b, 3);
  const m = Math.pow(L - 0.105561346 * a - 0.06385417 * b, 3);
  const s = Math.pow(L - 0.08948418 * a - 1.2914855 * b, 3);
  return [
    linearToByte(4.0767417 * l - 3.3077116 * m + 0.23096994 * s),
    linearToByte(-1.268438 * l + 2.6097574 * m - 0.34131938 * s),
    linearToByte(-0.0041960863 * l - 0.7034186 * m + 1.7076147 * s)
  ];
}

const lutCache = new Map();
function getRampLut(id) {
  if (lutCache.has(id)) return lutCache.get(id);
  const ramp = RAMPS.find(r => r.id === id) || RAMPS[0];
  const pts = ramp.stops.map(hexToOklab);
  const lut = new Array(256);
  for (let i = 0; i < 256; i++) {
    const v = (i / 255) * (pts.length - 1);
    const k = Math.min(pts.length - 2, Math.floor(v));
    const f = v - k;
    lut[i] = oklabToRgb(
      pts[k][0] + (pts[k + 1][0] - pts[k][0]) * f,
      pts[k][1] + (pts[k + 1][1] - pts[k][1]) * f,
      pts[k][2] + (pts[k + 1][2] - pts[k][2]) * f
    );
  }
  lutCache.set(id, lut);
  return lut;
}
function sampleRamp(id, t, opts) {
  let u = Math.max(0, Math.min(1, t));
  if (opts) {
    if (opts.repeat) u = (u * 3) % 1;
    if (opts.stepped) u = Math.floor(u * 8) / 7;
    if (opts.reverse) u = 1 - u;
  }
  return getRampLut(id)[Math.round(Math.max(0, Math.min(1, u)) * 255)];
}
function rampCssGradient(id, opts) {
  const parts = [];
  const steps = opts && opts.stepped ? 8 : 24;
  if (opts && opts.stepped) {
    for (let i = 0; i < steps; i++) {
      const t = (i + 0.5) / steps;
      const [r, g, b] = sampleRamp(id, t, opts);
      const p0 = ((i / steps) * 100).toFixed(2);
      const p1 = (((i + 1) / steps) * 100).toFixed(2);
      parts.push(`rgb(${r},${g},${b}) ${p0}%, rgb(${r},${g},${b}) ${p1}%`);
    }
  } else {
    for (let i = 0; i <= steps; i++) {
      const t = i / steps;
      const [r, g, b] = sampleRamp(id, t, opts);
      parts.push(`rgb(${r},${g},${b}) ${(t * 100).toFixed(1)}%`);
    }
  }
  return `linear-gradient(90deg, ${parts.join(', ')})`;
}

/* --------------------------------------------------------------------------
 * Seeded procedural 3D point cloud (stadium bowl, terrain, trees, road, noise)
 * -------------------------------------------------------------------------- */
function mulberry32(seed) {
  let a = seed >>> 0;
  return function () {
    a |= 0; a = (a + 0x6D2B79F5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function buildPointCloud() {
  const rand = mulberry32(20260407);
  const pts = [];
  const groundZ = (x, y) => {
    const ridge = Math.sin(x * 1.4 + 0.6) * Math.cos(y * 1.15 - 0.3) * 0.14;
    const slope = -0.05 * x + 0.04 * y;
    const river = -0.18 * Math.exp(-Math.pow((y + 0.82 - 0.12 * Math.sin(x * 2.1)) / 0.2, 2));
    return ridge + slope + river;
  };

  // Terrain grid with subtle jitter
  for (let i = 0; i < 2600; i++) {
    const x = (rand() * 2 - 1) * 1.25;
    const y = (rand() * 2 - 1) * 1.08;
    const z = groundZ(x, y) + (rand() - 0.5) * 0.015;
    const isWater = y < -0.68 + 0.12 * Math.sin(x * 2.1);
    const isRoad = Math.abs(y - (0.34 * x + 0.42)) < 0.055;
    const rgb = isWater
      ? [34 + rand() * 14, 78 + rand() * 22, 118 + rand() * 24]
      : isRoad
        ? [102 + rand() * 18, 108 + rand() * 18, 116 + rand() * 16]
        : [72 + rand() * 28, 116 + rand() * 34, 62 + rand() * 22];
    const level = i % 5 === 0 ? 0 : i % 3 === 0 ? 1 : i % 2 === 0 ? 2 : 3;
    pts.push({ x, y, z, rgb, noise: false, level, kind: isWater ? 'water' : isRoad ? 'road' : 'ground' });
  }

  // Stadium bowl & roof (center at 0.08, -0.04)
  const cx = 0.08, cy = -0.04;
  for (let i = 0; i < 950; i++) {
    const ang = rand() * Math.PI * 2;
    const ring = rand();
    const rx = 0.22 + ring * 0.2;
    const ry = 0.15 + ring * 0.13;
    const x = cx + Math.cos(ang) * rx;
    const y = cy + Math.sin(ang) * ry;
    const base = groundZ(cx, cy);
    let z, rgb;
    if (ring < 0.22) {
      // turf field
      z = base + 0.02;
      rgb = [46 + rand() * 16, 152 + rand() * 24, 76 + rand() * 18];
    } else if (ring < 0.78) {
      // tiered seating bowl
      z = base + 0.04 + (ring - 0.22) * 0.46;
      rgb = [182 + rand() * 26, 178 + rand() * 24, 170 + rand() * 22];
    } else {
      // overhang canopy / rim
      const canopy = Math.sin(ang) > -0.15;
      z = base + (canopy ? 0.36 + (rand() - 0.5) * 0.02 : 0.29);
      rgb = canopy ? [216 + rand() * 22, 224 + rand() * 18, 232 + rand() * 16] : [152, 160, 168];
    }
    pts.push({ x, y, z, rgb, noise: false, level: i % 4 === 0 ? 1 : i % 2 === 0 ? 2 : 3, kind: 'stadium' });
  }

  // Tree clusters around the perimeter & river bank
  const trees = [
    [-0.86, -0.45, 0.2], [-0.62, -0.5, 0.18], [-0.36, -0.48, 0.17], [0.42, -0.52, 0.19], [0.76, -0.44, 0.22],
    [-0.92, 0.18, 0.22], [-0.68, 0.54, 0.21], [-0.35, 0.7, 0.18], [0.68, 0.28, 0.23], [0.92, 0.58, 0.2],
    [0.88, -0.05, 0.19], [-0.14, -0.6, 0.16], [0.16, 0.66, 0.21], [-0.88, 0.74, 0.19]
  ];
  for (let i = 0; i < 820; i++) {
    const [tx, ty, tr] = trees[i % trees.length];
    const a = rand() * Math.PI * 2;
    const rad = Math.sqrt(rand()) * tr;
    const x = tx + Math.cos(a) * rad;
    const y = ty + Math.sin(a) * rad;
    const dome = Math.sqrt(Math.max(0, 1 - (rad / tr) * (rad / tr)));
    const z = groundZ(tx, ty) + 0.05 + dome * (0.28 + rand() * 0.18);
    pts.push({
      x, y, z,
      rgb: [44 + rand() * 28, 128 + rand() * 48, 52 + rand() * 26],
      noise: false,
      level: i % 5 === 0 ? 1 : i % 2 === 0 ? 2 : 3,
      kind: 'tree'
    });
  }

  // Outlier noise points (classes 7 & 18) for "Hide lonely points"
  for (let i = 0; i < 160; i++) {
    const high = i % 3 !== 0;
    const x = (rand() * 2 - 1) * 1.18;
    const y = (rand() * 2 - 1) * 0.98;
    const z = high ? 0.52 + rand() * 0.42 : -0.45 - rand() * 0.32;
    pts.push({ x, y, z, rgb: [220, 196, 178], noise: true, level: 2, kind: 'noise' });
  }

  // Compute elevation range
  let zMin = Infinity, zMax = -Infinity;
  for (const p of pts) {
    if (!p.noise) {
      if (p.z < zMin) zMin = p.z;
      if (p.z > zMax) zMax = p.z;
    }
  }
  for (const p of pts) {
    p.zt = Math.max(0, Math.min(1, (p.z - zMin) / (zMax - zMin)));
  }
  return { pts, zMin, zMax };
}

const CLOUD = buildPointCloud();

/* --------------------------------------------------------------------------
 * Showcase state & slide definitions
 * -------------------------------------------------------------------------- */
const SLIDES = [
  {
    id: 'octree',
    tab: 'Streaming Octree',
    tag: '01 / Instant open',
    title: 'Open huge clouds at once',
    desc: 'Only the header and first octree page are read before the window appears. Background threads decode the nodes closest to your camera first.',
    chips: ['Header + root first', 'Priority LOD queue', 'COPC & Potree 2.0'],
    actionHref: '#preview',
    actionText: 'Explore workspace ↓',
    modes: [['stream', 'COPC / Potree Stream'], ['full', 'Plain LAS / LAZ']],
    sub: [['mid', 'Mid-range'], ['overview', 'Overview'], ['close', 'Close-up']]
  },
  {
    id: 'colour',
    tab: 'OKLab Palettes & Look',
    tag: '02 / Perceptual shading',
    title: '19 OKLab ramps, shading & noise filter',
    desc: 'Colours blend in OKLab perceptual space so gradients never turn muddy. Add depth shading, relief light, contour lines, or hide lonely outlier points on the GPU.',
    chips: ['12 own + 7 classic ramps', 'Depth & relief shading', 'Hide lonely points'],
    actionHref: '#palettes',
    actionText: 'Browse all 19 palettes ↓',
    modes: [['height', 'Height'], ['shaded', 'Depth + Relief'], ['contours', 'Contours'], ['clean', 'Hide Noise']],
    sub: RAMPS.map(r => [r.id, r.name])
  },
  {
    id: 'tools',
    tab: 'Tools & Compare',
    tag: '03 / Measure, profile & compare',
    title: 'Inspect, slice & compare side by side',
    desc: 'Measure 3D distance, slope, area and 3-point circles, extract live elevation profiles, slice by height, or drag a divider between two datasets.',
    chips: ['3D distance & slope', 'Linked profile chart', 'Draggable compare'],
    actionHref: '#get-started',
    actionText: 'Keyboard shortcuts ↓',
    modes: [['measure', 'Measure (M)'], ['profile', 'Profile (P)'], ['slice', 'Height Slice (H)'], ['compare', 'Compare']],
    sub: [['orbit', 'Auto-orbit'], ['still', 'Still camera']]
  },
  {
    id: 'packed',
    tab: '16-Byte GPU Points',
    tag: '04 / Exact & compact',
    title: 'No jitter, even with UTM coordinates',
    desc: 'Each point takes just 16 bytes on the graphics card. Positions store 21 bits per axis relative to their octree node, delivering millimetre precision on multi-kilometre scenes.',
    chips: ['16 bytes / point', '21 bits per axis', 'Dots before discs'],
    actionHref: '#guide',
    actionText: 'Read architecture FAQ ↓',
    modes: [['layout', '16-Byte Layout'], ['precision', '21-Bit Precision'], ['discs', 'Dots vs Discs']],
    sub: [['w0', 'Word 0 (x, y)'], ['w1', 'Word 1 (y, z)'], ['w2', 'Word 2 (RGB, class)'], ['w3', 'Word 3 (I, gap, ret)']]
  }
];

let slideIndex = 0;
let activeMode = 'stream';
let subValue = 'mid';
let activeRamp = 'aurora';
let activeWord = 0;
let streamProgress = 0;
let compareRatio = 0.5;
let sliceMax = 0.62;
let profileT = 0.5;
let yaw = 0.62;
let pitch = 0.58;
let dragging = false;
let lastPointer = null;
let autoSpin = true;
let rafId = 0;
let lastFrameTime = 0;

/* --------------------------------------------------------------------------
 * 3D projection helper
 * -------------------------------------------------------------------------- */
function makeProjector(w, h, zoomMul) {
  const cy = Math.cos(yaw), sy = Math.sin(yaw);
  const cp = Math.cos(pitch), sp = Math.sin(pitch);
  const scale = Math.min(w, h) * 0.44 * zoomMul;
  const dist = 3.6;
  return (x, y, z) => {
    const rx = x * cy - y * sy;
    const ry = x * sy + y * cy;
    const rz = z;
    const py = ry * cp - rz * sp;
    const pz = ry * sp + rz * cp;
    const persp = dist / (dist + py);
    return {
      sx: w * 0.5 + rx * scale * persp,
      sy: h * 0.54 - pz * scale * persp,
      depth: py,
      persp
    };
  };
}

function drawWireBox(ctx, proj, x0, y0, z0, x1, y1, z1, color, alpha, lw) {
  const c = [
    proj(x0, y0, z0), proj(x1, y0, z0), proj(x1, y1, z0), proj(x0, y1, z0),
    proj(x0, y0, z1), proj(x1, y0, z1), proj(x1, y1, z1), proj(x0, y1, z1)
  ];
  const edges = [[0,1],[1,2],[2,3],[3,0],[4,5],[5,6],[6,7],[7,4],[0,4],[1,5],[2,6],[3,7]];
  ctx.save();
  ctx.strokeStyle = color;
  ctx.globalAlpha = alpha;
  ctx.lineWidth = lw || 1;
  ctx.beginPath();
  for (const [a, b] of edges) {
    ctx.moveTo(c[a].sx, c[a].sy);
    ctx.lineTo(c[b].sx, c[b].sy);
  }
  ctx.stroke();
  ctx.restore();
}

function renderCanvasFrame() {
  const canvas = el('stageCanvas');
  if (!canvas || canvas.hidden) return;
  const rect = canvas.getBoundingClientRect();
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const cw = Math.max(300, Math.round(rect.width * dpr));
  const ch = Math.max(220, Math.round(rect.height * dpr));
  if (canvas.width !== cw || canvas.height !== ch) {
    canvas.width = cw;
    canvas.height = ch;
  }
  const ctx = canvas.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const w = rect.width;
  const h = rect.height;

  // Clear dark viewport
  ctx.clearRect(0, 0, w, h);

  const slide = SLIDES[slideIndex];
  const zoomMul = slide.id === 'octree'
    ? (subValue === 'overview' ? 0.88 : subValue === 'close' ? 1.38 : 1.08)
    : 1.08;
  const proj = makeProjector(w, h, zoomMul);
  const isCompare = slide.id === 'tools' && activeMode === 'compare';
  const splitX = w * compareRatio;

  // Background bounding octree boxes on Slide 1
  if (slide.id === 'octree') {
    drawWireBox(ctx, proj, -1.25, -1.08, -0.26, 1.25, 1.08, 0.56, '#b6c0cb', 0.24, 1);
    if (activeMode === 'stream' && streamProgress > 0.15) {
      drawWireBox(ctx, proj, -0.26, -0.34, -0.1, 0.48, 0.3, 0.44, '#fa1228', 0.65, 1.4);
      if (streamProgress > 0.45) {
        drawWireBox(ctx, proj, -0.08, -0.2, -0.02, 0.28, 0.14, 0.42, '#63cf94', 0.6, 1.15);
      }
      if (subValue === 'close' && streamProgress > 0.65) {
        drawWireBox(ctx, proj, 0.0, -0.12, 0.04, 0.18, 0.06, 0.38, '#4cc9f5', 0.72, 1.15);
      }
    }
  }

  // Plain LAS/LAZ waiting overlay when < 1
  const fullBlocked = slide.id === 'octree' && activeMode === 'full' && streamProgress < 0.99;

  // Project visible points
  const drawPts = [];
  const targetMaxLevel = slide.id === 'octree'
    ? (activeMode === 'full'
        ? (streamProgress >= 0.99 ? 3 : -1)
        : (subValue === 'overview' ? 1 : subValue === 'close' ? 3 : 2))
    : 3;

  const hideNoise = (slide.id === 'colour' && activeMode === 'clean') || slide.id === 'tools' || slide.id === 'octree';
  const sliceActive = slide.id === 'tools' && activeMode === 'slice';
  const profileActive = slide.id === 'tools' && activeMode === 'profile';

  for (let i = 0; i < CLOUD.pts.length; i++) {
    const p = CLOUD.pts[i];
    if (p.noise && hideNoise) continue;
    if (slide.id === 'octree') {
      if (targetMaxLevel < 0) continue;
      if (activeMode === 'stream') {
        const distCenter = Math.hypot(p.x - 0.08, p.y + 0.04);
        const allow = p.level === 0 ||
          (p.level === 1 && streamProgress > 0.12) ||
          (p.level === 2 && streamProgress > 0.35 && (distCenter < 0.85 || subValue !== 'overview')) ||
          (p.level === 3 && streamProgress > 0.62 && (distCenter < 0.52 || subValue === 'close'));
        if (!allow) continue;
      }
    }
    if (sliceActive && p.zt > sliceMax) continue;

    const s = proj(p.x, p.y, p.z);
    if (s.sx < -8 || s.sx > w + 8 || s.sy < -8 || s.sy > h + 8) continue;
    drawPts.push({ p, sx: s.sx, sy: s.sy, depth: s.depth, persp: s.persp });
  }

  // Painter sort back-to-front
  drawPts.sort((a, b) => b.depth - a.depth);

  const rampId = slide.id === 'colour' ? activeRamp : 'aurora';
  const isShaded = slide.id === 'colour' && activeMode === 'shaded';
  const isContours = slide.id === 'colour' && activeMode === 'contours';

  for (let i = 0; i < drawPts.length; i++) {
    const item = drawPts[i];
    const p = item.p;
    let r, g, b;
    let size = (slide.id === 'octree' && subValue === 'close' ? 2.55 : 2.15) * item.persp;

    if (p.noise) {
      r = 250; g = 18; b = 40;
      size = 2.6 * item.persp;
    } else if (isCompare) {
      if (item.sx < splitX) {
        r = p.rgb[0]; g = p.rgb[1]; b = p.rgb[2];
      } else {
        [r, g, b] = sampleRamp('aurora', p.zt);
      }
    } else {
      [r, g, b] = sampleRamp(rampId, p.zt);
      if (isShaded) {
        const shade = 0.72 + 0.38 * Math.min(1, p.zt + (p.kind === 'stadium' ? 0.16 : 0)) - Math.max(0, (item.depth + 0.8) * 0.16);
        r = Math.round(Math.max(0, Math.min(255, r * shade)));
        g = Math.round(Math.max(0, Math.min(255, g * shade)));
        b = Math.round(Math.max(0, Math.min(255, b * shade)));
      }
      if (isContours) {
        const band = Math.abs((p.zt * 9) % 1);
        if (band < 0.085) {
          r = Math.min(255, r + 95);
          g = Math.min(255, g + 95);
          b = Math.min(255, b + 95);
          size *= 1.18;
        }
      }
      if (profileActive) {
        if (Math.abs(p.y + 0.04) < 0.055) {
          r = 240; g = 182; b = 87;
          size *= 1.32;
        }
      }
    }

    if (isShaded && i % 2 === 0 && !p.noise) {
      ctx.fillStyle = 'rgba(5,10,14,0.65)';
      ctx.fillRect(item.sx - size * 0.72, item.sy - size * 0.72, size * 1.44, size * 1.44);
    }

    ctx.fillStyle = `rgb(${r},${g},${b})`;
    ctx.fillRect(item.sx - size * 0.5, item.sy - size * 0.5, size, size);
  }

  // Tool overlays
  if (slide.id === 'tools' && activeMode === 'measure') {
    const a = proj(-0.56, -0.22, 0.08);
    const b = proj(0.28, 0.16, 0.36);
    ctx.save();
    ctx.strokeStyle = '#f0b657';
    ctx.lineWidth = 2.2;
    ctx.beginPath();
    ctx.moveTo(a.sx, a.sy);
    ctx.lineTo(b.sx, b.sy);
    ctx.stroke();

    // Dashed horizontal + vertical legs
    const c = proj(0.28, 0.16, 0.08);
    ctx.setLineDash([4, 4]);
    ctx.strokeStyle = 'rgba(240,182,87,.6)';
    ctx.lineWidth = 1.4;
    ctx.beginPath();
    ctx.moveTo(a.sx, a.sy); ctx.lineTo(c.sx, c.sy); ctx.lineTo(b.sx, b.sy);
    ctx.stroke();
    ctx.setLineDash([]);

    for (const pt of [a, b]) {
      ctx.fillStyle = '#f0b657';
      ctx.beginPath(); ctx.arc(pt.sx, pt.sy, 4.8, 0, Math.PI * 2); ctx.fill();
      ctx.strokeStyle = '#0a1318'; ctx.lineWidth = 1.6; ctx.stroke();
    }
    const mx = (a.sx + b.sx) * 0.5;
    const my = (a.sy + b.sy) * 0.5 - 14;
    ctx.font = '600 11.5px Geist, monospace';
    const label = '3D 142.8 m · Slope 11.4°';
    const tw = ctx.measureText(label).width + 14;
    ctx.fillStyle = 'rgba(18,28,34,.92)';
    ctx.strokeStyle = 'rgba(240,182,87,.7)';
    ctx.lineWidth = 1;
    ctx.beginPath(); ctx.roundRect(mx - tw / 2, my - 11, tw, 22, 6); ctx.fill(); ctx.stroke();
    ctx.fillStyle = '#edf2f5';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(label, mx, my);
    ctx.restore();
  }

  if (profileActive) {
    const px = -1.1 + profileT * 2.2;
    const p1 = proj(-1.1, -0.04, 0.04);
    const p2 = proj(1.1, -0.04, 0.04);
    const marker = proj(px, -0.04, 0.28 * Math.exp(-Math.pow((px - 0.08) / 0.35, 2)) + 0.04);
    ctx.save();
    ctx.strokeStyle = '#f0b657';
    ctx.lineWidth = 2;
    ctx.setLineDash([5, 4]);
    ctx.beginPath(); ctx.moveTo(p1.sx, p1.sy); ctx.lineTo(p2.sx, p2.sy); ctx.stroke();
    ctx.setLineDash([]);
    ctx.fillStyle = '#fa1228';
    ctx.beginPath(); ctx.arc(marker.sx, marker.sy, 6.5, 0, Math.PI * 2); ctx.fill();
    ctx.strokeStyle = '#ffffff'; ctx.lineWidth = 2; ctx.stroke();
    ctx.restore();
  }

  if (fullBlocked) {
    const pct = Math.round(streamProgress * 100);
    ctx.save();
    ctx.fillStyle = 'rgba(10,19,24,.78)';
    ctx.fillRect(0, 0, w, h);
    const bw = Math.min(280, w - 60);
    const bx = (w - bw) / 2;
    const by = h / 2 - 8;
    ctx.fillStyle = '#edf2f5';
    ctx.font = '600 13.5px Outfit, sans-serif';
    ctx.textAlign = 'center';
    ctx.fillText(`Reading full LAS / LAZ file… ${pct}%`, w / 2, by - 16);
    ctx.fillStyle = '#293237';
    ctx.beginPath(); ctx.roundRect(bx, by, bw, 8, 99); ctx.fill();
    ctx.fillStyle = '#fa1228';
    ctx.beginPath(); ctx.roundRect(bx, by, bw * streamProgress, 8, 99); ctx.fill();
    ctx.fillStyle = '#9aaab3';
    ctx.font = '500 11.5px Geist, monospace';
    ctx.fillText('Convert to COPC to stream the first frame instantly', w / 2, by + 28);
    ctx.restore();
  }

  // Update HUD overlay
  updateHud(drawPts.length, fullBlocked);
}

function updateHud(visibleCount, fullBlocked) {
  const hud = el('stageHud');
  const slide = SLIDES[slideIndex];
  if (slide.id === 'packed') { hud.innerHTML = ''; return; }
  if (slide.id === 'octree') {
    if (activeMode === 'full') {
      hud.innerHTML = fullBlocked
        ? `<span class="hud-pill"><i class="hud-dot red"></i>Waiting for full decode · ${Math.round(streamProgress * 100)}%</span>`
        : `<span class="hud-pill"><i class="hud-dot warn"></i>Full file in RAM · ${visibleCount.toLocaleString()} pts</span>`;
    } else {
      hud.innerHTML = `<span class="hud-pill"><i class="hud-dot"></i>Streaming octree · ${visibleCount.toLocaleString()} pts shown</span><span class="hud-pill">LOD ${subValue === 'overview' ? 'L0–L1' : subValue === 'close' ? 'L0–L3' : 'L0–L2'}</span>`;
    }
  } else if (slide.id === 'colour') {
    const rName = (RAMPS.find(r => r.id === activeRamp) || RAMPS[0]).name;
    const extra = activeMode === 'clean' ? ' · 160 outliers hidden' : activeMode === 'contours' ? ' · contour lines on' : activeMode === 'shaded' ? ' · depth + relief' : '';
    hud.innerHTML = `<span class="hud-pill"><i class="hud-dot"></i>${esc(rName)} (OKLab)${extra}</span>`;
  } else {
    const lbl = activeMode === 'measure' ? 'Measure · 3D span' : activeMode === 'profile' ? 'Profile corridor' : activeMode === 'slice' ? `Height slice ≤ ${Math.round(sliceMax * 100)}%` : `Compare · ${Math.round(compareRatio * 100)}%`;
    hud.innerHTML = `<span class="hud-pill"><i class="hud-dot"></i>${lbl}</span>`;
  }
}

/* --------------------------------------------------------------------------
 * Slide 4: Interactive 16-byte GPU point layout SVG (src/packed.rs)
 * -------------------------------------------------------------------------- */
function renderPackedSvg() {
  const svg = el('stageSvg');
  let out = '<title>16-byte PackedPoint layout from src/packed.rs</title>';
  if (activeMode === 'layout') {
    const words = [
      { idx: 0, title: 'w[0] · 32 bits', segs: [{ label: 'x (21 bits)', w: 354, c: '#fa1228' }, { label: 'y low (11b)', w: 186, c: '#0ea5e9' }], desc: 'Local node X coordinate (0..2,097,151) + lower 11 bits of Y.' },
      { idx: 1, title: 'w[1] · 32 bits', segs: [{ label: 'y high (10b)', w: 170, c: '#0ea5e9' }, { label: 'z (21 bits)', w: 354, c: '#10b981' }, { label: '1b', w: 16, c: '#64748b' }], desc: 'Upper 10 bits of Y + 21-bit local Z coordinate (no UTM jitter).' },
      { idx: 2, title: 'w[2] · 32 bits', segs: [{ label: 'R (8b)', w: 135, c: '#ef4444' }, { label: 'G (8b)', w: 135, c: '#22c55e' }, { label: 'B (8b)', w: 135, c: '#3b82f6' }, { label: 'class (8b)', w: 135, c: '#a855f7' }], desc: 'Packed RGB colour bytes and LAS 1.4 classification code.' },
      { idx: 3, title: 'w[3] · 32 bits', segs: [{ label: 'intensity (16 bits)', w: 270, c: '#eab308' }, { label: 'gap (8b)', w: 135, c: '#14b8a6' }, { label: 'ret 4b', w: 67, c: '#f97316' }, { label: 'n 4b', w: 68, c: '#ec4899' }], desc: '16-bit intensity, 8-bit neighbour gap code, return number, return count.' }
    ];
    out += '<text x="32" y="28" fill="var(--ink)" font-size="13.5" font-weight="700">PackedPoint (16 bytes total — click any 32-bit word)</text>';
    words.forEach((wd, i) => {
      const y = 46 + i * 58;
      const active = i === activeWord;
      out += `<g class="hit${active ? ' active' : ''}" data-word="${i}" role="button" tabindex="0" aria-label="${wd.title}">`;
      out += `<rect class="word-box" x="30" y="${y}" width="580" height="46" rx="8" fill="var(--tile-idle)" stroke="${active ? 'var(--red)' : 'var(--tile-stroke)'}" stroke-width="${active ? 2.2 : 1.2}"/>`;
      out += `<text x="42" y="${y + 15}" fill="var(--dim)" font-size="10.5" font-weight="600">${wd.title}</text>`;
      let sx = 42;
      wd.segs.forEach(sg => {
        const bw = Math.max(18, Math.round(sg.w * 0.995));
        out += `<rect x="${sx}" y="${y + 20}" width="${bw - 3}" height="19" rx="4" fill="${sg.c}" opacity="${active ? 0.95 : 0.72}"/>`;
        if (bw > 44) out += `<text x="${sx + (bw - 3) / 2}" y="${y + 33}" text-anchor="middle" fill="#ffffff" font-size="9.5" font-weight="700">${sg.label}</text>`;
        sx += bw;
      });
      out += '</g>';
    });
    const cur = words[activeWord];
    out += `<rect x="30" y="284" width="580" height="42" rx="8" fill="var(--pale)" stroke="var(--red)" stroke-width="1.2"/>`;
    out += `<text x="44" y="309" fill="var(--ink)" font-size="11.5" font-weight="600">${cur.title}: ${cur.desc}</text>`;
    el('detail').textContent = `${cur.title} selected · 16 bytes/point on GPU`;
    el('caption').innerHTML = '<b>src/packed.rs:</b> Click any word to inspect how coordinates, colour, class, intensity, and gap codes pack into 128 bits.';
  } else if (activeMode === 'precision') {
    out += '<text x="32" y="32" fill="var(--ink)" font-size="14" font-weight="700">Quantization step on a 3 km octree root node</text>';
    // 16-bit panel
    out += '<rect x="32" y="54" width="276" height="236" rx="10" fill="var(--tile-idle)" stroke="var(--tile-stroke)" stroke-width="1.4"/>';
    out += '<text x="52" y="84" fill="var(--dim)" font-size="12" font-weight="700">16-bit (legacy)</text>';
    out += '<text x="52" y="114" fill="var(--red)" font-size="24" font-weight="700">4.6 cm</text>';
    out += '<text x="52" y="136" fill="var(--sub)" font-size="11.5">65,536 steps per axis</text>';
    for (let i = 0; i < 6; i++) {
      out += `<rect x="${56 + i * 36}" y="${234 - i * 16}" width="32" height="10" rx="2" fill="var(--red)" opacity="0.72"/>`;
    }
    out += '<text x="52" y="268" fill="var(--sub)" font-size="11">Visible stair-stepping close up</text>';
    // 21-bit panel
    out += '<rect x="332" y="54" width="276" height="236" rx="10" fill="var(--pale)" stroke="var(--red)" stroke-width="1.8"/>';
    out += '<text x="352" y="84" fill="var(--red)" font-size="12" font-weight="700">21-bit (PointCloud View)</text>';
    out += '<text x="352" y="114" fill="var(--ok)" font-size="24" font-weight="700">1.4 mm</text>';
    out += '<text x="352" y="136" fill="var(--sub)" font-size="11.5">2,097,152 steps per axis</text>';
    for (let i = 0; i < 24; i++) {
      out += `<circle cx="${356 + i * 9.5}" cy="${238 - i * 3.8}" r="3.2" fill="var(--ok)"/>`;
    }
    out += '<text x="352" y="268" fill="var(--ink)" font-size="11" font-weight="600">Halves again at every deeper level</text>';
    el('detail').textContent = '21 bits/axis · 2,097,152 steps · 1.4 mm at 3 km root';
    el('caption').innerHTML = '<b>No UTM jitter:</b> Positions stay node-local until the GPU projects them relative to the camera.';
  } else {
    out += '<text x="32" y="32" fill="var(--ink)" font-size="14" font-weight="700">Adaptive primitives: dots before discs</text>';
    out += '<rect x="32" y="54" width="276" height="236" rx="10" fill="#0a1318" stroke="#293237" stroke-width="1.4"/>';
    out += '<text x="52" y="82" fill="#63cf94" font-size="12" font-weight="700">Far / dense · 1 px dots</text>';
    for (let r = 0; r < 10; r++) {
      for (let c = 0; c < 18; c++) {
        out += `<rect x="${56 + c * 12}" y="${108 + r * 12}" width="3" height="3" fill="#2bd98a"/>`;
      }
    }
    out += '<text x="52" y="266" fill="#9aaab3" font-size="11">Several× faster on Vulkan GPUs</text>';

    out += '<rect x="332" y="54" width="276" height="236" rx="10" fill="#0a1318" stroke="#293237" stroke-width="1.4"/>';
    out += '<text x="352" y="82" fill="#4cc9f5" font-size="12" font-weight="700">Close / sparse · discs</text>';
    for (let r = 0; r < 5; r++) {
      for (let c = 0; c < 8; c++) {
        out += `<circle cx="${368 + c * 28}" cy="${118 + r * 28}" r="9" fill="#12a5a0" opacity="0.9"/>`;
      }
    }
    out += '<text x="352" y="266" fill="#9aaab3" font-size="11">Sized from the 8-bit gap code</text>';
    el('detail').textContent = 'Dots where spacing ≤ 1 px · discs close up';
    el('caption').innerHTML = '<b>Fast by default:</b> Dense regions skip disc expansion entirely, keeping frame times low.';
  }
  svg.innerHTML = out;
  all('#stageSvg .hit').forEach(g => {
    const pick = () => {
      activeWord = +g.dataset.word;
      subValue = 'w' + activeWord;
      el('subSelect').value = subValue;
      renderPackedSvg();
    };
    g.onclick = pick;
    g.onkeydown = e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); pick(); } };
  });
}

/* --------------------------------------------------------------------------
 * Extras panel for Profile / Slice
 * -------------------------------------------------------------------------- */
function renderExtras() {
  const box = el('stageExtras');
  const slide = SLIDES[slideIndex];
  const handle = el('compareHandle');
  const clabels = el('compareLabels');
  const isCompare = slide.id === 'tools' && activeMode === 'compare';
  handle.hidden = !isCompare;
  clabels.hidden = !isCompare;
  handle.style.left = `${compareRatio * 100}%`;
  handle.setAttribute('aria-valuenow', String(Math.round(compareRatio * 100)));

  if (slide.id === 'tools' && activeMode === 'slice') {
    box.hidden = false;
    box.innerHTML = `<div class="slice-bar"><span>Height slice</span><input id="sliceSlider" type="range" min="15" max="100" value="${Math.round(sliceMax * 100)}" aria-label="Maximum visible height percent"><strong id="sliceOut">${Math.round(sliceMax * 100)}%</strong></div>`;
    const sl = el('sliceSlider');
    sl.oninput = () => {
      sliceMax = Number(sl.value) / 100;
      el('sliceOut').textContent = `${sl.value}%`;
      renderCanvasFrame();
    };
  } else if (slide.id === 'tools' && activeMode === 'profile') {
    box.hidden = false;
    const pts = [];
    for (let i = 0; i <= 48; i++) {
      const t = i / 48;
      const x = -1.1 + t * 2.2;
      const z = 0.08 + 0.34 * Math.exp(-Math.pow((x - 0.08) / 0.32, 2)) + Math.sin(x * 6) * 0.025;
      pts.push([i * 12.5, 86 - z * 165]);
    }
    const d = pts.map((p, i) => `${i === 0 ? 'M' : 'L'}${p[0].toFixed(1)},${p[1].toFixed(1)}`).join(' ');
    const mx = profileT * 600;
    const my = 86 - (0.08 + 0.34 * Math.exp(-Math.pow(((-1.1 + profileT * 2.2) - 0.08) / 0.32, 2))) * 165;
    box.innerHTML = `<svg class="profile-svg" id="profSvg" viewBox="0 0 600 96" aria-label="Interactive elevation profile"><path d="M0,86 L600,86" stroke="#293237" stroke-width="1"/><path d="${d} L600,86 L0,86 Z" fill="rgba(240,182,87,0.16)"/><path d="${d}" fill="none" stroke="#f0b657" stroke-width="2.2"/><line x1="${mx}" y1="6" x2="${mx}" y2="86" stroke="#fa1228" stroke-dasharray="3 3"/><circle cx="${mx}" cy="${my}" r="5" fill="#fa1228" stroke="#fff" stroke-width="1.5"/><text x="8" y="16" fill="#9aaab3" font-size="11" font-family="Geist, monospace">Click or drag along profile to move marker on 3D cloud</text></svg>`;
    const psvg = el('profSvg');
    const moveProf = e => {
      const r = psvg.getBoundingClientRect();
      profileT = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
      renderExtras();
      renderCanvasFrame();
    };
    psvg.onclick = moveProf;
  } else {
    box.hidden = true;
    box.innerHTML = '';
  }
}

/* --------------------------------------------------------------------------
 * Slide orchestration & animation loop
 * -------------------------------------------------------------------------- */
function renderSlide(idx, restartAnim) {
  slideIndex = (idx + SLIDES.length) % SLIDES.length;
  const s = SLIDES[slideIndex];

  all('#slidePills button').forEach((b, i) => b.setAttribute('aria-selected', String(i === slideIndex)));
  const counter = `${slideIndex + 1} / ${SLIDES.length}`;
  el('slideCounter').textContent = counter;
  el('slideMobileCounter').textContent = counter;
  el('slideTag').textContent = s.tag;
  el('slideTitle').textContent = s.title;
  el('slideDesc').textContent = s.desc;
  el('slideChips').innerHTML = s.chips.map(c => `<span>${esc(c)}</span>`).join('');
  el('slideAction').href = s.actionHref;
  el('slideAction').textContent = s.actionText;

  // Defaults for slide
  activeMode = s.modes[0][0];
  subValue = s.id === 'colour' ? activeRamp : s.sub[0][0];
  if (s.id === 'packed') activeWord = 0;

  // Build modes
  el('modes').innerHTML = s.modes.map(([k, lbl]) => `<button type="button" data-mode="${k}" aria-pressed="${k === activeMode}">${esc(lbl)}</button>`).join('');
  all('#modes button').forEach(b => b.onclick = () => {
    activeMode = b.dataset.mode;
    all('#modes button').forEach(x => x.setAttribute('aria-pressed', String(x.dataset.mode === activeMode)));
    if (s.id === 'octree') {
      streamProgress = reducedMotion() ? 1 : 0;
    }
    syncSlideDetail();
    renderExtras();
    if (s.id === 'packed') renderPackedSvg();
    else renderCanvasFrame();
  });

  // Build subSelect
  el('subSelect').innerHTML = s.sub.map(([k, lbl]) => `<option value="${k}">${esc(lbl)}</option>`).join('');
  el('subSelect').value = subValue;
  el('subSelect').onchange = () => {
    subValue = el('subSelect').value;
    if (s.id === 'colour') activeRamp = subValue;
    if (s.id === 'tools') autoSpin = subValue === 'orbit';
    if (s.id === 'packed' && activeMode === 'layout') activeWord = Number(subValue.slice(1));
    if (s.id === 'octree') streamProgress = reducedMotion() ? 1 : 0.08;
    syncSlideDetail();
    if (s.id === 'packed') renderPackedSvg();
    else renderCanvasFrame();
  };

  // Toggle canvas vs SVG
  const isSvg = s.id === 'packed';
  el('stageCanvas').hidden = isSvg;
  el('stageSvg').hidden = !isSvg;
  el('stageWrap').classList.toggle('svg-mode', isSvg);
  el('stageHint').textContent = isSvg ? 'Click words to inspect bits' : 'Drag to orbit · interactive 3D';

  if (restartAnim) streamProgress = reducedMotion() ? 1 : (s.id === 'octree' ? 0 : 1);
  syncSlideDetail();
  renderExtras();
  if (isSvg) renderPackedSvg();
  else renderCanvasFrame();
}

function syncSlideDetail() {
  const s = SLIDES[slideIndex];
  if (s.id === 'octree') {
    el('detail').textContent = activeMode === 'stream' ? 'Range-request octree · instant first frame' : 'Full-file decode · waits until 100%';
    el('caption').innerHTML = activeMode === 'stream'
      ? '<b>COPC / Potree 2.0:</b> Fine nodes stream in around the camera focus while distant points stay coarse.'
      : '<b>Plain LAS / LAZ:</b> All points must decode before the first frame appears. Use COPC Converter for instant opens.';
  } else if (s.id === 'colour') {
    const r = RAMPS.find(x => x.id === activeRamp) || RAMPS[0];
    el('detail').textContent = `Palette: ${r.name} · ${r.stops.length} OKLab stops`;
    el('caption').innerHTML = '<b>Perceptual OKLab:</b> Choose any of the 19 ramps from the dropdown above and drag to orbit.';
  } else if (s.id === 'tools') {
    el('detail').textContent = activeMode === 'measure' ? 'Measure · 3D distance, slope, area & 3-pt circle' : activeMode === 'profile' ? 'Profile · click chart to jump to point' : activeMode === 'slice' ? 'Height slice · drag slider to cut elevations' : 'Compare · drag red handle left or right';
    el('caption').innerHTML = '<b>Interactive tools:</b> All cuts, slices, and colour rules run directly on the graphics card.';
  }
}

function animateLoop(ts) {
  if (!lastFrameTime) lastFrameTime = ts;
  const dt = Math.min(0.05, (ts - lastFrameTime) / 1000);
  lastFrameTime = ts;

  const s = SLIDES[slideIndex];
  if (s.id !== 'packed' && !document.hidden) {
    let dirty = false;
    if (autoSpin && !dragging && !reducedMotion()) {
      yaw += dt * 0.2;
      dirty = true;
    }
    if (s.id === 'octree' && streamProgress < 1 && !reducedMotion()) {
      streamProgress = Math.min(1, streamProgress + dt * (activeMode === 'stream' ? 0.55 : 0.42));
      dirty = true;
    }
    if (dirty) renderCanvasFrame();
  }
  rafId = requestAnimationFrame(animateLoop);
}

/* Canvas orbit & compare drag */
const canvasEl = el('stageCanvas');
canvasEl.addEventListener('pointerdown', e => {
  dragging = true;
  lastPointer = { x: e.clientX, y: e.clientY };
  canvasEl.setPointerCapture(e.pointerId);
});
canvasEl.addEventListener('pointermove', e => {
  if (!dragging || !lastPointer) return;
  const dx = e.clientX - lastPointer.x;
  const dy = e.clientY - lastPointer.y;
  yaw += dx * 0.008;
  pitch = Math.max(0.18, Math.min(1.25, pitch + dy * 0.006));
  lastPointer = { x: e.clientX, y: e.clientY };
  renderCanvasFrame();
});
['pointerup', 'pointercancel'].forEach(ev => canvasEl.addEventListener(ev, () => { dragging = false; lastPointer = null; }));

const cmpHandle = el('compareHandle');
let cmpDrag = false;
cmpHandle.addEventListener('pointerdown', e => { cmpDrag = true; cmpHandle.setPointerCapture(e.pointerId); e.stopPropagation(); });
cmpHandle.addEventListener('pointermove', e => {
  if (!cmpDrag) return;
  const r = el('stageWrap').getBoundingClientRect();
  compareRatio = Math.max(0.08, Math.min(0.92, (e.clientX - r.left) / r.width));
  cmpHandle.style.left = `${compareRatio * 100}%`;
  cmpHandle.setAttribute('aria-valuenow', String(Math.round(compareRatio * 100)));
  renderCanvasFrame();
});
['pointerup', 'pointercancel'].forEach(ev => cmpHandle.addEventListener(ev, () => { cmpDrag = false; }));
cmpHandle.addEventListener('keydown', e => {
  if (e.key === 'ArrowLeft') compareRatio = Math.max(0.08, compareRatio - 0.05);
  else if (e.key === 'ArrowRight') compareRatio = Math.min(0.92, compareRatio + 0.05);
  else return;
  cmpHandle.style.left = `${compareRatio * 100}%`;
  renderCanvasFrame();
});

// Slide pills & arrows
el('slidePills').innerHTML = SLIDES.map((s, i) => `<button type="button" role="tab" aria-selected="${i === 0}">${esc(s.tab)}</button>`).join('');
all('#slidePills button').forEach((b, i) => b.onclick = () => renderSlide(i, true));
['prevSlide', 'prevSlideMobile'].forEach(id => el(id).onclick = () => renderSlide(slideIndex - 1, true));
['nextSlide', 'nextSlideMobile'].forEach(id => el(id).onclick = () => renderSlide(slideIndex + 1, true));
el('replayBtn').onclick = () => {
  if (SLIDES[slideIndex].id === 'octree') streamProgress = 0;
  yaw = 0.62; pitch = 0.58;
  renderCanvasFrame();
};
el('showcase').addEventListener('keydown', e => {
  if (e.target.tagName === 'INPUT' || e.target.tagName === 'SELECT') return;
  if (e.key === 'ArrowRight') renderSlide(slideIndex + 1, true);
  if (e.key === 'ArrowLeft') renderSlide(slideIndex - 1, true);
});
window.addEventListener('resize', () => {
  if (SLIDES[slideIndex].id !== 'packed') renderCanvasFrame();
});

/* --------------------------------------------------------------------------
 * Section 2: Annotated workspace preview hotspots
 * -------------------------------------------------------------------------- */
const SPOTS = {
  overview: {
    tag: 'Autzen Stadium · 10.7 M points',
    title: 'Calm dark-mode workspace built for inspection',
    desc: 'PointCloud View keeps the scene front and centre: a compact tool rail on the left, one clean panel on the right, and live detail status along the bottom.',
    bullets: [
      '<strong>Right-click any point</strong> to measure, start a profile, add a note, clip, slice, or hide its class.',
      '<strong>Home start page</strong> brings back recent scenes with thumbnails, camera angle, colours, and measurements.',
      '<strong>Compare mode</strong> splits two open clouds side by side along a draggable divider.'
    ],
    rect: null
  },
  rail: {
    tag: '1 · Left tool rail',
    title: 'Action tools open in compact cards beside the rail',
    desc: 'Move/inspect, measure, elevation profile, notes, classes, clipping box, height slice, and look-through live along one tidy strip.',
    bullets: [
      '<strong>Measure (M):</strong> distance, path, area, and 3-point circle diameter.',
      '<strong>Profile (P):</strong> cross-sections along straight lines or bent measured paths.',
      '<strong>Notes (N):</strong> auto-saved to <code>&lt;name&gt;.inspection.json</code>.'
    ],
    rect: { l: '1.3%', t: '7.5%', w: '4.2%', h: '39.5%' }
  },
  views: {
    tag: '2 · View controls',
    title: 'One-click camera snaps & clean viewport mode',
    desc: 'Jump straight to Fit, Plan, Front, Side, toggle parallel projection, or hide all panels for distraction-free viewing.',
    bullets: [
      'Keyboard equivalents: <code>F</code>, <code>1</code>, <code>2</code>, <code>3</code>, <code>O</code>, and <code>Space</code>.',
      'Parallel view makes architectural walls, facades, and profiles easy to read.'
    ],
    rect: { l: '56%', t: '7.5%', w: '17.2%', h: '5.2%' }
  },
  panel: {
    tag: '3 · Datasets, Colour & Look',
    title: 'All visual controls in one focused panel',
    desc: 'Manage multiple open clouds, switch colour modes and OKLab palettes, enable depth shading, relief light, contours, or hide lonely noise points.',
    bullets: [
      'Colour by true colour, height, height + intensity, intensity, class, return, flight line, scan angle, or dataset.',
      'Advanced settings stay tucked away until you need custom budgets or COPC hints.'
    ],
    rect: { l: '75.2%', t: '7%', w: '23.8%', h: '86.5%' }
  },
  legend: {
    tag: '4 · Scale bar & legend',
    title: 'Live scale bar & mapped elevation ramp',
    desc: 'Reads directly in the dataset’s own units (e.g., US survey feet or metres) with the active OKLab ramp bounds always legible over the scene.',
    bullets: [
      'Here: Autzen Stadium displays <code>407.2 ft</code> to <code>553.8 ft</code> across the Aurora ramp.',
      'Scale adapts smoothly as you zoom or switch to parallel projection.'
    ],
    rect: { l: '1.5%', t: '88.2%', w: '29.5%', h: '4.8%' }
  },
  status: {
    tag: '5 · Status bar & CRS',
    title: 'Coordinate readout, CRS & live detail state',
    desc: 'Shows hovered point coordinates, the declared coordinate system, points currently in view, and whether rendering reached Full detail.',
    bullets: [
      'Displays <strong>Full detail</strong> when every pixel is covered or <strong>Simplified</strong> when capped.',
      'Flags coordinate system mismatches automatically when combining datasets.'
    ],
    rect: { l: '0.5%', t: '94%', w: '99%', h: '5.5%' }
  }
};

function selectSpot(key) {
  const s = SPOTS[key] || SPOTS.overview;
  all('#previewTabs button').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.spot === key)));
  all('.hotspot').forEach(h => h.setAttribute('aria-pressed', String(h.dataset.spot === key)));
  el('spotTag').textContent = s.tag;
  el('spotTitle').textContent = s.title;
  el('spotDesc').textContent = s.desc;
  el('spotList').innerHTML = s.bullets.map(b => `<li>${b}</li>`).join('');
  const box = el('spotBox');
  if (s.rect) {
    box.style.left = s.rect.l;
    box.style.top = s.rect.t;
    box.style.width = s.rect.w;
    box.style.height = s.rect.h;
    box.classList.add('on');
  } else {
    box.classList.remove('on');
  }
}
all('#previewTabs button, .hotspot').forEach(btn => btn.onclick = () => selectSpot(btn.dataset.spot));

/* --------------------------------------------------------------------------
 * Section 3: Interactive OKLab Palette Gallery
 * -------------------------------------------------------------------------- */
let galRamp = 'aurora';
const galOpts = { reverse: false, stepped: false, repeat: false };

function renderPaletteGallery() {
  const renderCard = r => `<button type="button" class="swatch-card" data-pal="${r.id}" aria-pressed="${r.id === galRamp}"><span class="swatch-grad" style="background:${rampCssGradient(r.id, galOpts)}"></span><span class="swatch-name">${esc(r.name)}</span></button>`;
  el('palOwnGrid').innerHTML = RAMPS.filter(r => r.group === 'own').map(renderCard).join('');
  el('palClassicGrid').innerHTML = RAMPS.filter(r => r.group === 'classic').map(renderCard).join('');
  all('.swatch-card').forEach(c => c.onclick = () => {
    galRamp = c.dataset.pal;
    renderPaletteGallery();
  });
  const cur = RAMPS.find(r => r.id === galRamp) || RAMPS[0];
  el('palActiveName').textContent = cur.name;
  el('palActiveMeta').textContent = `${cur.group === 'own' ? 'Original palette' : 'Classic ramp'} · OKLab blended (${cur.stops.length} stops) · matches src/colour.rs`;
  el('palPreviewBar').style.background = rampCssGradient(cur.id, galOpts);
}
[['palReverse', 'reverse'], ['palStepped', 'stepped'], ['palRepeat', 'repeat']].forEach(([id, key]) => {
  el(id).onclick = () => {
    galOpts[key] = !galOpts[key];
    el(id).setAttribute('aria-pressed', String(galOpts[key]));
    renderPaletteGallery();
  };
});
el('palTry3d').onclick = () => {
  activeRamp = galRamp;
  renderSlide(1, false);
  el('subSelect').value = galRamp;
  syncSlideDetail();
  renderCanvasFrame();
  el('start').scrollIntoView({ behavior: reducedMotion() ? 'auto' : 'smooth' });
};

/* --------------------------------------------------------------------------
 * Section 4: Interactive CLI Terminal Snippet
 * -------------------------------------------------------------------------- */
const CLI_SNIPPETS = {
  open: {
    raw: '"PointCloud View.exe" site.copc.laz corridor.vpc survey.e57',
    html: `<span class="tok-prompt">$ </span><span class="tok-cmd">"PointCloud View.exe"</span> <span class="tok-str">site.copc.laz</span> <span class="tok-str">corridor.vpc</span> <span class="tok-str">survey.e57</span>\n<span class="tok-comment"># Opens all files, folders, or links together in one shared scene</span>`,
    note: 'Pass one or more local files, tile folders, .vpc catalogs, or remote URLs to combine them in one window.'
  },
  info: {
    raw: '"PointCloud View.exe" --info autzen-classified.copc.laz',
    html: `<span class="tok-prompt">$ </span><span class="tok-cmd">"PointCloud View.exe"</span> <span class="tok-flag">--info</span> <span class="tok-str">autzen-classified.copc.laz</span>\n<span class="tok-comment"># Prints format, point count, bounds, CRS, and streaming metadata without opening a window</span>`,
    note: 'Works with local files, folders, and remote HTTPS/S3 links.'
  },
  stream: {
    raw: '"PointCloud View.exe" https://example.org/clouds/site.copc.laz',
    html: `<span class="tok-prompt">$ </span><span class="tok-cmd">"PointCloud View.exe"</span> <span class="tok-str">https://example.org/clouds/site.copc.laz</span>\n<span class="tok-comment"># Streams only the octree nodes in view (up to 32 concurrent HTTP range requests)</span>`,
    note: 'Also supports signed S3 and Azure URLs, .vpc files, and Potree 2.0 metadata.json links.'
  },
  build: {
    raw: 'cargo build --release\ncargo test --release --offline',
    html: `<span class="tok-prompt">$ </span><span class="tok-cmd">cargo</span> build <span class="tok-flag">--release</span>\n<span class="tok-prompt">$ </span><span class="tok-cmd">cargo</span> test <span class="tok-flag">--release --offline</span>\n<span class="tok-comment"># Or double-click Rebuild Release.cmd on Windows</span>`,
    note: 'Needs Rust and Visual Studio C++ Build Tools. Only the first build requires internet access.'
  }
};
let activeCli = 'open';
function renderCli(key) {
  activeCli = key;
  const s = CLI_SNIPPETS[key] || CLI_SNIPPETS.open;
  all('[data-cli]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.cli === key)));
  el('termBody').innerHTML = s.html;
  el('termNote').textContent = s.note;
}
all('[data-cli]').forEach(b => b.onclick = () => renderCli(b.dataset.cli));
el('termCopy').onclick = async () => {
  const txt = CLI_SNIPPETS[activeCli].raw;
  const btn = el('termCopy');
  try {
    await navigator.clipboard.writeText(txt);
    btn.textContent = 'Copied ✓';
    btn.classList.add('copied');
  } catch {
    btn.textContent = 'Select text';
  }
  setTimeout(() => { btn.textContent = 'Copy'; btn.classList.remove('copied'); }, 1700);
};

/* --------------------------------------------------------------------------
 * Section 5: Searchable Guide filter
 * -------------------------------------------------------------------------- */
const topics = all('.topic');
const filterInput = el('filter');
let savedOpen = null;
filterInput.addEventListener('input', () => {
  const words = filterInput.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
  if (words.length && !savedOpen) savedOpen = topics.map(d => d.open);
  let count = 0;
  topics.forEach((item, i) => {
    const hay = (item.id + ' ' + item.textContent).toLowerCase();
    const match = words.every(w => hay.includes(w));
    item.hidden = !match;
    if (match) count++;
    if (words.length) item.open = match;
    else if (savedOpen) item.open = savedOpen[i];
  });
  if (!words.length) savedOpen = null;
  el('matches').textContent = words.length ? (count === 0 ? 'No matching topics. Try “octree”, “UTM”, “S3”, or “notes”.' : `${count} matching topic${count === 1 ? '' : 's'}`) : '';
});

/* --------------------------------------------------------------------------
 * Theme switcher & live GitHub Release resolver
 * -------------------------------------------------------------------------- */
function syncTheme() {
  const root = document.documentElement;
  all('#theme button').forEach(b => {
    b.setAttribute('aria-pressed', String(root.dataset.theme === b.value));
    b.onclick = () => {
      root.dataset.theme = b.value;
      try { localStorage.setItem('pcv-docs-theme', b.value); } catch {}
      syncTheme();
    };
  });
}

fetch('https://api.github.com/repos/MustafaMohammedain/PointCloud-View/releases/latest')
  .then(r => r.ok ? r.json() : Promise.reject(r.status))
  .then(release => {
    const asset = Array.isArray(release.assets) && release.assets.find(a => /-windows\.zip$/i.test(a.name));
    if (!asset) return;
    all('[data-download="windows"]').forEach(a => { a.href = asset.browser_download_url; });
    const mb = asset.size / 1048576;
    const sizeText = mb < 10 ? mb.toFixed(1) + ' MB' : Math.round(mb) + ' MB';
    const tag = release.tag_name ? ` \u00a0·\u00a0 ${release.tag_name}` : '';
    all('[data-size="windows"]').forEach(s => { s.textContent = `${tag} \u00a0·\u00a0 ${sizeText}`; });
  })
  .catch(() => {});

syncTheme();
renderPaletteGallery();
renderCli('open');
selectSpot('overview');
renderSlide(0, true);
rafId = requestAnimationFrame(animateLoop);
