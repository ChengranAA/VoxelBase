// Slice renderer over a streamed brick pool. Must match src/shade.rs (the
// CPU reference) exactly.

const MAX_LEVELS: u32 = 12u;
const BRICK: u32 = 32u;
const BRICK_VOXELS: u32 = 32768u;
const BRICK_WORDS: u32 = 16384u; // 32^3 u16 labels, two per word

struct Params {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    dims: vec4<u32>,   // level-0 nx, ny, nz, has_labels
    size: vec4<u32>,   // width, height, colormap, label outlines
    window: vec4<f32>, // lo, hi, label_opacity, _
    cross: vec4<i32>,  // column, row, _, _
    grid: vec4<u32>,   // label bricks along x, y, z, _
    level: vec4<u32>,  // wanted level, level count, brick element type, _
    scale: vec4<f32>,  // raw element to value: slope, intercept, _, _
    ldims: array<vec4<u32>, MAX_LEVELS>, // per level dims
    lgrid: array<vec4<u32>, MAX_LEVELS>, // per level brick grid + page-table offset
};

@group(0) @binding(0) var<uniform> p: Params;
// Resident bricks, BRICK_VOXELS raw elements per slot (type in p.level.z).
@group(0) @binding(1) var<storage, read> pool: array<u32>;
// Label bricks (u16, two per word), x fastest inside a brick.
@group(0) @binding(2) var<storage, read> lab: array<u32>;
@group(0) @binding(3) var<storage, read_write> out_px: array<u32>;
// Per brick of every level: 0 = not resident, else pool slot + 1.
@group(0) @binding(4) var<storage, read> page: array<u32>;
// Per level-0 brick: 0 = no labels, else label slot + 1.
@group(0) @binding(5) var<storage, read> lpage: array<u32>;
// Per label below SEQUENTIAL_BASE: packed RGBA8, alpha scales the opacity.
@group(0) @binding(6) var<storage, read> palette: array<u32>;

const CROSSHAIR = vec3<f32>(0.784, 0.063, 0.180);
const CROSSHAIR_ALPHA = 0.85;

// Nearest-voxel rounding, just over a half: see ROUND in shade.rs.
const ROUND: f32 = 0.500244140625;

fn colormap(code: u32, t: f32) -> vec3<f32> {
    if code == 1u {
        return clamp(vec3<f32>(3.0 * t, 3.0 * t - 1.0, 3.0 * t - 2.0), vec3(0.0), vec3(1.0));
    }
    return vec3<f32>(t);
}

fn label_at(v: vec3<u32>) -> u32 {
    let b = v / BRICK;
    let o = v % BRICK;
    let entry = lpage[b.x + p.grid.x * (b.y + p.grid.y * b.z)];
    if entry == 0u {
        return 0u;
    }
    let local = o.x + BRICK * (o.y + BRICK * o.z);
    let word = lab[(entry - 1u) * BRICK_WORDS + local / 2u];
    return (word >> ((local & 1u) * 16u)) & 0xffffu;
}

// Whether the voxel nearest `c` is inside and carries label `l`.
fn same_label(c: vec3<f32>, l: u32) -> bool {
    let q = floor(c + ROUND);
    if any(q < vec3(0.0)) || any(q >= vec3<f32>(p.dims.xyz)) {
        return false;
    }
    return label_at(vec3<u32>(q)) == l;
}

const SEQUENTIAL_BASE: u32 = 32768u;

fn sequential_color(k: u32, steps: f32) -> vec3<f32> {
    let c0 = vec3<f32>(0.27, 0.0, 0.33);
    let c1 = vec3<f32>(0.13, 0.57, 0.55);
    let c2 = vec3<f32>(0.99, 0.91, 0.14);
    let t = clamp((f32(k) - 1.0) / max(steps - 1.0, 1.0), 0.0, 1.0);
    if t < 0.5 {
        return mix(c0, c1, t * 2.0);
    }
    return mix(c1, c2, (t - 0.5) * 2.0);
}


