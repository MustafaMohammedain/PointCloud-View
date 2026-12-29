// Draws points as discs. Every point is one triangle around its disc: three vertices instead of six for a square.
//
// Small discs are flat. Large ones are bent backwards at their rim, so that where two of them overlap, each pixel
// belongs to the nearest point. The surface then looks closed instead of made of scales. The size of the point goes
// along with the colour, so that the next pass knows how large a gap may be, see `edl.wgsl`.

struct Scene {
    view_proj: mat4x4<f32>,
    viewport: vec4<f32>,      // width, height, smallest point, largest point (all px)
    style: vec4<f32>,         // px per metre where w is 1, gap to size, brightness, fixed point size (px)
    flags: vec4<u32>,         // colour mode, adaptive size, round points
    range: vec4<f32>,         // elevation min, max, intensity min, max
    clip_min: vec4<f32>,      // xyz, enabled
    clip_max: vec4<f32>,      // xyz, inverted
    band: vec4<f32>,          // lowest, highest elevation shown, 1 / depth range of a parallel view (0 in perspective)
    class_mask: array<vec4<u32>, 2>,
};

struct Node {
    origin: vec3<f32>,
    size: f32,
    gap: f32,
    flags: u32,
    child_mask: u32,
    first_child: u32,
};

@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var<storage, read> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> palette: array<u32>; // 256 of the colour ramp, 256 classes, 4 returns
@group(1) @binding(0) var<storage, read> points: array<vec4<u32>>;

struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) corner: vec2<f32>,
    @location(1) @interpolate(flat) colour: vec4<f32>, // and the size: px / 255
    @location(2) @interpolate(flat) round: f32,
    @location(3) @interpolate(flat) bend: vec3<f32>, // clip z, clip w, radius in metres
};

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

// Distance to the neighbouring points: the point's own one, or that of the finest node that is drawn around it.
fn gap_at(q: vec3<u32>, own: f32, slot: u32) -> f32 {
    var gap = own;
    var children = nodes[slot].child_mask;
    var first = nodes[slot].first_child;
    for (var bit = 20; bit >= 0 && children != 0u; bit--) {
        let b = (q >> vec3<u32>(u32(bit))) & vec3<u32>(1u);
        let child = b.x | (b.y << 1u) | (b.z << 2u);
        if (((children >> child) & 1u) == 0u) {
            break;
        }
        let next = first + countOneBits(children & ((1u << child) - 1u));
        gap = min(gap, nodes[next].gap);
        children = nodes[next].child_mask;
        first = nodes[next].first_child;
    }
    return gap;
}

fn colour_of(p: vec4<u32>, at: vec3<f32>, slot: u32) -> vec3<f32> {
    let intensity = (f32(p.w & 0xFFFFu) - scene.range.z) / max(scene.range.w - scene.range.z, 1e-6);
    var entry = 0u;
    switch scene.flags.x {
        case 1u: {
            let t = (at.z - scene.range.x) / max(scene.range.y - scene.range.x, 1e-6);
            entry = u32(clamp(t, 0.0, 1.0) * 255.0 + 0.5);
        }
        case 2u: {
            entry = u32(clamp(intensity, 0.0, 1.0) * 255.0 + 0.5);
        }
        case 3u: {
            entry = 256u + (p.z >> 24u);
        }
        case 4u: {
            // single, first, in between, last
            let number = (p.w >> 24u) & 15u;
            let count = p.w >> 28u;
            entry = 512u + select(select(select(2u, 3u, number >= count), 1u, number == 1u), 0u, count <= 1u);
        }
        default: {
            if ((nodes[slot].flags & 1u) == 0u) {
                return vec3<f32>(clamp(intensity, 0.05, 1.0)) * scene.style.z;
            }
            return unpack4x8unorm(p.z).rgb * scene.style.z;
        }
    }
    return unpack4x8unorm(palette[entry]).rgb * scene.style.z;
}

@vertex
fn vs_points(@builtin(vertex_index) vertex: u32, @builtin(instance_index) slot: u32) -> Vertex {
    var out: Vertex;
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0); // outside
    out.corner = vec2<f32>(0.0);
    out.colour = vec4<f32>(0.0);
    out.round = 0.0;
    out.bend = vec3<f32>(0.0);

    let p = points[vertex / 3u];
    let q = vec3<u32>(p.x & 0x1FFFFFu, (p.x >> 21u) | ((p.y & 0x3FFu) << 11u), (p.y >> 10u) & 0x1FFFFFu);
    let size = nodes[slot].size;
    let at = nodes[slot].origin + vec3<f32>(q) * (size / 2097152.0);
    if (!visible(at, p.z >> 24u)) {
        return out;
    }
    let clip = scene.view_proj * vec4<f32>(at, 1.0);
    var px = scene.style.w;
    if (scene.flags.y == 1u) {
        let own = exp2(-f32((p.w >> 16u) & 255u) / 16.0) * size;
        let gap = gap_at(q, own, slot) * scene.style.x / clip.w;
        // from near, gaps are seen between points that touch; from far, larger points would only blur the picture
        let cover = mix(1.9, 2.3, smoothstep(1.5, 5.0, gap));
        // noise (classes 7 and 18) is alone in the air and would look like balloons
        let code = p.z >> 24u;
        let most = select(scene.viewport.w, scene.viewport.z * 2.0, code == 7u || code == 18u);
        px = clamp(gap * cover * scene.style.y, scene.viewport.z, most);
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
    out.colour = vec4<f32>(colour_of(p, at, slot), px / 255.0);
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
