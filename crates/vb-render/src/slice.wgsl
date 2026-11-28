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
    size: vec4<u32>,   // width, height, colormap, _
    window: vec4<f32>, // lo, hi, label_opacity, _
    cross: vec4<i32>,  // column, row, _, _
    grid: vec4<u32>,   // label bricks along x, y, z, _
    level: vec4<u32>,  // wanted level, level count, _, _
    ldims: array<vec4<u32>, MAX_LEVELS>, // per level dims
    lgrid: array<vec4<u32>, MAX_LEVELS>, // per level brick grid + page-table offset
};

@group(0) @binding(0) var<uniform> p: Params;
// Resident bricks, BRICK_VOXELS floats per slot.
@group(0) @binding(1) var<storage, read> pool: array<f32>;
// Label bricks (u16, two per word), x fastest inside a brick.
@group(0) @binding(2) var<storage, read> lab: array<u32>;
@group(0) @binding(3) var<storage, read_write> out_px: array<u32>;
// Per brick of every level: 0 = not resident, else pool slot + 1.
@group(0) @binding(4) var<storage, read> page: array<u32>;
// Per level-0 brick: 0 = no labels, else label slot + 1.
@group(0) @binding(5) var<storage, read> lpage: array<u32>;

const CROSSHAIR = vec3<f32>(0.961, 0.718, 0.0);
const CROSSHAIR_ALPHA = 0.7;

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

fn label_color(l: u32) -> vec3<f32> {
    if l >= SEQUENTIAL_BASE {
        return sequential_color(l - SEQUENTIAL_BASE, p.window.w);
    }
    if l == 1u { return vec3<f32>(0.298, 0.604, 1.0); }
    if l == 2u { return vec3<f32>(1.0, 0.42, 0.29); }
    if l == 3u { return vec3<f32>(0.224, 0.753, 0.541); }
    let h = fract(f32(l) * 0.618034);
    let k = vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0);
    let q = clamp(abs(fract(h + k) * 6.0 - 3.0) - 1.0, vec3(0.0), vec3(1.0));
    return 1.0 + (q - 1.0) * 0.65;
}

// Intensity at the wanted level, or the finest coarser level that is resident.
fn sample(c: vec3<f32>, vox0: vec3<u32>) -> f32 {
    for (var l = p.level.x; l < p.level.y; l++) {
        var q = vox0;
        if l > 0u {
            let s = f32(1u << l);
            let t = (s - 1.0) / 2.0;
            let d = vec3<f32>(p.ldims[l].xyz);
            q = vec3<u32>(clamp(floor((c - t) / s + 0.5), vec3(0.0), d - 1.0));
        }
        let b = q / BRICK;
        let g = p.lgrid[l];
        let entry = page[g.w + b.x + g.x * (b.y + g.y * b.z)];
        if entry != 0u {
            let o = q % BRICK;
            return pool[(entry - 1u) * BRICK_VOXELS + o.x + BRICK * (o.y + BRICK * o.z)];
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
    let vox = floor(cont + 0.5);
    let n = vec3<f32>(p.dims.xyz);
    if all(vox >= vec3(0.0)) && all(vox < n) {
        let v = vec3<u32>(vox);
        let t = clamp((sample(cont, v) - p.window.x) / max(p.window.y - p.window.x, 1e-20), 0.0, 1.0);
        c = colormap(p.size.z, t);
        if p.dims.w != 0u {
            let l = label_at(v);
            if l != 0u {
                c = mix(c, label_color(l), p.window.z);
            }
        }
    }
    if i32(x) == p.cross.x || i32(y) == p.cross.y {
        c = mix(c, CROSSHAIR, CROSSHAIR_ALPHA);
    }
    out_px[x + y * p.size.x] = pack4x8unorm(vec4<f32>(c, 1.0));
}
