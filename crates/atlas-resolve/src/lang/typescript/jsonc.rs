//! A tolerant JSON reader for `tsconfig.json` and friends, which allow
//! `//` and `/* */` comments and trailing commas: both are removed, then
//! `serde_json` reads the rest. Strings are left exactly as written.

use serde_json::Value;

/// `text` without comments (each replaced by a space, newlines kept) and
/// without a comma that only whitespace or comments separate from a closing
/// `}` or `]`. A leading byte order mark is dropped.
pub(crate) fn strip(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let no_comments = strip_comments(text);
    strip_trailing_commas(&no_comments)
}

fn strip_comments(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut start = 0;
    while i < b.len() {
        match b[i] {
            b'"' => i = skip_string(b, i),
            b'/' if b.get(i + 1) == Some(&b'/') => {
                out.push_str(&text[start..i]);
                out.push(' ');
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                start = i;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                out.push_str(&text[start..i]);
                out.push(' ');
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    if b[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
                // An unclosed comment runs to the end.
                i = (i + 2).min(b.len());
                start = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(&text[start..]);
    out
}

/// The index just past the string that starts at `i` (a `"`), or the end
/// of the text for an unclosed string.
fn skip_string(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    b.len()
}

fn strip_trailing_commas(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut start = 0;
    while i < b.len() {
        match b[i] {
            b'"' => i = skip_string(b, i),
            b',' => {
                let mut j = i + 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if matches!(b.get(j), Some(b'}' | b']')) {
                    out.push_str(&text[start..i]);
                    start = i + 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    out.push_str(&text[start..]);
    out
}

/// Parse `text` as JSON with comments and trailing commas; `None` when it
/// is still not JSON.
pub(crate) fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(&strip(text)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn comments_and_trailing_commas() {
        let t = r#"{
  // line comment
  "compilerOptions": {
    /* block
       comment */ "baseUrl": ".",
    "paths": { "@/*": ["src/*",], },
  },
}"#;
        assert_eq!(
            parse(t),
            Some(json!({"compilerOptions": {"baseUrl": ".", "paths": {"@/*": ["src/*"]}}}))
        );
    }

    #[test]
    fn strings_are_untouched() {
        let t = r#"{"a": "http://x/*y*/", "b": "q\"//,}", "c": [1, ","]}"#;
        assert_eq!(
            parse(t),
            Some(json!({"a": "http://x/*y*/", "b": "q\"//,}", "c": [1, ","]}))
        );
    }

    #[test]
    fn bom_and_unclosed() {
        assert_eq!(parse("\u{feff}{\"a\": 1}"), Some(json!({"a": 1})));
        assert_eq!(parse("{\"a\": 1} /* open"), Some(json!({"a": 1})));
        assert_eq!(parse("{\"a\": "), None);
        assert_eq!(parse("{\"a\": \"open"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn comma_before_comment_then_close() {
        // The comment becomes a space first, so the comma is trailing.
        assert_eq!(parse("[1, // two\n]"), Some(json!([1])));
        assert_eq!(parse("[1, /* x */ ]"), Some(json!([1])));
    }
}
