//! Workflow benchmark: real research workflows on public data, driven
//! through `voxelbase ctl`, timed, checked and photographed.
//!
//! ```sh
//! cargo run --release -p vb-app --example workflow                 # every bench/workflows/*.vbw
//! cargo run --release -p vb-app --example workflow -- W1 W3        # some of them
//! cargo run --release -p vb-app --example workflow -- --lang zh    # one language (default both)
//! cargo run --release -p vb-app --example workflow -- --warm       # keep the brick cache between runs
//! cargo run --release -p vb-app --example workflow -- --accept     # this run becomes the timing baseline
//! cargo run --release -p vb-app --example workflow -- --heavy      # also the workflows marked `heavy` (big data)
//! ```
//!
//! Each workflow runs in a fresh app (own settings, own socket, a fresh
//! cache unless `--warm`), once per language. The report goes to
//! `target/bench/<time>/report.md` with the screenshots beside it; the
//! timing baseline is `target/bench/baseline.json` (timings belong to
//! one machine, so it is not in the repository). A step (`## …`) is
//! SLOWER when its sum is over 1.5× the baseline's and 300 ms more. An open
//! counts until its image is on screen (`ready_ms` in the answer).
//!
//! Scenario lines (`bench/workflows/*.vbw`):
//!
//! - `# …` comment; `title TEXT` the workflow's title; `needs PATH`
//!   skips the workflow (with the reason) when a file is missing;
//! - `## NAME` starts a named step (the report groups by it);
//! - any other line is a ctl command; it must answer 0;
//! - `fail CMD…` the command must be refused (code ≠ 0); `warn CMD…` done with a warning (code 2);
//! - `expect KEY OP VALUE` checks the last answer: KEY is a dotted path
//!   into its JSON (`dims.0`, `layers.len`) or `text`; OP is `=`, `!=`,
//!   `>`, `<`, `>=`, `<=`, `~` (contains), `!~` (does not) or `%`
//!   (a multiple of: `% 1` is a whole number);
//! - `shot NAME` takes `NAME.png` into the run's folder for this language;
//! - `copy FROM TO` copies a file first (edit a copy, never the data);
//! - `synth KIND TO` writes an edge-case NIfTI (see `synth::KINDS`);
//! - `cut FROM TO BYTES` a damaged copy (the first BYTES); `write TO TEXT`
//!   a file holding TEXT (a text file posing as an image);
//! - `truth FILE I J K [--layer N] [--frame K]` reads voxel I J K of a
//!   NIfTI or MGH with the runner's own reader (no code shared with the
//!   app) and checks the app shows that value at that scanner position;
//! - `truth-course FILE I J K` the same for every frame against `course`
//!   (values, mean, tSNR);
//! - `heavy` marks a workflow on big data: it runs only with `--heavy`.
//!
//! `$DATA` is `target/data/public`, `$TARGET` `target/` (the fetch
//! scripts' `real-bids`, `real-fs`), `$OUT` this language's output folder.
//! Every answer is kept in `answers.jsonl` there, for writing `expect`s.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use vb_app::ctl_wire::{send, Response};

struct Line {
    no: usize,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Want {
    Ok,
    Fail,
    Warn,
}

enum Kind {
    Step(String),
    Run(String),
    Fail(String),
    /// Must succeed with a warning (exit code 2: done, and said what to mind).
    Warn(String),
    /// A table the app wrote (TSV or CSV) as the answer `expect` checks:
    /// `rows.N.COLUMN`, numbers as numbers.
    Read(String),
    Expect { key: String, op: String, value: String },
    Shot(String),
    /// Copy a file into the output folder first, so edits and saves never
    /// touch the downloaded data.
    Copy(String, String),
    /// Damaged input: the first N bytes of a file (`cut FROM TO N`), or a
    /// file holding the given text (`write TO TEXT`).
    Cut(String, String, u64),
    /// `synth KIND TO`: an edge-case NIfTI written here, values known.
    Synth(String, String),
    Write(String, String),
    /// Ground truth: read FILE here, independently of the app, and check
    /// that the app shows the same value at the same scanner position.
    Truth { file: String, ijk: [usize; 3], layer: Option<usize>, frame: usize },
    /// `truth-course FILE I J K`: the voxel's every frame against `course`.
    TruthCourse { file: String, ijk: [usize; 3] },
}

struct Workflow {
    id: String,
    title: String,
    needs: Vec<String>,
    /// Big data (disk, time): only with `--heavy`.
    heavy: bool,
    /// Settings files written before the app starts (`config NAME TEXT`):
    /// what a person set up once, like where their atlases are.
    config: Vec<(String, String)>,
    lines: Vec<Line>,
}

#[derive(Clone)]
struct Done {
    step: String,
    no: usize,
    what: String,
    ms: Option<f64>,
    ok: bool,
    note: String,
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("repository root");
    let mut picks = Vec::new();
    let mut langs = vec!["zh".to_string(), "en".to_string()];
    let (mut warm, mut accept, mut heavy) = (false, false, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--lang" => langs = vec![args.next().expect("--lang zh|en")],
            "--warm" => warm = true,
            "--accept" => accept = true,
            "--heavy" => heavy = true,
            "--coverage" => {
                let flows = load(&root.join("bench/workflows"));
                let (hit, all, text) = coverage(&flows);
                println!("{hit} of {all} commands\n\n{text}");
                return;
            }
            "-h" | "--help" => {
                println!("workflow [W…] [--lang zh|en] [--warm] [--accept] [--heavy] | --coverage   (see the source's top comment)");
                return;
            }
            _ => picks.push(a),
        }
    }

    // Always the binary of these sources: a stale build would time old code.
    let status = Command::new(env!("CARGO"))
        .args(["build", "--release", "-p", "vb-app", "--bin", "voxelbase"])
        .current_dir(&root)
        .status()
        .expect("cargo build");
    assert!(status.success(), "building voxelbase failed");
    let app = root.join("target/release/voxelbase");

    let data = root.join("target/data/public");
    let bench = root.join("target/bench");
    let stamp = chrono_stamp();
    let run_dir = bench.join(&stamp);
    std::fs::create_dir_all(&run_dir).expect("run folder");

    let mut flows = load(&root.join("bench/workflows"));
    if !picks.is_empty() {
        flows.retain(|w| picks.iter().any(|p| w.id.eq_ignore_ascii_case(p)));
    }
    assert!(!flows.is_empty(), "no workflow matches {picks:?}");

