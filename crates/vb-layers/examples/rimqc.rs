//! rimqc: how close a LayNii rim (1 CSF, 2 WM, 3 GM) is to an expert's.
//!
//! cargo run --release -p vb-layers --example rimqc -- RIM.nii.gz T1.nii.gz [--list N]
//! cargo run --release -p vb-layers --example rimqc -- RIM T1 --crop I J K OUT.png [--crop …] [--half 24]
//!
//! cargo run --release -p vb-layers --example rimqc -- RIM T1 --islands OUT.ctl
//!
//! `--islands` lists the pieces an expert clicks away (WM islands, cavities
//! inside WM, vessel dots inside GM) as `voxelbase ctl run` lines: `label
//! set L` then `merge X Y Z` (mm) per piece. CSF pockets inside GM that are
//! bigger than a vessel dot are left (and counted): they are usually sulci
//! to open, not to fill. Give `--from L` to list one label's pieces only,
//! and run one label per pass: a merge creates its target label, which can
//! join pieces listed later (a WM island turned CSF can connect a CSF dot
//! to the background, whose merge then floods the whole background).
//!
//! `--crop` draws, instead of the report, the three planes through voxel
//! I J K (axial | coronal | sagittal, 2·half+1 voxels each, ×4) with the
//! boundaries on T1: yellow GM/WM, cyan GM/CSF, red WM/CSF; GM is tinted
//! green and WM blue.
//!
//! `--plain` draws the image without labels, `--win LO HI` sets the
//! display window (deep grey matter needs a narrow one) and the
//! environment variable `RIMQC_SCALE` the zoom (default ×4).
//!
//! `--smooth S` blurs T1 (Gaussian, S mm) before anything else and
//! `--write-t1 OUT` saves it: noisy places (B1 dropout) are easier to read
//! smoothed. `--hist I0 I1 J0 J1 K0 K1` prints the image values of each
//! label inside a box, to set a brush range for that part of the head.
//!
//! It only measures; it never changes the rim. The checks are the ones a
//! layer-fMRI expert makes by eye, turned into numbers:
//!
//! - tissue: every label 1/2/3, one GM and one WM piece, no WM face on CSF;
//! - boundaries on the image: a k-means on T1 (3 classes inside the head)
//!   gives the CSF/GM and GM/WM thresholds; a boundary voxel is "wrong" when
//!   it is clearly on the other side (past a quarter of the gap);
//! - thickness from LN2_LAYERS (d_in + d_out): too thick (> 5 mm, fused
//!   banks or a missing WM core) and too thin (< 1 mm);
//! - topology: the Euler number of WM and of WM+GM (a ball is 1; each
//!   handle takes 1 away, each cavity adds 1);
//! - jaggedness: spikes (≤ 1 face neighbour of the same label) and
//!   one-voxel holes.
//!
//! Then the largest clusters of each problem, with their voxel centre, so
//! they can be looked at and fixed one by one.
use std::collections::VecDeque;

const N6: [(i64, i64, i64); 6] = [(-1, 0, 0), (1, 0, 0), (0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1)];

struct G {
    n: [usize; 3],
}
impl G {
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        x + self.n[0] * (y + self.n[1] * z)
    }
    fn xyz(&self, i: usize) -> [usize; 3] {
        [i % self.n[0], (i / self.n[0]) % self.n[1], i / (self.n[0] * self.n[1])]
    }
    fn nb(&self, i: usize, d: (i64, i64, i64)) -> Option<usize> {
        let [x, y, z] = self.xyz(i);
        let (a, b, c) = (x as i64 + d.0, y as i64 + d.1, z as i64 + d.2);
        if a < 0 || b < 0 || c < 0 || a >= self.n[0] as i64 || b >= self.n[1] as i64 || c >= self.n[2] as i64 {
            return None;
        }
        Some(self.idx(a as usize, b as usize, c as usize))
    }
}

/// Euler number of the union of closed unit cubes at `fg` voxels
/// (26-connected foreground): V − E + F − C over the cubical complex.
fn euler(g: &G, fg: &dyn Fn(usize) -> bool) -> i64 {
    let [nx, ny, nz] = g.n;
    let at = |x: i64, y: i64, z: i64| -> bool {
        x >= 0 && y >= 0 && z >= 0 && (x as usize) < nx && (y as usize) < ny && (z as usize) < nz && fg(g.idx(x as usize, y as usize, z as usize))
    };
    let (mut v, mut e, mut f, mut c) = (0i64, 0i64, 0i64, 0i64);
    // Each lattice element (vertex, edge, face) is present when any voxel
    // touching it is foreground. Walk lattice points 0..=n.
    for z in 0..=nz as i64 {
        for y in 0..=ny as i64 {
            for x in 0..=nx as i64 {
                if x < nx as i64 && y < ny as i64 && z < nz as i64 && at(x, y, z) {
                    c += 1;
                }
                // vertex (x,y,z) touches voxels x-1..x, y-1..y, z-1..z
                let mut any = false;
                'v: for dz in -1..=0 {
                    for dy in -1..=0 {
                        for dx in -1..=0 {
                            if at(x + dx, y + dy, z + dz) {
                                any = true;
                                break 'v;
                            }
                        }
                    }
                }
                if any {
                    v += 1;
                }
                // edges along x (from (x,y,z) to (x+1,y,z)): voxels x, y-1..y, z-1..z
                if x < nx as i64 && (at(x, y, z) || at(x, y - 1, z) || at(x, y, z - 1) || at(x, y - 1, z - 1)) {
                    e += 1;
                }
                if y < ny as i64 && (at(x, y, z) || at(x - 1, y, z) || at(x, y, z - 1) || at(x - 1, y, z - 1)) {
                    e += 1;
                }
                if z < nz as i64 && (at(x, y, z) || at(x - 1, y, z) || at(x, y - 1, z) || at(x - 1, y - 1, z)) {
                    e += 1;
                }
                // faces normal to x at plane x: voxels (x-1|x, y, z)
                if y < ny as i64 && z < nz as i64 && (at(x, y, z) || at(x - 1, y, z)) {
                    f += 1;
                }
                if x < nx as i64 && z < nz as i64 && (at(x, y, z) || at(x, y - 1, z)) {
                    f += 1;
                }
                if x < nx as i64 && y < ny as i64 && (at(x, y, z) || at(x, y, z - 1)) {
                    f += 1;
                }
            }
        }
    }
    v - e + f - c
}

/// 26-connected clusters of `mark`, largest first: (size, centre voxel).
fn clusters(g: &G, mark: &[bool]) -> Vec<(usize, [usize; 3])> {
    let mut seen = vec![false; mark.len()];
    let mut out = Vec::new();
    let mut q = VecDeque::new();
    for s in 0..mark.len() {
        if !mark[s] || seen[s] {
            continue;
        }
        seen[s] = true;
        q.push_back(s);
        let (mut n, mut sum) = (0usize, [0usize; 3]);
        let mut members = Vec::new();
        while let Some(i) = q.pop_front() {
            n += 1;
            members.push(i);
            let p = g.xyz(i);
            for k in 0..3 {
                sum[k] += p[k];
            }
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if let Some(j) = g.nb(i, (dx, dy, dz))
                            && mark[j]
                            && !seen[j]
                        {
                            seen[j] = true;
                            q.push_back(j);
                        }
                    }
                }
            }
        }
        // the member nearest the centre (a big cluster's centre may lie outside it)
        let m = [sum[0] as f64 / n as f64, sum[1] as f64 / n as f64, sum[2] as f64 / n as f64];
        let near = members
            .iter()
            .map(|&i| g.xyz(i))
            .min_by(|a, b| {
                let d = |p: &[usize; 3]| (0..3).map(|k| (p[k] as f64 - m[k]).powi(2)).sum::<f64>();
                d(a).total_cmp(&d(b))
            })
            .unwrap();
        out.push((n, near));
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.0));
    out
}

/// 6-connected components of label `l`: (count, largest share).
fn pieces(g: &G, d: &[u16], l: u16) -> (usize, f64) {
    let mark: Vec<bool> = d.iter().map(|&v| v == l).collect();
    let mut seen = vec![false; d.len()];
    let (mut count, mut big, mut total) = (0usize, 0usize, 0usize);
    let mut q = VecDeque::new();
    for s in 0..d.len() {
        if !mark[s] || seen[s] {
            continue;
        }
        count += 1;
        seen[s] = true;
        q.push_back(s);
        let mut n = 0;
        while let Some(i) = q.pop_front() {
            n += 1;
            for o in N6 {
                if let Some(j) = g.nb(i, o)
                    && mark[j]
                    && !seen[j]
                {
                    seen[j] = true;
                    q.push_back(j);
                }
            }
        }
        big = big.max(n);
        total += n;
    }
    (count, big as f64 / total.max(1) as f64)
}

fn kmeans3(v: &mut [f32]) -> [f32; 3] {
    v.sort_by(|a, b| a.total_cmp(b));
    let q = |p: f64| v[((v.len() - 1) as f64 * p) as usize];
    let mut m = [q(0.15), q(0.5), q(0.85)];
    for _ in 0..50 {
        let (mut s, mut n) = ([0f64; 3], [0usize; 3]);
        for &x in v.iter() {
            let k = (0..3).min_by(|&a, &b| (x - m[a]).abs().total_cmp(&(x - m[b]).abs())).unwrap();
            s[k] += x as f64;
            n[k] += 1;
        }
        let new: [f32; 3] = std::array::from_fn(|k| if n[k] > 0 { (s[k] / n[k] as f64) as f32 } else { m[k] });
        if new == m {
            break;
        }
        m = new;
    }
    m
}

