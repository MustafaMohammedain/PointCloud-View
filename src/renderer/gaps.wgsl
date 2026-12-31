// Closes the small gaps between points, so that a surface looks like one. The result is a picture with colours, and one
// with depths, which `light.wgsl` works on.

struct Gaps {
    params: vec4<f32>,      // close gaps, parallel view, size of the largest points (px), depth of one pixel
    depth: vec4<f32>,       // near, far, camera distance, reach of the points for their size
};

@group(0) @binding(0) var colours: texture_2d<f32>;   // and the size of the point in alpha, px / 255
@group(0) @binding(1) var depths: texture_depth_2d;
@group(0) @binding(2) var<uniform> gaps: Gaps;

struct Vertex {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_whole(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Vertex;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return out;
}

// Depth on a scale where equal steps are equally visible: relative for perspective views, linear for parallel ones.
fn step_depth(d: f32) -> f32 {
    if (gaps.params.y > 0.5) {
        return mix(gaps.depth.y, gaps.depth.x, d) / gaps.depth.z * 1.4427;
    }
    return -log2(d); // d is near / distance
}

// True if something with depth n hides what has the depth d: it is nearer by more than its point is wide.
fn hides(n: f32, d: f32, point: f32) -> bool {
    if (d <= 0.0) {
        return true;
    }
    let width = point * gaps.params.w;
    return n - d > select(width * n, width, gaps.params.y > 0.5);
}

struct Out {
    @location(0) colour: vec4<f32>,
    @location(1) depth: f32,
};

// A gap in a surface has points on all sides, and at its narrowest place it is smaller than they are. What is seen
// through it is nothing, or something farther away: the back of a pipe, the ground behind a wall. The gap gets the
// colour of the nearest pixel around it, or of the farther one if they differ.
//
// One or two of the eight directions may lead to nothing, because points lie at random. If these are side by side, this is
// the edge of the surface, and if they are opposite, it is the space between two wires.
fn close_gap(px: vec2<i32>, size: vec2<i32>, own: Out) -> Out {
    var axes = array<vec2<i32>, 4>(vec2<i32>(1, 0), vec2<i32>(0, 1), vec2<i32>(1, 1), vec2<i32>(1, -1));
    var steps = array<i32, 9>(1, 2, 3, 4, 6, 8, 11, 15, 20);
    let empty = own.depth <= 0.0;
    let count = select(5, 9, empty);
    var best = own;
    var best_away = 1e9;
    var best_depth = -1e9;
    var narrow = 1e9;
    var open = vec3<f32>(0.0);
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
            if (d <= own.depth) {
                continue;
            }
            let c = textureLoad(colours, at, 0);
            let point = c.a * 255.0;
            if (!hides(d, own.depth, point)) {
                continue;
            }
            let away = f32(steps[n]) * length;
            // points of the largest size are too far apart to touch
            let reach = point * gaps.depth.w;
            found = point < gaps.params.z - 0.75 && away <= select(1.5 + reach * 0.8, 2.0 + reach * 1.6, empty);
            narrow = min(narrow, away - reach * 0.5);
            let depth = step_depth(d);
            if (depth > best_depth + 0.05 || (depth > best_depth - 0.05 && away < best_away)) {
                best = Out(c, d);
                best_away = away;
                best_depth = depth;
            }
            break;
        }
        if (!found) {
            open += vec3<f32>(vec2<f32>(step) / length, 1.0);
            // For most pixels of a surface that is clear after three directions. This pass looks at the whole window, so on
            // a large screen it matters.
            if (open.z > 2.5) {
                return own;
            }
        }
    }
    let apart = dot(open.xy, open.xy);
    let closed = open.z < 1.5 || (open.z < 2.5 && apart > 0.3 && apart < 2.5);
    if (closed && narrow <= 1.2) {
        return best;
    }
    return own;
}

@fragment
fn fs_gaps(in: Vertex) -> Out {
    let size = vec2<i32>(textureDimensions(depths));
    let px = clamp(vec2<i32>(in.pos.xy), vec2<i32>(0), size - 1);
    let own = Out(textureLoad(colours, px, 0), textureLoad(depths, px, 0));
    if (gaps.params.x < 0.5) {
        return own;
    }
    return close_gap(px, size, own);
}
