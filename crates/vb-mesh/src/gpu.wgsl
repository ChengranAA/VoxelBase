// 3D frames on the graphics card (board GPU3D). The same shading, cut and
// transparency as the CPU renderer in render.rs, which stays the reference.

// @common
fn removed(p: vec3f, at: vec4f, away: vec4f, n: vec4f) -> bool {
    let mode = u32(at.w + 0.5);
    let d = p - at.xyz;
    let s = d * away.xyz;
    if mode == 1u {
        return s.x > 0.0 && s.y > 0.0 && s.z > 0.0;
    }
    if mode == 2u {
        let a = u32(away.w + 0.5);
        if a == 0u { return s.x > 0.0; }
        if a == 1u { return s.y > 0.0; }
        return s.z > 0.0;
    }
    if mode == 3u {
        return dot(d, n.xyz) > 0.0;
    }
    if mode == 4u {
        return (dot(d, d) < n.w * n.w) != (away.w > 0.5);
    }
    return false;
}

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4f {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

const EMPTY: f32 = 1e30;

// @mesh
struct FrameU {
    right: vec4f,
    up: vec4f,
    fwd: vec4f,
    centre: vec4f,
    // w, h, scale (px per mm), cx
    view: vec4f,
    // cy, zmin, 1 / zrange, has opacity
    view2: vec4f,
    eye: vec4f,
    // w: 1 when lit by a light, 0 for the plain headlight
    light: vec4f,
    half: vec4f,
    // soft, gloss
    shade: vec4f,
    // w: 0 none, 1 corner, 2 half, 3 plane
    cut_at: vec4f,
    // w: axis (half)
    cut_away: vec4f,
    cut_n: vec4f,
}

struct PassU {
    layer: vec4u,
}

struct Geo {
    p: vec3f,
    // label | local opacity index << 16
    lab: u32,
    n: vec3f,
    pad: u32,
}

@group(0) @binding(0) var<uniform> F: FrameU;
@group(0) @binding(1) var<storage, read> alpha: array<f32>;
@group(0) @binding(2) var<storage, read> base: array<u32>;
@group(0) @binding(3) var prevz: texture_2d<f32>;
@group(0) @binding(4) var<uniform> P: PassU;

@group(1) @binding(0) var<storage, read> geo: array<Geo>;
@group(1) @binding(1) var<storage, read> col: array<u32>;
@group(1) @binding(2) var<storage, read> idx: array<u32>;

// A volume read across the ribbon (board SurfStats 03 A; ribbon.rs is the
// reference): white and pial points interpolated to the pixel, read at the
// chosen equivolume depths, combined, tested and looked up.
struct RibU {
    // on, a hanging layer, MIN, how combined
    flags: vec4u,
    // first and last depth, hanging nearest, value nearest
    sel: vec4u,
    // where the value, hanging, MIN grids and the colours start in rdata
    off: vec4u,
    vd: vec4u,
    hd: vec4u,
    kd: vec4u,
    v0: vec4f,
    v1: vec4f,
    v2: vec4f,
    h0: vec4f,
    h1: vec4f,
    h2: vec4f,
    k0: vec4f,
    k1: vec4f,
    k2: vec4f,
    // threshold, positive, negative, colours' max
    own: vec4f,
    hang: vec4f,
    // x: where each draw's ribbon starts in `base`
    rib: vec4u,
}

@group(0) @binding(5) var<uniform> R: RibU;
@group(0) @binding(6) var<storage, read> rdata: array<f32>;
@group(0) @binding(7) var<storage, read> ribv: array<vec4f>;

const NONE: u32 = 0xffffffffu;
const LUT_N: u32 = 1024u;

fn grid_at(off: u32, d: vec3u, m0: vec4f, m1: vec4f, m2: vec4f, nearest: bool, p: vec3f) -> vec2f {
    let q = vec4f(p, 1.0);
    let c = vec3f(dot(m0, q), dot(m1, q), dot(m2, q));
    let df = vec3f(d);
    if nearest {
        let v = floor(c + vec3f(0.5));
        if any(v < vec3f(0.0)) || any(v >= df) {
            return vec2f(0.0, 0.0);
        }
        let vi = vec3u(v);
        return vec2f(rdata[off + vi.x + d.x * (vi.y + d.y * vi.z)], 1.0);
    }
    if any(c < vec3f(-0.5)) || any(c > df - vec3f(0.5)) {
        return vec2f(0.0, 0.0);
    }
    let b = clamp(floor(c), vec3f(0.0), df - vec3f(1.0));
    let w = clamp(c - b, vec3f(0.0), vec3f(1.0));
    let bi = vec3u(b);
    var acc = 0.0;
    for (var k = 0u; k < 2u; k++) {
        for (var j = 0u; j < 2u; j++) {
            for (var i = 0u; i < 2u; i++) {
                let wt = select(1.0 - w.x, w.x, i == 1u) * select(1.0 - w.y, w.y, j == 1u)
                    * select(1.0 - w.z, w.z, k == 1u);
                let v = min(bi + vec3u(i, j, k), d - vec3u(1u));
                acc += wt * rdata[off + v.x + d.x * (v.y + d.y * v.z)];
            }
        }
    }
    return vec2f(acc, 1.0);
}

fn equivolume(alpha: f32, aw: f32, ap: f32) -> f32 {
    let delta = ap - aw;
    if abs(delta) <= 1e-4 * max(aw + ap, 1e-12) {
        return alpha;
    }
    let root = sqrt(max((1.0 - alpha) * aw * aw + alpha * ap * ap, 0.0));
    return clamp((root - aw) / delta, 0.0, 1.0);
}

fn combine(xs: array<f32, 5>, n: u32, how: u32) -> f32 {
    var v = xs;
    if how == 1u {
        var m = 0.0;
        for (var i = 0u; i < n; i++) {
            if abs(v[i]) > abs(m) {
                m = v[i];
            }
        }
        return m;
    }
    if how == 2u {
        for (var i = 1u; i < n; i++) {
            var j = i;
            while j > 0u && v[j - 1u] > v[j] {
                let t = v[j];
                v[j] = v[j - 1u];
                v[j - 1u] = t;
                j -= 1u;
            }
        }
        if n % 2u == 1u {
            return v[n / 2u];
        }
        return 0.5 * (v[n / 2u - 1u] + v[n / 2u]);
    }
    var s = 0.0;
    for (var i = 0u; i < n; i++) {
        s += v[i];
    }
    return s / f32(n);
}

fn passes(v: f32, t: vec4f) -> bool {
    let signed = (v > 0.0 && t.y > 0.5) || (v < 0.0 && t.z > 0.5);
    return signed && abs(v) >= t.x;
}

// The ribbon's colour at this pixel (w: 1 when it shows).
fn ribbon(draw: u32, ia: u32, ib: u32, ic: u32, w0: f32, w1: f32, w2: f32) -> vec4f {
    if R.flags.x == 0u {
        return vec4f(0.0);
    }
    let rb = base[R.rib.x + draw];
    if rb == NONE {
        return vec4f(0.0);
    }
    let a0 = ribv[rb + 2u * ia];
    let a1 = ribv[rb + 2u * ia + 1u];
    let b0 = ribv[rb + 2u * ib];
    let b1 = ribv[rb + 2u * ib + 1u];
    let c0 = ribv[rb + 2u * ic];
    let c1 = ribv[rb + 2u * ic + 1u];
    let wh = w0 * a0 + w1 * b0 + w2 * c0;
    let pi = w0 * a1 + w1 * b1 + w2 * c1;
    var depths = array<f32, 5>(0.1, 0.3, 0.5, 0.7, 0.9);
    var vals = array<f32, 5>(0.0, 0.0, 0.0, 0.0, 0.0);
    var hv = array<f32, 5>(0.0, 0.0, 0.0, 0.0, 0.0);
    var nv = 0u;
    var nh = 0u;
    let lo = R.sel.x;
    let hi = R.sel.y;
    let m = lo + (hi - lo + 1u) / 2u;
    var mid = wh.xyz;
    for (var l = lo; l <= hi; l++) {
        let d = equivolume(depths[l], wh.w, pi.w);
        let p = mix(wh.xyz, pi.xyz, d);
        if l == m {
            mid = p;
        }
        let x = grid_at(R.off.x, R.vd.xyz, R.v0, R.v1, R.v2, R.sel.w == 1u, p);
        if x.y > 0.5 {
            vals[nv] = x.x;
            nv += 1u;
        }
        if R.flags.y == 1u {
            let h = grid_at(R.off.y, R.hd.xyz, R.h0, R.h1, R.h2, R.sel.z == 1u, p);
            if h.y > 0.5 {
                hv[nh] = h.x;
                nh += 1u;
            }
        }
    }
    if R.flags.y == 1u {
        if nh == 0u || !passes(combine(hv, nh, R.flags.w), R.hang) {
            return vec4f(0.0);
        }
    }
    if nv == 0u {
        return vec4f(0.0);
    }
    let x = combine(vals, nv, R.flags.w);
    if !passes(x, R.own) {
        return vec4f(0.0);
    }
    if R.flags.z == 1u {
        let k = grid_at(R.off.z, R.kd.xyz, R.k0, R.k1, R.k2, true, mid);
        if k.y < 0.5 || k.x <= 0.5 {
            return vec4f(0.0);
        }
    }
    let t = x / max(abs(R.own.w), 1e-12) * 0.5 + 0.5;
    let i = u32(clamp(round(t * f32(LUT_N - 1u)), 0.0, f32(LUT_N - 1u)));
    return vec4f(unpack(bitcast<u32>(rdata[R.off.w + i])), 1.0);
}

struct VOut {
    @builtin(position) pos: vec4f,
    @location(0) bary: vec3f,
    @location(1) world: vec3f,
    @location(2) z: f32,
    @location(3) @interpolate(flat) tri: u32,
    @location(4) @interpolate(flat) draw: u32,
}

@vertex
fn vs_mesh(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VOut {
    let g = geo[idx[vi]];
    let d = g.p - F.centre.xyz;
    let x = F.view.w + dot(d, F.right.xyz) * F.view.z;
    let y = F.view2.x - dot(d, F.up.xyz) * F.view.z;
    let z = dot(d, F.fwd.xyz);
    var o: VOut;
    o.pos = vec4f(
        x / F.view.x * 2.0 - 1.0,
        1.0 - y / F.view.y * 2.0,
        clamp((z - F.view2.y) * F.view2.z, 0.0, 1.0),
        1.0,
    );
    let c = vi % 3u;
    o.bary = vec3f(select(0.0, 1.0, c == 0u), select(0.0, 1.0, c == 1u), select(0.0, 1.0, c == 2u));
    o.world = g.p;
    o.z = z;
    o.tri = vi / 3u;
    o.draw = ii;
    return o;
}

struct Layer {
    @location(0) color: vec4f,
    @location(1) z: f32,
    @location(2) label: u32,
}

fn unpack(c: u32) -> vec3f {
    return vec3f(f32(c & 255u), f32((c >> 8u) & 255u), f32((c >> 16u) & 255u));
}

@fragment
fn fs_mesh(v: VOut) -> Layer {
    if removed(v.world, F.cut_at, F.cut_away, F.cut_n) {
        discard;
    }
    if P.layer.x > 0u {
        let pz = textureLoad(prevz, vec2i(v.pos.xy), 0).x;
        if v.z <= pz {
            discard;
        }
    }
    let w0 = v.bary.x;
    let w1 = v.bary.y;
    let w2 = 1.0 - w0 - w1;
    let ia = idx[3u * v.tri];
    let ib = idx[3u * v.tri + 1u];
    let ic = idx[3u * v.tri + 2u];
    let ga = geo[ia];
    let gb = geo[ib];
    let gc = geo[ic];
    // The label of the nearest corner.
    var near = gc.lab;
    if w0 >= w1 && w0 >= w2 {
        near = ga.lab;
    } else if w1 >= w2 {
        near = gb.lab;
    }
    var a = 1.0;
    if F.view2.w > 0.5 {
        a = clamp(alpha[base[v.draw] + (near >> 16u)], 0.0, 1.0);
    }
    let nv = w0 * ga.n + w1 * gb.n + w2 * gc.n;
    var nn = nv / max(length(nv), 1e-6);
    var cl = w0 * unpack(col[ia]) + w1 * unpack(col[ib]) + w2 * unpack(col[ic]);
    let rc = ribbon(v.draw, ia, ib, ic, w0, w1, w2);
    if rc.w > 0.5 {
        cl = rc.xyz;
    }
    let eye = F.eye.xyz;
    var lit: vec3f;
    if F.light.w > 0.5 {
        if dot(nn, eye) < 0.0 {
            nn = -nn;
        }
        let soft = F.shade.x;
        let gloss = F.shade.y;
        let wrap = soft * 1.1;
        let d = max((dot(nn, F.light.xyz) + wrap) / (1.0 + wrap), 0.0);
        let fill = max(dot(nn, eye), 0.0);
        let shade = 0.10 + 0.25 * soft + 0.70 * d + 0.10 * fill;
        let sp = pow(max(dot(nn, F.half.xyz), 0.0), 6.0 + 50.0 * gloss) * 0.6 * gloss * 255.0;
        lit = cl * shade + vec3f(sp);
    } else {
        let lambert = abs(dot(nn, eye));
        lit = cl * (0.22 + 0.78 * lambert);
    }
    var out: Layer;
    out.color = vec4f(lit, a);
    out.z = v.z;
    out.label = near & 65535u;
    return out;
}

// @comp
// ---- composite: the layers front to back over the background ----

struct CompU {
    // layers, 0, 0, 0
    n: vec4u,
    bg: vec4f,
}

@group(0) @binding(0) var<uniform> C: CompU;
@group(0) @binding(1) var c0: texture_2d<f32>;
@group(0) @binding(2) var c1: texture_2d<f32>;
@group(0) @binding(3) var c2: texture_2d<f32>;
@group(0) @binding(4) var c3: texture_2d<f32>;
@group(0) @binding(5) var z0: texture_2d<f32>;
@group(0) @binding(6) var z1: texture_2d<f32>;
@group(0) @binding(7) var z2: texture_2d<f32>;
@group(0) @binding(8) var z3: texture_2d<f32>;
@group(0) @binding(9) var l0: texture_2d<u32>;
@group(0) @binding(10) var l1: texture_2d<u32>;
@group(0) @binding(11) var l2: texture_2d<u32>;
@group(0) @binding(12) var l3: texture_2d<u32>;

struct Out {
    @location(0) color: vec4f,
    @location(1) z: f32,
    @location(2) label: u32,
}

@fragment
fn fs_comp(@builtin(position) pos: vec4f) -> Out {
    let p = vec2i(pos.xy);
    var cs = array<vec4f, 4>(textureLoad(c0, p, 0), textureLoad(c1, p, 0), textureLoad(c2, p, 0), textureLoad(c3, p, 0));
    var zs = array<f32, 4>(textureLoad(z0, p, 0).x, textureLoad(z1, p, 0).x, textureLoad(z2, p, 0).x, textureLoad(z3, p, 0).x);
    var ls = array<u32, 4>(textureLoad(l0, p, 0).x, textureLoad(l1, p, 0).x, textureLoad(l2, p, 0).x, textureLoad(l3, p, 0).x);
    let n = C.n.x;
    var acc = vec3f(0.0);
    var through = 1.0;
    var chosen = false;
    var out: Out;
    out.z = EMPTY * 10.0;
    out.label = 0u;
    for (var i = 0u; i < n; i++) {
        if zs[i] >= EMPTY {
            break;
        }
        let a = cs[i].w;
        if a <= 0.0 {
            continue;
        }
        let last = i + 1u == n || zs[min(i + 1u, 3u)] >= EMPTY;
        if !chosen && (a >= 0.5 || last) {
            chosen = true;
            out.z = zs[i];
            out.label = ls[i];
        }
        acc += through * a * cs[i].xyz;
        through *= 1.0 - a;
        if through < 0.02 {
            break;
        }
    }
    if !chosen && zs[0] >= EMPTY {
        out.color = vec4f(C.bg.xyz / 255.0, 1.0);
        return out;
    }
    out.color = vec4f(clamp(round(acc + through * C.bg.xyz), vec3f(0.0), vec3f(255.0)) / 255.0, 1.0);
    return out;
}

// @ray
// ---- MIP and GLASS: rays through a grid (volume3d::raymarch) ----

struct RayU {
    right: vec4f,
    up: vec4f,
    fwd: vec4f,
    centre: vec4f,
    // w, h, scale, cx
    view: vec4f,
    // cy, t0, step, n
    view2: vec4f,
    // mode (1 MIP, 2 GLASS), window lo, window hi, GLASS from
    params: vec4f,
    inv0: vec4f,
    inv1: vec4f,
    inv2: vec4f,
    // dims, has layer
    dims: vec4u,
    cut_at: vec4f,
    cut_away: vec4f,
    cut_n: vec4f,
    bg: vec4f,
    // GLASS colours from FROM to TO (centre.w 1: in use)
    colors: array<vec4f, 16>,
}

@group(0) @binding(0) var<uniform> R: RayU;

// The GLASS ramp's colour at `t` in 0..=1, as Stops::at on the CPU.
fn ramp_at(t: f32) -> vec3f {
    let f = clamp(t, 0.0, 1.0) * 15.0;
    let i = min(u32(floor(f)), 14u);
    let w = f - f32(i);
    return round(R.colors[i].xyz * (1.0 - w) + R.colors[i + 1u].xyz * w);
}
@group(0) @binding(1) var<storage, read> grid: array<f32>;
@group(0) @binding(2) var<storage, read> layer: array<u32>;

struct Sample {
    v: f32,
    l: vec4u,
}

fn rnd(x: f32) -> i32 {
    // Rounds half away from zero, as f64::round.
    return i32(sign(x) * floor(abs(x) + 0.5));
}

fn at(p: vec3f) -> Sample {
    let ph = vec4f(p, 1.0);
    let c = vec3f(dot(R.inv0, ph), dot(R.inv1, ph), dot(R.inv2, ph));
    let v = vec3i(rnd(c.x), rnd(c.y), rnd(c.z));
    let d = vec3i(R.dims.xyz);
    var s: Sample;
    s.v = 0.0;
    s.l = vec4u(0u);
    if any(v < vec3i(0)) || any(v >= d) {
        return s;
    }
    let i = u32(v.x) + u32(d.x) * (u32(v.y) + u32(d.y) * u32(v.z));
    s.v = grid[i];
    if R.dims.w > 0u {
        let q = layer[i];
        s.l = vec4u(q & 255u, (q >> 8u) & 255u, (q >> 16u) & 255u, q >> 24u);
    }
    return s;
}

struct RayOut {
    @location(0) color: vec4f,
    @location(1) z: f32,
}

@fragment
fn fs_ray(@builtin(position) pos: vec4f) -> RayOut {
    let s = R.view.z;
    let dx = (pos.x - R.view.w) / s;
    let dy = (R.view2.x - pos.y) / s;
    let o = R.centre.xyz + R.right.xyz * dx + R.up.xyz * dy;
    let f = R.fwd.xyz;
    let t0 = R.view2.y;
    let step = R.view2.z;
    let n = u32(R.view2.w);
    let lo = R.params.y;
    let span = max(R.params.z - R.params.y, 1e-6);
    var outc = R.bg.xyz;
    var hit = false;
    var ht = 0.0;
    if R.params.x < 1.5 {
        var best = -3.0e38;
        var glow = vec4u(0u);
        var gs = 0u;
        for (var k = 0u; k < n; k++) {
            let t = t0 + (f32(k) + 0.5) * step;
            let p = o + f * t;
            if removed(p, R.cut_at, R.cut_away, R.cut_n) {
                continue;
            }
            let sm = at(p);
            if sm.v > best {
                best = sm.v;
                hit = true;
                ht = t;
            }
            if sm.l.w > gs {
                gs = sm.l.w;
                glow = sm.l;
            }
        }
        if best > lo {
            let g = clamp((best - lo) / span, 0.0, 1.0) * 255.0;
            outc = vec3f(g);
        } else {
            hit = false;
        }
        if gs > 0u {
            let a = 0.45 + 0.4 * (f32(gs) / 255.0);
            outc = outc * (1.0 - a) + vec3f(glow.xyz) * a;
        }
    } else {
        var acc = vec3f(0.0);
        var al = 0.0;
        // FROM and TO (bg.w carries TO).
        let s0 = R.params.w;
        let s1 = R.bg.w;
        for (var k = 0u; k < n; k++) {
            let t = t0 + (f32(k) + 0.5) * step;
            let p = o + f * t;
            if removed(p, R.cut_at, R.cut_away, R.cut_n) {
                continue;
            }
            let sm = at(p);
            var c: vec3f;
            var a: f32;
            if sm.l.w > 0u {
                c = vec3f(sm.l.xyz);
                a = 0.35;
            } else {
                let u = clamp((sm.v - s0) / max(s1 - s0, 1e-6), 0.0, 1.0);
                a = u * 0.035;
                if R.centre.w > 0.5 {
                    c = ramp_at(u);
                } else {
                    c = vec3f(clamp((sm.v - lo) / span, 0.0, 1.0) * 255.0);
                }
            }
            if a <= 0.0 {
                continue;
            }
            acc += (1.0 - al) * a * c;
            al += (1.0 - al) * a;
            if !hit && al > 0.3 {
                hit = true;
                ht = t;
            }
            if al > 0.97 {
                break;
            }
        }
        outc = acc + (1.0 - al) * outc;
    }
    var out: RayOut;
    // `as u8` on the CPU: cut toward zero, saturating.
    out.color = vec4f(clamp(floor(outc), vec3f(0.0), vec3f(255.0)) / 255.0, 1.0);
    out.z = select(EMPTY * 10.0, ht, hit);
    return out;
}