/// Separable Gaussian blur, sigma in voxels per axis, edges clamped.
fn smooth(v: &mut [f32], n: [usize; 3], sigma: [f32; 3]) {
    let stride = [1, n[0], n[0] * n[1]];
    for ax in 0..3 {
        let r = (3.0 * sigma[ax]).ceil() as i64;
        let w: Vec<f32> = (-r..=r).map(|k| (-(k * k) as f32 / (2.0 * sigma[ax] * sigma[ax])).exp()).collect();
        let tot: f32 = w.iter().sum();
        let src = v.to_vec();
        for i in 0..v.len() {
            let c = (i / stride[ax] % n[ax]) as i64;
            let mut acc = 0.0;
            for (t, wk) in w.iter().enumerate() {
                let p = (c + t as i64 - r).clamp(0, n[ax] as i64 - 1);
                acc += wk * src[(i as i64 + (p - c) * stride[ax] as i64) as usize];
            }
            v[i] = acc / tot;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rim_path = args.get(1).expect("usage: rimqc RIM T1 [--list N]");
    let t1_path = args.get(2).expect("usage: rimqc RIM T1 [--list N]");
    let list: usize = args.iter().position(|a| a == "--list").and_then(|i| args.get(i + 1)).map_or(8, |s| s.parse().unwrap());
    let rim = vb_core::nifti::read_labels(rim_path).expect("read rim");
    let mut t1 = vb_core::nifti::read_volume(t1_path).expect("read T1");
    // Noisy regions (B1 dropout) keep their tissue contrast on average:
    // `--smooth S` blurs the image (Gaussian, S mm) before anything else,
    // `--write-t1 OUT` saves it to load in the app as the underlay.
    if let Some(s) = args.iter().position(|a| a == "--smooth").and_then(|i| args.get(i + 1)) {
        let sigma: f32 = s.parse().unwrap();
        let sp = t1.spacing();
        let n = [t1.dims.0[0] as usize, t1.dims.0[1] as usize, t1.dims.0[2] as usize];
        smooth(&mut t1.data, n, [sigma / sp[0] as f32, sigma / sp[1] as f32, sigma / sp[2] as f32]);
    }
    if let Some(out) = args.iter().position(|a| a == "--write-t1").and_then(|i| args.get(i + 1)) {
        vb_core::nifti::write_volume(out, &t1).expect("write T1");
    }
    let dims = rim.dims.0;
    assert_eq!(dims, t1.dims.0, "rim and T1 must share the grid");
    let g = G { n: [dims[0] as usize, dims[1] as usize, dims[2] as usize] };
    let d: &[u16] = &rim.data;
    let img: &[f32] = &t1.data;
    let sp = rim.spacing();
    if let Some(k) = args.iter().position(|a| a == "--hist") {
        // Image values per label in a box (I0 I1 J0 J1 K0 K1, inclusive):
        // what a brush range should be in that part of the head.
        let b: Vec<usize> = (1..7).map(|o| args[k + o].parse().unwrap()).collect();
        for l in [1u16, 2, 3] {
            let mut v: Vec<f32> = Vec::new();
            for z in b[4]..=b[5] {
                for y in b[2]..=b[3] {
                    for x in b[0]..=b[1] {
                        let i = g.idx(x, y, z);
                        if d[i] == l {
                            v.push(img[i]);
                        }
                    }
                }
            }
            if v.is_empty() {
                continue;
            }
            v.sort_by(|a, b| a.total_cmp(b));
            let q = |p: usize| v[(v.len() - 1) * p / 100];
            println!("  label {l}: {} voxels, p5 {:.0} p25 {:.0} p50 {:.0} p75 {:.0} p95 {:.0}", v.len(), q(5), q(25), q(50), q(75), q(95));
        }
        return;
    }
    if args.iter().any(|a| a == "--crop") {
        let half: i64 = args.iter().position(|a| a == "--half").and_then(|i| args.get(i + 1)).map_or(24, |s| s.parse().unwrap());
        let mut sample: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3).map(|i| img[i]).collect();
        sample.sort_by(|a, b| a.total_cmp(b));
        let (mut lo, mut hi) = (0.0f32, sample.get(sample.len() * 99 / 100).map_or(4000.0, |v| v * 1.1));
        // `--win LO HI`: a display window (deep grey matter needs a narrow one).
        if let Some(t) = args.iter().position(|a| a == "--win") {
            lo = args[t + 1].parse().unwrap();
            hi = args[t + 2].parse().unwrap();
        }
        let marks: Option<Vec<bool>> = if let Some(t) = args.iter().position(|a| a == "--show-topo") {
            let both = args.get(t + 1).is_some_and(|a| a == "23");
            let mask: Vec<bool> = (0..d.len()).map(|i| d[i] == 2 || (both && d[i] == 3)).collect();
            let prio: Vec<f32> = (0..d.len()).map(|i| img[i].max(0.0) + if both && d[i] == 2 { 1e6 } else { 0.0 }).collect();
            Some(topo_cut(&g, &mask, &prio, false))
        } else if args.iter().any(|a| a == "--show-other") {
            // labels beyond the rim's 1–3 (a structure drawn on its own) in magenta
            Some(d.iter().map(|&l| l > 3).collect())
        } else {
            args.iter().any(|a| a == "--show-fused").then(|| fused(&g, d, img, sp).0)
        };
        for (k, a) in args.iter().enumerate() {
            if a == "--crop" {
                let p: Vec<i64> = (1..4).map(|o| args[k + o].parse().unwrap()).collect();
                // `--plain`: the image alone, no labels drawn.
                let none = vec![0u16; if args.iter().any(|a| a == "--plain") { d.len() } else { 0 }];
                let shown = if none.is_empty() { d } else { &none[..] };
                crop(&g, shown, img, [p[0], p[1], p[2]], half, (lo, hi), &args[k + 4], marks.as_deref());
            }
        }
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--apply") {
        // `--apply OUT PLAN…`: what the app does with these plans, straight
        // on the file: `label set L`, `stroke X1 Y1 Z1 X2 Y2 Z2` (one-voxel
        // brush, voxels along the line), `merge X Y Z` (the 6-connected
        // piece under the point takes the label). Other lines are settings.
        let inv = rim.affine.inverse().expect("affine");
        let vox = |p: [f64; 3]| -> Option<usize> {
            let v = inv.apply(p);
            let c: Vec<i64> = v.iter().map(|x| (x + 0.5).floor() as i64).collect();
            (c.iter().zip(g.n).all(|(&a, n)| a >= 0 && (a as usize) < n)).then(|| g.idx(c[0] as usize, c[1] as usize, c[2] as usize))
        };
        let mut lab = d.to_vec();
        let mut cur = 0u16;
        let (mut strokes, mut merges) = (0usize, 0usize);
        for plan in &args[k + 2..] {
            if plan.starts_with("--") {
                break;
            }
            for line in std::fs::read_to_string(plan).expect("read plan").lines() {
                let w: Vec<&str> = line.split_whitespace().collect();
                let num = |a: &[&str]| -> Vec<f64> { a.iter().map(|x| x.parse().unwrap()).collect() };
                match w.as_slice() {
                    ["label", "set", l] => cur = l.parse().unwrap(),
                    ["stroke", rest @ ..] if rest.len() == 6 => {
                        let v = num(rest);
                        let (a, b) = ([v[0], v[1], v[2]], [v[3], v[4], v[5]]);
                        let len = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                        let steps = (len / (0.25 * sp[0])).ceil().max(1.0) as usize;
                        for t in 0..=steps {
                            let f = t as f64 / steps as f64;
                            if let Some(i) = vox([a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1]), a[2] + f * (b[2] - a[2])]) {
                                lab[i] = cur;
                            }
                        }
                        strokes += 1;
                    }
                    ["merge", rest @ ..] if rest.len() == 3 => {
                        let v = num(rest);
                        if let Some(s0) = vox([v[0], v[1], v[2]]) {
                            let from = lab[s0];
                            if from != cur {
                                let mut st = vec![s0];
                                lab[s0] = cur;
                                while let Some(i) = st.pop() {
                                    for &o in &N6 {
                                        if let Some(j) = g.nb(i, o).filter(|&j| lab[j] == from) {
                                            lab[j] = cur;
                                            st.push(j);
                                        }
                                    }
                                }
                            }
                        }
                        merges += 1;
                    }
                    _ => {}
                }
            }
        }
        println!("  applied {strokes} strokes, {merges} merges");
        let mut out = rim.clone();
        out.data = lab;
        vb_core::nifti::write_volume(&args[k + 1], &out).expect("write rim");
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--far") {
        // Anatomy by thickness: cortex is at most ~4.5 mm thick, so every
        // GM voxel lies within ~5 mm of WM along GM. GM farther than
        // `--mm` (default 5) along GM is fused banks or not brain. Lists
        // the clusters and writes OUT painting the far voxels CSF.
        let mm = args.iter().position(|a| a == "--mm").and_then(|i| args.get(i + 1)).map_or(5.0, |s| s.parse::<f64>().unwrap());
        let cap = (mm / sp[0]).round() as u16;
        let mut dist = vec![u16::MAX; d.len()];
        let mut q = VecDeque::new();
        for i in 0..d.len() {
            if d[i] == 2 {
                dist[i] = 0;
                q.push_back(i);
            }
        }
        while let Some(i) = q.pop_front() {
            for &o in &N6 {
                if let Some(j) = g.nb(i, o).filter(|&j| d[j] == 3 && dist[j] == u16::MAX) {
                    dist[j] = dist[i] + 1;
                    q.push_back(j);
                }
            }
        }
        let mut far: Vec<bool> = (0..d.len()).map(|i| d[i] == 3 && dist[i] > cap).collect();
        // `--deep I J K …`: far clusters through these voxels are nuclei
        // (amygdala, hippocampus), not cortex: they go to 2 like the basal
        // ganglia, in OUT.deep, instead of CSF.
        let mut deep = vec![false; d.len()];
        if let Some(t) = args.iter().position(|a| a == "--deep") {
            let seeds: Vec<usize> = args[t + 1..].iter().map_while(|a| a.parse::<usize>().ok()).collect::<Vec<_>>().chunks(3).map(|c| g.idx(c[0], c[1], c[2])).collect();
            for s0 in seeds {
                if !far[s0] {
                    println!("  --deep {:?} is not in a far cluster", g.xyz(s0));
                    continue;
                }
                let mut st = vec![s0];
                deep[s0] = true;
                while let Some(i) = st.pop() {
                    for o in (0..27).filter(|&s| s != 13).map(|s| ((s % 3) as i64 - 1, (s / 3 % 3) as i64 - 1, (s / 9) as i64 - 1)) {
                        if let Some(j) = g.nb(i, o).filter(|&j| far[j] && !deep[j]) {
                            deep[j] = true;
                            st.push(j);
                        }
                    }
                }
            }
            for i in 0..d.len() {
                if deep[i] {
                    far[i] = false;
                }
            }
            println!("  deep (→ 2): {} voxels", deep.iter().filter(|&&b| b).count());
            write_paint(&g, &deep, &rim.affine, 2, &format!("{}.deep", args[k + 1]));
        }
        let cl = clusters(&g, &far);
        let n = far.iter().filter(|&&b| b).count();
        let shown: Vec<String> = cl.iter().take(10).map(|(n, p)| format!("{n}@{} {} {}", p[0], p[1], p[2])).collect();
        println!("  GM farther than {mm} mm from WM along GM: {n} voxels in {} clusters: {}", cl.len(), shown.join(", "));
        write_paint(&g, &far, &rim.affine, 1, &args[k + 1]);
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--ridge") {
        // Anatomy by shape. Vessels are bright tubes and dura / sinuses
        // bright sheets, each with dark CSF on both sides: the Hessian of
        // the smoothed image has one (sheet) or two (tube) strongly
        // negative eigenvalues there. Cortex is not a ridge (dark CSF on
        // one side, bright WM on the other). So GM-bright voxels on the
        // pial side split into ridges (vessel, dura: CSF is right) and
        // flat (missed cortex). Writes OUT (GM on a ridge, not touching
        // WM → 1) and OUT.gm (flat GM-bright CSF touching GM → 3).
        let mut f = img.to_vec();
        let sg = args.iter().position(|a| a == "--sigma").and_then(|i| args.get(i + 1)).map_or(0.7, |s| s.parse().unwrap());
        smooth(&mut f, g.n, [sg / sp[0] as f32, sg / sp[1] as f32, sg / sp[2] as f32]);
        let lam = |i: usize| -> Option<[f32; 3]> { hessian_eig(&g, &f, i) };
        let mut sample: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3).map(|i| img[i]).collect();
        let m = kmeans3(&mut sample);
        let cut_cg = 0.5 * (m[0] + m[1]);
        let near = |i: usize, l: u16| N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] == l));
        // ridge strength threshold: the 95th percentile over interior GM
        let mut gmr: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 3 && N6.iter().all(|&o| g.nb(i, o).is_some_and(|j| d[j] == 3))).step_by(7).filter_map(|i| lam(i).map(|l| -l[2])).collect();
        gmr.sort_by(|a, b| a.total_cmp(b));
        let t = gmr[gmr.len() * 95 / 100];
        let ridge = |i: usize| lam(i).is_some_and(|l| -l[2] > t);
        let tube = |i: usize| lam(i).is_some_and(|l| -l[2] > t && -l[1] > 0.5 * -l[2]);
        let csf_bright: Vec<usize> = (0..d.len()).filter(|&i| d[i] == 1 && near(i, 3) && img[i] >= cut_cg).collect();
        let (mut cr, mut ct) = (0, 0);
        let mut flat = vec![false; d.len()];
        for &i in &csf_bright {
            if ridge(i) {
                cr += 1;
                if tube(i) {
                    ct += 1;
                }
            } else {
                flat[i] = true;
            }
        }
        // Brighter than halfway to the local WM: no cortex is that bright,
        // a thin gyral crown (also a ridge between two CSF) is not.
        let gw = local_gw(&g, d, img, (m[1], m[2]));
        let gm_ridge: Vec<bool> = (0..d.len()).map(|i| d[i] == 3 && near(i, 1) && !near(i, 2) && img[i] >= gw(i).0 && ridge(i)).collect();
        let n = |v: &[bool]| v.iter().filter(|&&b| b).count();
        println!("  ridge threshold −λ3 > {t:.0} (95th percentile in GM)");
        println!("  CSF next to GM, GM-bright: {}; on a ridge {} ({} tubes: vessels; the rest sheets: dura, sinus); flat {}", csf_bright.len(), cr, ct, n(&flat));
        println!("  GM on the pial side on a bright ridge, not touching WM: {}", n(&gm_ridge));
        let cl = clusters(&g, &flat);
        let shown: Vec<String> = cl.iter().take(6).map(|(n, p)| format!("{n}@{} {} {}", p[0], p[1], p[2])).collect();
        println!("  flat GM-bright CSF clusters: {}", shown.join(", "));
        let cl = clusters(&g, &gm_ridge);
        let shown: Vec<String> = cl.iter().take(6).map(|(n, p)| format!("{n}@{} {} {}", p[0], p[1], p[2])).collect();
        println!("  GM-on-ridge clusters: {}", shown.join(", "));
        write_paint(&g, &gm_ridge, &rim.affine, 1, &args[k + 1]);
        write_paint(&g, &flat, &rim.affine, 3, &format!("{}.gm", args[k + 1]));
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--flood") {
        // `--flood OUT TO I J K [--wall I0 I1 J0 J1 K0 K1]`: the tissue (2
        // and 3) joined to the seed, not entering the wall box → TO. For a
        // part joined to the rest only through a known place (the
        // cerebellum through the brainstem: wall = the brainstem).
        let v: Vec<usize> = (2..6).map(|o| args[k + o].parse().unwrap()).collect();
        let wall: Option<Vec<usize>> = args.iter().position(|a| a == "--wall").map(|w| (1..7).map(|o| args[w + o].parse().unwrap()).collect());
        let in_wall = |i: usize| {
            let p = g.xyz(i);
            wall.as_ref().is_some_and(|w| p[0] >= w[0] && p[0] <= w[1] && p[1] >= w[2] && p[1] <= w[3] && p[2] >= w[4] && p[2] <= w[5])
        };
        // `--core R`: flood only tissue more than R voxels from CSF (thin
        // contacts across a membrane break), then grow back R voxels.
        let r: u8 = args.iter().position(|a| a == "--core").map_or(0, |c| args[c + 1].parse().unwrap());
        let td = bfs_dist(&g, |i| d[i] < 2, r + 1);
        let s0 = g.idx(v[1], v[2], v[3]);
        let mut seen = vec![false; d.len()];
        let mut q = vec![s0];
        seen[s0] = true;
        while let Some(i) = q.pop() {
            for &o in &N6 {
                if let Some(j) = g.nb(i, o).filter(|&j| !seen[j] && (d[j] == 2 || d[j] == 3) && td[j] > r && !in_wall(j)) {
                    seen[j] = true;
                    q.push(j);
                }
            }
        }
        if r > 0 {
            let back = bfs_dist(&g, |i| seen[i], r);
            for i in 0..d.len() {
                if back[i] <= r && (d[i] == 2 || d[i] == 3) && !in_wall(i) {
                    seen[i] = true;
                }
            }
        }
        let mut out = rim.clone();
        let mut c = 0usize;
        for i in 0..d.len() {
            if seen[i] && d[i] >= 2 {
                out.data[i] = v[0] as u16;
                c += 1;
            }
        }
        println!("  flood → {}: {c} voxels, {:.0} mL", v[0], c as f64 * sp[0] * sp[1] * sp[2] / 1000.0);
        vb_core::nifti::write_volume(&args[k + 1], &out).expect("write rim");
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--box") {
        // `--box OUT FROM TO I0 I1 J0 J1 K0 K1`: what a lasso does by hand,
        // on the file: inside the voxel box, label FROM → TO. For regions an
        // expert places by eye and anatomy (brainstem, a dropout region).
        let a: Vec<usize> = (2..10).map(|o| args[k + o].parse().unwrap()).collect();
        let (from, to) = (a[0] as u16, a[1] as u16);
        let mut out = rim.clone();
        let mut c = 0;
        for z in a[6]..=a[7].min(g.n[2] - 1) {
            for y in a[4]..=a[5].min(g.n[1] - 1) {
                for x in a[2]..=a[3].min(g.n[0] - 1) {
                    let i = g.idx(x, y, z);
                    if out.data[i] == from {
                        out.data[i] = to;
                        c += 1;
                    }
                }
            }
        }
        println!("  {from} → {to}: {c} voxels");
        vb_core::nifti::write_volume(&args[k + 1], &out).expect("write rim");
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--tube") {
        // `--tube OUT FROM TO R I J K I J K … [--min V]`: a box for a curved
        // structure (hippocampus, amygdala): within R voxels of the polyline
        // through the points read off the slices, label FROM → TO; with
        // `--min V`, only voxels brighter than V (a dark band inside the
        // structure, not the CSF beside it).
        let (from, to): (u16, u16) = (args[k + 2].parse().unwrap(), args[k + 3].parse().unwrap());
        let r: f32 = args[k + 4].parse().unwrap();
        let nums: Vec<f32> = args[k + 5..].iter().take_while(|a| !a.starts_with("--")).map(|a| a.parse().unwrap()).collect();
        assert!(nums.len() >= 6 && nums.len().is_multiple_of(3), "--tube needs two or more points I J K");
        let pts: Vec<[f32; 3]> = nums.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        let min = args.iter().position(|a| a == "--min").map_or(f32::MIN, |t| args[t + 1].parse().unwrap());
        let near = |p: [f32; 3]| {
            pts.windows(2).any(|s| {
                let (a, b) = (s[0], s[1]);
                let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
                let l2 = ab.iter().map(|v| v * v).sum::<f32>().max(1e-6);
                let t = ((0..3).map(|q| ab[q] * ap[q]).sum::<f32>() / l2).clamp(0.0, 1.0);
                (0..3).map(|q| (ap[q] - t * ab[q]).powi(2)).sum::<f32>() <= r * r
            })
        };
        let mut out = rim.clone();
        let mut c = 0;
        for i in 0..d.len() {
            if d[i] == from && img[i] > min {
                let p = g.xyz(i);
                if near([p[0] as f32, p[1] as f32, p[2] as f32]) {
                    out.data[i] = to;
                    c += 1;
                }
            }
        }
        println!("  {from} → {to}: {c} voxels");
        vb_core::nifti::write_volume(&args[k + 1], &out).expect("write rim");
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--compare") {
        // `--compare MASK… `: hand-drawn region masks on the same grid
        // (CEREBRUM-7T: 1 GM, 3 WM). For each, what the rim says on the
        // mask's GM and WM voxels, and the Dice of GM, of WM and of GM+WM
        // inside the mask's bounding box. Their GM fills the sulci (sulcal
        // CSF is GM there), so GM+WM and WM are the fair ones.
        for path in args[k + 1..].iter().take_while(|a| !a.starts_with("--")) {
            let m = vb_core::nifti::read_labels(path).expect("read mask").data;
            assert_eq!(m.len(), d.len(), "mask must share the grid");
            let mut c = [[0usize; 4]; 4];
            let (mut lo, mut hi) = ([usize::MAX; 3], [0usize; 3]);
            for i in 0..d.len() {
                if m[i] == 1 || m[i] == 3 {
                    c[m[i] as usize][d[i].min(3) as usize] += 1;
                    let p = g.xyz(i);
                    for a in 0..3 {
                        lo[a] = lo[a].min(p[a]);
                        hi[a] = hi[a].max(p[a]);
                    }
                }
            }
            let dice = |mine: &dyn Fn(u16) -> bool, theirs: &dyn Fn(u16) -> bool| {
                let (mut both, mut a, mut b) = (0usize, 0usize, 0usize);
                for z in lo[2]..=hi[2] {
                    for y in lo[1]..=hi[1] {
                        for x in lo[0]..=hi[0] {
                            let i = g.idx(x, y, z);
                            let (p, q) = (mine(d[i]), theirs(m[i]));
                            both += (p && q) as usize;
                            a += p as usize;
                            b += q as usize;
                        }
                    }
                }
                200.0 * both as f64 / (a + b).max(1) as f64
            };
            let pc = |r: [usize; 4], j: usize| 100.0 * r[j] as f64 / r.iter().sum::<usize>().max(1) as f64;
            let name = path.rsplit('/').next().unwrap_or(path);
            println!(
                "  {name}: their GM → ours CSF {:.1}% GM {:.1}% WM {:.1}%; their WM → ours CSF {:.1}% GM {:.1}% WM {:.1}%; Dice in box GM {:.1} WM {:.1} GM+WM {:.1}",
                pc(c[1], 1), pc(c[1], 3), pc(c[1], 2), pc(c[3], 1), pc(c[3], 3), pc(c[3], 2),
                dice(&|l| l == 3, &|l| l == 1), dice(&|l| l == 2, &|l| l == 3), dice(&|l| l == 2 || l == 3, &|l| l == 1 || l == 3)
            );
        }
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--init") {
        // `--init OUT --inv2 INV2`: a starting rim from the image alone (RIM
        // only gives the grid; the T1 itself will do). INV2 above its noise
        // is the head; three UNI classes in it give the CSF/GM and GM/WM
        // cuts. WM is the largest bright piece after an opening of 2 voxels
        // (it lets go of scalp fat); GM is tissue reached from WM through
        // tissue within 4.5 mm; the ventricles (large CSF that survives an
        // erosion of 2 voxels and does not reach the volume's edge) → 2, and
        // GM farther than 6 mm from the outer CSF (thalamus, basal ganglia)
        // → 2. Cerebellum and brainstem are left for the person to cut.
        //
        // Without `--inv2` (only UNI published): the head is where UNI is
        // smooth. The background is zero or MP2RAGE noise, which jumps by a
        // third of the range from voxel to voxel; tissue does not. The brain
        // is then what lies within 15 mm of the WM core.
        let n = d.len();
        let vox = |mm: f64| (mm / sp[0]).round() as u8;
        let inv2: Option<Vec<f32>> = args.iter().position(|a| a == "--inv2").map(|i| {
            let v = vb_core::nifti::read_volume(&args[i + 1]).expect("read INV2").data;
            assert_eq!(v.len(), d.len(), "INV2 must share the grid");
            v
        });
        let (head, head_cut): (Vec<bool>, f32) = match &inv2 {
            Some(inv2) => {
                let mut s2: Vec<f32> = inv2.iter().step_by(7).copied().collect();
                let m2 = kmeans3(&mut s2);
                let cut = (m2[0] + m2[1]) / 2.0;
                (inv2.iter().map(|&v| v > cut).collect(), cut)
            }
            None => {
                // the jumps of the image as read, before any `--smooth`
                let raw = vb_core::nifti::read_volume(t1_path).expect("read T1").data;
                let img = &raw[..];
                // Noise has no spatial correlation: its step to the next
                // voxel is as large as its step two voxels on. Tissue,
                // edges included, changes less over one voxel than over
                // two. The ratio of the two, averaged 2 voxels wide, is ~1
                // in noise and well below in the head.
                let mut d1 = vec![0f32; n];
                let mut d2 = vec![0f32; n];
                for i in 0..n {
                    for &o in &[(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
                        if let (Some(j), Some(k2)) = (g.nb(i, o), g.nb(i, (2 * o.0, 2 * o.1, 2 * o.2))) {
                            d1[i] += (img[j] - img[i]).abs();
                            d2[i] += (img[k2] - img[i]).abs();
                        }
                    }
                }
                smooth(&mut d1, g.n, [2.0, 2.0, 2.0]);
                smooth(&mut d2, g.n, [2.0, 2.0, 2.0]);
                let jump: Vec<f32> = (0..n).map(|i| if d2[i] > 0.0 { d1[i] / d2[i] } else { 1.0 }).collect();
                let cut = std::env::var("RIMQC_JUMP").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.85);
                let mut js: Vec<f32> = (0..n).step_by(5).filter(|&i| img[i] > 0.0).map(|i| jump[i]).collect();
                js.sort_by(|a, b| a.total_cmp(b));
                let pq = |q: usize| js[(js.len() - 1) * q / 100];
                println!("  step ratio: p5 {:.2} p25 {:.2} p50 {:.2} p75 {:.2} p95 {:.2}", pq(5), pq(25), pq(50), pq(75), pq(95));
                (( 0..n).map(|i| img[i] > 0.0 && jump[i] < cut).collect(), cut)
            }
        };
        let mut s: Vec<f32> = (0..n).filter(|&i| head[i]).step_by(3).map(|i| img[i]).collect();
        let m = kmeans3(&mut s);
        let (t_cg, t_gw) = ((m[0] + m[1]) / 2.0, (m[1] + m[2]) / 2.0);
        let largest = |mark: &[bool]| -> Vec<bool> {
            let mut comp = vec![u32::MAX; n];
            let mut sizes = Vec::new();
            for s in 0..n {
                if !mark[s] || comp[s] != u32::MAX {
                    continue;
                }
                let id = sizes.len() as u32;
                let mut q = vec![s];
                comp[s] = id;
                let mut k = 0;
                while k < q.len() {
                    let i = q[k];
                    k += 1;
                    for &o in &N6 {
                        if let Some(j) = g.nb(i, o).filter(|&j| mark[j] && comp[j] == u32::MAX) {
                            comp[j] = id;
                            q.push(j);
                        }
                    }
                }
                sizes.push(q);
            }
            let mut out = vec![false; n];
            if std::env::var("RIMQC_DEBUG").is_ok() {
                let mut by: Vec<&Vec<usize>> = sizes.iter().collect();
                by.sort_by_key(|q| std::cmp::Reverse(q.len()));
                for q in by.iter().take(8) {
                    println!("    piece {} at {:?}", q.len(), g.xyz(q[q.len() / 2]));
                }
            }
            if let Some(big) = sizes.iter().max_by_key(|q| q.len()) {
                big.iter().for_each(|&i| out[i] = true);
            }
            out
        };
        // `--flat MM`: B1 dims whole regions (the top of the head, the
        // temporal lobes) below any global cut. Divide UNI by its slow WM
        // level first: the WM above the cut, averaged MM wide (normalized
        // convolution, so it reaches where no WM is found yet), twice.
        let mut u: Vec<f32> = img.to_vec();
        let (mut m, mut t_cg, mut t_gw) = (m, t_cg, t_gw);
        if let Some(fl) = args.iter().position(|a| a == "--flat").map(|t| args[t + 1].parse::<f32>().unwrap()) {
            let level = m[2];
            let sg = [fl / sp[0] as f32, fl / sp[1] as f32, fl / sp[2] as f32];
            for _ in 0..2 {
                let mut num: Vec<f32> = (0..n).map(|i| if head[i] && u[i] > t_gw { img[i] } else { 0.0 }).collect();
                let mut den: Vec<f32> = (0..n).map(|i| if head[i] && u[i] > t_gw { 1.0 } else { 0.0 }).collect();
                smooth(&mut num, g.n, sg);
                smooth(&mut den, g.n, sg);
                for i in 0..n {
                    if den[i] > 1e-3 && num[i] > 0.0 {
                        u[i] = img[i] * level * den[i] / num[i];
                    }
                }
                let mut s: Vec<f32> = (0..n).filter(|&i| head[i]).step_by(3).map(|i| u[i]).collect();
                m = kmeans3(&mut s);
                (t_cg, t_gw) = ((m[0] + m[1]) / 2.0, (m[1] + m[2]) / 2.0);
            }
            println!("  flattened ({fl} mm): UNI CSF {:.0} GM {:.0} WM {:.0}", m[0], m[1], m[2]);
        }
        let img = &u[..];
        let wm0: Vec<bool> = (0..n).map(|i| head[i] && img[i] > t_gw).collect();
        let r = vox(1.3);
        let out_d = bfs_dist(&g, |i| !wm0[i], r);
        let eroded: Vec<bool> = (0..n).map(|i| out_d[i] > r).collect();
        let core = largest(&eroded);
        let back = bfs_dist(&g, |i| core[i], r);
        let mut wm: Vec<bool> = (0..n).map(|i| wm0[i] && back[i] <= r).collect();
        // The brain apart from the scalp: in INV2 the skull is dark, so an
        // opening of 3 mm of the head leaves the brain (with its CSF) as the
        // largest piece. Without INV2, what lies within 15 mm of the WM.
        let brain: Vec<bool> = if inv2.is_some() {
            let rb = vox(3.0);
            let hd = bfs_dist(&g, |i| !head[i], rb);
            let core_h: Vec<bool> = (0..n).map(|i| hd[i] > rb).collect();
            let brain_core = largest(&core_h);
            let bd = bfs_dist(&g, |i| brain_core[i], rb);
            (0..n).map(|i| head[i] && bd[i] <= rb).collect()
        } else {
            // In UNI the skull and CSF are dark: an opening of 2.5 mm of the
            // tissue (above the CSF/GM cut) lets go of the scalp; the
            // largest piece, dilated back and 2 mm more for the CSF, is the
            // brain,
            let rb = vox(2.5);
            let td = bfs_dist(&g, |i| !(head[i] && img[i] > t_cg), rb);
            let tcore: Vec<bool> = (0..n).map(|i| td[i] > rb).collect();
            let big = largest(&tcore);
            let r2 = rb + vox(2.0);
            let bd = bfs_dist(&g, |i| big[i], r2);
            // and within 15 mm of the WM core (bone marrow and scalp can
            // stay joined to the cortex at high field)
            let r3 = vox(15.0);
            let wd = bfs_dist(&g, |i| wm[i], r3);
            (0..n).map(|i| head[i] && bd[i] <= r2 && wd[i] <= r3).collect()
        };
        // Hysteresis: B1 dims whole lobes (temporal at 7T) below the global
        // cut; grow the WM through voxels above a lower cut, 30% of the way
        // from GM to WM, joined to it (the skull keeps the scalp out).
        let low = m[1] + 0.3 * (m[2] - m[1]);
        let mut q: Vec<usize> = (0..n).filter(|&i| wm[i]).collect();
        let before = q.len();
        while let Some(i) = q.pop() {
            for &o in &N6 {
                if let Some(j) = g.nb(i, o).filter(|&j| !wm[j] && brain[j] && img[j] > low) {
                    wm[j] = true;
                    q.push(j);
                }
            }
        }
        let grown = wm.iter().filter(|&&b| b).count() - before;
        println!("  WM grown below the cut ({low:.0}): {grown} voxels");
        // GM: tissue reached from WM through tissue.
        let cap = vox(4.5);
        let mut dist = vec![u8::MAX; n];
        let mut q: std::collections::VecDeque<usize> = (0..n).filter(|&i| wm[i]).collect();
        q.iter().for_each(|&i| dist[i] = 0);
        while let Some(i) = q.pop_front() {
            if dist[i] >= cap {
                continue;
            }
            for &o in &N6 {
                if let Some(j) = g.nb(i, o).filter(|&j| dist[j] == u8::MAX && (if inv2.is_some() { head[j] } else { brain[j] }) && img[j] > t_cg) {
                    dist[j] = dist[i] + 1;
                    q.push_back(j);
                }
            }
        }
        let mut lab: Vec<u16> = (0..n).map(|i| if wm[i] { 2 } else if dist[i] != u8::MAX { 3 } else { 1 }).collect();
        // Deep grey matter (caudate, putamen, thalamus) is thick and deep;
        // cortex is at most ~4.5 mm thick. GM more than 3 mm from any
        // non-GM and more than 15 mm inside the brain's closed outline (a
        // closing of 12 voxels) is the core of a nucleus: it and the GM
        // within 5 mm of it along GM → 2. Seeds stay > 5 mm off the midline
        // (left–right is the voxel axis that points most along scanner x).
        let h = 12u8;
        let brain = bfs_dist(&g, |i| lab[i] != 1, h);
        let shut = bfs_dist(&g, |i| brain[i] > h, h);
        let inside = bfs_dist(&g, |i| shut[i] <= h, vox(15.0));
        let thick = bfs_dist(&g, |i| lab[i] != 3, vox(3.0));
        // Nuclei come in pairs off the midline; GM thick on the midline is
        // the two hemispheres' medial cortex touching (cingulate, medial
        // frontal), not a nucleus.
        let a = &rim.affine.0;
        let lr = (0..3).max_by(|&p, &q| a[0][p].abs().total_cmp(&a[0][q].abs())).unwrap_or(0);
        let (mut sx, mut nb) = (0.0f64, 0.0f64);
        for (i, &l) in lab.iter().enumerate() {
            if l != 1 {
                sx += g.xyz(i)[lr] as f64;
                nb += 1.0;
            }
        }
        let mid = sx / nb.max(1.0);
        let off_mid = |i: usize| (g.xyz(i)[lr] as f64 - mid).abs() * sp[lr] > 5.0;
        let seed: Vec<bool> = (0..n).map(|i| lab[i] == 3 && thick[i] >= vox(3.0) && inside[i] >= vox(15.0) && off_mid(i)).collect();
        let r = vox(5.0);
        let mut dist = vec![u8::MAX; n];
        let mut q: std::collections::VecDeque<usize> = (0..n).filter(|&i| seed[i]).collect();
        q.iter().for_each(|&i| dist[i] = 0);
        while let Some(i) = q.pop_front() {
            for &o in &N6 {
                if let Some(j) = g.nb(i, o).filter(|&j| dist[j] == u8::MAX && lab[j] == 3 && dist[i] < r) {
                    dist[j] = dist[i] + 1;
                    q.push_back(j);
                }
            }
        }
        let mut nd = 0;
        for i in 0..n {
            if dist[i] != u8::MAX {
                lab[i] = 2;
                nd += 1;
            }
        }
        let ml = |l: u16| lab.iter().filter(|&&v| v == l).count() as f64 * sp[0] * sp[1] * sp[2] / 1000.0;
        println!("  head cut {head_cut:.0} ({}); left–right axis {lr}; UNI CSF {:.0} GM {:.0} WM {:.0}; deep GM {nd} voxels", if inv2.is_some() { "INV2" } else { "UNI step ratio" }, m[0], m[1], m[2]);
        println!("  WM {:.0} mL, GM {:.0} mL", ml(2), ml(3));
        let mut out = rim.clone();
        out.data = lab;
        vb_core::nifti::write_volume(&args[k + 1], &out).expect("write rim");
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--mrf") {
        // Not a person's method: every boundary voxel at once, from two
        // contrasts, keeping the topology. `--mrf OUT.nii.gz --inv2 INV2
        // [--beta B] [--iters N]` writes the new rim itself.
        let opt = |name: &str, def: f32| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map_or(def, |s| s.parse().unwrap());
        let inv2_path = args.iter().position(|a| a == "--inv2").map(|i| &args[i + 1]).expect("--mrf needs --inv2 INV2");
        let mut f2 = vb_core::nifti::read_volume(inv2_path).expect("read INV2").data;
        assert_eq!(f2.len(), d.len(), "INV2 must share the grid");
        let mut f1 = img.to_vec();
        let s = opt("--sigma", 0.5);
        let sv = [s / sp[0] as f32, s / sp[1] as f32, s / sp[2] as f32];
        smooth(&mut f1, g.n, sv);
        for v in f2.iter_mut() {
            *v = (v.max(0.0) + 1.0).ln();
        }
        smooth(&mut f2, g.n, sv);
        // INV2 fades smoothly with the receive and B1 fields, steeply at
        // the bottom of the brain, faster than the 48³ class windows follow:
        // WM there looks like GM. Take out the fade first: the level of
        // INV2 in deep WM (6-neighbour WM all round), averaged with a
        // Gaussian of `--bias` mm (normalized convolution), is subtracted
        // in log. Off by default (`--bias 10` to try): on ds003642 sub-045
        // it changed nothing, the 48³ windows already follow the fade.
        let bias_mm = opt("--bias", 0.0);
        if bias_mm > 0.0 {
            let deep: Vec<f32> = (0..d.len()).map(|i| (d[i] == 2 && N6.iter().all(|&o| g.nb(i, o).is_some_and(|j| d[j] == 2))) as u8 as f32).collect();
            let mut num: Vec<f32> = (0..d.len()).map(|i| f2[i] * deep[i]).collect();
            let mut den = deep.clone();
            let bv = [bias_mm / sp[0] as f32, bias_mm / sp[1] as f32, bias_mm / sp[2] as f32];
            smooth(&mut num, g.n, bv);
            smooth(&mut den, g.n, bv);
            let mut fallback = 0.0f64;
            let mut c = 0.0f64;
            for i in 0..d.len() {
                if deep[i] > 0.0 {
                    fallback += f2[i] as f64;
                    c += 1.0;
                }
            }
            let fallback = (fallback / c.max(1.0)) as f32;
            for i in 0..d.len() {
                let level = if den[i] > 1e-3 { num[i] / den[i] } else { fallback };
                f2[i] -= level;
            }
        }
        if args.iter().any(|a| a == "--uni-only") {
            f2.iter_mut().for_each(|v| *v = 0.0);
            f2[0] = 1.0; // a non-zero spread so the z-score below is defined
        }
        // Both features in z units over the brain, so neither dominates.
        for f in [&mut f1, &mut f2] {
            let v: Vec<f64> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3).map(|i| f[i] as f64).collect();
            let m = v.iter().sum::<f64>() / v.len() as f64;
            let sd = (v.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / v.len() as f64).sqrt();
            for x in f.iter_mut() {
                *x = ((*x as f64 - m) / sd) as f32;
            }
        }
        // UNI veto: UNI is the contrast the border is read on; INV2 only
        // settles voxels UNI leaves open. A voxel clearly on one side of the
        // local UNI GM/WM cut (past `--veto` of the gap, default 0.1) is not
        // moved to the other class (`--veto -1` turns it off). Without it,
        // at the bottom of the brain INV2 pulled voxels UNI puts two thirds
        // of the way to WM into GM and thinned the thin WM cores.
        let veto_at = opt("--veto", 0.1);
        let side: Vec<i8> = if veto_at >= 0.0 {
            let mut sample: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3).map(|i| img[i]).collect();
            let m = kmeans3(&mut sample);
            let cut = local_gw(&g, d, img, (m[1], m[2]));
            (0..d.len())
                .map(|i| {
                    if d[i] != 2 && d[i] != 3 {
                        return 0;
                    }
                    let (c, gap) = cut(i);
                    if img[i] > c + veto_at * gap {
                        1
                    } else if img[i] < c - veto_at * gap {
                        -1
                    } else {
                        0
                    }
                })
                .collect()
        } else {
            vec![0; d.len()]
        };
        let lab = mrf(&g, d, (&f1, &f2), opt("--beta", 1.0), opt("--iters", 10.0) as usize, args.iter().any(|a| a == "--only-gw"), &side);
        let mut out = rim.clone();
        out.data = lab;
        vb_core::nifti::write_volume(&args[k + 1], &out).expect("write rim");
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--topo") {
        // Handles: grow the tissue from its brightest deep voxel, brightest
        // first, adding a voxel only when that keeps the topology of a
        // ball. What is never added closes a loop at its darkest point: the
        // cut an expert makes. `--topo OUT 2`: WM, cuts become GM.
        // `--topo OUT 23`: GM+WM (WM first), cuts become CSF.
        let both = args.get(k + 2).is_some_and(|a| a == "23");
        let mask: Vec<bool> = (0..d.len()).map(|i| d[i] == 2 || (both && d[i] == 3)).collect();
        let prio: Vec<f32> = (0..d.len()).map(|i| img[i].max(0.0) + if both && d[i] == 2 { 1e6 } else { 0.0 }).collect();
        let before = euler(&g, &|i| mask[i]);
        if args.iter().any(|a| a == "--fill") {
            // The other way to close a handle: fill the hole. Grow the
            // outside (darkest first); the CSF it cannot reach in small
            // clusters that are all GM-bright gets filled with GM.
            let mut sample: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3).map(|i| img[i]).collect();
            let m = kmeans3(&mut sample);
            let cut_cg = 0.5 * (m[0] + m[1]);
            let out: Vec<bool> = mask.iter().map(|&b| !b).collect();
            let dark: Vec<f32> = (0..d.len()).map(|i| (1e5 - img[i]).max(0.0)).collect();
            let mut fill = topo_cut(&g, &out, &dark, true);
            keep_clusters(&g, &mut fill, |m| m.len() <= 8 && m.iter().all(|&i| img[i] >= cut_cg && N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| mask[j]))));
            let after = euler(&g, &|i| mask[i] || fill[i]);
            println!("  fill: Euler {before} -> {after} with {} voxels", fill.iter().filter(|&&b| b).count());
            write_paint(&g, &fill, &rim.affine, if both { 3 } else { 2 }, &args[k + 1]);
            return;
        }
        let mut cut = topo_cut(&g, &mask, &prio, false);
        // Only handles of the cortex matter to layering: cuts touching GM
        // (or, for GM+WM, touching CSF) and small. Large cut sheets are deep
        // structures drawn as boxes (brainstem, basal ganglia), left alone.
        let outer = if both { 1 } else { 3 };
        let gm_med = local_median(&g, d, img, 3);
        let (big, inner) = (std::cell::Cell::new((0, 0)), std::cell::Cell::new((0, 0)));
        let mut biggest: Vec<(usize, [usize; 3])> = Vec::new();
        keep_clusters(&g, &mut cut, |m| {
            let touches = m.iter().any(|&i| N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] == outer)));
            let add = |c: &std::cell::Cell<(usize, usize)>| c.set((c.get().0 + 1, c.get().1 + m.len()));
            // and dark: on average darker than the GM around it.
            let dark = m.iter().map(|&i| img[i] - gm_med(i)).sum::<f32>() < 0.0;
            let sheet = both && dark && m.iter().filter(|&&i| d[i] == 3).count() * 10 >= m.len() * 9;
            if !touches {
                add(&inner);
            } else if m.len() > 200 && !sheet {
                add(&big);
            }
            if m.len() > 200 {
                biggest.push((m.len(), g.xyz(m[0])));
            }
            // A long sheet of GM, darker than the GM around it, is two
            // banks or two hemispheres touching (the occipital poles at the
            // midline): cut whatever its size.
            touches && (m.len() <= 200 || sheet)
        });
        biggest.sort_by_key(|c| std::cmp::Reverse(c.0));
        println!("  left alone: {:?} (clusters, voxels) larger than 200, {:?} touching no {}; largest {:?}", big.get(), inner.get(), if both { "CSF" } else { "GM" }, &biggest[..biggest.len().min(5)]);
        let after = euler(&g, &|i| mask[i] && !cut[i]);
        let cl = clusters(&g, &cut);
        let shown: Vec<String> = cl.iter().take(8).map(|(n, p)| format!("{n}@{} {} {}", p[0], p[1], p[2])).collect();
        println!("  Euler {before} -> {after}; cut {} voxels in {} clusters: {}", cut.iter().filter(|&&b| b).count(), cl.len(), shown.join(", "));
        write_paint(&g, &cut, &rim.affine, if both { 1 } else { 3 }, &args[k + 1]);
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--fused") {
        let (paint, pairs) = fused(&g, d, img, sp);
        let n = paint.iter().filter(|&&b| b).count();
        println!("  GM-GM contacts between different gyri: {pairs}; dark side to paint CSF: {n} voxels");
        let cl = clusters(&g, &paint);
        let shown: Vec<String> = cl.iter().take(8).map(|(n, p)| format!("{n}@{} {} {}", p[0], p[1], p[2])).collect();
        println!("  {} clusters: {}", cl.len(), shown.join(", "));
        write_paint(&g, &paint, &rim.affine, 1, &args[k + 1]);
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--pial") {
        // The GM/CSF border, the counterpart of `--wm`: GM touching CSF (and
        // not WM) clearly darker than halfway from CSF to the local GM →
        // CSF. A start not drawn on this image can spill cortex into the
        // sulci. Darkest first, each only if it is a simple
        // point of GM+WM at the time, so no handle or hole is made.
        // CSF level from k-means over tissue plus the CSF beside GM (as the
        // report's), not over tissue alone, where the darkest class is GM.
        let by_gm = |i: usize| (-2..=2).any(|z| (-2..=2).any(|y| (-2..=2).any(|x| g.nb(i, (x, y, z)).is_some_and(|j| d[j] == 3))));
        let mut sample: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3 || (d[i] == 1 && by_gm(i))).map(|i| img[i]).collect();
        let m = kmeans3(&mut sample);
        let gm_med = local_median(&g, d, img, 3);
        let near = |i: usize, l: u16| N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] == l));
        let mut cand: Vec<usize> = (0..d.len())
            .filter(|&i| d[i] == 3 && near(i, 1) && !near(i, 2) && {
                let gm = gm_med(i).max(m[0] + 1.0);
                img[i] < m[0] + 0.25 * (gm - m[0])
            })
            .collect();
        cand.sort_by(|&a, &b| img[a].total_cmp(&img[b]));
        let mut tis: Vec<bool> = d.iter().map(|&l| l == 2 || l == 3).collect();
        let mut out = vec![false; d.len()];
        for &i in &cand {
            tis[i] = false;
            if simple(&g, &tis, i, false) && simple(&g, &tis, i, true) {
                out[i] = true;
            } else {
                tis[i] = true;
            }
        }
        let n = out.iter().filter(|&&b| b).count();
        println!("  GM → CSF {n} voxels of {} candidates (CSF level {:.0}, GM median {:.0})", cand.len(), m[0], gm_med(d.len() / 2));
        write_paint(&g, &out, &rim.affine, 1, &args[k + 1]);
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--wm") {
        // GM/WM boundary to the image: one voxel per pass, local cut.
        let mut sample: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3).map(|i| img[i]).collect();
        let m = kmeans3(&mut sample);
        let cut = local_gw(&g, d, img, (m[1], m[2]));
        let near = |i: usize, l: u16| N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] == l));
        // `--at F` (default 0.25): grow GM brighter than the local cut by F
        // of the gap.
        let at: f32 = args.iter().position(|a| a == "--at").map_or(0.25, |t| args[t + 1].parse().unwrap());
        let grow: Vec<bool> = (0..d.len()).map(|i| d[i] == 3 && near(i, 2) && { let (c, gap) = cut(i); img[i] > c + at * gap }).collect();
        let shrink: Vec<bool> = (0..d.len()).map(|i| d[i] == 2 && near(i, 3) && { let (c, gap) = cut(i); img[i] < c - 0.25 * gap }).collect();
        // Large dark WM clusters are deep GM (thalamus, putamen) kept as 2
        // on purpose: only small ones are boundary errors.
        let keep_small = |mark: Vec<bool>, max: usize| -> (Vec<bool>, usize) {
            let mut out = vec![false; mark.len()];
            let mut seen = vec![false; mark.len()];
            let mut big = 0;
            for s in 0..mark.len() {
                if !mark[s] || seen[s] {
                    continue;
                }
                let mut members = vec![s];
                seen[s] = true;
                let mut k = 0;
                while k < members.len() {
                    let i = members[k];
                    k += 1;
                    for dz in -1..=1 {
                        for dy in -1..=1 {
                            for dx in -1..=1 {
                                if let Some(j) = g.nb(i, (dx, dy, dz))
                                    && mark[j]
                                    && !seen[j]
                                {
                                    seen[j] = true;
                                    members.push(j);
                                }
                            }
                        }
                    }
                }
                if members.len() <= max {
                    for i in members {
                        out[i] = true;
                    }
                } else {
                    big += 1;
                }
            }
            (out, big)
        };
        let (shrink, big) = keep_small(shrink, 200);
        let c = |v: &[bool]| v.iter().filter(|&&b| b).count();
        println!("  GM → WM {} voxels; WM → GM {} voxels ({big} large dark WM clusters left: deep GM)", c(&grow), c(&shrink));
        write_paint(&g, &grow, &rim.affine, 2, &args[k + 1]);
        let more = format!("{}.shrink", args[k + 1]);
        write_paint(&g, &shrink, &rim.affine, 3, &more);
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--spikes") {
        // A GM or WM voxel with at most one face neighbour of its own label
        // sticks out of its surface: give it the label most of its face
        // neighbours have (never 0).
        for target in 1..4u16 {
            let mark: Vec<bool> = (0..d.len())
                .map(|i| {
                    if !(d[i] == 2 || d[i] == 3) {
                        return false;
                    }
                    let mut n = [0usize; 4];
                    for o in N6 {
                        if let Some(j) = g.nb(i, o) {
                            n[(d[j] as usize).min(3)] += 1;
                        }
                    }
                    n[d[i] as usize] <= 1 && (1..4).max_by_key(|&l| n[l]) == Some(target as usize) && target != d[i]
                })
                .collect();
            println!("  spikes → {target}: {}", mark.iter().filter(|&&b| b).count());
            write_paint(&g, &mark, &rim.affine, target, &format!("{}.{target}", args[k + 1]));
        }
        return;
    }
    if let Some(k) = args.iter().position(|a| a == "--islands") {
        let only: Option<u16> = args.iter().position(|a| a == "--from").and_then(|i| args.get(i + 1)).map(|s| s.parse().unwrap());
        islands(&g, d, img, &rim.affine, &args[k + 1], only);
        return;
    }
    let vox_ml = sp[0] * sp[1] * sp[2] / 1000.0;
    let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;

    // ── tissue ──
    let mut count = [0usize; 4];
    let mut other = 0usize;
    for &v in d {
        if v < 4 { count[v as usize] += 1 } else { other += 1 }
    }
    let (gm_pieces, gm_big) = pieces(&g, d, 3);
    let (wm_pieces, wm_big) = pieces(&g, d, 2);
    let near = |i: usize, l: u16| N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] == l));
    let wm_csf: Vec<bool> = (0..d.len()).map(|i| d[i] == 2 && near(i, 1)).collect();
    let wm_surface = (0..d.len()).filter(|&i| d[i] == 2 && N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] != 2))).count();
    println!("── tissue");
    println!("  GM {:.0} mL, WM {:.0} mL, other labels {}", count[3] as f64 * vox_ml, count[2] as f64 * vox_ml, other);
    println!("  GM pieces {gm_pieces} (largest {:.2}%), WM pieces {wm_pieces} (largest {:.2}%)", gm_big * 100.0, wm_big * 100.0);
    let n_wm_csf = wm_csf.iter().filter(|&&b| b).count();
    println!("  WM touching CSF: {n_wm_csf} voxels ({:.2}% of the WM surface)", pct(n_wm_csf, wm_surface));

    // ── intensity classes ──
    // Inside the head: GM, WM, and CSF-labelled voxels within 2 of GM.
    let mut near_gm = vec![false; d.len()];
    for (i, &l) in d.iter().enumerate() {
        if l == 3 {
            for dz in -2..=2 {
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        if let Some(j) = g.nb(i, (dx, dy, dz)) {
                            near_gm[j] = true;
                        }
                    }
                }
            }
        }
    }
    let mut sample: Vec<f32> = (0..d.len()).filter(|&i| d[i] == 2 || d[i] == 3 || (d[i] == 1 && near_gm[i])).map(|i| img[i]).collect();
    let m = kmeans3(&mut sample);
    let (t_cg, t_gw) = ((m[0] + m[1]) / 2.0, (m[1] + m[2]) / 2.0);
    let (gap_cg, gap_gw) = (m[1] - m[0], m[2] - m[1]);
    println!("── boundaries on the image (k-means CSF {:.0}, GM {:.0}, WM {:.0}; cuts {:.0} / {:.0})", m[0], m[1], m[2], t_cg, t_gw);
    // GM/WM: B1 makes both brighter or darker in places, so the cut is
    // local: per 16³ block, the medians of GM and of inner WM (all six
    // neighbours WM) over the 48³ around it.
    let local = local_gw(&g, d, img, (m[1], m[2]));
    let lcut = |i: usize| local(i);
    // clearly-wrong boundary voxels (past a quarter of the gap)
    let gm_like_wm: Vec<bool> = (0..d.len()).map(|i| d[i] == 3 && near(i, 2) && { let (c, gap) = lcut(i); img[i] > c + 0.25 * gap }).collect();
    let wm_like_gm: Vec<bool> = (0..d.len()).map(|i| d[i] == 2 && near(i, 3) && { let (c, gap) = lcut(i); img[i] < c - 0.25 * gap }).collect();
    // WM-bright GM that does not touch WM: the core of a thin gyrus left
    // as GM. The boundary counts above cannot see it.
    let lost_wm: Vec<bool> = (0..d.len()).map(|i| d[i] == 3 && !near(i, 2) && { let (c, gap) = lcut(i); img[i] > c + 0.25 * gap }).collect();
    println!("  WM-bright GM not touching WM (lost gyral WM): {}", lost_wm.iter().filter(|&&b| b).count());
    let _ = (t_gw, gap_gw);
    let csf_like_gm: Vec<bool> = (0..d.len()).map(|i| d[i] == 1 && near(i, 3) && img[i] > t_cg + 0.25 * gap_cg && img[i] < t_gw).collect();
    let gm_like_csf: Vec<bool> = (0..d.len()).map(|i| d[i] == 3 && near(i, 1) && img[i] < t_cg - 0.25 * gap_cg).collect();
    let gw_faces = (0..d.len()).filter(|&i| (d[i] == 3 && near(i, 2)) || (d[i] == 2 && near(i, 3))).count();
    let cg_faces = (0..d.len()).filter(|&i| (d[i] == 3 && near(i, 1)) || (d[i] == 1 && near(i, 3))).count();
    let c = |v: &[bool]| v.iter().filter(|&&b| b).count();
    println!("  GM/WM boundary voxels {gw_faces}: GM that looks like WM {:.2}%, WM that looks like GM {:.2}%", pct(c(&gm_like_wm), gw_faces), pct(c(&wm_like_gm), gw_faces));
    println!("  CSF/GM boundary voxels {cg_faces}: CSF that looks like GM {:.2}%, GM that looks like CSF {:.2}%", pct(c(&csf_like_gm), cg_faces), pct(c(&gm_like_csf), cg_faces));
    let mean = |l: u16| {
        let (s, n) = (0..d.len()).filter(|&i| d[i] == l && (l != 1 || near_gm[i])).fold((0f64, 0usize), |(s, n), i| (s + img[i] as f64, n + 1));
        s / n.max(1) as f64
    };
    println!("  mean T1: CSF next to GM {:.0}, GM {:.0}, WM {:.0}", mean(1), mean(3), mean(2));
    // Contrast across the border, from the image alone: the mean step over
    // every face between two labels. A border on the image's edge makes
    // the step largest; no threshold is involved.
    let mut step = [(0f64, 0usize); 2];
    for i in 0..d.len() {
        for &o in &[(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
            if let Some(j) = g.nb(i, o) {
                let (a, b) = (d[i].min(d[j]), d[i].max(d[j]));
                let k = match (a, b) {
                    (2, 3) => 0,
                    (1, 3) => 1,
                    _ => continue,
                };
                let (lo, hi) = if d[i] == a { (i, j) } else { (j, i) };
                let v = if k == 0 { img[lo] - img[hi] } else { img[hi] - img[lo] };
                step[k].0 += v as f64;
                step[k].1 += 1;
            }
        }
    }
    println!("  mean step across the border: WM−GM {:.0}, GM−CSF {:.0}", step[0].0 / step[0].1 as f64, step[1].0 / step[1].1 as f64);

    // ── thickness ──
    let rim8: Vec<u8> = d.iter().map(|&v| if v < 4 { v as u8 } else { 0 }).collect();
    let pix = [sp[0] as f32, sp[1] as f32, sp[2] as f32];
    let out = vb_layers::laynii::run(&rim8, dims, pix, 3, false, None, &|_, _| {}).expect("layers");
    let mut th: Vec<f32> = out.d_in.iter().zip(&out.d_out).map(|(a, b)| a + b).collect();
    let mut thick = vec![false; d.len()];
    let mut thin = vec![false; d.len()];
    for (k, &gi) in out.gm.iter().enumerate() {
        thick[gi as usize] = th[k] > 5.0;
        thin[gi as usize] = th[k] < 1.0;
    }
    let reached = out.gm.len();
    th.sort_by(|a, b| a.total_cmp(b));
    let q = |p: f64| th[((th.len() - 1) as f64 * p) as usize];
    println!("── thickness (LN2_LAYERS d_in + d_out, mm)");
    println!("  layered {:.2}% of GM; p5 {:.2}  p25 {:.2}  median {:.2}  p75 {:.2}  p95 {:.2}", pct(reached, count[3]), q(0.05), q(0.25), q(0.5), q(0.75), q(0.95));
    println!("  > 5 mm {:.2}%, < 1 mm {:.2}%", pct(c(&thick), reached), pct(c(&thin), reached));

    // ── topology ──
    let chi_wm = euler(&g, &|i| d[i] == 2);
    let chi_brain = euler(&g, &|i| d[i] == 2 || d[i] == 3);
    println!("── topology (Euler number; a ball is 1, each handle −1, each cavity +1)");
    println!("  WM {chi_wm}, WM+GM {chi_brain}");

    // ── jaggedness ──
    let same = |i: usize| N6.iter().filter(|&&o| g.nb(i, o).is_some_and(|j| d[j] == d[i])).count();
    let spikes: Vec<bool> = (0..d.len()).map(|i| (d[i] == 2 || d[i] == 3) && same(i) <= 1).collect();
    let holes: Vec<bool> = (0..d.len())
        .map(|i| {
            let mut it = N6.iter().filter_map(|&o| g.nb(i, o).map(|j| d[j]));
            match it.next() {
                Some(first) => first != d[i] && it.all(|v| v == first),
                None => false,
            }
        })
        .collect();
    println!("── jaggedness");
    println!("  spikes {} ({:.3}% of GM+WM), one-voxel holes {}", c(&spikes), pct(c(&spikes), count[2] + count[3]), c(&holes));

    // ── where ──
    println!("── largest clusters (voxels@i j k: the member nearest the centre)");
    for (name, mark) in [
        ("too thick > 5 mm", &thick),
        ("GM that looks like WM", &gm_like_wm),
        ("lost gyral WM", &lost_wm),
        ("WM that looks like GM", &wm_like_gm),
        ("CSF that looks like GM", &csf_like_gm),
        ("GM that looks like CSF", &gm_like_csf),
        ("WM touching CSF", &wm_csf),
    ] {
        let cl = clusters(&g, mark);
        let shown: Vec<String> = cl.iter().take(list).map(|(n, p)| format!("{n}@{} {} {}", p[0], p[1], p[2])).collect();
        println!("  {name} ({} clusters): {}", cl.len(), shown.join(", "));
    }
}

