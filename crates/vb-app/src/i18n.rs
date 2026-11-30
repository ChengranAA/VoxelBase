//! Interface language for the words the library makes (notices, issue
//! descriptions, "5 minutes ago"). The shell sets it from its settings;
//! Chinese is the default.
//!
//! Every user-facing string with Chinese in it goes through [`tr`] (or an
//! `if english()` pair for formatted text); `tests/i18n.rs` checks that.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Switch the interface language.
pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

/// Whether the interface is in English.
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// The string for the interface language.
pub fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    pick(english(), zh, en)
}

fn pick<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

/// Default label names (made by `vb_seg::table`) in the interface
/// language. Names are data shared with collaborators, so they are kept as
/// written and only translated for display; a name someone typed is shown
/// as it is.
pub fn label_name(name: &str) -> std::borrow::Cow<'_, str> {
    if !english() {
        return name.into();
    }
    let fixed = match name {
        "CSF 边界" => Some("CSF boundary"),
        "WM 边界" => Some("WM boundary"),
        "灰质 GM" => Some("Gray matter"),
        "背景" => Some("Background"),
        _ => None,
    };
    if let Some(en) = fixed {
        return en.into();
    }
    match name.strip_prefix("标签 ") {
        Some(n) if n.parse::<u16>().is_ok() => format!("Label {n}").into(),
        _ => name.into(),
    }
}

/// `s` cut to about `units` Latin letters of width (a Chinese character
/// counts two), with "…" when cut: Chinese and English names take the
/// same room.
pub fn clip(s: &str, units: usize) -> String {
    let width = |c: char| if c.is_ascii() { 1 } else { 2 };
    if s.chars().map(width).sum::<usize>() <= units {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 1; // the ellipsis
    for c in s.chars() {
        used += width(c);
        if used > units {
            break;
        }
        out.push(c);
    }
    format!("{}…", out.trim_end())
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
}

/// Never at the start of a line.
fn closing(c: char) -> bool {
    "，。、；：！？）」』〉》】”’…·,.;:!?)]}%".contains(c)
}

/// Never at the end of a line.
fn opening(c: char) -> bool {
    "（「『〈《【“‘([{".contains(c)
}

/// `text` cut where a line may break, for wrapping it piece by piece.
/// A break may fall after a space or between Chinese characters, but
/// never before closing punctuation (，。） …) or after an opening one,
/// and never at a non-breaking space (U+00A0), which holds groups such as
/// "(B / A / G)" together.
pub fn chunks(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev: Option<char> = None;
    for c in text.chars() {
        if let Some(p) = prev {
            let breaks = if c == ' ' || c == '\u{A0}' || p == '\u{A0}' {
                false
            } else if p == ' ' {
                true
            } else if closing(c) || opening(p) {
                false
            } else {
                is_cjk(p) || is_cjk(c)
            };
            if breaks && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.push(c);
        prev = Some(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_by_default() {
        assert_eq!(pick(false, "刚刚", "just now"), "刚刚");
        assert_eq!(pick(true, "刚刚", "just now"), "just now");
    }

    #[test]
    fn clip_counts_chinese_double() {
        assert_eq!(clip("灰质 GM", 12), "灰质 GM");
        assert_eq!(clip("Gray matter", 12), "Gray matter");
        assert_eq!(clip("Superior temporal", 12), "Superior te…");
        assert_eq!(clip("左侧颞上回皮层", 12), "左侧颞上回…");
    }

    #[test]
    fn chinese_punctuation_stays_with_its_word() {
        let c = chunks("没有记录，同事会收到（提醒）。");
        assert!(
            c.iter().all(|p| !p.starts_with(['，', '）', '。'])),
            "{c:?}"
        );
        assert!(c.iter().all(|p| !p.ends_with('（')), "{c:?}");
        assert!(c.contains(&"录，".to_string()), "{c:?}");
        assert_eq!(c.concat(), "没有记录，同事会收到（提醒）。");
    }

    #[test]
    fn english_breaks_at_spaces_but_not_held_ones() {
        let c = chunks("Choose a tool (B\u{A0}/\u{A0}A) to edit.");
        assert_eq!(
            c,
            [
                "Choose ",
                "a ",
                "tool ",
                "(B\u{A0}/\u{A0}A) ",
                "to ",
                "edit."
            ]
        );
        // Mixed text: a break between Chinese and a Latin word.
        assert_eq!(chunks("按 Q 查看"), ["按 ", "Q ", "查", "看"]);
    }

    #[test]
    fn typed_names_stay() {
        // In Chinese nothing changes; English is checked through `pick`.
        assert_eq!(label_name("血管"), "血管");
        assert_eq!(label_name("灰质 GM"), "灰质 GM");
    }
}
