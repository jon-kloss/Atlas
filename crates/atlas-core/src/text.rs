//! Words for the full-text index (decision 0029, story #315): one tokenizer
//! shared by the words written to the index and the words of a query, so
//! both sides agree.
//!
//! A token is a run of alphanumeric characters (`char::is_alphanumeric`);
//! everything else, `_` included, separates tokens. This is the split of
//! SQLite's `unicode61` tokenizer on all but a few characters (combining
//! marks that Rust counts as alphabetic, private-use characters), which the
//! query builder in `atlas-graph` guards against.
//!
//! An indexed word is a token, lower-cased, of [`MIN_WORD_BYTES`] to
//! [`MAX_WORD_BYTES`] bytes, plus the sub-words of a token written in
//! camel case or with digits (`parseJsonFile` gives `parsejsonfile`,
//! `parse`, `json`, `file`). A token over [`MAX_WORD_BYTES`] (a base64 blob,
//! a long hash) is dropped with its sub-words.

/// Shortest word kept: one-letter names (`i`, `x`) are not worth a row each.
/// A single CJK character is three bytes and kept.
pub const MIN_WORD_BYTES: usize = 2;

/// Longest token kept, in bytes of its lower-cased form.
pub const MAX_WORD_BYTES: usize = 64;

/// The tokens of `s`: runs of alphanumeric characters, as written.
pub fn tokens(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Upper,
    Lower,
    Digit,
    /// A letter without case (CJK, most other scripts).
    Other,
}

fn class(c: char) -> Class {
    if c.is_numeric() {
        Class::Digit
    } else if c.is_uppercase() {
        Class::Upper
    } else if c.is_lowercase() {
        Class::Lower
    } else {
        Class::Other
    }
}

/// The sub-words of one token, as written: split where lower case meets
/// upper case (`parseJson`), before the last capital of a run of capitals
/// followed by lower case (`HTTPServer` gives `HTTP`, `Server`), and between
/// digits and anything else (`utf8Decode` gives `utf`, `8`, `Decode`).
/// Calls `f` only when there are two or more.
pub fn sub_words(token: &str, mut f: impl FnMut(&str)) {
    let mut chars = token.char_indices().map(|(i, c)| (i, class(c))).peekable();
    let Some((_, mut prev)) = chars.next() else {
        return;
    };
    let mut start = 0;
    let mut cut_any = false;
    while let Some((at, cur)) = chars.next() {
        let next = chars.peek().map(|x| x.1);
        let cut = (prev == Class::Digit) != (cur == Class::Digit)
            || (prev == Class::Lower && cur == Class::Upper)
            || (prev == Class::Upper && cur == Class::Upper && next == Some(Class::Lower));
        if cut {
            f(&token[start..at]);
            start = at;
            cut_any = true;
        }
        prev = cur;
    }
    if cut_any {
        f(&token[start..]);
    }
}

/// Whether a lower-cased word is kept in the index.
pub fn keep(word: &str) -> bool {
    (MIN_WORD_BYTES..=MAX_WORD_BYTES).contains(&word.len())
}

/// The indexed words of one token, lower-cased, in order: the token, then
/// its sub-words. Nothing for a token over [`MAX_WORD_BYTES`]; returns
/// false then, so the caller can count it as cut.
pub fn token_words(token: &str, f: impl FnMut(&str)) -> bool {
    token_words_with(token, &mut String::new(), f)
}

/// [`token_words`] with a scratch buffer the caller keeps between calls.
pub fn token_words_with(token: &str, buf: &mut String, mut f: impl FnMut(&str)) -> bool {
    lower_into(token, buf);
    if buf.len() > MAX_WORD_BYTES {
        return false;
    }
    if keep(buf) {
        f(buf);
    }
    sub_words(token, |w| {
        lower_into(w, buf);
        if keep(buf) {
            f(buf);
        }
    });
    true
}

/// A word lower-cased the way the index writes it: per character, so a
/// final capital sigma gives `σ` (not `ς`, which `str::to_lowercase` gives
/// and `unicode61` does not fold). Query and index must agree.
pub fn lower(s: &str) -> String {
    let mut b = String::with_capacity(s.len());
    lower_into(s, &mut b);
    b
}

fn lower_into(s: &str, buf: &mut String) {
    buf.clear();
    if s.is_ascii() {
        buf.extend(s.chars().map(|c| c.to_ascii_lowercase()));
    } else {
        buf.extend(s.chars().flat_map(char::to_lowercase));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subs(t: &str) -> Vec<String> {
        let mut v = Vec::new();
        sub_words(t, |w| v.push(w.to_owned()));
        v
    }

    fn words(t: &str) -> Vec<String> {
        let mut v = Vec::new();
        for tok in tokens(t) {
            token_words(tok, |w| v.push(w.to_owned()));
        }
        v
    }

    #[test]
    fn splits_tokens_on_anything_not_alphanumeric() {
        let t: Vec<&str> = tokens("a_b::c(d) \"e\" f\0g é").collect();
        assert_eq!(t, ["a", "b", "c", "d", "e", "f", "g", "é"]);
    }

    #[test]
    fn sub_words_follow_case_and_digits() {
        assert_eq!(subs("parseJsonFile"), ["parse", "Json", "File"]);
        assert_eq!(subs("HTTPServer"), ["HTTP", "Server"]);
        assert_eq!(subs("utf8Decode"), ["utf", "8", "Decode"]);
        assert_eq!(subs("ParseJSON"), ["Parse", "JSON"]);
        assert!(subs("parse").is_empty());
        assert!(subs("API").is_empty());
        assert!(subs("数据库").is_empty());
    }

    #[test]
    fn words_are_lower_cased_and_filtered() {
        assert_eq!(
            words("parseJsonFile x HTTPServer"),
            [
                "parsejsonfile",
                "parse",
                "json",
                "file",
                "httpserver",
                "http",
                "server"
            ]
        );
        // Single-letter sub-words and tokens are dropped; long tokens go whole.
        assert_eq!(words("utf8 i"), ["utf8", "utf"]);
        let long = "a".repeat(65);
        assert!(words(&format!("{long}Bc")).is_empty());
        assert!(!token_words(&long, |_| {}));
        assert_eq!(words("数据"), ["数据"]);
    }
}
