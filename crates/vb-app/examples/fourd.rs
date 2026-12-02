//! 4D benchmark: convert, reopen, step frames, time courses, carpet, InstaCorr.
//!
//! `cargo run --release -p vb-app --example fourd -- BOLD.nii.gz [CACHE_DIR]`
//! (an empty CACHE_DIR measures the first-open conversion).

use std::time::Instant;

use vb_app::series::Series;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = std::path::PathBuf::from(args.next().expect("BOLD.nii.gz"));
    let cache = args.next().map(std::path::PathBuf::from);
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let s = Series::open(&path, cache.as_deref(), |_| {}).unwrap();
    println!(
        "open {:?} x {} frames, TR {:.2} s: {:.0} ms",
        s.dims.0, s.frames, s.tr, ms(t)
    );
    let t = Instant::now();
    let s = Series::open(&path, cache.as_deref(), |_| {}).unwrap();
    println!("reopen (cached): {:.0} ms", ms(t));

    let t = Instant::now();
    let n = s.frames.min(60);
    for i in 0..n {
        let _ = s.frame(i).unwrap();
    }
    println!("frame step: {:.1} ms per frame ({n} frames)", ms(t) / n as f64);

    let [w, h, d] = s.dims.0;
    let t = Instant::now();
    for k in 0..20 {
        let _ = s.time_course([w / 2 + k, h / 2, d / 2]).unwrap();
    }
    println!("time course (one voxel): {:.1} ms", ms(t) / 20.0);

    let t = Instant::now();
    let groups = vb_app::timecourse::groups_by_mean(&s);
    println!("carpet groups: {:.0} ms", ms(t));
    let t = Instant::now();
    let _ = vb_app::timecourse::carpet(&s, &groups, 200);
    println!("carpet (200 rows): {:.0} ms", ms(t));

    let t = Instant::now();
    let _ = vb_app::timecourse::instacorr(&s, [w / 2, h / 2, d / 2], |_| {}).unwrap();
    println!("InstaCorr (whole run): {:.0} ms", ms(t));
}
