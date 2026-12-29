// Puts the points on the background, closes the small gaps between them and shades them by depth (eye-dome lighting),
// so that edges stand out.

struct Edl {
    params: vec4<f32>,      // strength (0 = off), radius px, parallel view, camera distance
    depth: vec4<f32>,       // near, far, close gaps, depth of one pixel at the distance 1 (perspective) or anywhere
    background: vec4<f32>,  // and the size of the largest points, px
};

@group(0) @binding(0) var colours: texture_2d<f32>;
@group(0) @binding(1) var depths: texture_depth_2d;
@group(0) @binding(2) var<uniform> edl: Edl;

struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_edl(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Vertex;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

// Depth on a scale where equal steps are equally visible: relative for perspective views, linear for parallel ones.
fn step_depth(d: f32) -> f32 {
    if (edl.params.z > 0.5) {
        return mix(edl.depth.y, edl.depth.x, d) / edl.params.w * 1.4427;
    }
    return -log2(d); // d is near / distance
}

// True if something with depth n hides what has the depth d: it is nearer by more than its point is wide.
fn hides(n: f32, d: f32, point: f32) -> bool {
    if (d <= 0.0) {
        return true;
    }
    let width = point * edl.depth.w;
    return n - d > select(width * n, width, edl.params.z > 0.5);
}

// A gap in a surface has points on all sides, and at its narrowest place it is smaller than they are. What is seen
// through it is nothing, or something farther away: the back of a pipe, the ground behind a wall. The gap gets the
// colour of the nearest pixel around it, or of the farther one if they differ. Returns the colour and the depth, 0 if
// the pixel with the depth `own` is not in a gap.
fn close_gap(px: vec2<i32>, size: vec2<i32>, own: f32) -> vec4<f32> {
    var axes = array<vec2<i32>, 4>(vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1), vec2<i32>(1, -1));
    var steps = array<i32, 9>(1, 2, 3, 4, 6, 8, 11, 15, 20);
    let empty = own <= 0.0;
    let count = select(5, 9, empty);
    var best = vec4<f32>(0.0);
    var best_away = 1e9;
    var best_depth = -1e9;
    var narrow = 1e9;
    for (var i = 0; i < 8; i++) {
        let step = axes[i >> 1u] * (1 - 2 * (i & 1));
        let length = select(1.0, 1.4142, i > 3);
        var found = false;
        for (var n = 0; n < count; n++) {
            let at = px + step * steps[n];
            if (any(at < vec2<i32>(0)) || any(at >= size)) {
                found = empty; // nobody knows
                break;
            }
            let d = textureLoad(depths, at, 0);
            if (d <= own) {
                continue;
            }
            let c = textureLoad(colours, at, 0);
            let point = c.a * 255.0;
            if (!hides(d, own, point)) {
                continue;
            }
            let away = f32(steps[n]) * length;
            // points of the largest size are too far apart to touch
            found = point < edl.background.w - 0.75 && away <= select(1.5 + point * 0.8, 2.0 + point * 1.6, empty);
            narrow = min(narrow, away - point * 0.5);
            let depth = step_depth(d);
            if (depth > best_depth + 0.05 || (depth > best_depth - 0.05 && away < best_away)) {
                best = vec4<f32>(c.rgb, d);
                best_away = away;
                best_depth = depth;
            }
            break;
        }
        if (!found) {
            return vec4<f32>(0.0);
        }
    }
    return select(vec4<f32>(0.0), best, narrow <= 1.2);
}

@fragment
fn fs_edl(in: Vertex) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(depths));
    let px = clamp(vec2<i32>(in.uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    var d = textureLoad(depths, px, 0);
    var colour = textureLoad(colours, px, 0).rgb;
    if (edl.depth.z > 0.5) {
        let closed = close_gap(px, size, d);
        if (closed.w > 0.0) {
            colour = closed.rgb;
            d = closed.w;
        }
    }
    if (d <= 0.0) {
        return vec4<f32>(edl.background.rgb, 1.0);
    }
    if (edl.params.x <= 0.0) {
        return vec4<f32>(colour, 1.0);
    }
    var around = array<vec2<f32>, 8>(
        vec2<f32>(1.0, 0.0), vec2<f32>(0.7071, 0.7071), vec2<f32>(0.0, 1.0), vec2<f32>(-0.7071, 0.7071),
        vec2<f32>(-1.0, 0.0), vec2<f32>(-0.7071, -0.7071), vec2<f32>(0.0, -1.0), vec2<f32>(0.7071, -0.7071),
    );
    let own = step_depth(d);
    var sum = 0.0;
    for (var i = 0; i < 8; i++) {
        let at = clamp(px + vec2<i32>(round(around[i] * edl.params.y)), vec2<i32>(0), size - 1);
        let other = textureLoad(depths, at, 0);
        if (other > 0.0) {
            // one much nearer neighbour should not turn the pixel black
            sum += clamp(own - step_depth(other), 0.0, 0.08);
        }
    }
    return vec4<f32>(colour * exp(-sum * edl.params.x), 1.0);
}

// The finished picture goes into the window as it is.
@fragment
fn fs_copy(in: Vertex) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(colours));
    return textureLoad(colours, clamp(vec2<i32>(in.uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0);
}