    let baseline: BTreeMap<String, f64> = std::fs::read_to_string(bench.join("baseline.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut times: BTreeMap<String, f64> = BTreeMap::new();
    let mut report = format!("# Workflow benchmark {stamp}\n\n");
    report.push_str(&format!("{}\n\n", machine()));
    let mut summary = Vec::new();
    // What a person should look at first: failures, screens that did not
    // change, the app's own warnings, slow commands.
    let mut findings: Vec<String> = Vec::new();

    for w in &flows {
        if w.heavy && !heavy {
            println!("{} {} — skipped: big data, run with --heavy", w.id, w.title);
            summary.push(format!("| {} | – | – | big data: --heavy |", w.id));
            continue;
        }
        let missing: Vec<&String> = w.needs.iter().filter(|n| !Path::new(&subst(n, &data, Path::new(""))).exists()).collect();
        if !missing.is_empty() {
            let why = format!("skipped: missing {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
            println!("{} {} — {why}", w.id, w.title);
            report.push_str(&format!("## {} {}\n\n{why}\n\n", w.id, w.title));
            summary.push(format!("| {} | – | – | {why} |", w.id));
            continue;
        }
        for lang in &langs {
            let out = run_dir.join(format!("{}-{lang}", w.id));
            std::fs::create_dir_all(&out).expect("output folder");
            println!("{} {} [{lang}]", w.id, w.title);
            let cache = if warm { bench.join("cache") } else { out.join("cache") };
            let t0 = Instant::now();
            let done = run(&app, w, lang, &data, &out, &cache);
            let total = t0.elapsed().as_secs_f64();
            if !warm {
                let _ = std::fs::remove_dir_all(&cache);
            }
            let fails = done.iter().filter(|d| !d.ok).count();
            for d in done.iter().filter(|d| !d.ok) {
                findings.push(format!("FAIL {} {lang} line {}: `{}` {}", w.id, d.no, d.what, d.note.replace('\n', " ")));
            }
            for d in done.iter().filter(|d| d.ms.is_some_and(|ms| ms > 2500.0) && d.what != "launch") {
                findings.push(format!("SLOW {} {lang} line {}: `{}` {:.1} s", w.id, d.no, d.what, d.ms.unwrap() / 1e3));
            }
            let log = std::fs::read_to_string(out.join("app.log")).unwrap_or_default();
            let mut seen = std::collections::BTreeSet::new();
            for line in log.lines() {
                let low = line.to_lowercase();
                if (low.contains("panic") || low.contains("error") || low.contains("warn")) && seen.insert(line.to_string()) && seen.len() <= 8 {
                    findings.push(format!("LOG {} {lang}: {}", w.id, line.chars().take(200).collect::<String>()));
                }
            }
            report.push_str(&format!("## {} {} — {lang}\n\n", w.id, w.title));
            report.push_str("| step | line | command / check | ms | baseline | |\n|---|---:|---|---:|---:|---|\n");
            let mut slower = 0usize;
            for d in &done {
                let key = format!("{}/{lang}/{}:{}", w.id, d.no, d.what);
                let (ms, base, mark) = match d.ms {
                    Some(ms) => {
                        times.insert(key.clone(), ms);
                        let b = baseline.get(&key).copied();
                        (format!("{ms:.0}"), b.map(|b| format!("{b:.0}")).unwrap_or_default(), "")
                    }
                    None => (String::new(), String::new(), ""),
                };
                let ok = if d.ok { "ok" } else { "**FAIL**" };
                let note = if d.note.is_empty() { String::new() } else { format!(" — {}", d.note.replace('|', "\\|").replace('\n', " ")) };
                report.push_str(&format!(
                    "| {} | {} | `{}` | {ms} | {base} | {ok}{mark}{note} |\n",
                    d.step,
                    d.no,
                    d.what.replace('|', "\\|"),
                ));
            }
            // Slower is judged per step: waits (a name arriving in the
            // header) fall on one command or the next, the step's sum not.
            let mut steps: Vec<(String, f64)> = Vec::new();
            for d in &done {
                if let Some(ms) = d.ms {
                    match steps.last_mut() {
                        Some((s, t)) if *s == d.step => *t += ms,
                        _ => steps.push((d.step.clone(), ms)),
                    }
                }
            }
            report.push_str("\n| step | ms | baseline | |\n|---|---:|---:|---|\n");
            for (name, ms) in &steps {
                let key = format!("{}/{lang}/## {name}", w.id);
                let b = baseline.get(&key).copied();
                let slow = b.is_some_and(|b| *ms > b * 1.5 && ms - b > 300.0);
                slower += slow as usize;
                report.push_str(&format!(
                    "| {name} | {ms:.0} | {} | {} |\n",
                    b.map(|b| format!("{b:.0}")).unwrap_or_default(),
                    if slow { "SLOWER" } else { "" }
                ));
                times.insert(key, *ms);
            }
            let mut shots: Vec<_> = std::fs::read_dir(&out).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
            shots.sort();
            // A screenshot the same as the one before it: the commands
            // between them changed nothing on screen (a silent no-op?).
            let mut prev: Option<(String, Vec<u8>)> = None;
            for s in &shots {
                let bytes = std::fs::read(s).unwrap_or_default();
                let name = s.file_stem().unwrap().to_string_lossy().to_string();
                if let Some((pn, pb)) = &prev
                    && *pb == bytes
                {
                    findings.push(format!("SAME {} {lang}: shot `{name}` is identical to `{pn}`", w.id));
                }
                prev = Some((name, bytes));
            }
            if !shots.is_empty() {
                report.push('\n');
                for s in shots {
                    let rel = s.strip_prefix(&run_dir).unwrap().display().to_string();
                    report.push_str(&format!("![{rel}]({rel})\n"));
                }
            }
            report.push('\n');
            let verdict = if fails == 0 { "pass".to_string() } else { format!("{fails} failed") };
            println!("  {verdict}, {total:.1} s{}", if slower > 0 { format!(", {slower} slower") } else { String::new() });
            summary.push(format!("| {} {lang} | {verdict} | {total:.1} s | {} |", w.id, if slower > 0 { format!("{slower} slower than baseline") } else { String::new() }));
        }
    }

    let (hit, all, miss) = coverage(&flows);
    let cover = format!("## Coverage\n\n{hit} of {all} commands ({:.0} %) are used by these workflows. Not yet:\n\n{miss}", 100.0 * hit as f64 / all as f64);
    println!("coverage: {hit} of {all} commands");
    let found = if findings.is_empty() {
        "## Findings\n\nnone\n\n".to_string()
    } else {
        format!("## Findings\n\n{}\n\n", findings.iter().map(|f| format!("- {}", f.replace('|', "\\|"))).collect::<Vec<_>>().join("\n"))
    };
    println!("findings: {}", findings.len());
    let head = format!("| workflow | result | time | |\n|---|---|---:|---|\n{}\n\n{found}{cover}\n", summary.join("\n"));
    let report = report.replacen("\n\n", &format!("\n\n{head}"), 1);
    std::fs::write(run_dir.join("report.md"), report).expect("write report");
    std::fs::write(run_dir.join("times.json"), serde_json::to_string_pretty(&times).unwrap()).expect("write times");
    if accept {
        let mut merged = baseline;
        merged.extend(times);
        std::fs::write(bench.join("baseline.json"), serde_json::to_string_pretty(&merged).unwrap()).expect("write baseline");
        println!("baseline updated");
    }
    // Disk: keep the last three runs.
    let mut runs: Vec<PathBuf> = std::fs::read_dir(&bench).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("20"))).collect();
    runs.sort();
    for old in runs.iter().rev().skip(3) {
        let _ = std::fs::remove_dir_all(old);
    }
    println!("report: {}", run_dir.join("report.md").display());
}

fn run(app: &Path, w: &Workflow, lang: &str, data: &Path, out: &Path, cache: &Path) -> Vec<Done> {
    let config = out.join("config");
    std::fs::create_dir_all(&config).ok();
    for (name, text) in &w.config {
        let _ = std::fs::write(config.join(name), subst(text, data, out));
    }
    let sock = std::env::temp_dir().join(format!("vb-bench-{}-{}.sock", std::process::id(), w.id));
    let _ = std::fs::remove_file(&sock);
    let log = std::fs::File::create(out.join("app.log")).expect("app log");
    let child = Command::new(app)
        .args(["--ctl", "--size", "1440x900", "--cache"])
        .arg(cache)
        .env("VOXELBASE_CONFIG", &config)
        .env("VOXELBASE_CTL", &sock)
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("start voxelbase");
    let mut app = Guard(child);
    let mut done = Vec::new();
    let mut step = String::from("start");

    let t = Instant::now();
    let ready = loop {
        if let Ok(r) = send(&sock, vec!["version".into()], |_| {}) {
            break Ok(r);
        }
        if let Ok(Some(s)) = app.0.try_wait() {
            break Err(format!("the app exited: {s}"));
        }
        if t.elapsed() > Duration::from_secs(30) {
            break Err("no answer in 30 s".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let ms = t.elapsed().as_secs_f64() * 1e3;
    match ready {
        Ok(_) => done.push(Done { step: step.clone(), no: 0, what: "launch".into(), ms: Some(ms), ok: true, note: String::new() }),
        Err(e) => {
            done.push(Done { step, no: 0, what: "launch".into(), ms: None, ok: false, note: e });
            return done;
        }
    }

    let mut last: Option<Response> = None;
    let mut ask = |raw: &str, done: &mut Vec<Done>, step: &str, no: usize, want: Want| -> Option<Response> {
        let shown = raw.to_string();
        let line = subst(raw, data, out);
        let words = match vb_app::ctl::split_line(&line) {
            Ok(w) => w,
            Err(e) => {
                done.push(Done { step: step.into(), no, what: shown, ms: None, ok: false, note: format!("scenario: {e}") });
                return None;
            }
        };
        let t = Instant::now();
        let r = send(&sock, words, |_| {});
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if let Ok(r) = &r {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(out.join("answers.jsonl")) {
                let _ = writeln!(f, "{}", serde_json::json!({ "line": no, "cmd": line, "ms": ms, "code": r.code, "text": r.text, "json": r.json }));
            }
        }
        // An open is timed to its image on screen (`ready_ms`), not to the
        // header's name finishing its arrival.
        let ms = r
            .as_ref()
            .ok()
            .and_then(|r| r.json.as_ref()?.get("ready_ms")?.as_f64())
            .unwrap_or(ms);
        let (ok, note, r) = match r {
            Ok(r) => {
                let ok = match want {
                    Want::Ok => r.code == 0,
                    Want::Fail => r.code != 0,
                    Want::Warn => r.code == 2,
                };
                let note = if ok { String::new() } else { format!("code {}: {}", r.code, first_line(&r.text)) };
                (ok, note, Some(r))
            }
            Err(e) => (false, format!("{e:?}"), None),
        };
        done.push(Done { step: step.into(), no, what: match want {
            Want::Ok => shown,
            Want::Fail => format!("fail {shown}"),
            Want::Warn => format!("warn {shown}"),
        }, ms: Some(ms), ok, note });
        r
    };

    for l in &w.lines {
        match &l.kind {
            Kind::Step(s) => step = s.clone(),
            Kind::Copy(from, to) => {
                let (from, to) = (subst(from, data, out), subst(to, data, out));
                if let Some(dir) = Path::new(&to).parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let r = copy_tree(Path::new(&from), Path::new(&to));
                done.push(Done { step: step.clone(), no: l.no, what: format!("copy → {}", Path::new(&to).file_name().unwrap_or_default().to_string_lossy()), ms: None, ok: r.is_ok(), note: r.err().map(|e| e.to_string()).unwrap_or_default() });
            }
            Kind::Run(c) => {
                lang_once(&mut ask, &mut done, lang, &step);
                last = ask(c, &mut done, &step, l.no, Want::Ok);
            }
            Kind::Fail(c) => last = ask(c, &mut done, &step, l.no, Want::Fail),
            Kind::Warn(c) => last = ask(c, &mut done, &step, l.no, Want::Warn),
            Kind::Synth(kind, to) => {
                let to = subst(to, data, out);
                let r = synth::write(kind, Path::new(&to));
                done.push(Done { step: step.clone(), no: l.no, what: format!("synth {kind} → {}", Path::new(&to).file_name().unwrap_or_default().to_string_lossy()), ms: None, ok: r.is_ok(), note: r.err().unwrap_or_default() });
            }
            Kind::Cut(from, to, n) => {
                let (from, to) = (subst(from, data, out), subst(to, data, out));
                let r = std::fs::read(&from).and_then(|b| std::fs::write(&to, &b[..(*n as usize).min(b.len())]));
                done.push(Done { step: step.clone(), no: l.no, what: format!("cut {n} B → {}", Path::new(&to).file_name().unwrap_or_default().to_string_lossy()), ms: None, ok: r.is_ok(), note: r.err().map(|e| e.to_string()).unwrap_or_default() });
            }
            Kind::Write(to, text) => {
                let to = subst(to, data, out);
                let r = std::fs::write(&to, subst(text, data, out));
                done.push(Done { step: step.clone(), no: l.no, what: format!("write → {}", Path::new(&to).file_name().unwrap_or_default().to_string_lossy()), ms: None, ok: r.is_ok(), note: r.err().map(|e| e.to_string()).unwrap_or_default() });
            }
            Kind::TruthCourse { file, ijk } => {
                let what = format!("truth-course {} {:?}", Path::new(file).file_name().unwrap_or_default().to_string_lossy(), ijk);
                let (ok, note) = match truth::series(Path::new(&subst(file, data, out)), *ijk) {
                    Err(e) => (false, format!("truth: {e}")),
                    Ok((mm, want)) => {
                        let r = ask(&format!("course {} {} {}", mm[0], mm[1], mm[2]), &mut done, &step, l.no, Want::Ok);
                        last = r.clone();
                        let j = r.and_then(|r| r.json).unwrap_or(Value::Null);
                        let got: Vec<f64> = j.get("course").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                        let n = want.len() as f64;
                        let mean = want.iter().sum::<f64>() / n;
                        let sd = (want.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt();
                        let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * b.abs().max(1.0);
                        if got.len() != want.len() {
                            (false, format!("{} frames in the file, {} in the course", want.len(), got.len()))
                        } else if let Some(k) = (0..want.len()).find(|&k| !close(got[k], want[k])) {
                            (false, format!("frame {}: the file holds {}, the course {}", k + 1, want[k], got[k]))
                        } else if !j.get("mean").and_then(Value::as_f64).is_some_and(|m| close(m, mean)) {
                            (false, format!("mean {mean} in the file, {:?} shown", j.get("mean")))
                        } else if sd > 0.0 && !j.get("tsnr").and_then(Value::as_f64).is_some_and(|t| close(t, mean / sd)) {
                            (false, format!("tSNR {} in the file, {:?} shown", mean / sd, j.get("tsnr")))
                        } else {
                            (true, String::new())
                        }
                    }
                };
                done.push(Done { step: step.clone(), no: l.no, what, ms: None, ok, note });
            }
            Kind::Truth { file, ijk, layer, frame } => {
                let what = format!("truth {} {:?}{}", Path::new(file).file_name().unwrap_or_default().to_string_lossy(), ijk, layer.map(|n| format!(" layer {n}")).unwrap_or_default());
                let (ok, note) = match truth::sample(Path::new(&subst(file, data, out)), *ijk, *frame) {
                    Err(e) => (false, format!("truth: {e}")),
                    Ok((mm, want)) => {
                        let r = ask(&format!("value {} {} {}", mm[0], mm[1], mm[2]), &mut done, &step, l.no, Want::Ok);
                        last = r.clone();
                        let got = r.as_ref().and_then(|r| r.json.clone()).and_then(|j| match layer {
                            None => j.get("image").and_then(Value::as_f64),
                            Some(n) => j.get("layers").and_then(|a| a.get(n - 1)).and_then(|x| x.get("value")).and_then(Value::as_f64),
                        });
                        let tol = 1e-4 * want.abs().max(1.0);
                        match got {
                            Some(g) if (g - want).abs() <= tol => (true, String::new()),
                            g => (false, format!("at {:.2?} mm the file holds {want}, the app shows {g:?}", mm)),
                        }
                    }
                };
                done.push(Done { step: step.clone(), no: l.no, what, ms: None, ok, note });
            }
            Kind::Shot(name) => {
                // A picture is in the scenario's language too, even first.
                lang_once(&mut ask, &mut done, lang, &step);
                ask(&format!("shot \"$OUT/{name}.png\""), &mut done, &step, l.no, Want::Ok);
            }
            Kind::Read(file) => {
                let file = subst(file, data, out);
                let r = std::fs::read_to_string(&file).map_err(|e| e.to_string());
                done.push(Done { step: step.clone(), no: l.no, what: format!("read {}", Path::new(&file).file_name().unwrap_or_default().to_string_lossy()), ms: None, ok: r.is_ok(), note: r.as_ref().err().cloned().unwrap_or_default() });
                last = r.ok().map(|text| Response { code: 0, json: Some(table_json(&text)), text });
            }
            Kind::Expect { key, op, value } => {
                let what = format!("expect {key} {op} {value}");
                let (ok, note) = match &last {
                    Some(r) => check(r, key, op, &subst(value, data, out)),
                    None => (false, "no answer to check".into()),
                };
                done.push(Done { step: step.clone(), no: l.no, what, ms: None, ok, note });
            }
        }
        if app.0.try_wait().ok().flatten().is_some() {
            done.push(Done { step: step.clone(), no: l.no, what: "app".into(), ms: None, ok: false, note: "the app exited".into() });
            return done;
        }
    }
    let _ = send(&sock, vec!["quit".into()], |_| {});
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(5) && app.0.try_wait().ok().flatten().is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&sock);
    done
}

/// Which commands the workflows reach (consent ones need a person): how
/// many, of how many, and the ones not yet by group.
fn coverage(flows: &[Workflow]) -> (usize, usize, String) {
    // The runner itself sends these to every app.
    let mut used: std::collections::BTreeSet<String> = ["Lang", "Version", "Quit"].map(String::from).into();
    for w in flows {
        for l in &w.lines {
            if let Kind::Run(c) | Kind::Fail(c) | Kind::Warn(c) = &l.kind
                && let Ok(a) = vb_app::ctl::Action::line(c)
            {
                used.insert(format!("{:?}", a.verb));
            }
            if let Kind::Shot(_) = &l.kind {
                used.insert("Shot".into());
            }
        }
    }
    let all: Vec<_> = vb_app::ctl::Verb::ALL.iter().filter(|v| !v.spec().consent).collect();
    let hit = all.iter().filter(|v| used.contains(&format!("{v:?}"))).count();
    let mut text = String::new();
    for g in vb_app::ctl::Group::ALL {
        let miss: Vec<String> = all.iter().filter(|v| v.spec().group == *g && !used.contains(&format!("{v:?}"))).map(|v| format!("`{}`", v.spec().pattern)).collect();
        if !miss.is_empty() {
            text.push_str(&format!("- **{}**: {}\n", g.en(), miss.join(", ")));
        }
    }
    (hit, all.len(), text)
}

/// Switch the language before the first command (only once per app).
fn lang_once(ask: &mut impl FnMut(&str, &mut Vec<Done>, &str, usize, Want) -> Option<Response>, done: &mut Vec<Done>, lang: &str, step: &str) {
    if done.iter().any(|d| d.what.starts_with("lang ")) {
        return;
    }
    ask(&format!("lang {lang}"), done, step, 0, Want::Ok);
}

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// A TSV or CSV with a header line as `{"rows": [{column: value}…]}`.
fn table_json(text: &str) -> Value {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let head = lines.next().unwrap_or("");
    let sep = if head.contains('\t') { '\t' } else { ',' };
    let cols: Vec<&str> = head.split(sep).map(str::trim).collect();
    let rows: Vec<Value> = lines
        .map(|l| {
            let mut o = serde_json::Map::new();
            for (c, v) in cols.iter().zip(l.split(sep).map(str::trim)) {
                let v = v.parse::<f64>().map(Value::from).unwrap_or_else(|_| Value::String(v.to_string()));
                o.insert(c.to_string(), v);
            }
            Value::Object(o)
        })
        .collect();
    serde_json::json!({ "rows": rows })
}

fn check(r: &Response, key: &str, op: &str, want: &str) -> (bool, String) {
    let got: Value = if key == "text" {
        Value::String(r.text.clone())
    } else {
        let mut v = r.json.clone().unwrap_or(Value::Null);
        for part in key.split('.') {
            v = match (part, &v) {
                ("len", Value::Array(a)) => Value::from(a.len()),
                ("len", Value::String(s)) => Value::from(s.chars().count()),
                (p, Value::Array(a)) => p.parse::<usize>().ok().and_then(|i| a.get(i).cloned()).unwrap_or(Value::Null),
                (p, Value::Object(o)) => o.get(p).cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            };
        }
        v
    };
    let num = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()));
    let want_v: Value = serde_json::from_str(want).unwrap_or_else(|_| Value::String(want.to_string()));
    let ok = match op {
        "=" => got == want_v || num(&got).zip(num(&want_v)).is_some_and(|(a, b)| (a - b).abs() < 1e-6) || got.as_str() == Some(want),
        "!=" => got != want_v && got.as_str() != Some(want),
        "~" | "!~" => {
            let has = match &got {
                Value::String(s) => s.contains(want),
                v => v.to_string().contains(want),
            };
            has == (op == "~")
        }
        // A multiple of: `% 1` is a whole number (a label, not a blend).
        "%" => match (num(&got), num(&want_v)) {
            (Some(a), Some(b)) if b != 0.0 => ((a / b).round() * b - a).abs() < 1e-6,
            _ => false,
        },
        ">" | "<" | ">=" | "<=" => match (num(&got), num(&want_v)) {
            (Some(a), Some(b)) => match op {
                ">" => a > b,
                "<" => a < b,
                ">=" => a >= b,
                _ => a <= b,
            },
            _ => false,
        },
        _ => false,
    };
    let shown = match &got {
        Value::String(s) => first_line(s).to_string(),
        v => {
            let s = v.to_string();
            if s.chars().count() > 80 { format!("{}…", s.chars().take(80).collect::<String>()) } else { s }
        }
    };
    (ok, if ok { String::new() } else { format!("got {shown}") })
}

fn load(dir: &Path) -> Vec<Workflow> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).expect("bench/workflows").flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "vbw")).collect();
    files.sort();
    files
        .iter()
        .map(|f| {
            let stem = f.file_stem().unwrap().to_string_lossy().to_string();
            let id = stem.split('-').next().unwrap_or(&stem).to_string();
            let mut w = Workflow { id, title: stem.clone(), needs: Vec::new(), heavy: false, config: Vec::new(), lines: Vec::new() };
            for (i, raw) in std::fs::read_to_string(f).expect("read workflow").lines().enumerate() {
                let no = i + 1;
                let s = raw.trim();
                if let Some(name) = s.strip_prefix("## ") {
                    w.lines.push(Line { no, kind: Kind::Step(name.trim().to_string()) });
                    continue;
                }
                if s.is_empty() || s.starts_with('#') {
                    continue;
                }
                let (head, rest) = s.split_once(char::is_whitespace).map(|(a, b)| (a, b.trim())).unwrap_or((s, ""));
                let kind = match head {
                    "title" => {
                        w.title = rest.to_string();
                        continue;
                    }
                    "heavy" => {
                        w.heavy = true;
                        continue;
                    }
                    "copy" => {
                        let words = vb_app::ctl::split_line(rest).unwrap_or_default();
                        let mut p = words.iter().map(String::as_str);
                        Kind::Copy(p.next().unwrap_or("").into(), p.next().unwrap_or("").into())
                    }
                    "needs" => {
                        w.needs.push(rest.to_string());
                        continue;
                    }
                    "config" => {
                        let (name, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                        w.config.push((name.to_string(), text.trim().to_string()));
                        continue;
                    }
                    "fail" => Kind::Fail(rest.to_string()),
                    "warn" => Kind::Warn(rest.to_string()),
                    "synth" => {
                        let words = vb_app::ctl::split_line(rest).unwrap_or_default();
                        Kind::Synth(words[0].clone(), words.get(1).cloned().expect("synth KIND TO"))
                    }
                    "cut" => {
                        let words = vb_app::ctl::split_line(rest).unwrap_or_default();
                        let p: Vec<&str> = words.iter().map(String::as_str).collect();
                        Kind::Cut(p[0].into(), p[1].into(), p[2].parse().expect("cut FROM TO BYTES"))
                    }
                    "write" => {
                        let (to, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                        Kind::Write(to.into(), text.trim().replace("\\n", "\n"))
                    }
                    "truth-course" => {
                        let words = vb_app::ctl::split_line(rest).unwrap_or_default();
                        let n = |i: usize| words.get(i).and_then(|x| x.parse::<usize>().ok()).unwrap_or_else(|| panic!("{}:{no}: truth-course FILE I J K", f.display()));
                        Kind::TruthCourse { file: words[0].clone(), ijk: [n(1), n(2), n(3)] }
                    }
                    "truth" => {
                        // truth FILE I J K [--layer N] [--frame K]
                        let words = vb_app::ctl::split_line(rest).unwrap_or_default();
                        let p: Vec<&str> = words.iter().map(String::as_str).collect();
                        let n = |i: usize| p.get(i).and_then(|x| x.parse::<usize>().ok()).unwrap_or_else(|| panic!("{}:{no}: truth FILE I J K [--layer N] [--frame K]", f.display()));
                        let flag = |name: &str| p.iter().position(|x| *x == name).map(|i| n(i + 1));
                        Kind::Truth { file: p[0].into(), ijk: [n(1), n(2), n(3)], layer: flag("--layer"), frame: flag("--frame").unwrap_or(1) }
                    }
                    "shot" => Kind::Shot(rest.to_string()),
                    "read" => Kind::Read(rest.to_string()),
                    "expect" => {
                        let mut p = rest.splitn(3, char::is_whitespace);
                        let (key, op, value) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or("").trim());
                        assert!(
                            ["=", "!=", ">", "<", ">=", "<=", "~", "!~", "%"].contains(&op),
                            "{}:{no}: expect KEY OP VALUE (OP one of = != > < >= <= ~ !~ %)",
                            f.display()
                        );
                        Kind::Expect { key: key.into(), op: op.into(), value: value.into() }
                    }
                    _ => Kind::Run(s.to_string()),
                };
                w.lines.push(Line { no, kind });
            }
            w
        })
        .collect()
}

