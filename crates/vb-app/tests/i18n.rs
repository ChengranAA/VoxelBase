//! Every Chinese string the interface shows has an English twin.
//!
//! Scans the library and the shell for string literals with Chinese in
//! them. Each must be
//! - the first argument of a `tr(zh, en)` call, or
//! - one side of a language switch: `english()` (or the `Language` match)
//!   within the few lines before it, or
//! - marked `// i18n: data` (stored names that are translated for display
//!   by `i18n::label_name`, the language's own name in the menu).
//!
//! The command table (`commands.rs`), the quick ring (`quick.rs`) and the
//! translation table itself (`i18n.rs`) keep their English names next to
//! the Chinese ones.

use std::path::Path;

fn cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
    })
}

fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// String literals with Chinese, outside comments and tests: (line, text).
fn chinese_literals(src: &str) -> Vec<(usize, String)> {
    let src = match src.find("#[cfg(test)]") {
        Some(i) => &src[..i],
        None => src,
    };
    let mut out = Vec::new();
    for (n, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        // Literals on this line (no raw strings or escaped quotes in the
        // shell's Chinese text).
        let mut rest = code;
        while let Some(a) = rest.find('"') {
            let Some(b) = rest[a + 1..].find('"') else {
                break;
            };
            let lit = &rest[a + 1..a + 1 + b];
            if cjk(lit) {
                out.push((n, lit.to_string()));
            }
            rest = &rest[a + 2 + b..];
        }
    }
    out
}

#[test]
fn chinese_text_has_english() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    files.sort();
    let mut missing = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy();
        // ctl.rs: the command table, each row its Chinese and English.
        if name == "commands.rs" || name == "quick.rs" || name == "i18n.rs" || name == "ctl.rs" {
            continue;
        }
        let src = std::fs::read_to_string(f).unwrap();
        let lines: Vec<&str> = src.lines().collect();
        for (n, lit) in chinese_literals(&src) {
            let line = lines[n];
            if line.contains("// i18n:") {
                continue;
            }
            // `tr(` right before the literal, on this line or the last.
            let before = format!("{}{}", if n > 0 { lines[n - 1] } else { "" }, line);
            let head = &before[..before.find(&format!("\"{lit}\"")).unwrap_or(0)];
            let head = head.trim_end();
            // `tr(zh, en)`, and `CtlError::failed(zh, en)` (command-line
            // answers carry both and pick by the app's language).
            let tight: String = head.chars().filter(|c| !c.is_whitespace()).collect();
            if head.ends_with("tr(") || head.ends_with("failed(") || tight.ends_with("failed(format!(") {
                continue;
            }
            // A language switch just above.
            let from = n.saturating_sub(14);
            if lines[from..n]
                .iter()
                .any(|l| l.contains("english()") || l.contains("Language::"))
            {
                continue;
            }
            missing.push(format!(
                "{}:{}: \"{lit}\"",
                f.strip_prefix(&root).unwrap().display(),
                n + 1
            ));
        }
    }
    assert!(
        missing.is_empty(),
        "Chinese text without an English twin (wrap it in tr(zh, en)):\n{}",
        missing.join("\n")
    );
}

#[test]
fn the_scan_sees_what_it_should() {
    let src = "let a = \"中文\";\n// \"注释\"\nlet b = tr(\"好\", \"ok\");\n#[cfg(test)]\nlet c = \"测试\";";
    let found: Vec<String> = chinese_literals(src).into_iter().map(|x| x.1).collect();
    assert_eq!(found, ["中文", "好"]);
}
