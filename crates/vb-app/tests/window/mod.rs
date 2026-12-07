//! The real window, driven through `voxelbase ctl`: launched in the
//! background (VOXELBASE_BACKGROUND, so the person at the machine keeps
//! their screen), input sent as `input …` commands, the screen read with
//! `shot --device`. The same on macOS and on Linux; nothing but the app.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use vb_app::ctl_wire::{send, Response};
use vb_render::Image;

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Win {
    sock: PathBuf,
    shot: PathBuf,
    /// Device pixels per logical pixel (2 on a Retina Mac).
    pub scale: f64,
    _app: Kill,
}

impl Win {
    /// The app at `size` logical pixels, its files in `dir`.
    pub fn open(size: (u32, u32), args: &[&str], dir: &Path, env: &[(&str, &str)]) -> Self {
        std::fs::create_dir_all(dir).unwrap();
        // Unix socket paths are short: in the temp folder, by process and folder.
        let tag: String = dir
            .file_name()
            .map(|n| n.to_string_lossy().chars().rev().take(24).collect())
            .unwrap_or_default();
        let sock = std::env::temp_dir().join(format!("vbw-{}-{tag}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let app = Kill(
            Command::new(env!("CARGO_BIN_EXE_voxelbase"))
                .args(["--ctl", "--size", &format!("{}x{}", size.0, size.1)])
                .args(args)
                .env("VOXELBASE_CTL", &sock)
                .env("VOXELBASE_BACKGROUND", "1")
                .env("XDG_RUNTIME_DIR", dir)
                .env("VOXELBASE_CONFIG", dir.join("config"))
                // The CPU renderer is the reference for pixels (board GPU3D).
                .env("VOXELBASE_3D", "cpu")
                .env("VOXELBASE_CACHE", dir.join("cache"))
                .env("VOXELBASE_REDUCED_MOTION", "1")
                .env("RUST_BACKTRACE", "1")
                .envs(env.iter().copied())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("voxelbase"),
        );
        let t = Instant::now();
        while send(&sock, vec!["version".into()], |_| {}).is_err() {
            assert!(t.elapsed() < Duration::from_secs(30), "the app did not answer on its ctl socket");
            sleep(Duration::from_millis(100));
        }
        let mut w = Win {
            sock,
            shot: dir.join("shot.png"),
            scale: 1.0,
            _app: app,
        };
        w.ctl(&["wait"]);
        w.scale = w
            .ctl(&["status"])
            .json
            .and_then(|j| j["scale"].as_f64())
            .unwrap_or(1.0);
        w
    }

    /// The window's size in logical pixels, as it came out (macOS may
    /// round an odd size up).
    pub fn size(&self) -> (u32, u32) {
        let j = self.ctl(&["status"]).json.unwrap_or_default();
        let v = |i: usize| j["window_size"][i].as_f64().unwrap_or(0.0).round() as u32;
        (v(0), v(1))
    }

    /// One `voxelbase ctl` command; it must not be refused.
    pub fn ctl(&self, words: &[&str]) -> Response {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let r = send(&self.sock, words.clone(), |_| {}).unwrap_or_else(|e| panic!("ctl {words:?}: {e:?}"));
        assert!(r.code != 1, "ctl {words:?}: {}", r.text);
        r
    }

    fn input(&self, words: &[&str]) {
        let mut all = vec!["input"];
        all.extend_from_slice(words);
        self.ctl(&all);
    }

    pub fn move_to(&self, x: u32, y: u32) {
        self.input(&["move", &x.to_string(), &y.to_string()]);
    }

    pub fn click(&self, x: u32, y: u32) {
        self.input(&["click", &x.to_string(), &y.to_string()]);
    }

    /// Click with modifiers held (`shift`, `alt`, `ctrl`, `cmd`, joined by `+`).
    pub fn click_with(&self, mods: &str, x: u32, y: u32) {
        self.input(&["click", &x.to_string(), &y.to_string(), "--mods", mods]);
    }

    /// Wheel `n` notches: positive up (towards the top), negative down.
    pub fn wheel(&self, x: u32, y: u32, n: i32) {
        self.input(&["wheel", &x.to_string(), &y.to_string(), &n.to_string()]);
    }

    /// Press at the first point, move through the rest with the button
    /// held, release at the last (`right`: the secondary button).
    pub fn drag_through(&self, points: &[(u32, u32)], right: bool, mods: &str) {
        let s = |v: u32| v.to_string();
        let mut extra: Vec<&str> = Vec::new();
        if right {
            extra.push("--right");
        }
        if !mods.is_empty() {
            extra.extend_from_slice(&["--mods", mods]);
        }
        let (x, y) = points[0];
        let mut down = vec!["move", &s(x), &s(y)].into_iter().map(String::from).collect::<Vec<_>>();
        self.input(&down.iter().map(String::as_str).collect::<Vec<_>>());
        down = ["down", &s(x), &s(y)].into_iter().map(String::from).collect();
        down.extend(extra.iter().map(|e| e.to_string()));
        self.input(&down.iter().map(String::as_str).collect::<Vec<_>>());
        for &(x, y) in &points[1..] {
            let mut m: Vec<String> = ["move", &s(x), &s(y), "--held"].into_iter().map(String::from).collect();
            if right {
                m.push("--right".into());
            }
            if !mods.is_empty() {
                m.extend(["--mods".to_string(), mods.to_string()]);
            }
            self.input(&m.iter().map(String::as_str).collect::<Vec<_>>());
        }
        let (x, y) = points[points.len() - 1];
        let mut up: Vec<String> = ["up", &s(x), &s(y)].into_iter().map(String::from).collect();
        up.extend(extra.iter().map(|e| e.to_string()));
        self.input(&up.iter().map(String::as_str).collect::<Vec<_>>());
    }

    /// A key chord as ctl names it (`equal`, `alt-down`, `cmd-z`, `9`).
    pub fn key(&self, k: &str) {
        self.input(&["key", k]);
    }

    /// The window in device pixels, once the screen has settled.
    pub fn capture(&self) -> Image {
        let path = self.shot.display().to_string();
        self.ctl(&["shot", &path, "--device"]);
        Image::load_png(&self.shot).expect("capture")
    }
}

/// The app's layout for a `w`×`h` logical window at `scale`, in device
/// pixels. macOS keeps a strip free at the top for the traffic lights.
pub fn layout(w: u32, h: u32, scale: f64) -> vb_app::Layout {
    let inset = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };
    let (dw, dh) = ((w as f64 * scale).round() as u32, (h as f64 * scale).round() as u32);
    vb_app::Layout::with_options(dw, dh, scale, false, inset, 0.0)
}

/// An X keysym chord (`ctrl+shift+z`, `Escape`, `grave`) as a ctl key
/// (`cmd-shift-z`, `escape`, `` ` ``). `ctrl` and `super` are the platform's
/// primary modifier: ⌘ on macOS, Ctrl elsewhere.
pub fn key_name(k: &str) -> String {
    let primary = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    k.split('+')
        .map(|p| match p {
            "ctrl" | "super" => primary.to_string(),
            "Escape" => "escape".into(),
            "Return" => "enter".into(),
            "BackSpace" => "backspace".into(),
            "Tab" => "tab".into(),
            "grave" => "`".into(),
            "semicolon" => ";".into(),
            "equal" => "=".into(),
            "plus" => "+".into(),
            "minus" => "-".into(),
            "backslash" => "\\".into(),
            "bracketleft" => "[".into(),
            "bracketright" => "]".into(),
            "Up" | "Down" | "Left" | "Right" | "Home" | "End" => p.to_ascii_lowercase(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("-")
}