fn subst(s: &str, data: &Path, out: &Path) -> String {
    let target = data.parent().and_then(Path::parent).unwrap_or(data);
    s.replace("$DATA", &data.display().to_string())
        .replace("$TARGET", &target.display().to_string())
        .replace("$OUT", &out.display().to_string())
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}

fn chrono_stamp() -> String {
    let out = Command::new("date").arg("+%Y%m%d-%H%M%S").output().ok();
    out.and_then(|o| String::from_utf8(o.stdout).ok()).map(|s| s.trim().to_string()).unwrap_or_else(|| "run".into())
}

fn machine() -> String {
    let sh = |c: &str, a: &[&str]| Command::new(c).args(a).output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).map(|s| s.trim().to_string()).unwrap_or_default();
    let cpu = sh("sysctl", &["-n", "machdep.cpu.brand_string"]);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let rev = sh("git", &["rev-parse", "--short", "HEAD"]);
    let dirty = if sh("git", &["status", "--porcelain", "--untracked-files=no"]).is_empty() { "" } else { " (uncommitted changes)" };
    format!("{} · {cores} threads · {} · commit {rev}{dirty}", if cpu.is_empty() { std::env::consts::ARCH.to_string() } else { cpu }, std::env::consts::OS)
}

/// A NIfTI-1 reader of its own, sharing no code with the app, so the app's
/// orientation and scaling are checked against the file and not against
/// themselves. Scanner position from the sform (or the qform when the sform
/// code is 0), value scaled by scl_slope / scl_inter.
mod truth {
    use std::io::Read;
    use std::path::Path;

