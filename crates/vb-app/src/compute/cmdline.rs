//! Shell words: splitting a pasted ffs_autoproc command and joining one back
//! (POSIX quoting: single and double quotes, backslash, line continuations).

/// Split `line` into words as a POSIX shell would (no expansion). A leading
/// `ffs_autoproc` (or a path ending in it) is dropped. Err on an unclosed
/// quote.
pub fn split(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(n) => {
                    cur.push(n);
                    has = true;
                }
                None => {}
            },
            '\'' => {
                has = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(n) => cur.push(n),
                        None => return Err("unclosed '".into()),
                    }
                }
            }
            '"' => {
                has = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if matches!(chars.peek(), Some('"' | '\\' | '$' | '`')) => {
                            cur.push(chars.next().unwrap_or('\\'));
                        }
                        Some(n) => cur.push(n),
                        None => return Err("unclosed \"".into()),
                    }
                }
            }
            c if c.is_whitespace() => {
                if has {
                    words.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        words.push(cur);
    }
    if words.first().is_some_and(|w| w == "ffs_autoproc" || w.ends_with("/ffs_autoproc")) {
        words.remove(0);
    }
    Ok(words)
}

/// One word, quoted only when it needs it.
pub fn quote(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c)) {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', r"'\''"))
    }
}

pub fn join(words: &[String]) -> String {
    words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_split_and_join_back() {
        let line = "ffs_autoproc -bids_dir /data/ds-7T-loc -subject 01 \\\n -moco_opts \"-cost lpa\" -x 'a b'";
        let w = split(line).unwrap();
        assert_eq!(w, ["-bids_dir", "/data/ds-7T-loc", "-subject", "01", "-moco_opts", "-cost lpa", "-x", "a b"]);
        assert_eq!(split(&join(&w)).unwrap(), w);
        assert!(split("-a 'open").is_err());
        assert_eq!(quote("it's"), r"'it'\''s'");
    }
}
