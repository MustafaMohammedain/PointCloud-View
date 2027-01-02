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
const flatLutCache = new Map();
function getRampLut(id) {
  if (lutCache.has(id)) return lutCache.get(id);
  const ramp = RAMPS.find(r => r.id === id) || RAMPS[0];
  const pts = ramp.stops.map(hexToOklab);
  const lut = new Array(256);
  const rArr = new Uint8Array(256);
  const gArr = new Uint8Array(256);
  const bArr = new Uint8Array(256);
  for (let i = 0; i < 256; i++) {
    const v = (i / 255) * (pts.length - 1);
    const k = Math.min(pts.length - 2, Math.floor(v));
    const f = v - k;
    const rgb = oklabToRgb(
      pts[k][0] + (pts[k + 1][0] - pts[k][0]) * f,
      pts[k][1] + (pts[k + 1][1] - pts[k][1]) * f,
      pts[k][2] + (pts[k + 1][2] - pts[k][2]) * f
    );
    lut[i] = rgb;
    rArr[i] = rgb[0];
    gArr[i] = rgb[1];
    bArr[i] = rgb[2];
  }
  lutCache.set(id, lut);
  flatLutCache.set(id, { r: rArr, g: gArr, b: bArr });
  return lut;
}
function getFlatLut(id) {
  if (!flatLutCache.has(id)) getRampLut(id);
  return flatLutCache.get(id);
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
 * Dense ~55,000-point Autzen-inspired LiDAR scene in flat TypedArrays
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

function buildDensePointCloud() {
  const rand = mulberry32(20260407);
  const MAX_PTS = 58000;
  const x = new Float32Array(MAX_PTS);
  const y = new Float32Array(MAX_PTS);
  const z = new Float32Array(MAX_PTS);
  const zt = new Float32Array(MAX_PTS);
  const relief = new Float32Array(MAX_PTS);
  const cr = new Uint8Array(MAX_PTS);
  const cg = new Uint8Array(MAX_PTS);
  const cb = new Uint8Array(MAX_PTS);
  const level = new Uint8Array(MAX_PTS);
  const noise = new Uint8Array(MAX_PTS);
  const kind = new Uint8Array(MAX_PTS); // 0=ground, 1=water, 2=road, 3=stadium, 4=building, 5=tree, 6=noise
  let n = 0;

  const push = (px, py, pz, r, g, b, lvl, knd, rel, ns) => {
    if (n >= MAX_PTS) return;
    x[n] = px; y[n] = py; z[n] = pz;
    cr[n] = Math.max(0, Math.min(255, r));
    cg[n] = Math.max(0, Math.min(255, g));
    cb[n] = Math.max(0, Math.min(255, b));
    level[n] = lvl;
    kind[n] = knd;
    relief[n] = rel;
    noise[n] = ns ? 1 : 0;
    n++;
  };

  // Terrain surface matching Autzen Stadium river valley & terraced plaza
  const stCx = 0.04, stCy = -0.02;
  const groundZ = (px, py) => {
    const rolling = Math.sin(px * 1.35 + 0.5) * Math.cos(py * 1.15 - 0.25) * 0.075
      + Math.sin(px * 2.6 - py * 1.8) * 0.025;
    // Gently flatten around the stadium campus plaza
    const ds = Math.hypot((px - stCx) * 0.85, py - stCy);
    const flatW = Math.exp(-ds * ds * 3.1);
    let h = rolling * (1 - flatW * 0.82) + 0.03 * py - 0.015 * px;
    // Smooth river channel sweeping along the front-left/bottom edge
    const riverCenter = -0.84 + 0.13 * Math.sin(px * 2.0 + 0.4);
    const dRiver = Math.abs(py - riverCenter);
    if (dRiver < 0.29) {
      const t = 1 - dRiver / 0.29;
      h -= 0.11 * t * t * (3 - 2 * t);
    }
    return h;
  };

  // Deterministic sun relief from finite difference
  const sunRelief = (px, py) => {
    const e = 0.035;
    const dzdx = (groundZ(px + e, py) - groundZ(px - e, py)) / (2 * e);
    const dzdy = (groundZ(px, py + e) - groundZ(px, py - e)) / (2 * e);
    const dot = (-dzdx * 0.55 - dzdy * 0.42 + 0.72) / Math.hypot(dzdx, dzdy, 1);
    return Math.max(0.68, Math.min(1.22, 0.56 + dot * 0.68));
  };

  // 1. Continuous structured terrain grid (175 x 160 = 28,000 pts)
  const gx = 175, gy = 160;
  for (let iy = 0; iy < gy; iy++) {
    for (let ix = 0; ix < gx; ix++) {
      const px = -1.24 + (ix + (rand() - 0.5) * 0.85) * (2.48 / gx);
      const py = -1.14 + (iy + (rand() - 0.5) * 0.85) * (2.28 / gy);
      const pz = groundZ(px, py) + (rand() - 0.5) * 0.006;

      const riverCenter = -0.84 + 0.13 * Math.sin(px * 2.0 + 0.4);
      const isWater = Math.abs(py - riverCenter) < 0.16;
      const roadLine = 0.32 * px + 0.54;
      const road2 = -0.52 * px + 0.08;
      const isRoad = !isWater && (Math.abs(py - roadLine) < 0.048 || (py < -0.25 && Math.abs(px + 0.78) < 0.036) || (py > 0.36 && Math.abs(py - road2) < 0.034));
      const parkingDist = Math.hypot((px + 0.55) * 0.8, py - 0.04);
      const isPlaza = !isWater && (parkingDist < 0.36 || Math.hypot((px - stCx) * 0.85, py - stCy) < 0.55);

      // Progressive LOD density (even grid for L0/L1, fuller around center for L2/L3)
      const lvl = ((ix & 3) === 0 && (iy & 3) === 0) ? 0
        : ((ix & 1) === 0 && (iy & 1) === 0) ? 1
        : (((ix + iy) & 1) === 0) ? 2 : 3;

      const rel = isWater ? 0.94 : sunRelief(px, py);
      if (isWater) {
        push(px, py, groundZ(px, riverCenter) + 0.008, 28 + rand() * 14, 68 + rand() * 20, 112 + rand() * 24, lvl, 1, rel, false);
      } else if (isRoad) {
        push(px, py, pz + 0.006, 98 + rand() * 18, 104 + rand() * 18, 112 + rand() * 16, lvl, 2, rel, false);
      } else if (isPlaza) {
        push(px, py, pz + 0.003, 122 + rand() * 24, 126 + rand() * 20, 124 + rand() * 18, lvl, 0, rel, false);
      } else {
        const gVar = rand();
        push(px, py, pz, 62 + gVar * 26, 108 + gVar * 34, 58 + gVar * 20, lvl, 0, rel, false);
      }
    }
  }

  // 2. Wide, realistic oval stadium (Autzen-inspired proportions, ~7,600 pts)
  const stBase = groundZ(stCx, stCy);
  const stRot = -0.14;
  const crS = Math.cos(stRot), srS = Math.sin(stRot);
  const toWorld = (lx, ly, lz) => [stCx + lx * crS - ly * srS, stCy + lx * srS + ly * crS, stBase + lz];

  // Turf field
  for (let i = 0; i < 1200; i++) {
    const lx = (rand() * 2 - 1) * 0.21;
    const ly = (rand() * 2 - 1) * 0.115;
    if ((lx * lx) / (0.21 * 0.21) + (ly * ly) / (0.115 * 0.115) > 1) continue;
    const stripe = (Math.floor((lx + 0.21) / 0.042) & 1) === 0 ? 12 : -8;
    const [px, py, pz] = toWorld(lx, ly, 0.012);
    const lvl = i % 10 === 0 ? 0 : i % 4 === 0 ? 1 : i % 2 === 0 ? 2 : 3;
    push(px, py, pz, 38 + rand() * 12, 138 + stripe + rand() * 18, 66 + rand() * 14, lvl, 3, 1.0, false);
  }
  // Stepped oval seating bowl (gentle realistic height 0.02..0.18)
  for (let i = 0; i < 4000; i++) {
    const ang = rand() * Math.PI * 2;
    const ring = Math.pow(rand(), 0.72);
    const rx = 0.20 + ring * 0.19;
    const ry = 0.115 + ring * 0.145;
    const tierH = 0.02 + Math.floor(ring * 10) * 0.016;
    const [px, py, pz] = toWorld(Math.cos(ang) * rx, Math.sin(ang) * ry, tierH);
    const sun = 0.85 + Math.cos(ang - 1.1) * 0.18;
    const lvl = i % 12 === 0 ? 0 : i % 4 === 0 ? 1 : i % 2 === 0 ? 2 : 3;
    push(px, py, pz, 170 + rand() * 30, 166 + rand() * 28, 158 + rand() * 24, lvl, 3, sun, false);
  }
  // Two iconic curved grandstand canopies (north & south)
  for (let side = -1; side <= 1; side += 2) {
    for (let i = 0; i < 1100; i++) {
      const ang = (side > 0 ? Math.PI * 0.5 : -Math.PI * 0.5) + (rand() - 0.5) * 1.45;
      const ring = 0.62 + rand() * 0.36;
      const rx = 0.21 + ring * 0.20;
      const ry = 0.125 + ring * 0.15;
      const arch = 0.255 + (1 - ring) * 0.028 + Math.cos((ang - side * Math.PI * 0.5) * 1.8) * 0.018;
      const [px, py, pz] = toWorld(Math.cos(ang) * rx, Math.sin(ang) * ry, arch);
      const lvl = i % 8 === 0 ? 0 : i % 3 === 0 ? 1 : i % 2 === 0 ? 2 : 3;
      push(px, py, pz, 212 + rand() * 26, 218 + rand() * 22, 226 + rand() * 18, lvl, 3, 1.12, false);
    }
  }
  // Exterior stadium facade wall
  for (let i = 0; i < 900; i++) {
    const ang = rand() * Math.PI * 2;
    const h = rand() * 0.175;
    const [px, py, pz] = toWorld(Math.cos(ang) * 0.39, Math.sin(ang) * 0.26, h);
    const sun = 0.78 + Math.cos(ang - 0.8) * 0.22;
    push(px, py, pz, 148 + rand() * 24, 152 + rand() * 22, 158 + rand() * 20, i % 3 === 0 ? 1 : 2, 3, sun, false);
  }
  // 4 stadium floodlight towers
  const towers = [[0.34, 0.21], [-0.34, 0.21], [0.34, -0.21], [-0.34, -0.21]];
  for (const [tlx, tly] of towers) {
    for (let i = 0; i < 42; i++) {
      const h = 0.18 + (i / 41) * 0.19;
      const [px, py, pz] = toWorld(tlx + (rand() - 0.5) * 0.012, tly + (rand() - 0.5) * 0.012, h);
      push(px, py, pz, 225, 232, 240, 2, 3, 1.18, false);
    }
  }

  // 3. Adjacent campus & practice buildings with crisp roofs + walls (~3,200 pts)
  const buildings = [
    { cx: -0.58, cy: 0.42, w: 0.28, d: 0.17, h: 0.12, rot: -0.14 },
    { cx: 0.56, cy: 0.34, w: 0.22, d: 0.15, h: 0.10, rot: -0.12 },
    { cx: -0.68, cy: -0.16, w: 0.19, d: 0.14, h: 0.09, rot: 0.08 },
    { cx: 0.48, cy: -0.22, w: 0.17, d: 0.11, h: 0.085, rot: -0.18 }
  ];
  for (const b of buildings) {
    const cb_ = Math.cos(b.rot), sb_ = Math.sin(b.rot);
    const base = groundZ(b.cx, b.cy);
    const roofPts = 520;
    for (let i = 0; i < roofPts; i++) {
      const lx = (rand() - 0.5) * b.w;
      const ly = (rand() - 0.5) * b.d;
      const px = b.cx + lx * cb_ - ly * sb_;
      const py = b.cy + lx * sb_ + ly * cb_;
      const lvl = i % 10 === 0 ? 0 : i % 4 === 0 ? 1 : i % 2 === 0 ? 2 : 3;
      push(px, py, base + b.h + (rand() - 0.5) * 0.005, 198 + rand() * 24, 202 + rand() * 22, 208 + rand() * 20, lvl, 4, 1.08, false);
    }
    for (let i = 0; i < 280; i++) {
      const side = Math.floor(rand() * 4);
      const u = rand() - 0.5;
      const lx = side === 0 ? -b.w * 0.5 : side === 1 ? b.w * 0.5 : u * b.w;
      const ly = side === 2 ? -b.d * 0.5 : side === 3 ? b.d * 0.5 : u * b.d;
      const lz = rand() * b.h;
      const px = b.cx + lx * cb_ - ly * sb_;
      const py = b.cy + lx * sb_ + ly * cb_;
      const sun = side === 1 || side === 2 ? 0.78 : 1.02;
      push(px, py, base + lz, 156 + rand() * 20, 158 + rand() * 20, 162 + rand() * 18, i % 3 === 0 ? 1 : 2, 4, sun, false);
    }
  }

  // 4. Lush multi-lobe forest belts & tree clusters (~17,000 pts)
  const groves = [
    // Riverbank forest belt
    [-1.08, -0.56, 0.16, 0.34], [-0.92, -0.58, 0.15, 0.38], [-0.72, -0.54, 0.17, 0.32], [-0.50, -0.57, 0.16, 0.40],
    [-0.30, -0.53, 0.14, 0.33], [-0.08, -0.56, 0.16, 0.39], [0.14, -0.52, 0.15, 0.35], [0.36, -0.54, 0.17, 0.42],
    [0.58, -0.50, 0.16, 0.36], [0.80, -0.54, 0.18, 0.38], [1.02, -0.46, 0.17, 0.33],
    // West woodland
    [-1.08, -0.24, 0.17, 0.36], [-0.98, 0.04, 0.18, 0.40], [-1.06, 0.32, 0.16, 0.35], [-0.94, 0.58, 0.18, 0.41],
    [-0.86, 0.82, 0.17, 0.37], [-1.08, 0.72, 0.16, 0.32], [-0.76, 0.14, 0.12, 0.25], [-0.44, -0.34, 0.12, 0.27],
    // East woodland
    [0.86, -0.22, 0.18, 0.38], [1.05, -0.06, 0.17, 0.42], [0.92, 0.18, 0.16, 0.34], [1.06, 0.42, 0.19, 0.40],
    [0.84, 0.56, 0.17, 0.36], [0.96, 0.80, 0.18, 0.39], [0.72, 0.78, 0.16, 0.33], [0.68, -0.02, 0.13, 0.29],
    // North ridge trees
    [-0.58, 0.84, 0.18, 0.38], [-0.34, 0.88, 0.17, 0.42], [-0.10, 0.82, 0.16, 0.34], [0.16, 0.88, 0.18, 0.40],
    [0.42, 0.84, 0.17, 0.37], [-0.22, 0.62, 0.12, 0.27], [0.06, 0.60, 0.13, 0.29], [0.30, 0.62, 0.12, 0.26],
    // Far south bank trees
    [-0.95, -1.04, 0.14, 0.28], [-0.45, -1.06, 0.15, 0.32], [0.05, -1.02, 0.16, 0.30], [0.55, -1.05, 0.15, 0.31], [0.95, -1.00, 0.14, 0.28],
    // Scattered campus specimen trees
    [-0.28, 0.34, 0.085, 0.21], [0.28, 0.44, 0.09, 0.23], [-0.42, 0.08, 0.08, 0.20], [0.44, 0.06, 0.085, 0.22],
    [-0.20, -0.34, 0.085, 0.20], [0.24, -0.35, 0.09, 0.22], [-0.82, 0.42, 0.11, 0.26], [0.64, -0.36, 0.11, 0.28],
    [-0.68, 0.66, 0.12, 0.29], [0.58, 0.58, 0.12, 0.30], [0.80, -0.80, 0.11, 0.25], [-0.14, 0.42, 0.08, 0.19],
    [0.74, 0.14, 0.12, 0.28], [-0.84, -0.32, 0.13, 0.31], [0.24, 0.72, 0.12, 0.29], [-0.46, 0.66, 0.13, 0.32]
  ];
  const ptsPerGrove = 300;
  for (let g = 0; g < groves.length; g++) {
    const [gx0, gy0, gr, gh] = groves[g];
    const base = groundZ(gx0, gy0);
    for (let i = 0; i < ptsPerGrove; i++) {
      // Multi-lobe irregular crown feel
      const a = rand() * Math.PI * 2;
      const radN = Math.pow(rand(), 0.52);
      const lobe = 0.8 + 0.26 * Math.sin(a * 3 + g * 1.7);
      const rad = radN * gr * lobe;
      const px = gx0 + Math.cos(a) * rad;
      const py = gy0 + Math.sin(a) * rad;
      const dome = Math.sqrt(Math.max(0.02, 1 - Math.min(1, radN * radN)));
      const shell = 0.62 + rand() * 0.42;
      const pz = base + 0.03 + dome * gh * shell;
      // Subtle canopy directional lighting
      const light = Math.max(0.62, Math.min(1.22, 0.65 + dome * 0.42 + (Math.cos(a - 0.85) * 0.16 * radN)));
      const lvl = i % 16 === 0 ? 0 : i % 5 === 0 ? 1 : i % 2 === 0 ? 2 : 3;
      const v = rand();
      push(px, py, pz, 34 + v * 32, 108 + v * 66, 42 + v * 28, lvl, 5, light, false);
    }
  }

  // 5. Outlier / noise points (classes 7 & 18) for "Hide Noise"
  for (let i = 0; i < 240; i++) {
    const high = i % 3 !== 0;
    const px = (rand() * 2 - 1) * 1.18;
    const py = (rand() * 2 - 1) * 1.02;
    const pz = high ? 0.50 + rand() * 0.36 : -0.34 - rand() * 0.24;
    push(px, py, pz, 220, 190, 175, 2, 6, 1.0, true);
  }

  // Compute elevation normalization (excluding noise)
  let zMin = Infinity, zMax = -Infinity;
  for (let i = 0; i < n; i++) {
    if (!noise[i]) {
      if (z[i] < zMin) zMin = z[i];
      if (z[i] > zMax) zMax = z[i];
    }
  }
  const invSpan = 1 / Math.max(1e-5, zMax - zMin);
  for (let i = 0; i < n; i++) {
    const t = (z[i] - zMin) * invSpan;
    zt[i] = t < 0 ? 0 : t > 1 ? 1 : t;
  }

  return { count: n, x, y, z, zt, relief, cr, cg, cb, level, kind, noise, zMin, zMax };
}

const CLOUD = buildDensePointCloud();

/* --------------------------------------------------------------------------
 * Pre-sampled real elevation profile along stadium center line (y ≈ -0.02)
 * -------------------------------------------------------------------------- */
const PROFILE_SAMPLES = (() => {
  const bins = 64;
  const maxZ = new Float32Array(bins);
  for (let i = 0; i < bins; i++) maxZ[i] = -1e9;
  for (let i = 0; i < CLOUD.count; i++) {
    if (CLOUD.noise[i]) continue;
    if (Math.abs(CLOUD.y[i] + 0.02) > 0.055) continue;
    const b = Math.floor(((CLOUD.x[i] + 1.18) / 2.36) * (bins - 1));
    if (b >= 0 && b < bins && CLOUD.zt[i] > maxZ[b]) maxZ[b] = CLOUD.zt[i];
  }
  for (let i = 0; i < bins; i++) {
    if (maxZ[i] < 0) maxZ[i] = i > 0 ? maxZ[i - 1] : 0.25;
  }
  return maxZ;
})();

/* --------------------------------------------------------------------------
 * Showcase state & slide definitions
 * -------------------------------------------------------------------------- */
const SLIDES = [
  {
    id: 'octree',
    tab: 'Streaming Octree',
    tag: '01 / Streaming',
    title: 'See how a point cloud loads',
    desc: 'Switch between COPC and plain LAS to see the difference. COPC shows an overview first, then brings in finer detail near the camera. Plain LAS needs a full read before the first view.',
    chips: ['Header + root first', 'Priority LOD queue', 'COPC & Potree 2.0'],
    actionHref: '#preview',
    actionText: 'Tour the workspace ↑',
    modes: [['stream', 'COPC / Potree Stream'], ['full', 'Plain LAS / LAZ']],
    sub: [['mid', 'Mid-range'], ['overview', 'Overview'], ['close', 'Close-up']]
  },
  {
    id: 'colour',
    tab: 'OKLab Palettes & Look',
    tag: '02 / Colour and shading',
    title: 'Read the shape of the ground',
    desc: 'Colour the scene by height, then add relief shading or contours. Try hiding isolated points to see the surfaces more clearly.',
    chips: ['12 original + 7 classic', 'Depth & relief shading', 'Hide lonely points'],
    actionHref: '#palettes',
    actionText: 'Explore all 19 palettes ↑',
    modes: [['height', 'Height'], ['shaded', 'Depth + Relief'], ['contours', 'Contours'], ['clean', 'Hide Noise']],
    sub: RAMPS.map(r => [r.id, r.name])
  },
  {
    id: 'tools',
    tab: 'Tools & Compare',
    tag: '03 / Inspection',
    title: 'Follow a feature through the scan',
    desc: 'Click a point on the profile, move a height slice through the scene or drag the divider to compare true colour with elevation.',
    chips: ['3D distance & slope', 'Linked profile chart', 'Split view'],
    actionHref: '#preview',
    actionText: 'Explore the workspace ↑',
    modes: [['measure', 'Measure (M)'], ['profile', 'Profile (P)'], ['slice', 'Height Slice (H)'], ['compare', 'Compare']],
    sub: [['orbit', 'Auto-orbit'], ['still', 'Still camera']]
  },
  {
    id: 'packed',
    tab: '16-Byte GPU Points',
    tag: '04 / GPU rendering',
    title: 'Keep fine detail at large coordinates',
    desc: 'The viewer stores positions relative to small sections of the cloud. This reduces visible jitter in UTM coordinates while keeping each point to 16 bytes on the GPU.',
    chips: ['16 bytes / point', '21 bits per axis', 'Dots before discs'],
    actionHref: '#guide',
    actionText: 'Read the technical guide ↓',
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
let profileT = 0.52;
let yaw = -0.62;
let pitch = 0.64;
let userZoom = 1.0;
let dragging = false;
let lastPointer = null;
let autoSpin = true;
let lastFrameTime = 0;

/* --------------------------------------------------------------------------
 * Fast Software Z-Buffer + Screen-Space EDL Renderer
 * -------------------------------------------------------------------------- */
const IS_LITTLE_ENDIAN = (() => {
  const buf = new ArrayBuffer(4);
  new Uint32Array(buf)[0] = 0x0A0B0C0D;
  return new Uint8Array(buf)[0] === 0x0D;
})();

function packRGBA(r, g, b) {
  return IS_LITTLE_ENDIAN
    ? (0xFF000000 | (b << 16) | (g << 8) | r) >>> 0
    : ((r << 24) | (g << 16) | (b << 8) | 0xFF) >>> 0;
}
const BG_PIXEL = packRGBA(10, 19, 24); // #0a1318 matching Theme::Dark::ground

let zbuf = null;
let imgData = null;
let pixels32 = null;
let bufW = 0;
let bufH = 0;

function ensureBuffers(ctx, rw, rh) {
  if (bufW === rw && bufH === rh && imgData) return;
  bufW = rw;
  bufH = rh;
  imgData = ctx.createImageData(rw, rh);
  pixels32 = new Uint32Array(imgData.data.buffer);
  zbuf = new Float32Array(rw * rh);
}

function makeProjector(w, h, zoomMul) {
  const cy = Math.cos(yaw), sy = Math.sin(yaw);
  const cp = Math.cos(pitch), sp = Math.sin(pitch);
  const scale = Math.min(w, h) * 0.58 * zoomMul * userZoom;
  const dist = 3.6;
  const hw = w * 0.5;
  const hh = h * 0.54;
  return (px, py, pz) => {
    const rx = px * cy - py * sy;
    const ry = px * sy + py * cy;
    const depth = ry * cp - pz * sp;
    const pz2 = ry * sp + pz * cp;
    const inv = dist / (dist + depth);
    return {
      sx: hw + rx * scale * inv,
      sy: hh - pz2 * scale * inv,
      depth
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
  for (let i = 0; i < edges.length; i++) {
    const a = c[edges[i][0]], b = c[edges[i][1]];
    ctx.moveTo(a.sx, a.sy);
    ctx.lineTo(b.sx, b.sy);
  }
  ctx.stroke();
  ctx.restore();
}

function updateLegendBar() {
  const leg = el('stageLegend');
  const bar = el('stageLegendBar');
  const zoom = el('stageZoom');
  const slide = SLIDES[slideIndex];
  const hideAll = slide.id === 'packed';
  zoom.hidden = hideAll;
  leg.hidden = hideAll || (slide.id === 'tools' && activeMode === 'compare');
  if (!leg.hidden) {
    const rampId = slide.id === 'colour' ? activeRamp : 'aurora';
    bar.style.background = rampCssGradient(rampId, null);
  }
}

function renderCanvasFrame() {
  const canvas = el('stageCanvas');
  if (!canvas || canvas.hidden) return;
  const rect = canvas.getBoundingClientRect();
  if (rect.width < 10 || rect.height < 10) return;

  const dpr = Math.min(window.devicePixelRatio || 1, rect.width < 520 ? 1.0 : 1.5);
  const maxW = 900;
  const scaleD = Math.min(dpr, maxW / rect.width);
  const rw = Math.max(300, Math.round(rect.width * scaleD));
  const rh = Math.max(220, Math.round(rect.height * scaleD));
  if (canvas.width !== rw || canvas.height !== rh) {
    canvas.width = rw;
    canvas.height = rh;
  }

  const ctx = canvas.getContext('2d');
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ensureBuffers(ctx, rw, rh);

  // Clear Z-buffer & background
  pixels32.fill(BG_PIXEL);
  zbuf.fill(1e9);

  const slide = SLIDES[slideIndex];
  const zoomMul = slide.id === 'octree'
    ? (subValue === 'overview' ? 0.84 : subValue === 'close' ? 1.38 : 1.04)
    : 1.04;
  const cy = Math.cos(yaw), sy = Math.sin(yaw);
  const cp = Math.cos(pitch), sp = Math.sin(pitch);
  const pScale = Math.min(rw, rh) * 0.58 * zoomMul * userZoom;
  const dist = 3.6;
  const hw = rw * 0.5;
  const hh = rh * 0.54;

  const rampId = slide.id === 'colour' ? activeRamp : 'aurora';
  const lut = getFlatLut(rampId);
  const lr = lut.r, lg = lut.g, lb = lut.b;

  const isCompare = slide.id === 'tools' && activeMode === 'compare';
  const splitX = rw * compareRatio;
  const isShaded = slide.id === 'colour' && activeMode === 'shaded';
  const isContours = slide.id === 'colour' && activeMode === 'contours';
  const hideNoise = !(slide.id === 'colour' && activeMode !== 'clean');
  const sliceActive = slide.id === 'tools' && activeMode === 'slice';
  const profileActive = slide.id === 'tools' && activeMode === 'profile';
  const fullBlocked = slide.id === 'octree' && activeMode === 'full' && streamProgress < 0.99;

  let visibleCount = 0;
  const { count, x, y, z, zt, relief, cr, cg, cb, level, noise } = CLOUD;

  const splatBase = (slide.id === 'octree' && subValue === 'close') || userZoom > 1.25 ? 2 : 2;
  const rw1 = rw - 1;
  const rh1 = rh - 1;

  if (!fullBlocked) {
    const prog = streamProgress;
    const isOctreeStream = slide.id === 'octree' && activeMode === 'stream';
    const isOverview = subValue === 'overview';
    const isClose = subValue === 'close';

    for (let i = 0; i < count; i++) {
      if (noise[i] && hideNoise) continue;
      if (sliceActive && zt[i] > sliceMax) continue;

      const px = x[i], py = y[i];
      if (isOctreeStream) {
        const lv = level[i];
        if (lv === 1 && prog < 0.08) continue;
        if (lv === 2) {
          if (prog < 0.28) continue;
          if (isOverview) {
            const dx = px - 0.04, dy = py + 0.02;
            if (dx * dx + dy * dy > 0.68) continue;
          }
        }
        if (lv === 3) {
          if (prog < 0.56) continue;
          if (!isClose) {
            const dx = px - 0.04, dy = py + 0.02;
            if (dx * dx + dy * dy > 0.95) continue;
          }
        }
      }

      const pz = z[i];
      const rx = px * cy - py * sy;
      const ry = px * sy + py * cy;
      const depth = ry * cp - pz * sp;
      const inv = dist / (dist + depth);
      const sx = (hw + rx * pScale * inv) | 0;
      const sy_ = (hh - (ry * sp + pz * cp) * pScale * inv) | 0;
      if (sx < 1 || sx >= rw1 || sy_ < 1 || sy_ >= rh1) continue;

      const idx = sy_ * rw + sx;
      if (depth >= zbuf[idx]) continue;

      let r, g, b;
      if (noise[i]) {
        r = 250; g = 34; b = 52;
      } else if (profileActive && Math.abs(py + 0.02) < 0.045) {
        r = 240; g = 182; b = 87;
      } else if (isCompare && sx < splitX) {
        const rel = relief[i];
        r = Math.min(255, (cr[i] * rel) | 0);
        g = Math.min(255, (cg[i] * rel) | 0);
        b = Math.min(255, (cb[i] * rel) | 0);
      } else {
        const ti = (zt[i] * 255) | 0;
        r = lr[ti]; g = lg[ti]; b = lb[ti];
        if (isShaded) {
          const rel = relief[i];
          r = Math.min(255, (r * rel) | 0);
          g = Math.min(255, (g * rel) | 0);
          b = Math.min(255, (b * rel) | 0);
        }
        if (isContours) {
          const band = (zt[i] * 10) % 1;
          if (band < 0.095) {
            r = Math.min(255, r + 95);
            g = Math.min(255, g + 95);
            b = Math.min(255, b + 95);
          }
        }
      }

      const col = packRGBA(r, g, b);
      // 2x2 splat seals sparse areas cleanly like PointCloud View discs
      const s2 = (isOctreeStream && level[i] <= 1 && prog < 0.45) || noise[i] ? 2 : splatBase;
      if (s2 === 2) {
        if (depth < zbuf[idx]) { zbuf[idx] = depth; pixels32[idx] = col; }
        if (depth < zbuf[idx + 1]) { zbuf[idx + 1] = depth; pixels32[idx + 1] = col; }
        const idx2 = idx + rw;
        if (depth < zbuf[idx2]) { zbuf[idx2] = depth; pixels32[idx2] = col; }
        if (depth < zbuf[idx2 + 1]) { zbuf[idx2 + 1] = depth; pixels32[idx2 + 1] = col; }
      } else {
        zbuf[idx] = depth;
        pixels32[idx] = col;
      }
      visibleCount++;
    }

    // Screen-space Eye-Dome Lighting (EDL) pass (endian-agnostic)
    const edlStrength = isShaded ? 3.8 : 1.7;
    const u8 = imgData.data;
    for (let yy = 1; yy < rh1; yy++) {
      let row = yy * rw;
      for (let xx = 1; xx < rw1; xx++) {
        const i = row + xx;
        const d = zbuf[i];
        if (d > 1e8) continue;
        let sum = 0;
        const d0 = zbuf[i - 1]; if (d0 < 1e8 && d > d0) sum += d - d0;
        const d1 = zbuf[i + 1]; if (d1 < 1e8 && d > d1) sum += d - d1;
        const d2 = zbuf[i - rw]; if (d2 < 1e8 && d > d2) sum += d - d2;
        const d3 = zbuf[i + rw]; if (d3 < 1e8 && d > d3) sum += d - d3;
        if (sum > 0.008) {
          const shade = Math.exp(-sum * edlStrength);
          const o = i << 2;
          u8[o] = (u8[o] * shade) | 0;
          u8[o + 1] = (u8[o + 1] * shade) | 0;
          u8[o + 2] = (u8[o + 2] * shade) | 0;
        }
      }
    }
  }

  ctx.putImageData(imgData, 0, 0);

  // Subtle vector overlays drawn cleanly in buffer space (rw, rh)
  const proj = makeProjector(rw, rh, zoomMul);

  if (slide.id === 'octree') {
    drawWireBox(ctx, proj, -1.24, -1.14, -0.18, 1.24, 1.14, 0.44, '#b6c0cb', 0.22, 1.1);
    if (activeMode === 'stream' && streamProgress > 0.12) {
      drawWireBox(ctx, proj, -0.44, -0.34, -0.06, 0.52, 0.30, 0.36, '#fa1228', 0.72, 1.6);
      if (streamProgress > 0.42) {
        drawWireBox(ctx, proj, -0.22, -0.20, -0.02, 0.30, 0.16, 0.32, '#63cf94', 0.65, 1.25);
      }
    }
  }

  if (slide.id === 'tools' && activeMode === 'measure') {
    const a = proj(-0.58, -0.02, 0.12);
    const b = proj(0.32, 0.14, 0.28);
    const c = proj(0.32, 0.14, 0.12);
    ctx.save();
    ctx.strokeStyle = '#f0b657';
    ctx.lineWidth = Math.max(2, 2.2 * scaleD);
    ctx.beginPath(); ctx.moveTo(a.sx, a.sy); ctx.lineTo(b.sx, b.sy); ctx.stroke();

    ctx.setLineDash([5, 4]);
    ctx.strokeStyle = 'rgba(240,182,87,.62)';
    ctx.lineWidth = Math.max(1.2, 1.4 * scaleD);
    ctx.beginPath(); ctx.moveTo(a.sx, a.sy); ctx.lineTo(c.sx, c.sy); ctx.lineTo(b.sx, b.sy); ctx.stroke();
    ctx.setLineDash([]);

    for (const pt of [a, b]) {
      ctx.fillStyle = '#f0b657';
      ctx.beginPath(); ctx.arc(pt.sx, pt.sy, 5 * scaleD, 0, Math.PI * 2); ctx.fill();
      ctx.strokeStyle = '#0a1318'; ctx.lineWidth = 1.6 * scaleD; ctx.stroke();
    }
    const mx = (a.sx + b.sx) * 0.5;
    const my = (a.sy + b.sy) * 0.5 - 16 * scaleD;
    ctx.font = `600 ${Math.round(11.5 * scaleD)}px Geist, monospace`;
    const label = '3D 142.8 m · ΔXY 141.1 m · ΔZ 22.1 m';
    const tw = ctx.measureText(label).width + 16 * scaleD;
    const th = 22 * scaleD;
    ctx.fillStyle = 'rgba(18,28,34,.92)';
    ctx.strokeStyle = 'rgba(240,182,87,.72)';
    ctx.lineWidth = 1;
    ctx.beginPath(); ctx.roundRect(mx - tw / 2, my - th / 2, tw, th, 6 * scaleD); ctx.fill(); ctx.stroke();
    ctx.fillStyle = '#edf2f5';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(label, mx, my);
    ctx.restore();
  }

  if (profileActive) {
    const px = -1.16 + profileT * 2.32;
    const bi = Math.max(0, Math.min(PROFILE_SAMPLES.length - 1, Math.round(profileT * (PROFILE_SAMPLES.length - 1))));
    const mz = CLOUD.zMin + PROFILE_SAMPLES[bi] * (CLOUD.zMax - CLOUD.zMin);
    const p1 = proj(-1.16, -0.02, 0.04);
    const p2 = proj(1.16, -0.02, 0.04);
    const marker = proj(px, -0.02, mz + 0.02);
    ctx.save();
    ctx.strokeStyle = '#f0b657';
    ctx.lineWidth = 2 * scaleD;
    ctx.setLineDash([6, 4]);
    ctx.beginPath(); ctx.moveTo(p1.sx, p1.sy); ctx.lineTo(p2.sx, p2.sy); ctx.stroke();
    ctx.setLineDash([]);
    ctx.fillStyle = '#fa1228';
    ctx.beginPath(); ctx.arc(marker.sx, marker.sy, 6.5 * scaleD, 0, Math.PI * 2); ctx.fill();
    ctx.strokeStyle = '#ffffff'; ctx.lineWidth = 2 * scaleD; ctx.stroke();
    ctx.restore();
  }

  if (fullBlocked) {
    const pct = Math.round(streamProgress * 100);
    ctx.save();
    ctx.fillStyle = 'rgba(10,19,24,.78)';
    ctx.fillRect(0, 0, rw, rh);
    const bw = Math.min(300 * scaleD, rw - 60);
    const bx = (rw - bw) / 2;
    const by = rh / 2 - 6 * scaleD;
    ctx.fillStyle = '#edf2f5';
    ctx.font = `600 ${Math.round(14 * scaleD)}px Outfit, sans-serif`;
    ctx.textAlign = 'center';
    ctx.fillText(`Reading full LAS / LAZ file… ${pct}%`, rw / 2, by - 16 * scaleD);
    ctx.fillStyle = '#293237';
    ctx.beginPath(); ctx.roundRect(bx, by, bw, 8 * scaleD, 99); ctx.fill();
    ctx.fillStyle = '#fa1228';
    ctx.beginPath(); ctx.roundRect(bx, by, bw * streamProgress, 8 * scaleD, 99); ctx.fill();
    ctx.fillStyle = '#9aaab3';
    ctx.font = `500 ${Math.round(11.5 * scaleD)}px Geist, monospace`;
    ctx.fillText('Convert to COPC to stream a first view', rw / 2, by + 28 * scaleD);
    ctx.restore();
  }

  updateLegendBar();
  updateHud(visibleCount, fullBlocked);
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
      hud.innerHTML = `<span class="hud-pill"><i class="hud-dot"></i>Streaming octree · ${visibleCount.toLocaleString()} pts</span><span class="hud-pill">LOD ${subValue === 'overview' ? 'L0–L1' : subValue === 'close' ? 'L0–L3' : 'L0–L2'}</span>`;
    }
  } else if (slide.id === 'colour') {
    const rName = (RAMPS.find(r => r.id === activeRamp) || RAMPS[0]).name;
    const extra = activeMode === 'clean' ? ' · 240 outliers hidden' : activeMode === 'contours' ? ' · contours on' : activeMode === 'shaded' ? ' · EDL + relief' : '';
    hud.innerHTML = `<span class="hud-pill"><i class="hud-dot"></i>${esc(rName)} (OKLab)${extra}</span><span class="hud-pill">${visibleCount.toLocaleString()} pts</span>`;
  } else {
    const lbl = activeMode === 'measure' ? 'Measure · 3D span' : activeMode === 'profile' ? 'Profile corridor' : activeMode === 'slice' ? `Height slice ≤ ${Math.round(sliceMax * 100)}%` : `Compare · ${Math.round(compareRatio * 100)}%`;
    hud.innerHTML = `<span class="hud-pill"><i class="hud-dot"></i>${lbl}</span><span class="hud-pill">${visibleCount.toLocaleString()} pts</span>`;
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
      { idx: 1, title: 'w[1] · 32 bits', segs: [{ label: 'y high (10b)', w: 170, c: '#0ea5e9' }, { label: 'z (21 bits)', w: 354, c: '#10b981' }, { label: '1b', w: 16, c: '#64748b' }], desc: 'Upper 10 bits of Y + 21-bit local Z coordinate (reduced jitter).' },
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
    el('caption').innerHTML = 'Select a word to see how the viewer fits coordinates, colour and other attributes into 128 bits.';
  } else if (activeMode === 'precision') {
    out += '<text x="32" y="32" fill="var(--ink)" font-size="14" font-weight="700">Quantization step on a 3 km octree root node</text>';
    out += '<rect x="32" y="54" width="276" height="236" rx="10" fill="var(--tile-idle)" stroke="var(--tile-stroke)" stroke-width="1.4"/>';
    out += '<text x="52" y="84" fill="var(--dim)" font-size="12" font-weight="700">16-bit (legacy)</text>';
    out += '<text x="52" y="114" fill="var(--red)" font-size="24" font-weight="700">4.6 cm</text>';
    out += '<text x="52" y="136" fill="var(--sub)" font-size="11.5">65,536 steps per axis</text>';
    for (let i = 0; i < 6; i++) {
      out += `<rect x="${56 + i * 36}" y="${234 - i * 16}" width="32" height="10" rx="2" fill="var(--red)" opacity="0.72"/>`;
    }
    out += '<text x="52" y="268" fill="var(--sub)" font-size="11">Visible stair-stepping close up</text>';
    out += '<rect x="332" y="54" width="276" height="236" rx="10" fill="var(--pale)" stroke="var(--red)" stroke-width="1.8"/>';
    out += '<text x="352" y="84" fill="var(--red)" font-size="12" font-weight="700">21-bit (PointCloud View)</text>';
    out += '<text x="352" y="114" fill="var(--ok)" font-size="24" font-weight="700">1.4 mm</text>';
    out += '<text x="352" y="136" fill="var(--sub)" font-size="11.5">2,097,152 steps per axis</text>';
    for (let i = 0; i < 24; i++) {
      out += `<circle cx="${356 + i * 9.5}" cy="${238 - i * 3.8}" r="3.2" fill="var(--ok)"/>`;
    }
    out += '<text x="352" y="268" fill="var(--ink)" font-size="11" font-weight="600">Halves again at every deeper level</text>';
    el('detail').textContent = '21 bits/axis · 2,097,152 steps · 1.4 mm at 3 km root';
    el('caption').innerHTML = 'The GPU calculates positions relative to the camera to reduce visible jitter.';
  } else {
    out += '<text x="32" y="32" fill="var(--ink)" font-size="14" font-weight="700">Adaptive primitives: dots before discs</text>';
    out += '<rect x="32" y="54" width="276" height="236" rx="10" fill="#0a1318" stroke="#293237" stroke-width="1.4"/>';
    out += '<text x="52" y="82" fill="#63cf94" font-size="12" font-weight="700">Far / dense · 1 px dots</text>';
    for (let r = 0; r < 10; r++) {
      for (let c = 0; c < 18; c++) {
        out += `<rect x="${56 + c * 12}" y="${108 + r * 12}" width="3" height="3" fill="#2bd98a"/>`;
      }
    }
    out += '<text x="52" y="266" fill="#9aaab3" font-size="11">Less GPU work in dense regions</text>';
    out += '<rect x="332" y="54" width="276" height="236" rx="10" fill="#0a1318" stroke="#293237" stroke-width="1.4"/>';
    out += '<text x="352" y="82" fill="#4cc9f5" font-size="12" font-weight="700">Close / sparse · discs</text>';
    for (let r = 0; r < 5; r++) {
      for (let c = 0; c < 8; c++) {
        out += `<circle cx="${368 + c * 28}" cy="${118 + r * 28}" r="9" fill="#12a5a0" opacity="0.9"/>`;
      }
    }
    out += '<text x="352" y="266" fill="#9aaab3" font-size="11">Sized from the 8-bit gap code</text>';
    el('detail').textContent = 'Dots where spacing ≤ 1 px · discs close up';
    el('caption').innerHTML = 'Where points are close enough to cover the screen, the viewer draws dots to reduce GPU work.';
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
    const len = PROFILE_SAMPLES.length;
    const pts = [];
    for (let i = 0; i < len; i++) {
      pts.push([(i / (len - 1)) * 600, 86 - PROFILE_SAMPLES[i] * 70]);
    }
    const d = pts.map((p, i) => `${i === 0 ? 'M' : 'L'}${p[0].toFixed(1)},${p[1].toFixed(1)}`).join(' ');
    const bi = Math.max(0, Math.min(len - 1, Math.round(profileT * (len - 1))));
    const mx = profileT * 600;
    const my = 86 - PROFILE_SAMPLES[bi] * 70;
    box.innerHTML = `<svg class="profile-svg" id="profSvg" viewBox="0 0 600 96" aria-label="Interactive elevation profile"><path d="M0,86 L600,86" stroke="#293237" stroke-width="1"/><path d="${d} L600,86 L0,86 Z" fill="rgba(240,182,87,0.16)"/><path d="${d}" fill="none" stroke="#f0b657" stroke-width="2.2"/><line x1="${mx}" y1="6" x2="${mx}" y2="86" stroke="#fa1228" stroke-dasharray="3 3"/><circle cx="${mx}" cy="${my}" r="5" fill="#fa1228" stroke="#fff" stroke-width="1.5"/><text x="8" y="16" fill="#9aaab3" font-size="11" font-family="Geist, monospace">Sample profile · click to move the 3D marker</text></svg>`;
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

  activeMode = s.modes[0][0];
  subValue = s.id === 'colour' ? activeRamp : s.sub[0][0];
  if (s.id === 'packed') activeWord = 0;

  el('modes').innerHTML = s.modes.map(([k, lbl]) => `<button type="button" data-mode="${k}" aria-pressed="${k === activeMode}">${esc(lbl)}</button>`).join('');
  all('#modes button').forEach(b => b.onclick = () => {
    activeMode = b.dataset.mode;
    all('#modes button').forEach(x => x.setAttribute('aria-pressed', String(x.dataset.mode === activeMode)));
    if (s.id === 'octree') streamProgress = reducedMotion() ? 1 : 0;
    syncSlideDetail();
    renderExtras();
    if (s.id === 'packed') renderPackedSvg();
    else renderCanvasFrame();
  });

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

  const isSvg = s.id === 'packed';
  el('stageCanvas').hidden = isSvg;
  el('stageSvg').hidden = !isSvg;
  el('stageWrap').classList.toggle('svg-mode', isSvg);
  el('stageHint').textContent = isSvg ? 'Click words to inspect bits' : 'Drag to orbit · interactive 3D';

  if (restartAnim) streamProgress = reducedMotion() ? 1 : (s.id === 'octree' ? 0 : 1);
  syncSlideDetail();
  renderExtras();
  updateLegendBar();
  if (isSvg) renderPackedSvg();
  else renderCanvasFrame();
}

function syncSlideDetail() {
  const s = SLIDES[slideIndex];
  if (s.id === 'octree') {
    el('detail').textContent = activeMode === 'stream' ? 'Streaming · overview first' : 'Full-file decode · waits until 100%';
    el('caption').innerHTML = activeMode === 'stream'
      ? 'Choose a closer view to see how COPC and Potree prioritise nearby points.'
      : 'Plain LAS and LAZ files must be read from start to finish before the scene appears.';
  } else if (s.id === 'colour') {
    const r = RAMPS.find(x => x.id === activeRamp) || RAMPS[0];
    el('detail').textContent = `Palette: ${r.name} · ${r.stops.length} OKLab stops`;
    el('caption').innerHTML = 'Select a palette, then drag to view the terrain from another angle.';
  } else if (s.id === 'tools') {
    el('detail').textContent = activeMode === 'measure' ? 'Measure · 3D distance, slope, area & 3-pt circle' : activeMode === 'profile' ? 'Profile · click chart to jump to point' : activeMode === 'slice' ? 'Height slice · drag slider to cut elevations' : 'Compare · drag red handle left or right';
    el('caption').innerHTML = 'In the desktop app, the graphics card handles clipping, height slices and colour changes.';
  }
}

function animateLoop(ts) {
  if (!lastFrameTime) lastFrameTime = ts;
  const dt = Math.min(0.05, (ts - lastFrameTime) / 1000);
  lastFrameTime = ts;

  const s = SLIDES[slideIndex];
  if (el('under-the-hood').open && s.id !== 'packed' && !document.hidden) {
    let dirty = false;
    if (autoSpin && !dragging && !reducedMotion()) {
      yaw += dt * 0.14;
      dirty = true;
    }
    if (s.id === 'octree' && streamProgress < 1 && !reducedMotion()) {
      streamProgress = Math.min(1, streamProgress + dt * (activeMode === 'stream' ? 0.65 : 0.45));
      dirty = true;
    }
    if (dirty) renderCanvasFrame();
  }
  if (demoFold.open) demoAnimation = requestAnimationFrame(animateLoop);
}

/* Canvas orbit, zoom & compare drag */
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

el('zoomIn').onclick = () => { userZoom = Math.min(1.85, userZoom * 1.18); renderCanvasFrame(); };
el('zoomOut').onclick = () => { userZoom = Math.max(0.72, userZoom / 1.18); renderCanvasFrame(); };
el('zoomFit').onclick = () => { userZoom = 1.0; yaw = -0.62; pitch = 0.64; renderCanvasFrame(); };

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
  yaw = -0.62; pitch = 0.64; userZoom = 1.0;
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
    tag: 'Ljubljana, Slovenia · 16.4 M points · True colour',
    title: 'Explore the Ljubljana scan',
    desc: 'This 16.4-million-point cloud streams over HTTPS. Select a numbered marker to explore the tools.',
    bullets: [
      '<strong>Right-click a point</strong> to start a measurement or leave a note.',
      '<strong>Compare</strong> two point clouds side by side with a draggable divider.',
      'Press <strong>Home</strong> to reopen a recent scene with its view, colours and measurements.'
    ],
    rect: null,
    crop: null
  },
  rail: {
    tag: '1 · Left tool rail',
    title: 'Measure a feature in place',
    desc: 'Right-click the point you want to inspect, or choose a tool on the left. Its settings and results appear beside it.',
    bullets: [
      '<strong>Measure (M)</strong> gives you distance, slope and area. Pick three points around a pipe to estimate its diameter.',
      '<strong>Profile (P)</strong> cuts a section across a road or follows a path around bends.',
      '<strong>Notes (N)</strong> saves the location and an optional view so you can return to it.'
    ],
    rect: { l: '1.3%', t: '7.5%', w: '4.2%', h: '39.5%' },
    crop: { size: '950% auto', pos: '1.2% 16%', cap: 'Left rail · Move, Measure, Profile, Notes, Slice, Clip' }
  },
  views: {
    tag: '2 · View controls',
    title: 'Check a façade straight on',
    desc: 'Switch from plan to front or side view. Use parallel projection to remove perspective when you inspect a wall or roof.',
    bullets: [
      'Use <code>1</code>, <code>2</code> and <code>3</code> for plan, front and side. Press <code>O</code> for parallel projection.',
      'Press <code>F</code> to fit the whole scene or <code>Space</code> to hide the panels.'
    ],
    rect: { l: '56%', t: '7.5%', w: '17.2%', h: '5.2%' },
    crop: { size: '340% auto', pos: '79% 9.8%', cap: 'View bar · Fit, Plan, Front, Side, Ortho, Clean view' }
  },
  panel: {
    tag: '3 · Datasets, Colour & Look',
    title: 'See where flight lines overlap',
    desc: 'Colour by flight line when the data supports it. To separate two point clouds in the same scene, colour by dataset.',
    bullets: [
      'Switch to height, intensity, class or return to inspect the same feature in different ways.',
      'Use relief shading and contours to reveal changes in terrain. Hide isolated points to reduce visual clutter.'
    ],
    rect: { l: '75.2%', t: '7%', w: '23.8%', h: '86.5%' },
    crop: { size: '240% auto', pos: '99% 38%', cap: 'Right panel · Datasets, 9 colour modes, 19 OKLab palettes' }
  },
  legend: {
    tag: '4 · Scale bar',
    title: 'Keep distances in perspective',
    desc: 'The scale bar updates as you zoom and uses the units of your point cloud. This scan uses metres.',
    bullets: [
      'Use the bar as a quick size reference. Pick two points with <strong>Measure</strong> for a distance reading.',
      'Colour by height to see the elevation legend beside the scale.'
    ],
    rect: { l: '1.5%', t: '88.2%', w: '12.5%', h: '4.8%' },
    crop: { size: '420% auto', pos: '1.5% 96%', cap: 'Scale bar · adapts live in metres or US survey feet' }
  },
  status: {
    tag: '5 · Status bar & detail',
    title: 'Check how much detail is visible',
    desc: 'Hover over a point to read its coordinates. The status bar also shows the coordinate system, visible point count and current level of detail.',
    bullets: [
      'This view has <strong>10.1 million points</strong> on screen at <strong>Full detail</strong>.',
      'If the datasets declare different coordinate systems, the viewer flags the mismatch.'
    ],
    rect: { l: '0.5%', t: '94%', w: '99%', h: '5.5%' },
    crop: { size: '220% auto', pos: '62% 100%', cap: 'Status bar · 10.1 M points in view, Full detail' }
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
  const cropEl = el('spotCrop');
  if (s.crop) {
    const img = el('spotCropImg');
    img.style.backgroundSize = s.crop.size;
    img.style.backgroundPosition = s.crop.pos;
    el('spotCropCap').textContent = s.crop.cap;
    cropEl.hidden = false;
  } else {
    cropEl.hidden = true;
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
  el('palActiveMeta').textContent = `${cur.group === 'own' ? 'Original palette' : 'Classic ramp'} · ${cur.stops.length} stops blended in OKLab`;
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
  el('under-the-hood').open = true;
  activeRamp = galRamp;
  renderSlide(1, false);
  el('subSelect').value = galRamp;
  syncSlideDetail();
  renderCanvasFrame();
  el('under-the-hood').scrollIntoView({ behavior: reducedMotion() ? 'auto' : 'smooth' });
};

/* --------------------------------------------------------------------------
 * Section 4: Interactive CLI Terminal Snippet
 * -------------------------------------------------------------------------- */
const CLI_SNIPPETS = {
  open: {
    raw: '"PointCloud-View.exe" site.copc.laz corridor.vpc scan.e57',
    html: `<span class="tok-prompt">$ </span><span class="tok-cmd">"PointCloud-View.exe"</span> <span class="tok-str">site.copc.laz</span> <span class="tok-str">corridor.vpc</span> <span class="tok-str">scan.e57</span>\n<span class="tok-comment"># Opens all files, folders, or links together in one shared scene</span>`,
    note: 'Pass one or more local files, tile folders, .vpc catalogs, or remote URLs to combine them in one window.'
  },
  info: {
    raw: '"PointCloud-View.exe" --info https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/SI/GURS/CLSS_2023/copc/GKOT_462_100.copc.laz',
    html: `<span class="tok-prompt">$ </span><span class="tok-cmd">"PointCloud-View.exe"</span> <span class="tok-flag">--info</span> <span class="tok-str">https://.../GKOT_462_100.copc.laz</span>\n<span class="tok-comment">Cloud:         https://.../GKOT_462_100.copc.laz\nFormat:        COPC\nPoints:        16,385,982\nCoordinates:   no coordinate system\nOctree:        streamable octree nodes\nOpened in:     under 1 s</span>`,
    note: 'Works with local files, Potree folders, and remote HTTPS/S3 links without opening a window.'
  },
  stream: {
    raw: '"PointCloud-View.exe" https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/SI/GURS/CLSS_2023/copc/GKOT_462_100.copc.laz',
    html: `<span class="tok-prompt">$ </span><span class="tok-cmd">"PointCloud-View.exe"</span> <span class="tok-str">https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/SI/GURS/CLSS_2023/copc/GKOT_462_100.copc.laz</span>\n<span class="tok-comment"># Streams only the octree nodes in view (up to 32 concurrent HTTP range requests)</span>`,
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
    const assets = Array.isArray(release.assets) ? release.assets : [];
    const exeAsset = assets.find(a => /\.exe$/i.test(a.name));
    const zipAsset = assets.find(a => /-windows\.zip$/i.test(a.name));
    const primary = exeAsset || zipAsset;
    if (!primary) return;
    all('[data-download="windows"]').forEach(a => { a.href = primary.browser_download_url; });
    if (zipAsset) {
      all('[data-download="zip"]').forEach(a => { a.href = zipAsset.browser_download_url; });
    }
    const sizeText = (primary.size / 1048576).toFixed(1) + ' MB';
    const tag = release.tag_name ? ` \u00a0·\u00a0 ${release.tag_name}` : '';
    all('[data-size="windows"]').forEach(s => { s.textContent = `${tag} \u00a0·\u00a0 ${sizeText}`; });
  })
  .catch(() => {});

/* --------------------------------------------------------------------------
 * Section 2: Comparison Video Switcher & Verified Benchmarks vs CloudCompare
 * -------------------------------------------------------------------------- */
const VIDEOS = {
  copc: {
    src: 'images/comparison.mp4',
    poster: 'images/comparison-poster.jpg',
    title: 'COPC streaming · PointCloud View vs CloudCompare',
    meta: '<code>GKOT_462_100.copc.laz</code> · 16.4M pts · 154.3 MB · Ljubljana RGB · warm OS cache',
    bench: 'ljubljana'
  },
  laz: {
    src: 'images/comparison-laz.mp4',
    poster: 'images/comparison-laz-poster.jpg',
    title: 'Plain LAZ · PointCloud View vs CloudCompare',
    meta: '<code>Ljubljana_16M.laz</code> · 16.4M pts · 148.9 MB · non-COPC · warm OS cache',
    bench: 'laz'
  },
  las: {
    src: 'images/comparison-las.mp4',
    poster: 'images/comparison-las-poster.jpg',
    title: 'Plain LAS · PointCloud View vs CloudCompare',
    meta: '<code>Ljubljana_16M.las</code> · 16.4M pts · 593.8 MB · uncompressed · warm OS cache',
    bench: 'las'
  }
};

function selectVideo(key) {
  const v = VIDEOS[key] || VIDEOS.copc;
  all('#videoTabs button').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.video === key)));
  const videoEl = el('benchVideo');
  const srcEl = el('benchVideoSrc');
  if (srcEl.getAttribute('src') !== v.src) {
    videoEl.pause();
    videoEl.poster = v.poster;
    srcEl.src = v.src;
    videoEl.load();
  }
  el('benchVideoTitle').textContent = v.title;
  el('benchVideoMeta').innerHTML = v.meta;
}
all('#videoTabs button').forEach(btn => btn.onclick = () => {
  selectVideo(btn.dataset.video);
  if (VIDEOS[btn.dataset.video] && VIDEOS[btn.dataset.video].bench) {
    showBenchmark(VIDEOS[btn.dataset.video].bench);
  }
});

const BENCHMARKS = {
  ahn4: {
    title: 'Netherlands AHN4 (90.1M points)',
    file: 'C_01CZ1.copc.laz · 474.9 MB · local NVMe',
    badge: '42.7× faster',
    ramNote: '−93.2% RAM',
    pcvTime: '1.12 s',
    ccTime: '47.83 s',
    pcvTimePct: 2.3,
    ccTimePct: 100,
    pcvRamShort: '384 MB',
    ccRamShort: '5.53 GB',
    pcvRam: '384.4 MB',
    ccRam: '5,659.9 MB',
    pcvRamPct: 6.8,
    ccRamPct: 100,
    summary: 'The Dutch AHN4 tile was ready to explore in 1.12 seconds. PointCloud View streamed the visible parts of the tile and used 93.2% less peak RAM than CloudCompare in this test.',
    url: 'https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/NL/AHN/AHN4_2020-2022/copc/C_01CZ1.copc.laz',
    linkText: 'Download the AHN4 tile ↗'
  },
  ljubljana: {
    title: 'Ljubljana RGB (16.4M points · COPC)',
    file: 'GKOT_462_100.copc.laz · 154.3 MB · true colour RGB',
    badge: '9.4× faster',
    ramNote: '−36.1% RAM',
    pcvTime: '1.19 s',
    ccTime: '11.13 s',
    pcvTimePct: 10.7,
    ccTimePct: 100,
    pcvRamShort: '622 MB',
    ccRamShort: '973 MB',
    pcvRam: '622.3 MB',
    ccRam: '973.4 MB',
    pcvRamPct: 63.9,
    ccRamPct: 100,
    summary: 'This colour scan of Ljubljana was interactive in 1.19 seconds. Compare the LAZ and LAS tabs to see how the same points load in different formats.',
    url: 'https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/SI/GURS/CLSS_2023/copc/GKOT_462_100.copc.laz',
    linkText: 'Download the Ljubljana tile ↗'
  },
  laz: {
    title: 'Ljubljana RGB (16.4M points · Plain LAZ)',
    file: 'Ljubljana_16M.laz · 148.9 MB · non-COPC compressed',
    badge: '4.3× faster',
    ramNote: 'builds octree in RAM',
    pcvTime: '2.41 s',
    ccTime: '10.26 s',
    pcvTimePct: 23.5,
    ccTimePct: 100,
    pcvRamShort: '1.09 GB',
    ccRamShort: '970 MB',
    pcvRam: '1,119.1 MB',
    ccRam: '970.1 MB',
    pcvRamPct: 100,
    ccRamPct: 86.7,
    summary: 'PointCloud View decoded the compressed LAZ file across multiple CPU cores. It opened sooner than CloudCompare and used 149 MB more peak RAM.',
    url: 'https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/SI/GURS/CLSS_2023/copc/GKOT_462_100.copc.laz',
    linkText: 'Get the original COPC tile ↗'
  },
  las: {
    title: 'Ljubljana RGB (16.4M points · Plain LAS)',
    file: 'Ljubljana_16M.las · 593.8 MB · uncompressed LAS 1.4',
    badge: '5.1× faster',
    ramNote: 'builds octree in RAM',
    pcvTime: '0.74 s',
    ccTime: '3.75 s',
    pcvTimePct: 19.7,
    ccTimePct: 100,
    pcvRamShort: '1.08 GB',
    ccRamShort: '969 MB',
    pcvRam: '1,108.8 MB',
    ccRam: '968.7 MB',
    pcvRamPct: 100,
    ccRamPct: 87.4,
    summary: 'The uncompressed LAS file opened in 0.74 seconds, the shortest time for this scan. It occupied 593.8 MB on disk, nearly four times the size of the COPC file.',
    url: 'https://open-lidar-data.s3.eu-central-1.amazonaws.com/data/SI/GURS/CLSS_2023/copc/GKOT_462_100.copc.laz',
    linkText: 'Get the original COPC tile ↗'
  },
  remote: {
    title: 'Colorado I-70A (1.64B points · HTTPS)',
    file: 'I70A.copc.laz · AWS S3 · streamed over HTTPS',
    badge: 'Remote test',
    ramNote: '255.5 MB RAM',
    pcvTime: '0.78 s',
    ccTime: '—',
    pcvTimePct: 100,
    ccTimePct: 0,
    pcvRamShort: '256 MB',
    ccRamShort: '—',
    pcvRam: '255.5 MB',
    ccRam: '—',
    pcvRamPct: 100,
    ccRamPct: 0,
    summary: 'This remote COPC file contains 1.64 billion points. PointCloud View requested just the parts needed for the first view over HTTPS. This run has no CloudCompare timing. Network speed affects the result.',
    url: 'https://arpa-i-insights.s3.us-west-2.amazonaws.com/lidar/v1/data/I70A/Dissemination/L3_unified_copc/I70A.copc.laz',
    linkText: 'View the I-70A source file ↗'
  }
};

function showBenchmark(key) {
  const b = BENCHMARKS[key] || BENCHMARKS.ahn4;
  all('#benchTabs button').forEach(btn => btn.setAttribute('aria-pressed', String(btn.dataset.bench === key)));
  el('benchTitle').textContent = b.title;
  el('benchFile').textContent = b.file;
  el('benchSpeedBadge').textContent = b.badge;
  el('benchRamNote').textContent = b.ramNote;
  el('benchTimePcv').textContent = b.pcvTime;
  el('benchTimeCc').textContent = b.ccTime;
  el('benchTimePcvBar').style.width = b.pcvTimePct + '%';
  el('benchTimeCcBar').style.width = b.ccTimePct + '%';
  el('benchRamPcv').textContent = b.pcvRamShort;
  el('benchRamCc').textContent = b.ccRamShort;
  el('benchRamPcvBar').style.width = b.pcvRamPct + '%';
  el('benchRamCcBar').style.width = b.ccRamPct + '%';
  el('mPcvTime').textContent = b.pcvTime;
  el('mCcTime').textContent = b.ccTime;
  el('mPcvRam').textContent = b.pcvRam;
  el('mCcRam').textContent = b.ccRam;
  el('benchSummary').textContent = b.summary;
  const link = el('benchSourceLink');
  link.href = b.url;
  link.textContent = b.linkText;
}
all('#benchTabs button').forEach(btn => btn.onclick = () => {
  const key = btn.dataset.bench;
  showBenchmark(key);
  const format = Object.keys(VIDEOS).find(k => VIDEOS[k].bench === key);
  if (format) selectVideo(format);
});
all('[data-result]').forEach(a => a.addEventListener('click', () => showBenchmark(a.dataset.result)));

syncTheme();
showBenchmark('ljubljana');
renderPaletteGallery();
renderCli('open');
selectSpot('overview');
renderSlide(0, true);
const demoFold = el('under-the-hood');
let demoAnimation = 0;
function toggleDemos() {
  cancelAnimationFrame(demoAnimation);
  if (demoFold.open) {
    lastFrameTime = 0;
    renderCanvasFrame();
    demoAnimation = requestAnimationFrame(animateLoop);
  }
}
demoFold.addEventListener('toggle', toggleDemos);
if (location.hash === '#under-the-hood') demoFold.open = true;
if (demoFold.open) toggleDemos();

/* The short, silent start-screen film plays once when in view. */
const film = el('welcomeVideo');
const control = el('playWelcome');
function playFilm() {
  film.play().catch(() => { control.textContent = 'Play clip'; });
}
film.addEventListener('play', () => { control.textContent = 'Pause'; });
film.addEventListener('pause', () => { control.textContent = film.ended ? 'Replay' : 'Resume'; });
film.addEventListener('ended', () => { control.textContent = 'Replay'; });
let filmObserver;
control.addEventListener('click', () => {
  if (filmObserver) filmObserver.disconnect();
  if (!film.paused) film.pause();
  else playFilm();
});
if (!reducedMotion() && 'IntersectionObserver' in window) {
  filmObserver = new IntersectionObserver(entries => {
    if (entries.some(entry => entry.intersectionRatio >= 0.6)) {
      filmObserver.disconnect();
      playFilm();
    }
  }, { threshold: 0.6 });
  filmObserver.observe(film);
}
el('copyCloudLink').addEventListener('click', async () => {
  const box = el('sampleUrl');
  const message = el('copyStatus');
  try {
    await navigator.clipboard.writeText(box.value);
    box.hidden = true;
    message.textContent = 'Link copied';
  } catch {
    box.hidden = false;
    box.focus();
    box.select();
    message.textContent = 'Press Ctrl+C to copy the selected link.';
  }
});