/// Three planes through `c` side by side, ×4, boundaries drawn on the edges.
#[allow(clippy::too_many_arguments)]
fn crop(g: &G, d: &[u16], img: &[f32], c: [i64; 3], half: i64, win: (f32, f32), out: &str, marks: Option<&[bool]>) {
    #[allow(non_snake_case)]
    let S: usize = std::env::var("RIMQC_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    let side = (2 * half + 1) as usize;
    let (w, h) = (3 * side * S + 2 * 6, side * S);
    let mut px = vec![0u8; w * h * 3];
    // plane p: (u axis, v axis); v grows upward on screen
    let planes = [(0usize, 1usize, 2usize), (0, 2, 1), (1, 2, 0)];
    for (pi, &(ua, va, na)) in planes.iter().enumerate() {
        let x0 = pi * (side * S + 6);
        let at = |u: i64, v: i64| -> Option<usize> {
            let mut q = [0i64; 3];
            q[ua] = c[ua] + u;
            q[va] = c[va] + v;
            q[na] = c[na];
            if (0..3).all(|k| q[k] >= 0 && (q[k] as usize) < g.n[k]) { Some(g.idx(q[0] as usize, q[1] as usize, q[2] as usize)) } else { None }
        };
        let edge = |a: u16, b: u16| -> Option<[u8; 3]> {
            match (a.min(b), a.max(b)) {
                (2, 3) => Some([255, 210, 0]),
                (1, 3) => Some([0, 220, 255]),
                (1, 2) => Some([255, 40, 40]),
                _ => None,
            }
        };
        for v in -half..=half {
            for u in -half..=half {
                let Some(i) = at(u, v) else { continue };
                let gray = ((img[i] - win.0) / (win.1 - win.0)).clamp(0.0, 1.0) * 255.0;
                // a light tint per label: GM green, WM blue, other labels none
                let tint = match d[i] {
                    3 => [0.80, 1.0, 0.80],
                    2 => [0.85, 0.85, 1.0],
                    _ => [1.0, 1.0, 1.0],
                };
                let mut col: [u8; 3] = std::array::from_fn(|k| (gray * tint[k]) as u8);
                if marks.is_some_and(|m| m[i]) {
                    col = [255, 0, 200];
                }
                let (sx, sy) = ((u + half) as usize * S, (half - v) as usize * S);
                for yy in 0..S {
                    for xx in 0..S {
                        let o = ((sy + yy) * w + x0 + sx + xx) * 3;
                        px[o..o + 3].copy_from_slice(&col);
                    }
                }
                // right edge and top edge of this voxel
                if let Some(j) = at(u + 1, v)
                    && let Some(col) = edge(d[i], d[j])
                {
                    for yy in 0..S {
                        let o = ((sy + yy) * w + x0 + sx + S - 1) * 3;
                        px[o..o + 3].copy_from_slice(&col);
                    }
                }
                if let Some(j) = at(u, v + 1)
                    && let Some(col) = edge(d[i], d[j])
                {
                    for xx in 0..S {
                        let o = (sy * w + x0 + sx + xx) * 3;
                        px[o..o + 3].copy_from_slice(&col);
                    }
                }
            }
        }
        // centre tick
        let (cx, cy) = (x0 + half as usize * S + S / 2, half as usize * S + S / 2);
        for t in 0..S {
            for (x, y) in [(cx + 2 * S + t, cy), (cx - 2 * S - t, cy), (cx, cy + 2 * S + t), (cx, cy - 2 * S - t)] {
                let o = (y * w + x) * 3;
                px[o..o + 3].copy_from_slice(&[255, 0, 255]);
            }
        }
    }
    let f = std::fs::File::create(out).expect("create png");
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&px).unwrap();
}

