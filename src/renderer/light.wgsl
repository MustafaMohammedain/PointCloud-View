// Turns colours and depths into the finished picture: darker edges (eye-dome lighting), sunlight on slopes, contour lines
// and the background.

struct Light {
    params: vec4<f32>,      // strength of the edges (0 = off), radius px, parallel view, camera distance
    depth: vec4<f32>,       // near, far, depth of one pixel at the distance 1 (perspective) or anywhere, sunlight (0 to 1)
    sun: vec4<f32>,         // direction to the sun: right, up, towards the viewer
    rise: vec4<f32>,        // how much the elevation grows to the right, upwards and away from the viewer; that of the eye
    lines: vec4<f32>,       // distance of the contour lines (0 = none), width px, strength, 0
    top: vec4<f32>,         // background
    bottom: vec4<f32>,
};

@group(0) @binding(0) var colours: texture_2d<f32>;
@group(0) @binding(1) var depths: texture_2d<f32>;
@group(0) @binding(2) var<uniform> light: Light;

struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_whole(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Vertex;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn step_depth(d: f32) -> f32 {
    if (light.params.z > 0.5) {
        return mix(light.depth.y, light.depth.x, d) / light.params.w * 1.4427;
    }
    return -log2(d); // d is near / distance
}

// Distance from the eye, in metres.
fn away(d: f32) -> f32 {
    if (light.params.z > 0.5) {
        return mix(light.depth.y, light.depth.x, d);
    }
    return light.depth.x / d;
}

// Place relative to the eye: right, up, away.
fn place(px: vec2<f32>, half: vec2<f32>, w: f32) -> vec3<f32> {
    let scale = light.depth.z * select(w, 1.0, light.params.z > 0.5);
    return vec3<f32>((px.x - half.x) * scale, (half.y - px.y) * scale, w);
}

fn rise_of(at: vec3<f32>) -> f32 {
    return dot(at, light.rise.xyz);
}

// The surface around a pixel, evened out over some of its neighbours: points are never quite where they should be.
struct Surface {
    // change of the place from one pixel to the next, to the right and downwards
    x: vec3<f32>,
    y: vec3<f32>,
    // elevation
    rise: f32,
    // share of the neighbours that belong to it
    sure: f32,
    found: bool,
};

fn surface(px: vec2<i32>, size: vec2<i32>, half: vec2<f32>, own: vec3<f32>, reach: f32) -> Surface {
    var ways = array<vec2<f32>, 6>(
        vec2<f32>(1.0, 0.0), vec2<f32>(0.8660, 0.5), vec2<f32>(0.5, 0.8660),
        vec2<f32>(0.0, 1.0), vec2<f32>(-0.5, 0.8660), vec2<f32>(-0.8660, 0.5),
    );
    var rings = array<f32, 3>(0.32, 0.64, 1.0);
    let pixel = light.depth.z * select(own.z, 1.0, light.params.z > 0.5);
    let own_rise = rise_of(own);
    var x = vec3<f32>(0.0);
    var y = vec3<f32>(0.0);
    var share = vec2<f32>(0.0);
    var rise = own_rise;
    var count = 1.0;
    for (var r = 0; r < 3; r++) {
        for (var i = 0; i < 6; i++) {
            let step = vec2<i32>(round(ways[i] * rings[r] * reach));
            let a = px + step;
            let b = px - step;
            if (any(min(a, b) < vec2<i32>(0)) || any(max(a, b) >= size)) {
                continue;
            }
            let da = textureLoad(depths, a, 0).r;
            let db = textureLoad(depths, b, 0).r;
            if (da <= 0.0 || db <= 0.0) {
                continue;
            }
            let pa = place(vec2<f32>(a) + 0.5, half, away(da));
            let pb = place(vec2<f32>(b) + 0.5, half, away(db));
            let far = length(vec2<f32>(step));
            // both belong to this surface if they lie on a line with it
            if (abs(pa.z + pb.z - 2.0 * own.z) > (4.0 + 5.0 * far) * pixel) {
                continue;
            }
            let u = vec2<f32>(step) / far;
            let slope = (pa - pb) / (2.0 * far);
            x += slope * u.x;
            y += slope * u.y;
            share += u * u;
            rise += rise_of(pa) + rise_of(pb);
            count += 2.0;
        }
    }
    if (min(share.x, share.y) < 0.4) {
        return Surface(vec3<f32>(0.0), vec3<f32>(0.0), own_rise, 0.0, false);
    }
    return Surface(x / share.x, y / share.y, rise / count, (count - 1.0) / 36.0, true);
}

@fragment
fn fs_light(in: Vertex) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(depths));
    let px = clamp(vec2<i32>(in.pos.xy), vec2<i32>(0), size - 1);
    let d = textureLoad(depths, px, 0).r;
    if (d <= 0.0) {
        let t = in.pos.y / f32(size.y);
        // a little noise hides the steps between the shades
        let grain = (fract(52.9829189 * fract(dot(in.pos.xy, vec2<f32>(0.06711056, 0.00583715)))) - 0.5) / 255.0;
        return vec4<f32>(mix(light.top.rgb, light.bottom.rgb, t) + grain, 1.0);
    }
    let own_colour = textureLoad(colours, px, 0);
    var colour = own_colour.rgb;
    let half = vec2<f32>(size) * 0.5;
    let own = place(vec2<f32>(px) + 0.5, half, away(d));

    if (light.depth.w > 0.0 || light.lines.x > 0.0) {
        // beyond the point itself, or the shape of the points would be seen
        let reach = clamp(own_colour.a * 255.0 * 0.8, 6.5 * light.params.y, 32.0 * light.params.y);
        let s = surface(px, size, half, own, reach);
        if (s.found) {
            if (light.depth.w > 0.0) {
                // y grows downwards; the normal looks at the viewer
                var n = normalize(cross(s.x, -s.y) * vec3<f32>(1.0, 1.0, -1.0));
                n = select(-n, n, n.z > 0.0);
                let lit = max(dot(n, light.sun.xyz), 0.0);
                // From very near, points lie apart. They are no surface then, and light would show them as balls.
                let apart = smoothstep(7.0, 18.5, own_colour.a * 255.0 / light.params.y) * (1.0 - smoothstep(0.4, 0.85, s.sure));
                // level ground keeps its colour
                colour *= mix(1.0, clamp(0.12 + 1.25 * lit, 0.12, 1.35), light.depth.w * (1.0 - apart));
            }
            if (light.lines.x > 0.0) {
                let f = (s.rise + light.rise.w) / light.lines.x;
                let line = round(f);
                let steep = length(vec2<f32>(rise_of(s.x), rise_of(s.y)));
                let off = abs(f - line) * light.lines.x / max(steep, 1e-9);
                let main = abs(line - 5.0 * round(line / 5.0)) < 0.5;
                let width = light.lines.y * select(1.0, 1.9, main);
                let ink = (1.0 - smoothstep(width * 0.5 - 0.45, width * 0.5 + 0.55, off)) * light.lines.z * select(0.62, 1.0, main);
                let bright = dot(colour, vec3<f32>(0.3, 0.59, 0.11));
                colour = mix(colour, select(vec3<f32>(1.0), vec3<f32>(0.03, 0.05, 0.07), bright > 0.32), ink);
            }
        }
    }

    if (light.params.x > 0.0) {
        var around = array<vec2<f32>, 8>(
            vec2<f32>(1.0, 0.0), vec2<f32>(0.7071, 0.7071), vec2<f32>(0.0, 1.0), vec2<f32>(-0.7071, 0.7071),
            vec2<f32>(-1.0, 0.0), vec2<f32>(-0.7071, -0.7071), vec2<f32>(0.0, -1.0), vec2<f32>(0.7071, -0.7071),
        );
        let level = step_depth(d);
        var sum = 0.0;
        for (var i = 0; i < 8; i++) {
            let at = clamp(px + vec2<i32>(round(around[i] * light.params.y)), vec2<i32>(0), size - 1);
            let other = textureLoad(depths, at, 0).r;
            if (other > 0.0) {
                // one much nearer neighbour should not turn the pixel black
                sum += clamp(level - step_depth(other), 0.0, 0.08);
            }
        }
        // the edges of large points are not those of things
        let small = clamp(5.0 * light.params.y / max(own_colour.a * 255.0, 1.0), 0.12, 1.0);
        colour *= exp(-sum * light.params.x * small);
    }
    return vec4<f32>(colour, 1.0);
}

// The finished picture goes into the window as it is.
@fragment
fn fs_copy(in: Vertex) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(colours));
    return textureLoad(colours, clamp(vec2<i32>(in.uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0);
}
