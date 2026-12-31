// Draws points in three ways:
//
// * dots: one pixel, one vertex. By far the fastest, for everything whose points are not farther apart than a pixel or two.
// * flat discs, for points that have to be a little larger. Every point is one triangle around its disc.
// * bent discs, for large ones. Their rim is farther away, so that where two of them overlap, each pixel belongs to the
//   nearest point. The surface then looks closed instead of made of scales.
//
// The size of the point goes along with the colour, so that the next pass knows how large a gap may be, see `gaps.wgsl`.

struct Scene {
    view_proj: mat4x4<f32>,
    viewport: vec4<f32>,      // width, height, size of a point that stands alone, largest point (all px)
    style: vec4<f32>,         // px per metre where w is 1, gap to size, brightness, fixed point size (px)
    // colour mode, size by distance (1) and fewer points than the cloud has (2), round points, hide points that stand alone
    flags: vec4<u32>,
    range: vec4<f32>,         // elevation min, max, intensity min, max
    clip_min: vec4<f32>,      // xyz, enabled
    clip_max: vec4<f32>,      // xyz, inverted
    band: vec4<f32>,          // lowest, highest elevation shown, 1 / depth range of a parallel view (0 in perspective), front cut
    class_mask: array<vec4<u32>, 2>,
    more: vec4<f32>,          // place of the dividing line (-1 to 1), how often the ramp goes up or down, scan angle min, max
};

struct Node {
    origin: vec3<f32>,
    size: f32,
    gap: f32,
    flags: u32,               // see `FrameNode`
    child_mask: u32,
    first_child: u32,
    key: vec3<u32>,
    place: u32,
};

@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var<storage, read> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> palette: array<u32>; // 256 of the colour ramp, 256 classes, 4 returns, 16 layers
@group(0) @binding(3) var<storage, read> air: array<u32>;     // cells with points in the air, see `air.rs`
@group(1) @binding(0) var<storage, read> points: array<vec4<u32>>;

fn steps_of(p: vec4<u32>) -> vec3<u32> {
    return vec3<u32>(p.x & 0x1FFFFFu, (p.x >> 21u) | ((p.y & 0x3FFu) << 11u), (p.y >> 10u) & 0x1FFFFFu);
}

fn visible(at: vec3<f32>, class_code: u32) -> bool {
    let word = scene.class_mask[class_code >> 7u][(class_code >> 5u) & 3u];
    if (((word >> (class_code & 31u)) & 1u) == 0u || at.z < scene.band.x || at.z > scene.band.y) {
        return false;
    }
    if (scene.clip_min.w > 0.5) {
        let inside = all(at >= scene.clip_min.xyz) && all(at <= scene.clip_max.xyz);
        return inside != (scene.clip_max.w > 0.5);
    }
    return true;
}

// True on the wrong side of the dividing line, or in front of the front cut.
fn cut_off(clip: vec4<f32>, flags: u32) -> bool {
    let side = (flags >> 2u) & 3u;
    if (side != 0u) {
        let right = clip.x > scene.more.x * clip.w;
        if (right != (side == 2u)) {
            return true;
        }
    }
    if (scene.band.z > 0.0) {
        return (1.0 - clip.z) < scene.band.w * scene.band.z;
    }
    return clip.w < scene.band.w;
}

struct Place {
    gap: f32,
    alone: bool,
    last: bool, // all points of the cloud are drawn here
};