/// Local GM/WM cut and gap at each voxel (block medians; `global` where a
/// block has too few voxels of either).
fn local_gw(g: &G, d: &[u16], img: &[f32], global: (f32, f32)) -> impl Fn(usize) -> (f32, f32) {
    const B: usize = 16;
    let nb = [g.n[0].div_ceil(B), g.n[1].div_ceil(B), g.n[2].div_ceil(B)];
    let bi = |x: usize, y: usize, z: usize| x + nb[0] * (y + nb[1] * z);
    let mut gm: Vec<Vec<f32>> = vec![Vec::new(); nb[0] * nb[1] * nb[2]];
    let mut wm: Vec<Vec<f32>> = vec![Vec::new(); nb[0] * nb[1] * nb[2]];
    for i in 0..d.len() {
        let [x, y, z] = g.xyz(i);
        let b = bi(x / B, y / B, z / B);
        if d[i] == 3 {
            gm[b].push(img[i]);
        } else if d[i] == 2 && N6.iter().all(|&o| g.nb(i, o).is_some_and(|j| d[j] == 2)) {
            wm[b].push(img[i]);
        }
    }
    let median = |v: &mut Vec<f32>| -> Option<f32> {
        if v.len() < 200 {
            return None;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        Some(v[v.len() / 2])
    };
    let mut cut = vec![(global.0 + global.1) / 2.0; gm.len()];
    let mut gap = vec![global.1 - global.0; gm.len()];
    for z in 0..nb[2] {
        for y in 0..nb[1] {
            for x in 0..nb[0] {
                let (mut a, mut b) = (Vec::new(), Vec::new());
                for dz in -1i64..=1 {
                    for dy in -1i64..=1 {
                        for dx in -1i64..=1 {
                            let (p, q, r) = (x as i64 + dx, y as i64 + dy, z as i64 + dz);
                            if p < 0 || q < 0 || r < 0 || p >= nb[0] as i64 || q >= nb[1] as i64 || r >= nb[2] as i64 {
                                continue;
                            }
                            let k = bi(p as usize, q as usize, r as usize);
                            a.extend_from_slice(&gm[k]);
                            b.extend_from_slice(&wm[k]);
                        }
                    }
                }
                if let (Some(mg), Some(mw)) = (median(&mut a), median(&mut b))
                    && mw > mg
                {
                    let k = bi(x, y, z);
                    cut[k] = (mg + mw) / 2.0;
                    gap[k] = mw - mg;
                }
            }
        }
    }
    let n = g.n;
    move |i: usize| {
        let (x, y, z) = (i % n[0], (i / n[0]) % n[1], i / (n[0] * n[1]));
        let k = x / B + nb[0] * (y / B + nb[1] * (z / B));
        (cut[k], gap[k])
    }
}

/// Pieces to merge into the label around them; see the module docs.
fn islands(g: &G, d: &[u16], img: &[f32], aff: &vb_core::Affine, out: &str, only: Option<u16>) {
    // CSF/GM cut: halfway between the medians of GM and of CSF next to GM
    let near = |i: usize, l: u16| N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] == l));
    let med = |mut v: Vec<f32>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let gm_med = med((0..d.len()).filter(|&i| d[i] == 3).map(|i| img[i]).collect());
    let csf_med = med((0..d.len()).filter(|&i| d[i] == 1 && near(i, 3)).map(|i| img[i]).collect());
    let t_cg = (gm_med + csf_med) / 2.0;
    let mut dark_dots = (0usize, 0usize);
    let mut comp = vec![u32::MAX; d.len()];
    // (label, size, seed, contacts with labels 0..4)
    let mut pieces: Vec<(u16, usize, usize, [usize; 4])> = Vec::new();
    let mut q = VecDeque::new();
    let mut darkest: Vec<f32> = Vec::new();
    for s in 0..d.len() {
        if comp[s] != u32::MAX || !(1..=3).contains(&d[s]) {
            continue;
        }
        let id = pieces.len() as u32;
        let l = d[s];
        comp[s] = id;
        q.push_back(s);
        let (mut n, mut touch) = (0usize, [0usize; 4]);
        let mut edge = false;
        let mut dark = f32::MAX;
        while let Some(i) = q.pop_front() {
            n += 1;
            dark = dark.min(img[i]);
            for o in N6 {
                match g.nb(i, o) {
                    None => edge = true,
                    Some(j) if d[j] == l => {
                        if comp[j] == u32::MAX {
                            comp[j] = id;
                            q.push_back(j);
                        }
                    }
                    Some(j) => touch[(d[j] as usize).min(3)] += 1,
                }
            }
        }
        if edge {
            touch[0] += 1_000_000; // touches the volume edge: never an island
        }
        pieces.push((l, n, s, touch));
        darkest.push(dark);
    }
    let mut biggest = [0usize; 4];
    for p in &pieces {
        biggest[p.0 as usize] = biggest[p.0 as usize].max(p.1);
    }
    let mut plan: [Vec<usize>; 4] = Default::default();
    let mut kept_pockets = (0usize, 0usize);
    let mut summary = std::collections::BTreeMap::<(u16, u16), (usize, usize, usize, usize)>::new();
    for (pi, &(l, n, _, t)) in pieces.iter().enumerate() {
        if n == biggest[l as usize] || only.is_some_and(|o| o != l) {
            continue;
        }
        let total: usize = t.iter().sum();
        let (best, &most) = t.iter().enumerate().max_by_key(|&(_, &c)| c).unwrap();
        let best = best as u16;
        if best == 0 || best == l {
            continue;
        }
        // A GM piece that touches WM is cortex (cut off from the rest by a
        // sulcus line): it stays. Only GM touching no WM goes.
        if l == 3 && t[2] > 0 {
            continue;
        }
        // CSF inside GM: only vessel-sized dots are filled.
        if l == 1 && best == 3 && n > 3 {
            kept_pockets.0 += 1;
            kept_pockets.1 += n;
            continue;
        }
        // A dark dot inside GM is sulcal CSF seen in part: keep it (it marks
        // where the banks meet); only GM-bright dots (noise, vessels) go.
        if l == 1 && best == 3 && darkest[pi] < t_cg {
            dark_dots.0 += 1;
            dark_dots.1 += n;
            continue;
        }
        // CSF next to WM is filled only when WM all but encloses it.
        if l == 1 && best == 2 && most * 10 < total * 8 {
            continue;
        }
        plan[best as usize].push(pi);
        let e = summary.entry((l, best)).or_default();
        e.0 += 1;
        e.1 += n;
        if n > e.2 {
            e.2 = n;
            e.3 = pieces[pi].2;
        }
    }
    let mut text = String::new();
    for target in 1..4u16 {
        if plan[target as usize].is_empty() {
            continue;
        }
        text += &format!("label set {target}\n");
        for &pi in &plan[target as usize] {
            let [x, y, z] = g.xyz(pieces[pi].2);
            let w = aff.apply([x as f64, y as f64, z as f64]);
            text += &format!("merge {:.3} {:.3} {:.3}\n", w[0], w[1], w[2]);
        }
    }
    std::fs::write(out, text).expect("write");
    for ((from, to), (k, n, big, at)) in summary {
        let [x, y, z] = g.xyz(at);
        println!("  {from} → {to}: {k} pieces, {n} voxels (largest {big} at voxel {x} {y} {z})");
    }
    println!("  CSF pockets inside GM left alone: {} ({} voxels)", kept_pockets.0, kept_pockets.1);
    println!("  dark CSF dots inside GM kept (sulci, cut {t_cg:.0}): {} ({} voxels)", dark_dots.0, dark_dots.1);
}

