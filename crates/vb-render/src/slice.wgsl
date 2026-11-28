// Slice renderer. Must match src/shade.rs (the CPU reference) exactly.

struct Params {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    dims: vec4<u32>,   // nx, ny, nz, has_labels
    size: vec4<u32>,   // width, height, colormap, _
    window: vec4<f32>, // lo, hi, label_opacity, _
    cross: vec4<i32>,  // column, row, _, _
    grid: vec4<u32>,   // label bricks along x, y, z, _
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> img: array<f32>;
// Labels: 32^3 bricks, x fastest inside a brick, bricks x fastest; two u16 per word.
@group(0) @binding(2) var<storage, read> lab: array<u32>;
@group(0) @binding(3) var<storage, read_write> out_px: array<u32>;

const CROSSHAIR = vec3<f32>(1.0, 0.85, 0.2);
const CROSSHAIR_ALPHA = 0.7;

fn colormap(code: u32, t: f32) -> vec3<f32> {
    if code == 1u {
        return clamp(vec3<f32>(3.0 * t, 3.0 * t - 1.0, 3.0 * t - 2.0), vec3(0.0), vec3(1.0));
    }
    return vec3<f32>(t);
}

const BRICK: u32 = 32u;
const BRICK_WORDS: u32 = 16384u; // 32^3 u16 / 2

fn label_at(v: vec3<u32>) -> u32 {
    let b = v / BRICK;
    let o = v % BRICK;
    let brick = b.x + p.grid.x * (b.y + p.grid.y * b.z);
    let local = o.x + BRICK * (o.y + BRICK * o.z);
    let word = lab[brick * BRICK_WORDS + local / 2u];
    return (word >> ((local & 1u) * 16u)) & 0xffffu;
}

fn label_color(l: u32) -> vec3<f32> {
    if l == 1u { return vec3<f32>(0.25, 0.55, 1.0); }
    if l == 2u { return vec3<f32>(1.0, 0.35, 0.3); }
    if l == 3u { return vec3<f32>(0.3, 0.9, 0.4); }
    let h = fract(f32(l) * 0.618034);
    let k = vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0);
    let q = clamp(abs(fract(h + k) * 6.0 - 3.0) - 1.0, vec3(0.0), vec3(1.0));
    return 1.0 + (q - 1.0) * 0.65;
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
    let vox = floor(p.m0.xyz * fx + p.m1.xyz * fy + p.m2.xyz + 0.5);
    let n = vec3<f32>(p.dims.xyz);
    if all(vox >= vec3(0.0)) && all(vox < n) {
        let v = vec3<u32>(vox);
        let idx = v.x + p.dims.x * (v.y + p.dims.y * v.z);
        let t = clamp((img[idx] - p.window.x) / max(p.window.y - p.window.x, 1e-20), 0.0, 1.0);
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
