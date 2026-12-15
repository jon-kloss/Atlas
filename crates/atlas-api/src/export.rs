//! Exporting a list as CSV or JSON (#475, SDD 15.3).
//!
//! The page sends the list it shows as a table: a name, column names and
//! rows of cells. This module turns it into text; `atlas-app` writes the
//! text to the path the user chose. Paths inside a table are relative to
//! the repository root, as the lists already carry them.
//!
//! - **CSV** follows RFC 4180: UTF-8, no byte-order mark, `CRLF` line ends,
//!   a header row, and a field is quoted when it holds a comma, a double
//!   quote, a carriage return or a line feed (a quote inside is doubled).
//!   A text cell that starts with `=`, `+`, `-`, `@`, a tab or a carriage return
//!   gets a leading `'`, so a spreadsheet does not run it as a formula.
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

fn csv_field(out: &mut String, s: &str) {
    // A spreadsheet reads a cell that starts with one of these as a formula,
    // and file names are repository text: mark it as text with a leading `'`.
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        out.push('\'');
    }
    if s.contains([',', '"', '\r', '\n']) {
        out.push('"');
        out.push_str(&s.replace('"', "\"\""));
        out.push('"');
    } else {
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
    let mut out = String::new();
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
            "depth,name,path\r\n\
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
            "a\r\n'=cmd|' /C calc'!A0\r\n'@x\r\n'-1\r\nok=1\r\n7\r\n"
        );
    }

    #[test]
    fn empty_table_has_header_only() {
        let e = ExportTable {
            name: "x".into(),
            columns: vec!["a".into()],
            rows: vec![],
        };
        assert_eq!(to_csv(&e).unwrap(), "a\r\n");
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