/// Fused banks: GM where two gyri touch with no CSF between. Each GM voxel
/// takes its nearest WM voxel (26-neighbour Dijkstra through GM, mm); where
/// two face-neighbours have nearest WM more than 3 mm apart, they sit on
/// different banks. The darker of the two is marked, if it is darker than
/// the GM median there (the image shows a valley, not a missing WM core).
/// Returns (marks, pairs found).
fn fused(g: &G, d: &[u16], img: &[f32], sp: [f64; 3]) -> (Vec<bool>, usize) {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let mut dist = vec![f32::INFINITY; d.len()];
    let mut src = vec![u32::MAX; d.len()];
    let mut heap = BinaryHeap::new();
    let key = |x: f32| Reverse((x * 1000.0) as u32);
    for i in 0..d.len() {
        if d[i] == 2 && N6.iter().any(|&o| g.nb(i, o).is_some_and(|j| d[j] == 3)) {
            dist[i] = 0.0;
            src[i] = i as u32;
            heap.push((key(0.0), i));
        }
    }
    let mut steps = Vec::new();
    for dz in -1i64..=1 {
        for dy in -1i64..=1 {
            for dx in -1i64..=1 {
                if (dx, dy, dz) != (0, 0, 0) {
                    let l = ((dx as f64 * sp[0]).powi(2) + (dy as f64 * sp[1]).powi(2) + (dz as f64 * sp[2]).powi(2)).sqrt() as f32;
                    steps.push(((dx, dy, dz), l));
                }
            }
        }
    }
    while let Some((Reverse(k), i)) = heap.pop() {
        if k > (dist[i] * 1000.0) as u32 {
            continue;
        }
        for &(o, l) in &steps {
            if let Some(j) = g.nb(i, o)
                && d[j] == 3
                && dist[i] + l < dist[j]
            {
                dist[j] = dist[i] + l;
                src[j] = src[i];
                heap.push((key(dist[j]), j));
            }
        }
    }
    let far = |a: u32, b: u32| {
        let (p, q) = (g.xyz(a as usize), g.xyz(b as usize));
        (0..3).map(|k| ((p[k] as f64 - q[k] as f64) * sp[k]).powi(2)).sum::<f64>().sqrt() > 3.0
    };
    // local GM median (16³ blocks over 48³)
    let gm_med = local_median(g, d, img, 3);
    let mut mark = vec![false; d.len()];
    let mut pairs = 0;
    for i in 0..d.len() {
        if d[i] != 3 || src[i] == u32::MAX {
            continue;
        }
        for o in [(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
            if let Some(j) = g.nb(i, o)
                && d[j] == 3
                && src[j] != u32::MAX
                && far(src[i], src[j])
            {
                pairs += 1;
                let k = if img[i] <= img[j] { i } else { j };
                if img[k] < gm_med(k) {
                    mark[k] = true;
                }
            }
        }
    }
    (mark, pairs)
}

/// Median of label `l` per 16³ block over the 48³ around it.
fn local_median(g: &G, d: &[u16], img: &[f32], l: u16) -> impl Fn(usize) -> f32 {
    const B: usize = 16;
    let nb = [g.n[0].div_ceil(B), g.n[1].div_ceil(B), g.n[2].div_ceil(B)];
    let bi = |x: usize, y: usize, z: usize| x + nb[0] * (y + nb[1] * z);
    let mut vals: Vec<Vec<f32>> = vec![Vec::new(); nb[0] * nb[1] * nb[2]];
    for i in 0..d.len() {
        if d[i] == l {
            let [x, y, z] = g.xyz(i);
            vals[bi(x / B, y / B, z / B)].push(img[i]);
        }
    }
    let mut all: Vec<f32> = vals.iter().flatten().copied().collect();
    all.sort_by(|a, b| a.total_cmp(b));
    let global = all[all.len() / 2];
    let mut med = vec![global; vals.len()];
    for z in 0..nb[2] {
        for y in 0..nb[1] {
            for x in 0..nb[0] {
                let mut a = Vec::new();
                for dz in -1i64..=1 {
                    for dy in -1i64..=1 {
                        for dx in -1i64..=1 {
                            let (p, q, r) = (x as i64 + dx, y as i64 + dy, z as i64 + dz);
                            if p >= 0 && q >= 0 && r >= 0 && p < nb[0] as i64 && q < nb[1] as i64 && r < nb[2] as i64 {
                                a.extend_from_slice(&vals[bi(p as usize, q as usize, r as usize)]);
                            }
                        }
                    }
                }
                if a.len() >= 200 {
                    a.sort_by(|p, q| p.total_cmp(q));
                    med[bi(x, y, z)] = a[a.len() / 2];
                }
            }
        }
    }
    let n = g.n;
    move |i: usize| {
        let (x, y, z) = (i % n[0], (i / n[0]) % n[1], i / (n[0] * n[1]));
        med[x / B + nb[0] * (y / B + nb[1] * (z / B))]
    }
}

/// Adding voxel `i` to `fg` keeps its topology ((26, 6) connectivity):
/// one foreground 26-component around it and one background 6-component
/// (within the 18-neighbourhood) touching it.
fn simple(g: &G, fg: &[bool], i: usize, six: bool) -> bool {
    let [x, y, z] = g.xyz(i);
    let mut c = [false; 27];
    for (s, v) in c.iter_mut().enumerate() {
        let (a, b, e) = (x as i64 + (s % 3) as i64 - 1, y as i64 + (s / 3 % 3) as i64 - 1, z as i64 + (s / 9) as i64 - 1);
        *v = a >= 0 && b >= 0 && e >= 0 && a < g.n[0] as i64 && b < g.n[1] as i64 && e < g.n[2] as i64 && fg[g.idx(a as usize, b as usize, e as usize)];
    }
    c[13] = false;
    let at = |s: usize| [(s % 3) as i64, (s / 3 % 3) as i64, (s / 9) as i64];
    let off = |s: usize| at(s).iter().filter(|&&v| v != 1).count();
    let count = |inside: &dyn Fn(usize) -> bool, adj: &dyn Fn(usize, usize) -> bool, starts: &[usize]| -> usize {
        let mut seen = [false; 27];
        let mut n = 0;
        for &s in starts {
            if !inside(s) || seen[s] {
                continue;
            }
            n += 1;
            let mut st = vec![s];
            seen[s] = true;
            while let Some(p) = st.pop() {
                for (q, sq) in seen.iter_mut().enumerate() {
                    if !*sq && inside(q) && adj(p, q) {
                        *sq = true;
                        st.push(q);
                    }
                }
            }
        }
        n
    };
    let dist = |p: usize, q: usize| -> (i64, i64) {
        let (a, b) = (at(p), at(q));
        let d: Vec<i64> = (0..3).map(|k| (a[k] - b[k]).abs()).collect();
        (d.iter().copied().max().unwrap(), d.iter().sum())
    };
    let all: Vec<usize> = (0..27).collect();
    let faces = [4, 10, 12, 14, 16, 22];
    let thin = |inside: &dyn Fn(usize) -> bool| count(&|s| s != 13 && inside(s) && off(s) <= 2, &|p, q| dist(p, q).1 == 1, &faces);
    let thick = |inside: &dyn Fn(usize) -> bool| count(&|s| s != 13 && inside(s), &|p, q| dist(p, q).0 == 1, &all);
    if six {
        thin(&|s| c[s]) == 1 && thick(&|s| !c[s]) == 1
    } else {
        thick(&|s| c[s]) == 1 && thin(&|s| !c[s]) == 1
    }
}

/// The voxels of `mask` that homotopic growth from its highest-`prio` deep
/// voxel (highest first) cannot add. `six`: grow with 6-connectivity
/// (the background of a (26, 6) foreground).
fn topo_cut(g: &G, mask: &[bool], prio: &[f32], six: bool) -> Vec<bool> {
    use std::collections::BinaryHeap;
    let n26: Vec<(i64, i64, i64)> = (0..27).filter(|&s| s != 13).map(|s| ((s % 3) as i64 - 1, (s / 3 % 3) as i64 - 1, (s / 9) as i64 - 1)).collect();
    let deep = |i: usize| n26.iter().all(|&o| g.nb(i, o).is_some_and(|j| mask[j]));
    // The outside grows from the corner of the volume, not from a dark
    // voxel that may lie in a ventricle.
    let seed = if six && mask[0] { 0 } else { (0..mask.len()).filter(|&i| mask[i] && deep(i)).max_by(|&a, &b| prio[a].total_cmp(&prio[b])).expect("no deep voxel") };
    let mut fg = vec![false; mask.len()];
    let mut queued = vec![false; mask.len()];
    let mut heap = BinaryHeap::new();
    fg[seed] = true;
    let push = |i: usize, heap: &mut BinaryHeap<(u32, usize)>, queued: &mut Vec<bool>, fg: &Vec<bool>| {
        for &o in &n26 {
            if let Some(j) = g.nb(i, o).filter(|&j| mask[j] && !fg[j] && !queued[j]) {
                queued[j] = true;
                heap.push((prio[j].to_bits(), j));
            }
        }
    };
    push(seed, &mut heap, &mut queued, &fg);
    while let Some((_, i)) = heap.pop() {
        queued[i] = false;
        if fg[i] || !simple(g, &fg, i, six) {
            continue;
        }
        fg[i] = true;
        push(i, &mut heap, &mut queued, &fg);
    }
    (0..mask.len()).map(|i| mask[i] && !fg[i]).collect()
}

/// Eigenvalues (ascending: λ3 most negative last… sorted by value
/// descending, so [0] ≥ [1] ≥ [2]) of the Hessian of `f` at `i` by central
/// differences; None at the volume's edge.
fn hessian_eig(g: &G, f: &[f32], i: usize) -> Option<[f32; 3]> {
    let [x, y, z] = g.xyz(i);
    if x == 0 || y == 0 || z == 0 || x + 1 >= g.n[0] || y + 1 >= g.n[1] || z + 1 >= g.n[2] {
        return None;
    }
    let s = [1usize, g.n[0], g.n[0] * g.n[1]];
    let v = |o: [i64; 3]| f[(i as i64 + o[0] * s[0] as i64 + o[1] * s[1] as i64 + o[2] * s[2] as i64) as usize] as f64;
    let c = v([0, 0, 0]);
    let mut h = [[0f64; 3]; 3];
    for a in 0..3 {
        let mut e = [0i64; 3];
        e[a] = 1;
        h[a][a] = v(e) - 2.0 * c + v([-e[0], -e[1], -e[2]]);
        for b in a + 1..3 {
            let mut p = [0i64; 3];
            p[a] = 1;
            p[b] = 1;
            let mut q = [0i64; 3];
            q[a] = 1;
            q[b] = -1;
            let x = 0.25 * (v(p) - v(q) - v([-q[0], -q[1], -q[2]]) + v([-p[0], -p[1], -p[2]]));
            h[a][b] = x;
            h[b][a] = x;
        }
    }
    // closed form for a symmetric 3×3
    let p1 = h[0][1] * h[0][1] + h[0][2] * h[0][2] + h[1][2] * h[1][2];
    let q = (h[0][0] + h[1][1] + h[2][2]) / 3.0;
    let p2 = (h[0][0] - q).powi(2) + (h[1][1] - q).powi(2) + (h[2][2] - q).powi(2) + 2.0 * p1;
    let p = (p2 / 6.0).sqrt();
    if p < 1e-12 {
        return Some([q as f32; 3]);
    }
    let b: Vec<Vec<f64>> = (0..3).map(|r| (0..3).map(|c| (h[r][c] - if r == c { q } else { 0.0 }) / p).collect()).collect();
    let det = b[0][0] * (b[1][1] * b[2][2] - b[1][2] * b[2][1]) - b[0][1] * (b[1][0] * b[2][2] - b[1][2] * b[2][0]) + b[0][2] * (b[1][0] * b[2][1] - b[1][1] * b[2][0]);
    let phi = (det / 2.0).clamp(-1.0, 1.0).acos() / 3.0;
    let e1 = q + 2.0 * p * phi.cos();
    let e3 = q + 2.0 * p * (phi + 2.0 * std::f64::consts::PI / 3.0).cos();
    let e2 = 3.0 * q - e1 - e3;
    Some([e1 as f32, e2 as f32, e3 as f32])
}

/// 6-neighbour distance (in voxels, capped at `cap`) to the voxels `from`.
fn bfs_dist(g: &G, from: impl Fn(usize) -> bool, cap: u8) -> Vec<u8> {
    let n = g.n[0] * g.n[1] * g.n[2];
    let mut dist = vec![u8::MAX; n];
    let mut q = VecDeque::new();
    for (i, v) in dist.iter_mut().enumerate() {
        if from(i) {
            *v = 0;
            q.push_back(i);
        }
    }
    while let Some(i) = q.pop_front() {
        if dist[i] >= cap {
            continue;
        }
        for &o in &N6 {
            if let Some(j) = g.nb(i, o).filter(|&j| dist[j] == u8::MAX) {
                dist[j] = dist[i] + 1;
                q.push_back(j);
            }
        }
    }
    dist
}

/// Topology-preserving relabelling of the cortical boundary (ICM on a
/// Markov random field). Each label (1 CSF, 2 WM, 3 GM) gets a Gaussian
/// over the two features (UNI, log INV2) estimated per 16³ block from its
/// confident voxels in the 48³ around, which takes B1 out. A boundary
/// voxel near the cortex (≤ 3 voxels from GM) takes the label of lowest
/// energy: −log likelihood + `beta` per face neighbour of another label
/// (+ a large cost for WM touching CSF), but only when the change is a
/// simple point of WM and of GM+WM, so no handle or hole is ever made.
fn mrf(g: &G, d: &[u16], (f1, f2): (&[f32], &[f32]), beta: f32, iters: usize, only_gw: bool, side: &[i8]) -> Vec<u16> {
    const B: usize = 16;
    let n = d.len();
    let near_gm = bfs_dist(g, |i| d[i] == 3, 6);
    let interior = |i: usize| N6.iter().all(|&o| g.nb(i, o).is_some_and(|j| d[j] == d[i]));
    // Training classes: CSF two voxels out from GM, interior WM of the
    // cortex (not the deep boxes), interior GM.
    let class = |i: usize| -> Option<usize> {
        match d[i] {
            1 if near_gm[i] == 2 => Some(0),
            2 if near_gm[i] <= 4 && interior(i) => Some(1),
            3 if interior(i) => Some(2),
            _ => None,
        }
    };
    let nb = [g.n[0].div_ceil(B), g.n[1].div_ceil(B), g.n[2].div_ceil(B)];
    let nblk = nb[0] * nb[1] * nb[2];
    let blk = |i: usize| {
        let [x, y, z] = g.xyz(i);
        x / B + nb[0] * (y / B + nb[1] * (z / B))
    };
    // per block, per class: n, s1, s2, s11, s12, s22
    let mut acc = vec![[[0f64; 6]; 3]; nblk];
    for i in 0..n {
        if let Some(c) = class(i) {
            let (a, b) = (f1[i] as f64, f2[i] as f64);
            let t = &mut acc[blk(i)][c];
            t[0] += 1.0;
            t[1] += a;
            t[2] += b;
            t[3] += a * a;
            t[4] += a * b;
            t[5] += b * b;
        }
    }
    let mut glob = [[0f64; 6]; 3];
    for a in &acc {
        for c in 0..3 {
            for k in 0..6 {
                glob[c][k] += a[c][k];
            }
        }
    }
    // Gaussian (mean, inverse covariance, log determinant) from sums.
    let gauss = |t: &[f64; 6]| -> [f64; 6] {
        let m1 = t[1] / t[0];
        let m2 = t[2] / t[0];
        let c11 = t[3] / t[0] - m1 * m1 + 0.05;
        let c12 = t[4] / t[0] - m1 * m2;
        let c22 = t[5] / t[0] - m2 * m2 + 0.05;
        let det = (c11 * c22 - c12 * c12).max(1e-12);
        [m1, m2, c22 / det, -c12 / det, c11 / det, det.ln()]
    };
    let gl: Vec<[f64; 6]> = glob.iter().map(gauss).collect();
    let mut model = vec![[[0f64; 6]; 3]; nblk];
    for z in 0..nb[2] {
        for y in 0..nb[1] {
            for x in 0..nb[0] {
                let mut sum = [[0f64; 6]; 3];
                for dz in -1i64..=1 {
                    for dy in -1i64..=1 {
                        for dx in -1i64..=1 {
                            let (p, q, r) = (x as i64 + dx, y as i64 + dy, z as i64 + dz);
                            if p >= 0 && q >= 0 && r >= 0 && p < nb[0] as i64 && q < nb[1] as i64 && r < nb[2] as i64 {
                                let a = &acc[p as usize + nb[0] * (q as usize + nb[1] * r as usize)];
                                for c in 0..3 {
                                    for k in 0..6 {
                                        sum[c][k] += a[c][k];
                                    }
                                }
                            }
                        }
                    }
                }
                let mut m: Vec<[f64; 6]> = (0..3).map(|c| if sum[c][0] >= 50.0 { gauss(&sum[c]) } else { gl[c] }).collect();
                // One covariance for all (that of GM and WM pooled): with a
                // class's own, the broad GM wins every partial-volume voxel
                // and the border slides into WM.
                let inv = |t: &[f64; 6]| {
                    let det = t[5].exp();
                    [t[4] * det, -t[3] * det, t[2] * det] // back to c11, c12, c22
                };
                let (a, b) = (inv(&m[1]), inv(&m[2]));
                let (c11, c12, c22) = (0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2]));
                let det = (c11 * c22 - c12 * c12).max(1e-12);
                for t in m.iter_mut() {
                    t[2] = c22 / det;
                    t[3] = -c12 / det;
                    t[4] = c11 / det;
                    t[5] = det.ln();
                }
                model[x + nb[0] * (y + nb[1] * z)].copy_from_slice(&m[..3]);
            }
        }
    }
    let data = |i: usize, l: u16| -> f32 {
        let m = &model[blk(i)][(l - 1) as usize];
        let (a, b) = (f1[i] as f64 - m[0], f2[i] as f64 - m[1]);
        (0.5 * (a * a * m[2] + 2.0 * a * b * m[3] + b * b * m[4]) + 0.5 * m[5]) as f32
    };
    let mut lab = d.to_vec();
    let mut wm: Vec<bool> = lab.iter().map(|&l| l == 2).collect();
    let mut tis: Vec<bool> = lab.iter().map(|&l| l == 2 || l == 3).collect();
    let cand: Vec<usize> = (0..n).filter(|&i| near_gm[i] <= 3 && !(d[i] == 2 && near_gm[i] > 3)).collect();
    for sweep in 0..iters {
        let mut changes = [0usize; 6];
        for &i in &cand {
            let cur = lab[i];
            let nbl: Vec<u16> = N6.iter().filter_map(|&o| g.nb(i, o).map(|j| lab[j])).collect();
            if !(1..=3).contains(&cur) || nbl.iter().all(|&l| l == cur) || (only_gw && cur == 1) {
                continue;
            }
            let energy = |l: u16| {
                let other = nbl.iter().filter(|&&m| m != l).count() as f32;
                let clash = (l == 2 && nbl.contains(&1)) || (l == 1 && nbl.contains(&2));
                data(i, l) + beta * other + if clash { 20.0 } else { 0.0 }
            };
            let ecur = energy(cur);
            let mut best = cur;
            let mut eb = ecur - 1e-3;
            for &l in &[1u16, 2, 3] {
                if l != cur && nbl.contains(&l) && !(only_gw && l == 1) {
                    let e = energy(l);
                    if e < eb {
                        eb = e;
                        best = l;
                    }
                }
            }
            if best == cur {
                continue;
            }
            // UNI says clearly WM (side 1) or clearly GM (−1): no move across.
            if (side[i] == 1 && cur == 2 && best == 3) || (side[i] == -1 && cur == 3 && best == 2) {
                continue;
            }
            // WM keeps its topology in both senses (26 and 6 connected),
            // so it never splits into face-connected pieces.
            if (cur == 2) != (best == 2) && !(simple(g, &wm, i, false) && simple(g, &wm, i, true)) {
                continue;
            }
            if (cur != 1) != (best != 1) && !simple(g, &tis, i, false) {
                continue;
            }
            lab[i] = best;
            wm[i] = best == 2;
            tis[i] = best != 1;
            changes[((cur - 1) * 2 + if best > cur { best - 2 } else { best - 1 }) as usize] += 1;
        }
        let total: usize = changes.iter().sum();
        println!("  sweep {sweep}: {total} changes (1→2 {}, 1→3 {}, 2→1 {}, 2→3 {}, 3→1 {}, 3→2 {})", changes[0], changes[1], changes[2], changes[3], changes[4], changes[5]);
        if total == 0 {
            break;
        }
    }
    lab
}

