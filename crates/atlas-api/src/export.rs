//! Exporting a list as CSV or JSON (#475, SDD 15.3).
//!
//! The page sends the list it shows as a table: a name, column names and
//! rows of cells. This module turns it into text; `atlas-app` writes the
//! text to the path the user chose. Paths inside a table are relative to
//! the repository root, as the lists already carry them.
//!
//! - **CSV** follows RFC 4180 except for a deliberate UTF-8 byte-order mark
//!   at the start (so Excel on Windows reads non-ASCII names; a strict reader
//!   strips it), `CRLF` line ends,
//!   a header row, and a field is quoted when it holds a comma, a double
//!   quote, a carriage return or a line feed (a quote inside is doubled).
//!   A text cell that starts with `=`, `+`, `-`, `@`, a tab or a carriage return
//!   gets a leading `'` inside the quotes when it is quoted, so a spreadsheet does not run it as a formula.
//! - **JSON** is an object `{"list": name, "rows": [{column: value, ...}]}`,
//!   pretty-printed, columns in table order. Numbers stay numbers.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use specta::Type;

/// The file format of an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    Csv,
    Json,
}

impl ExportFormat {
    /// The file extension, without the dot.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Json => "json",
        }
    }
}

/// One cell: text (repository text, never markup) or a count.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(untagged)]
pub enum ExportCell {
    Count(u32),
    Text(String),
}

/// A list to export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportTable {
    /// What the list is, such as `blast-radius`; also the suggested file name.
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<ExportCell>>,
}

/// What an export wrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportOutcome {
    pub path: String,
    pub bytes: u32,
    pub rows: u32,
}

/// A table whose rows do not all have one cell per column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaggedRow(pub usize);

/// The UTF-8 byte-order mark, written first in a CSV file.
pub const BOM: &str = "\u{feff}";

fn csv_field(out: &mut String, s: &str) {
    // A spreadsheet reads a cell that starts with one of these as a formula,
    // and file names are repository text: mark it as text with a leading `'`,
    // which goes inside the quotes of a quoted field.
    let guard = s.starts_with(['=', '+', '-', '@', '\t', '\r']);
    if s.contains([',', '"', '\r', '\n']) {
        out.push('"');
        if guard {
            out.push('\'');
        }
        out.push_str(&s.replace('"', "\"\""));
        out.push('"');
    } else {
        if guard {
            out.push('\'');
        }
        out.push_str(s);
    }
}

pub fn check(table: &ExportTable) -> Result<(), RaggedRow> {
    match table
        .rows
        .iter()
        .position(|r| r.len() != table.columns.len())
    {
        Some(i) => Err(RaggedRow(i)),
        None => Ok(()),
    }
}

/// The table as CSV text.
pub fn to_csv(table: &ExportTable) -> Result<String, RaggedRow> {
    check(table)?;
    let mut out = String::from(BOM);
    for (i, c) in table.columns.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        csv_field(&mut out, c);
    }
    out.push_str("\r\n");
    for row in &table.rows {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            match cell {
                ExportCell::Count(n) => {
                    let _ = write!(out, "{n}");
                }
                ExportCell::Text(s) => csv_field(&mut out, s),
            }
        }
        out.push_str("\r\n");
    }
    Ok(out)
}

/// The table as pretty-printed JSON text.
pub fn to_json(table: &ExportTable) -> Result<String, RaggedRow> {
    check(table)?;
    let rows: Vec<serde_json::Map<String, serde_json::Value>> = table
        .rows
        .iter()
        .map(|row| {
            table
                .columns
                .iter()
                .cloned()
                .zip(row.iter().map(|c| match c {
                    ExportCell::Count(n) => serde_json::Value::from(*n),
                    ExportCell::Text(s) => serde_json::Value::from(s.as_str()),
                }))
                .collect()
        })
        .collect();
    let doc = serde_json::json!({ "list": table.name, "rows": rows });
    let mut s = serde_json::to_string_pretty(&doc).expect("a JSON value serialises");
    s.push('\n');
    Ok(s)
}