    pub fn sample(path: &Path, ijk: [usize; 3], frame: usize) -> Result<([f64; 3], f64), String> {
        let name = path.to_string_lossy().to_ascii_lowercase();
        at(&load(path)?, name.ends_with(".mgz") || name.ends_with(".mgh"), ijk, frame)
    }

    /// Every frame at one voxel, read once.
    pub fn series(path: &Path, ijk: [usize; 3]) -> Result<([f64; 3], Vec<f64>), String> {
        let name = path.to_string_lossy().to_ascii_lowercase();
        let mgh = name.ends_with(".mgz") || name.ends_with(".mgh");
        let raw = load(path)?;
        let (mm, first) = at(&raw, mgh, ijk, 1)?;
        let mut out = vec![first];
        while let Ok((_, v)) = at(&raw, mgh, ijk, out.len() + 1) {
            out.push(v);
        }
        Ok((mm, out))
    }

    fn load(path: &Path) -> Result<Vec<u8>, String> {
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        std::io::BufReader::new(f).read_to_end(&mut raw).map_err(|e| e.to_string())?;
        if raw.starts_with(&[0x1f, 0x8b]) {
            let mut out = Vec::new();
            flate2::read::MultiGzDecoder::new(&raw[..]).read_to_end(&mut out).map_err(|e| e.to_string())?;
            raw = out;
        }
        Ok(raw)
    }