// Distance to the neighbouring points: the point's own one, or that of the finest node that is drawn around it. And
// whether it stands alone, far away from any surface, and whether the cloud has more points there.
fn place_of(q: vec3<u32>, own: f32, code: u32, slot: u32, thinner: f32) -> Place {
    var gap = own;
    var at = slot;
    for (var bit = 20; bit >= 0; bit--) {
        let b = (q >> vec3<u32>(u32(bit))) & vec3<u32>(1u);
        let child = b.x | (b.y << 1u) | (b.z << 2u);
        let children = nodes[at].child_mask;
        if (((children >> child) & 1u) == 0u) {
            let sparse = ((nodes[at].flags >> (8u + child)) & 1u) == 1u;
            let last = ((children >> (16u + child)) & 1u) == 1u;
            if (last) {
                // nothing finer will come, so points that are far apart here are no surface
                gap = min(gap, exp2(-f32(children >> 24u) / 16.0) * nodes[at].size * thinner);
            }
            return Place(gap, sparse && (at != slot || code <= (nodes[at].flags >> 24u)), last && step_of(at) == 0u);
        }
        at = nodes[at].first_child + countOneBits(children & ((1u << child) - 1u));
        gap = min(gap, nodes[at].gap);
    }
    return Place(gap, false, false);
}

// True for a point in a clump that hangs in the air and touches nothing. The cells of such clumps are in a hash table. They
// have five sizes.
fn in_air(q: vec3<u32>, slot: u32) -> bool {
    let place = nodes[slot].place;
    let smallest = (place >> 8u) & 255u;
    if (smallest == 255u || air[0] == 0u) {
        return false;
    }
    let own = place & 255u;
    for (var up = 0u; up < min(5u, smallest); up++) {
        let level = smallest - up;
        var cell: vec3<u32>;
        if (level > own) {
            cell = (nodes[slot].key << vec3<u32>(level - own)) | (q >> vec3<u32>(21u + own - level));
        } else {
            cell = nodes[slot].key >> vec3<u32>(own - level);
        }
        let cloud = (place >> 16u) | (level << 16u);
        var at = (cell.x * 0x8DA6B343u) ^ (cell.y * 0xD8163841u) ^ (cell.z * 0xCB1AB31Fu) ^ (cloud * 0x9E3779B9u);
        at = (at ^ (at >> 15u)) * 0x85EBCA6Bu;
        at ^= at >> 13u;
        var code = (cell.x * 0x27D4EB2Fu) ^ (cell.y * 0x165667B1u) ^ (cell.z * 0x9E3779B1u) ^ (cloud * 0x85EBCA77u);
        code = (code ^ (code >> 13u)) * 0xC2B2AE35u;
        code = (code ^ (code >> 16u)) | 1u;
        for (var i = 0u; i < 64u; i++) {
            let found = air[1u + ((at + i) & air[0])];
            if (found == 0u) {
                break;
            }
            if (found == code) {
                return true;
            }
        }
    }
    return false;
}

fn hue(h: f32) -> vec3<f32> {
    let k = abs(fract(vec3<f32>(h) + vec3<f32>(1.0, 0.6667, 0.3333)) * 6.0 - 3.0);
    return mix(vec3<f32>(0.42), vec3<f32>(0.98), clamp(k - 1.0, vec3<f32>(0.0), vec3<f32>(1.0)));
}

