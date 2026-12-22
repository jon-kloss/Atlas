//! Shared subset for schema files, migrations and literal client queries.
//! Only the first target of a simple statement is supported. Skip unsupported
//! statements as a unit so text in comments, defaults and bodies is inert.

use atlas_core::EdgeKind::{Reads, Writes};
use tree_sitter::Point;

use super::{Evidence, Kind};

pub(super) fn scan(source: &str, position: Point, out: &mut Evidence<'_>) {
    let mut sql = Sql {
        rest: source,
        position,
    };
    while let Some(head) = sql.token() {
        if head == ";" {
            continue;
        }
        // A COPY data stream has no SQL statement boundaries.
        if head.eq_ignore_ascii_case("copy") {
            break;
        }
        let effect = match head.to_ascii_lowercase().as_str() {
            "create" if sql.take("table") => {
                if sql.take("if") && !(sql.take("not") && sql.take("exists")) {
                    sql.skip_statement();
                    continue;
                }
                Writes
            }
            "alter" | "drop" if sql.take("table") => {
                if sql.take("if") && !sql.take("exists") {
                    sql.skip_statement();
                    continue;
                }
                Writes
            }
            "insert" if sql.take("into") => Writes,
            "update" => Writes,
            "delete" if sql.take("from") => Writes,
            "select" if sql.find_from() => Reads,
            _ => {
                sql.skip_statement();
                continue;
            }
        };
        sql.trivia();
        let position = sql.position;
        if let Some(name) = sql.token() {
            if name == ";" {
                continue;
            }
            // A suffix such as ://, @, or a template delimiter makes
            // the entire token unsuitable for a label.
            let boundary = sql
                .rest
                .as_bytes()
                .first()
                .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'(' | b';' | b','));
            sql.trivia();
            let function = effect == Reads && sql.rest.starts_with('(');
            if boundary
                && !function
                && !sql.rest.starts_with('.')
                && !["only", "if", "select", "set", "where", "values", "lateral"]
                    .iter()
                    .any(|word| name.eq_ignore_ascii_case(word))
            {
                out.push(Kind::Table, name, effect, position);
            }
        }
        sql.skip_statement();
    }
}

#[derive(Clone, Copy)]
struct Sql<'a> {
    rest: &'a str,
    position: Point,
}

impl<'a> Sql<'a> {
    fn advance(&mut self, bytes: usize) -> &'a str {
        let (text, rest) = self.rest.split_at(bytes);
        self.rest = rest;
        for b in text.bytes() {
            if b == b'\n' {
                self.position.row += 1;
                self.position.column = 0;
            } else {
                self.position.column += 1;
            }
        }
        text
    }

    fn trivia(&mut self) {
        loop {
            let space = self.rest.len() - self.rest.trim_start().len();
            self.advance(space);
            if self.rest.starts_with("--") {
                self.advance(self.rest.find('\n').unwrap_or(self.rest.len()));
            } else if self.rest.starts_with("/*") {
                let mut depth = 1;
                self.advance(2);
                while depth > 0 && !self.rest.is_empty() {
                    if self.rest.starts_with("/*") {
                        depth += 1;
                        self.advance(2);
                    } else if self.rest.starts_with("*/") {
                        depth -= 1;
                        self.advance(2);
                    } else {
                        self.advance(self.rest.chars().next().unwrap().len_utf8());
                    }
                }
            } else {
                break;
            }
        }
    }

    fn token(&mut self) -> Option<&'a str> {
        self.trivia();
        let first = self.rest.chars().next()?;
        if matches!(first, '\'' | '"' | '`') {
            // Doubled delimiters are consecutive quoted tokens.
            self.advance(1);
            while let Some(ch) = self.rest.chars().next() {
                self.advance(ch.len_utf8());
                if ch == first {
                    break;
                }
                if ch == '\\'
                    && let Some(escaped) = self.rest.chars().next()
                {
                    self.advance(escaped.len_utf8());
                }
            }
            return Some("?");
        }
        if first == '$' {
            // PostgreSQL dollar-quoted bodies, including $tag$...$tag$.
            let tag =
                self.rest[1..].trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
            if tag.starts_with('$') {
                let delimiter = self.advance(self.rest.len() - tag.len() + 1);
                self.advance(
                    self.rest
                        .find(delimiter)
                        .map_or(self.rest.len(), |i| i + delimiter.len()),
                );
                return Some("?");
            }
        }
        let word = self
            .rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
            .count();
        Some(self.advance(word.max(first.len_utf8())))
    }

    fn take(&mut self, word: &str) -> bool {
        let mut probe = *self;
        if probe.token().is_some_and(|s| s.eq_ignore_ascii_case(word)) {
            *self = probe;
            return true;
        }
        false
    }

    fn find_from(&mut self) -> bool {
        // Skip FROM inside expressions such as extract(year FROM date).
        let mut depth = 0;
        loop {
            self.trivia();
            if self.rest.starts_with(';') {
                return false;
            }
            match self.token() {
                Some("(") => depth += 1,
                Some(")") if depth > 0 => depth -= 1,
                Some(word) if depth == 0 && word.eq_ignore_ascii_case("from") => return true,
                Some(_) => {}
                None => return false,
            }
        }
    }

    fn skip_statement(&mut self) {
        while let Some(token) = self.token() {
            if token == ";" {
                break;
            }
        }
    }
}