/// The table in `format`.
pub fn render(table: &ExportTable, format: ExportFormat) -> Result<String, RaggedRow> {
    match format {
        ExportFormat::Csv => to_csv(table),
        ExportFormat::Json => to_json(table),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> ExportCell {
        ExportCell::Text(s.into())
    }

    fn table() -> ExportTable {
        ExportTable {
            name: "blast-radius".into(),
            columns: vec!["depth".into(), "name".into(), "path".into()],
            rows: vec![
                vec![ExportCell::Count(1), t("a,b.rs"), t("src/a,b.rs")],
                vec![
                    ExportCell::Count(2),
                    t("say \"hi\".rs"),
                    t("src/say \"hi\".rs"),
                ],
                vec![
                    ExportCell::Count(2),
                    t("line\nbreak"),
                    t("src/日本語/ファイル.rs"),
                ],
                vec![ExportCell::Count(3), t("cr\rhere"), t("plain/ü.rs")],
            ],
        }
    }

    #[test]
    fn csv_quotes_commas_quotes_and_newlines() {
        let csv = to_csv(&table()).unwrap();
        assert_eq!(
            csv,
            "\u{feff}depth,name,path\r\n\
             1,\"a,b.rs\",\"src/a,b.rs\"\r\n\
             2,\"say \"\"hi\"\".rs\",\"src/say \"\"hi\"\".rs\"\r\n\
             2,\"line\nbreak\",src/日本語/ファイル.rs\r\n\
             3,\"cr\rhere\",plain/ü.rs\r\n"
        );
    }

    #[test]
    fn json_keeps_numbers_and_non_ascii() {
        let json = to_json(&table()).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["list"], "blast-radius");
        assert_eq!(v["rows"][0]["depth"], 1);
        assert_eq!(v["rows"][1]["name"], "say \"hi\".rs");
        assert_eq!(v["rows"][2]["path"], "src/日本語/ファイル.rs");
        assert_eq!(v["rows"][2]["name"], "line\nbreak");
        assert!(json.contains("日本語"), "not escaped to \\u sequences");
        assert!(json.ends_with("}\n"));
    }

    #[test]
    fn csv_marks_formula_looking_text() {
        let t = ExportTable {
            name: "x".into(),
            columns: vec!["a".into()],
            rows: vec![
                vec![t("=cmd|' /C calc'!A0")],
                vec![t("@x")],
                vec![t("-1")],
                vec![t("ok=1")],
                vec![ExportCell::Count(7)],
            ],
        };
        assert_eq!(
            to_csv(&t).unwrap(),
            "\u{feff}a\r\n'=cmd|' /C calc'!A0\r\n'@x\r\n'-1\r\nok=1\r\n7\r\n"
        );
    }

    /// A strict RFC 4180 reader: rows of fields; errors on a stray quote.
    fn read_csv(text: &str) -> Vec<Vec<String>> {
        let text = text.strip_prefix(BOM).unwrap_or(text);
        let mut rows = vec![];
        let mut row = vec![];
        let mut field = String::new();
        let mut chars = text.chars().peekable();
        let mut at_start = true; // at the start of a field
        while let Some(c) = chars.next() {
            if at_start && c == '"' {
                loop {
                    match chars.next().expect("unterminated quote") {
                        '"' if chars.peek() == Some(&'"') => {
                            chars.next();
                            field.push('"');
                        }
                        '"' => break,
                        c => field.push(c),
                    }
                }
                at_start = false;
                assert!(
                    matches!(chars.peek(), Some(',' | '\r') | None),
                    "text after a closing quote"
                );
                continue;
            }
            match c {
                ',' => {
                    row.push(std::mem::take(&mut field));
                    at_start = true;
                    continue;
                }
                '\r' => {
                    assert_eq!(chars.next(), Some('\n'), "bare CR in an unquoted field");
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                    at_start = true;
                    continue;
                }
                '"' | '\n' => panic!("stray {c:?} in an unquoted field"),
                _ => field.push(c),
            }
            at_start = false;
        }
        assert!(field.is_empty() && row.is_empty(), "no final line end");
        rows
    }

    #[test]
    fn guarded_and_quoted_cells_read_back_as_one_field() {
        let mut cells = vec![];
        for lead in ["=", "+", "-", "@", "\t", "\r"] {
            for tail in [",", "\"", "\n", "\r", ",\"\r\n", ""] {
                cells.push(format!("{lead}a{tail}b"));
            }
        }
        let table = ExportTable {
            name: "x".into(),
            columns: vec!["n".into(), "text".into()],
            rows: cells
                .iter()
                .enumerate()
                .map(|(i, c)| vec![ExportCell::Count(i as u32), t(c)])
                .collect(),
        };
        let rows = read_csv(&to_csv(&table).unwrap());
        assert_eq!(rows.len(), cells.len() + 1);
        for (i, c) in cells.iter().enumerate() {
            assert_eq!(rows[i + 1].len(), 2, "cell {c:?}");
            assert_eq!(rows[i + 1][1], format!("'{c}"), "cell {c:?}");
        }
    }

    #[test]
    fn csv_starts_with_a_byte_order_mark_and_json_does_not() {
        let csv = to_csv(&table()).unwrap();
        assert_eq!(&csv.as_bytes()[..3], [0xEF, 0xBB, 0xBF]);
        assert!(csv[3..].starts_with("depth,name,path\r\n"));
        assert_ne!(to_json(&table()).unwrap().as_bytes()[0], 0xEF);
    }

    #[test]
    fn empty_table_has_header_only() {
        let e = ExportTable {
            name: "x".into(),
            columns: vec!["a".into()],
            rows: vec![],
        };
        assert_eq!(to_csv(&e).unwrap(), "\u{feff}a\r\n");
        let v: serde_json::Value = serde_json::from_str(&to_json(&e).unwrap()).unwrap();
        assert_eq!(v["rows"], serde_json::json!([]));
    }

    #[test]
    fn ragged_rows_are_refused() {
        let mut bad = table();
        bad.rows[2].pop();
        assert_eq!(to_csv(&bad), Err(RaggedRow(2)));
        assert_eq!(render(&bad, ExportFormat::Json), Err(RaggedRow(2)));
    }

    #[test]
    fn same_table_same_bytes() {
        assert_eq!(
            render(&table(), ExportFormat::Csv),
            render(&table(), ExportFormat::Csv)
        );
    }

    #[test]
    fn cells_deserialise_untagged() {
        let c: Vec<ExportCell> = serde_json::from_str(r#"[3,"x"]"#).unwrap();
        assert_eq!(c, vec![ExportCell::Count(3), t("x")]);
    }
}