fn colour_of(p: vec4<u32>, at: vec3<f32>, flags: u32) -> vec3<f32> {
    let intensity = clamp((f32(p.w & 0xFFFFu) - scene.range.z) / max(scene.range.w - scene.range.z, 1e-6), 0.0, 1.0);
    var height = clamp((at.z - scene.range.x) / max(scene.range.y - scene.range.x, 1e-6), 0.0, 1.0);
    if (scene.more.y > 1.0) {
        // up and down again, several times
        let x = height * scene.more.y;
        height = 1.0 - abs(x - 2.0 * floor(x * 0.5) - 1.0);
    }
    var entry = 0u;
    var light = scene.style.z;
    switch scene.flags.x {
        case 1u: { entry = u32(height * 255.0 + 0.5); }
        case 2u: { entry = u32(intensity * 255.0 + 0.5); }
        case 3u: { entry = 256u + (p.z >> 24u); }
        case 4u: {
            // single, first, in between, last
            let number = (p.w >> 24u) & 15u;
            let count = p.w >> 28u;
            entry = 512u + select(select(select(2u, 3u, number >= count), 1u, number == 1u), 0u, count <= 1u);
        }
        case 5u: { entry = 516u + ((flags >> 16u) & 15u); }
        case 6u: {
            // colour by height, brightness by intensity
            entry = u32(height * 255.0 + 0.5);
            light *= 0.3 + 0.95 * sqrt(intensity);
        }
        case 7u: {
            // flight line; clouds without colours keep it in the red byte
            if ((flags & 1u) == 0u) {
                return hue(f32(p.z & 255u) * 0.618034) * light;
            }
            return vec3<f32>(0.55) * light;
        }
        case 8u: {
            // scan angle, in the green byte
            if ((flags & 1u) != 0u) {
                return vec3<f32>(0.55) * light;
            }
            let angle = f32((p.z >> 8u) & 255u) / 255.0;
            entry = u32(clamp((angle - scene.more.z) / max(scene.more.w - scene.more.z, 1e-6), 0.0, 1.0) * 255.0 + 0.5);
        }
        default: {
            if ((flags & 1u) == 0u) {
                return vec3<f32>(max(intensity, 0.05)) * light;
            }
            return unpack4x8unorm(p.z).rgb * light;
        }
    }
    return unpack4x8unorm(palette[entry]).rgb * light;
}

// Only every 2^step-th point of a node is drawn.
fn step_of(slot: u32) -> u32 {
    return (nodes[slot].flags >> 20u) & 15u;
}

// Diameter of a point in pixels, 0 if it is hidden.
fn size_of(p: vec4<u32>, slot: u32, w: f32) -> f32 {
    let adaptive = (scene.flags.y & 1u) == 1u;
    if (scene.flags.y == 0u && scene.flags.w == 0u) {
        return scene.style.w;
    }
    let code = (p.w >> 16u) & 255u;
    // where classes are hidden or points are left out, the others are farther apart
    let thinner = (1.0 + 0.2 * f32((nodes[slot].flags >> 4u) & 15u)) * exp2(0.5 * f32(step_of(slot)));
    // one without a surface around it is as large as the others
    let usual = (nodes[slot].child_mask >> 8u) & 255u;
    let own = exp2(-f32(select(code, usual, code == 0u)) / 16.0) * nodes[slot].size * thinner;
    let place = place_of(steps_of(p), own, code, slot, thinner);
    // what is marked as noise (classes 7 and 18) counts as alone, too
    let class_code = p.z >> 24u;
    let alone = place.alone || class_code == 7u || class_code == 18u;
    if (scene.flags.w == 1u && (alone || in_air(steps_of(p), slot))) {
        return 0.0;
    }
    if (alone) {
        return select(scene.style.w, scene.viewport.z, adaptive);
    }
    let gap = place.gap * scene.style.x / w;
    // from near, gaps are seen between points that touch; from far, larger points would only blur the picture
    let closed = gap * mix(1.9, 2.3, smoothstep(1.5, 5.0, gap));
    var px = select(scene.style.w, closed * scene.style.y, adaptive);
    if (scene.flags.y >= 2u && !place.last) {
        // The size that was asked for is meant for all points. While some are left out, the others have to fill in for
        // them, or a surface would turn dark and full of holes in every movement.
        px = max(px, closed * smoothstep(1.0, 1.6, gap));
        // No point is smaller than a pixel. One that stands for several others covers as much as all of them would, also
        // where the ground is so thin that its gaps are not closed. Up to 4 pixels: more would be a blob, not ground.
        let apart = own * scene.style.x / w;
        px = max(px, min(exp2(0.5 * f32(min(step_of(slot), 4u))), apart * 1.9) * smoothstep(1.0, 1.6, apart));
    }
    return clamp(px, 1.0, scene.viewport.w);
}

struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) corner: vec2<f32>,
    @location(1) @interpolate(flat) colour: vec4<f32>, // and the size: px / 255
    @location(2) @interpolate(flat) round: f32,
    @location(3) @interpolate(flat) bend: vec3<f32>, // clip z, clip w, radius in metres
};

@vertex
fn vs_points(@builtin(vertex_index) vertex: u32, @builtin(instance_index) slot: u32) -> Vertex {
    var out: Vertex;
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0); // outside
    out.corner = vec2<f32>(0.0);
    out.colour = vec4<f32>(0.0);
    out.round = 0.0;
    out.bend = vec3<f32>(0.0);

    let p = points[(vertex / 3u) << step_of(slot)];
    let at = nodes[slot].origin + vec3<f32>(steps_of(p)) * (nodes[slot].size / 2097152.0);
    if (!visible(at, p.z >> 24u)) {
        return out;
    }
    let clip = scene.view_proj * vec4<f32>(at, 1.0);
    if (cut_off(clip, nodes[slot].flags)) {
        return out;
    }
    let px = size_of(p, slot, clip.w);
    if (px <= 0.0) {
        return out;
    }

    // discs of one or two pixels would lose some of them, so these are square
    let is_round = scene.flags.z == 1u && px > 2.5;
    var corner: vec2<f32>;
    let which = vertex % 3u;
    if (is_round) {
        corner = vec2<f32>(f32(i32(which) - 1) * 1.7320508, select(-1.0, 2.0, which == 1u));
    } else {
        corner = vec2<f32>(select(-1.0, 3.0, which == 1u), select(-1.0, 3.0, which == 2u));
    }
    out.pos = vec4<f32>(clip.xy + corner * px / scene.viewport.xy * clip.w, clip.zw);
    out.corner = corner;
    out.colour = vec4<f32>(colour_of(p, at, nodes[slot].flags), px / 255.0);
    out.round = select(0.0, 1.0, is_round);
    out.bend = vec3<f32>(clip.zw, 0.5 * px * clip.w / scene.style.x);
    return out;
}

fn outside(in: Vertex) -> bool {
    if (in.round > 0.5) {
        return dot(in.corner, in.corner) > 1.0;
    }
    return max(in.corner.x, in.corner.y) > 1.0;
}

@fragment
fn fs_flat(in: Vertex) -> @location(0) vec4<f32> {
    if (outside(in)) {
        discard;
    }
    return in.colour;
}

struct Bent {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_bent(in: Vertex) -> Bent {
    if (outside(in)) {
        discard;
    }
    let back = dot(in.corner, in.corner) * in.bend.z;
    var out: Bent;
    out.colour = in.colour;
    // the depth is z / w; in a parallel view z falls by one over the depth range
    out.depth = (in.bend.x - back * scene.band.z) / (in.bend.y + select(back, 0.0, scene.band.z > 0.0));
    return out;
}

struct Dot {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) colour: vec4<f32>,
};

@vertex
fn vs_dots(@builtin(vertex_index) vertex: u32, @builtin(instance_index) slot: u32) -> Dot {
    var out: Dot;
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.colour = vec4<f32>(0.0);
    let p = points[vertex << step_of(slot)];
    let at = nodes[slot].origin + vec3<f32>(steps_of(p)) * (nodes[slot].size / 2097152.0);
    if (!visible(at, p.z >> 24u)) {
        return out;
    }
    let clip = scene.view_proj * vec4<f32>(at, 1.0);
    if (cut_off(clip, nodes[slot].flags)) {
        return out;
    }
    if (scene.flags.w == 1u && size_of(p, slot, clip.w) <= 0.0) {
        return out;
    }
    out.pos = clip;
    out.colour = vec4<f32>(colour_of(p, at, nodes[slot].flags), 2.0 / 255.0);
    return out;
}

@fragment
fn fs_dots(in: Dot) -> @location(0) vec4<f32> {
    return in.colour;
}