    fn at(raw: &[u8], is_mgh: bool, ijk: [usize; 3], frame: usize) -> Result<([f64; 3], f64), String> {
        if is_mgh {
            return mgh(raw, ijk, frame);
        }
        if raw.len() < 348 {
            return Err("short file".into());
        }
        let le = i32::from_le_bytes(raw[0..4].try_into().unwrap()) == 348;
        let i16_ = |o: usize| { let b = [raw[o], raw[o + 1]]; if le { i16::from_le_bytes(b) } else { i16::from_be_bytes(b) } };
        let f32_ = |o: usize| { let b: [u8; 4] = raw[o..o + 4].try_into().unwrap(); if le { f32::from_le_bytes(b) } else { f32::from_be_bytes(b) } };
        // Everything past the third dimension counts as frames (5D too).
        let nd = (i16_(40).clamp(1, 7)) as usize;
        let mut dim: Vec<usize> = (0..3).map(|i| i16_(40 + 2 * (i + 1)).max(1) as usize).collect();
        dim.push((4..=nd.max(3)).map(|i| i16_(40 + 2 * i).max(1) as usize).product::<usize>().max(1));
        let (dt, bitpix) = (i16_(70), i16_(72) as usize);
        let pixdim: Vec<f64> = (0..8).map(|i| f32_(76 + 4 * i) as f64).collect();
        let off = f32_(108) as usize;
        let (slope, inter) = (f32_(112) as f64, f32_(116) as f64);
        let (qcode, scode) = (i16_(252), i16_(254));
        if ijk.iter().zip(&dim).any(|(a, d)| a >= d) {
            return Err(format!("{ijk:?} outside {:?}", &dim[..3]));
        }
        let p = [ijk[0] as f64, ijk[1] as f64, ijk[2] as f64];
        let mm = if scode > 0 {
            let row = |o: usize| [f32_(o) as f64, f32_(o + 4) as f64, f32_(o + 8) as f64, f32_(o + 12) as f64];
            let r = [row(280), row(296), row(312)];
            r.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3])
        } else if qcode > 0 {
            let (b, c, d) = (f32_(256) as f64, f32_(260) as f64, f32_(264) as f64);
            let a = (1.0 - (b * b + c * c + d * d)).max(0.0).sqrt();
            let q = if pixdim[0] < 0.0 { -1.0 } else { 1.0 };
            let m = [
                [a * a + b * b - c * c - d * d, 2.0 * (b * c - a * d), 2.0 * (b * d + a * c)],
                [2.0 * (b * c + a * d), a * a + c * c - b * b - d * d, 2.0 * (c * d - a * b)],
                [2.0 * (b * d - a * c), 2.0 * (c * d + a * b), a * a + d * d - c * c - b * b],
            ];
            let s = [p[0] * pixdim[1], p[1] * pixdim[2], p[2] * pixdim[3] * q];
            let t = [f32_(268) as f64, f32_(272) as f64, f32_(276) as f64];
            [0, 1, 2].map(|r| m[r][0] * s[0] + m[r][1] * s[1] + m[r][2] * s[2] + t[r])
        } else {
            [p[0] * pixdim[1], p[1] * pixdim[2], p[2] * pixdim[3]]
        };
        if frame == 0 || frame > dim[3] {
            return Err(format!("frame {frame} outside 1–{}", dim[3]));
        }
        let n = ijk[0] + dim[0] * (ijk[1] + dim[1] * (ijk[2] + dim[2] * (frame - 1)));
        let at = off + n * bitpix / 8;
        let b = raw.get(at..at + bitpix / 8).ok_or("data short")?;
        let pick = |n: usize| -> [u8; 8] { let mut x = [0u8; 8]; x[..n].copy_from_slice(&b[..n]); if !le { x[..n].reverse(); } x };
        let v = match dt {
            2 => b[0] as f64,
            256 => b[0] as i8 as f64,
            4 => i16::from_le_bytes(pick(2)[..2].try_into().unwrap()) as f64,
            512 => u16::from_le_bytes(pick(2)[..2].try_into().unwrap()) as f64,
            8 => i32::from_le_bytes(pick(4)[..4].try_into().unwrap()) as f64,
            768 => u32::from_le_bytes(pick(4)[..4].try_into().unwrap()) as f64,
            16 => f32::from_le_bytes(pick(4)[..4].try_into().unwrap()) as f64,
            64 => f64::from_le_bytes(pick(8)),
            _ => return Err(format!("datatype {dt}")),
        };
        let v = if slope != 0.0 && slope.is_finite() { v * slope + inter } else { v };
        Ok((mm, v))
    }

    /// FreeSurfer MGH: big-endian, vox2ras from the direction cosines, the
    /// spacing and the centre (c_ras at voxel dims/2).
    fn mgh(raw: &[u8], ijk: [usize; 3], frame: usize) -> Result<([f64; 3], f64), String> {
        if raw.len() < 284 {
            return Err("short file".into());
        }
        let i32_ = |o: usize| i32::from_be_bytes(raw[o..o + 4].try_into().unwrap());
        let f32_ = |o: usize| f32::from_be_bytes(raw[o..o + 4].try_into().unwrap()) as f64;
        let dim = [i32_(4) as usize, i32_(8) as usize, i32_(12) as usize, i32_(16).max(1) as usize];
        let ty = i32_(20);
        let sp = [f32_(30), f32_(34), f32_(38)];
        let mdc: Vec<f64> = (0..9).map(|i| f32_(42 + 4 * i)).collect(); // x_ras, y_ras, z_ras columns
        let c = [f32_(78), f32_(82), f32_(86)];
        if ijk.iter().zip(&dim).any(|(a, d)| a >= d) || frame == 0 || frame > dim[3] {
            return Err(format!("{ijk:?} frame {frame} outside {dim:?}"));
        }
        let m = |r: usize, k: usize| mdc[3 * k + r] * sp[k];
        let centre = [dim[0] as f64 / 2.0, dim[1] as f64 / 2.0, dim[2] as f64 / 2.0];
        let p = [ijk[0] as f64, ijk[1] as f64, ijk[2] as f64];
        let mm = [0, 1, 2].map(|r| c[r] + (0..3).map(|k| m(r, k) * (p[k] - centre[k])).sum::<f64>());
        let size = match ty { 0 => 1, 4 => 2, 1 | 3 => 4, _ => return Err(format!("MGH type {ty}")) };
        let n = ijk[0] + dim[0] * (ijk[1] + dim[1] * (ijk[2] + dim[2] * (frame - 1)));
        let b = raw.get(284 + n * size..284 + (n + 1) * size).ok_or("data short")?;
        let v = match ty {
            0 => b[0] as f64,
            4 => i16::from_be_bytes([b[0], b[1]]) as f64,
            1 => i32::from_be_bytes(b.try_into().unwrap()) as f64,
            _ => f32::from_be_bytes(b.try_into().unwrap()) as f64,
        };
        Ok((mm, v))
    }
}