// Raw element `i` of pool slot `slot`, by type: 0 f32, 1 u8, 2 i8,
// 3 u16, 4 i16 (Params::with_encoding).
fn raw_at(slot: u32, i: u32) -> f32 {
    switch p.level.z {
        case 1u: {
            let w = pool[slot * (BRICK_VOXELS / 4u) + i / 4u];
            return f32(extractBits(w, (i & 3u) * 8u, 8u));
        }
        case 2u: {
            let w = bitcast<i32>(pool[slot * (BRICK_VOXELS / 4u) + i / 4u]);
            return f32(extractBits(w, (i & 3u) * 8u, 8u));
        }
        case 3u: {
            let w = pool[slot * (BRICK_VOXELS / 2u) + i / 2u];
            return f32(extractBits(w, (i & 1u) * 16u, 16u));
        }
        case 4u: {
            let w = bitcast<i32>(pool[slot * (BRICK_VOXELS / 2u) + i / 2u]);
            return f32(extractBits(w, (i & 1u) * 16u, 16u));
        }
        default: {
            return bitcast<f32>(pool[slot * BRICK_VOXELS + i]);
        }
    }
}

// Intensity at the wanted level, or the finest coarser level that is resident.
fn sample(c: vec3<f32>, vox0: vec3<u32>) -> f32 {
    for (var l = p.level.x; l < p.level.y; l++) {
        var q = vox0;
        if l > 0u {
            let s = f32(1u << l);
            let t = (s - 1.0) / 2.0;
            let d = vec3<f32>(p.ldims[l].xyz);
            q = vec3<u32>(clamp(floor((c - t) / s + ROUND), vec3(0.0), d - 1.0));
        }
        let b = q / BRICK;
        let g = p.lgrid[l];
        let entry = page[g.w + b.x + g.x * (b.y + g.y * b.z)];
        if entry == 0xFFFFFFFFu {
            return p.scale.y; // known all raw zero: no slot
        }
        if entry != 0u {
            let o = q % BRICK;
            let raw = raw_at(entry - 1u, o.x + BRICK * (o.y + BRICK * o.z));
            return raw * p.scale.x + p.scale.y;
        }
    }
    return 0.0;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if x >= p.size.x || y >= p.size.y {
        return;
    }
    let fx = f32(x) + 0.5;
    let fy = f32(y) + 0.5;
    var c = vec3<f32>(0.0);
    let cont = p.m0.xyz * fx + p.m1.xyz * fy + p.m2.xyz;
    let vox = floor(cont + ROUND);
    let n = vec3<f32>(p.dims.xyz);
    if all(vox >= vec3(0.0)) && all(vox < n) {
        let v = vec3<u32>(vox);
        let sv = sample(cont, v);
        if p.size.z == 2u {
            // A packed RGB24 value, as unpack_rgb in shade.rs.
            let k = u32(max(sv, 0.0));
            c = vec3<f32>(f32((k >> 16u) & 255u), f32((k >> 8u) & 255u), f32(k & 255u)) / 255.0;
        } else {
            let t = clamp((sv - p.window.x) / max(p.window.y - p.window.x, 1e-20), 0.0, 1.0);
            c = colormap(p.size.z, t);
        }
        if p.dims.w != 0u {
            let l = label_at(v);
            // Outlines: only where a neighbouring pixel is another label.
            var opacity = p.window.z;
            if p.size.w != 0u && l != 0u {
                let edge = !(same_label(cont + p.m0.xyz, l) && same_label(cont - p.m0.xyz, l)
                    && same_label(cont + p.m1.xyz, l) && same_label(cont - p.m1.xyz, l));
                opacity = select(0.0, 1.0, edge);
            }
            if l >= SEQUENTIAL_BASE {
                c = mix(c, sequential_color(l - SEQUENTIAL_BASE, p.window.w), opacity);
            } else if l != 0u {
                let e = unpack4x8unorm(palette[l]);
                if e.w > 0.0 {
                    c = mix(c, e.xyz, opacity * e.w);
                }
            }
        }
        // Voxel grid: a line where the next pixel right or down is another voxel.
        if p.cross.z > 0 {
            let r = floor((cont + p.m0.xyz) + ROUND);
            let d = floor((cont + p.m1.xyz) + ROUND);
            if any(r != vox) || any(d != vox) {
                c = mix(c, vec3<f32>(0.0), f32(p.cross.z) / 1000.0);
            }
        }
    }
    // Keep in sync with shade::crosshair_at.
    if (i32(x) == p.cross.x && (abs(i32(y) - p.cross.y) + 1) % 7 < 4)
        || (i32(y) == p.cross.y && (abs(i32(x) - p.cross.x) + 1) % 7 < 4) {
        c = mix(c, CROSSHAIR, CROSSHAIR_ALPHA);
    }
    out_px[x + y * p.size.x] = pack4x8unorm(vec4<f32>(c, 1.0));
}