/// Unmarks every 26-connected cluster of `mark` that `keep` refuses.
fn keep_clusters(g: &G, mark: &mut [bool], mut keep: impl FnMut(&[usize]) -> bool) {
    let mut seen = vec![false; mark.len()];
    for s0 in 0..mark.len() {
        if !mark[s0] || seen[s0] {
            continue;
        }
        let mut members = vec![s0];
        seen[s0] = true;
        let mut q = 0;
        while q < members.len() {
            let i = members[q];
            q += 1;
            for o in (0..27).filter(|&s| s != 13).map(|s| ((s % 3) as i64 - 1, (s / 3 % 3) as i64 - 1, (s / 9) as i64 - 1)) {
                if let Some(j) = g.nb(i, o).filter(|&j| mark[j] && !seen[j]) {
                    seen[j] = true;
                    members.push(j);
                }
            }
        }
        if !keep(&members) {
            for &i in &members {
                mark[i] = false;
            }
        }
    }
}

/// ctl lines that paint `mark` with `label`: one-voxel 3D brush, a
/// stroke per run of marked voxels along x.
fn write_paint(g: &G, mark: &[bool], aff: &vb_core::Affine, label: u16, out: &str) {
    let mut text = format!("tool brush\nlabel set {label}\nbrush 3d\nbrush size 0.3\nbrush range off\nerase off\nprotect off\n");
    let w = |x: usize, y: usize, z: usize| aff.apply([x as f64, y as f64, z as f64]);
    for z in 0..g.n[2] {
        for y in 0..g.n[1] {
            let mut x = 0;
            while x < g.n[0] {
                if !mark[g.idx(x, y, z)] {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < g.n[0] && mark[g.idx(x, y, z)] {
                    x += 1;
                }
                let (a, b) = (w(start, y, z), w(x - 1, y, z));
                text += &format!("stroke {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}\n", a[0], a[1], a[2], b[0], b[1], b[2]);
            }
        }
    }
    std::fs::write(out, text).expect("write");
}