/// Edge-case NIfTI-1 files written by the spec, each voxel's value a known
/// function of its index, so `truth` can check the app on them.
mod synth {
    use std::io::Write;
    use std::path::Path;

    pub const KINDS: &[&str] = &["oblique", "las", "qs-differ", "aniso", "nan", "slope", "f64", "i8", "2d", "5d", "tmap", "u8-gz", "shell-rim", "shell-bold"];

    /// The shell phantom: distance (mm) from the centre of a 32³ grid.
    /// White matter inside 6 mm, grey matter 6–12 mm, the CSF border
    /// 12–14 mm (a LAYNII rim: 2 inner, 3 grey, 1 outer); depth in the grey
    /// matter is (r − 6) / 6, so every layer's true radius is known.
    fn radius(i: usize, j: usize, k: usize) -> f64 {
        let d = |x: usize| x as f64 - 16.0;
        (d(i).powi(2) + d(j).powi(2) + d(k).powi(2)).sqrt()
    }

    /// (dims incl. frames, datatype, bitpix, pixdim, srow (None: qform only), qform offset, slope/inter)
    struct Spec {
        dim: Vec<usize>,
        dt: i16,
        bits: i16,
        pix: [f32; 3],
        srow: Option<[[f32; 4]; 3]>,
        qoff: [f32; 3],
        scl: (f32, f32),
        gz: bool,
    }

    fn value(kind: &str, i: usize, j: usize, k: usize, t: usize) -> f64 {
        let base = (i * 7 + j * 13 + k * 29 + t * 31) % 200;
        match kind {
            "i8" => base as f64 - 100.0,
            "nan" if (i + j + k).is_multiple_of(17) => f64::NAN,
            "nan" if (i + j + k).is_multiple_of(19) => f64::INFINITY,
            "f64" => base as f64 + 0.125,
            "tmap" => base as f64 / 20.0 - 5.0,
            "shell-rim" => match radius(i, j, k) {
                r if r < 6.0 => 2.0,
                r if r < 12.0 => 3.0,
                r if r < 14.0 => 1.0,
                _ => 0.0,
            },
            // 5 per mm of radius, 50 per frame: a layer's mean in frame t
            // lies between 100 + 5·r_in + 50·t and 100 + 5·r_out + 50·t.
            "shell-bold" => 100.0 + 5.0 * radius(i, j, k) + 50.0 * t as f64,
            _ => base as f64,
        }
    }

    pub fn write(kind: &str, to: &Path) -> Result<(), String> {
        let rot = |deg: f32| { let r = deg.to_radians(); (r.cos(), r.sin()) };
        let (c, s) = rot(20.0);
        let (c2, s2) = rot(15.0);
        let mut sp = Spec { dim: vec![40, 48, 36, 1], dt: 4, bits: 16, pix: [1.0; 3], srow: Some([[1.0, 0.0, 0.0, -20.0], [0.0, 1.0, 0.0, -30.0], [0.0, 0.0, 1.0, -10.0]]), qoff: [0.0; 3], scl: (1.0, 0.0), gz: false };
        match kind {
            // Rotated 20° about z then 15° about x, 1.2 mm voxels.
            "oblique" => {
                let z = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
                let x = [[1.0, 0.0, 0.0], [0.0, c2, -s2], [0.0, s2, c2]];
                let m: Vec<[f32; 3]> = (0..3).map(|r| [0, 1, 2].map(|cc| (0..3).map(|q| x[r][q] * z[q][cc]).sum::<f32>() * 1.2)).collect();
                sp.pix = [1.2; 3];
                sp.srow = Some([[m[0][0], m[0][1], m[0][2], 12.0], [m[1][0], m[1][1], m[1][2], -40.0], [m[2][0], m[2][1], m[2][2], 5.0]]);
            }
            // Radiological: i runs right to left.
            "las" => sp.srow = Some([[-1.0, 0.0, 0.0, 20.0], [0.0, 1.0, 0.0, -30.0], [0.0, 0.0, 1.0, -10.0]]),
            // qform and sform disagree by 50 mm: the sform is the one to use.
            "qs-differ" => sp.qoff = [30.0, -30.0, -10.0],
            "aniso" => {
                sp.pix = [0.5, 0.5, 3.0];
                sp.srow = Some([[0.5, 0.0, 0.0, -10.0], [0.0, 0.5, 0.0, -12.0], [0.0, 0.0, 3.0, -50.0]]);
            }
            "nan" | "tmap" => (sp.dt, sp.bits) = (16, 32),
            "slope" => sp.scl = (0.5, -100.0),
            "f64" => (sp.dt, sp.bits) = (64, 64),
            "i8" => (sp.dt, sp.bits) = (256, 8),
            "2d" => sp.dim = vec![64, 64, 1, 1],
            "5d" => sp.dim = vec![16, 16, 16, 1, 3],
            "u8-gz" => {
                (sp.dt, sp.bits) = (2, 8);
                sp.gz = true;
            }
            "shell-rim" => {
                sp.dim = vec![32, 32, 32, 1];
                (sp.dt, sp.bits) = (2, 8);
            }
            "shell-bold" => {
                sp.dim = vec![32, 32, 32, 4];
                (sp.dt, sp.bits) = (16, 32);
            }
            _ => return Err(format!("no synth kind {kind} ({})", KINDS.join(" "))),
        }
        let mut h = vec![0u8; 352];
        let put16 = |h: &mut Vec<u8>, o: usize, v: i16| h[o..o + 2].copy_from_slice(&v.to_le_bytes());
        let putf = |h: &mut Vec<u8>, o: usize, v: f32| h[o..o + 4].copy_from_slice(&v.to_le_bytes());
        h[0..4].copy_from_slice(&348i32.to_le_bytes());
        put16(&mut h, 40, sp.dim.len() as i16);
        for (n, d) in sp.dim.iter().enumerate() {
            put16(&mut h, 42 + 2 * n, *d as i16);
        }
        if sp.dim.len() == 4 && sp.dim[3] == 1 {
            put16(&mut h, 40, if sp.dim[2] == 1 { 2 } else { 3 });
        }
        put16(&mut h, 70, sp.dt);
        put16(&mut h, 72, sp.bits);
        putf(&mut h, 76, 1.0);
        for (n, p) in sp.pix.iter().enumerate() {
            putf(&mut h, 80 + 4 * n, *p);
        }
        putf(&mut h, 92, 1.0);
        putf(&mut h, 108, 352.0);
        putf(&mut h, 112, sp.scl.0);
        putf(&mut h, 116, sp.scl.1);
        h[123] = 10;
        put16(&mut h, 252, 1);
        for (n, q) in sp.qoff.iter().enumerate() {
            putf(&mut h, 268 + 4 * n, *q);
        }
        if let Some(r) = sp.srow {
            put16(&mut h, 254, 1);
            for (row, o) in r.iter().zip([280, 296, 312]) {
                for (n, x) in row.iter().enumerate() {
                    putf(&mut h, o + 4 * n, *x);
                }
            }
        }
        h[344..348].copy_from_slice(b"n+1\0");
        let frames: usize = sp.dim[3..].iter().product();
        let (d0, d1, d2) = (sp.dim[0], sp.dim[1], sp.dim[2]);
        for t in 0..frames {
            for k in 0..d2 {
                for j in 0..d1 {
                    for i in 0..d0 {
                        // Stored so that slope · stored + inter = value.
                        let v = (value(kind, i, j, k, t) - sp.scl.1 as f64) / sp.scl.0 as f64;
                        match sp.dt {
                            2 => h.push(v as u8),
                            256 => h.push(v as i8 as u8),
                            4 => h.extend((v as i16).to_le_bytes()),
                            16 => h.extend((v as f32).to_le_bytes()),
                            _ => h.extend(v.to_le_bytes()),
                        }
                    }
                }
            }
        }
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        if sp.gz {
            let f = std::fs::File::create(to).map_err(|e| e.to_string())?;
            let mut z = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
            z.write_all(&h).and_then(|_| z.finish().map(|_| ())).map_err(|e| e.to_string())
        } else {
            std::fs::write(to, &h).map_err(|e| e.to_string())
        }
    }
}

/// A file, or a folder with everything in it.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}
