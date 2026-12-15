//! The Custom lens file (#561, SDD 9): a CSV with a header row and the
//! columns `path,value` or `path,value,height`, or the same fields as a
//! JSON array of objects. Paths are relative to the repository root.
//!
//! The file is data. It is never executed or evaluated (a cell that looks
//! like a spreadsheet formula is a path that matches nothing, or not a
//! number), it is read with a size limit, it must be UTF-8 text, it has at
//! most [`MAX_ROWS`] rows, and a path that is absolute or climbs out of the
//! repository with `..` is refused before anything is matched. A bad file
//! gives one plain message that names the line. Paths that are well formed
//! but not in the repository are not an error: the lens counts them.
//! Values are numbers only (categorical values are not supported in M2).

use std::io::Read;
use std::path::Path;

use atlas_scene::CustomValues;

/// The largest file read, in bytes.
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
/// The most rows a file may have (the SDD's largest repository).
pub const MAX_ROWS: usize = 1_000_000;
/// The longest path, in bytes.
pub const MAX_PATH_BYTES: usize = 4096;

/// What a file held.
#[derive(Debug, PartialEq)]
pub struct Parsed {
    pub values: CustomValues,
    /// The file has a height column (or a `height` field).
    pub has_height: bool,
}

/// Reads and parses the file at `path`: a full path, or `~/` and a path
/// from the home folder (the app has no folder a relative path could mean).
///
/// # Errors
/// A plain message: the file cannot be read, is too big, is not a regular
/// file, is not UTF-8 text, or does not parse ([`parse`]).
pub fn read_file(path: &str, home: Option<&Path>) -> Result<Parsed, String> {
    let typed = path.trim().trim_matches('"');
    if typed.is_empty() {
        return Err("give the path of a CSV or JSON file".to_owned());
    }
    let full = match (typed.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => std::path::PathBuf::from(typed),
    };
    if !full.is_absolute() {
        return Err(format!(
            "give the full path of the file (starting with / or ~/), not {typed}"
        ));
    }
    let meta =
        std::fs::metadata(&full).map_err(|e| format!("cannot read {typed}: {}", reason(&e)))?;
    if !meta.is_file() {
        return Err(format!("{typed} is not a file"));
    }
    if meta.len() > MAX_BYTES {
        return Err(too_big());
    }
    // The size is read again from the bytes: the file may grow, and a
    // special file may report 0.
    let mut bytes = Vec::new();
    std::fs::File::open(&full)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read {typed}: {}", reason(&e)))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_big());
    }
    parse_bytes(&bytes)
}

fn reason(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no such file".to_owned(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        _ => e.to_string(),
    }
}

fn too_big() -> String {
    format!(
        "the file is larger than {} MB, the most a lens file may be",
        MAX_BYTES / (1024 * 1024)
    )
}

/// Parses the bytes of a lens file, CSV or JSON.
///
/// # Errors
/// A plain message with the line (CSV) or item (JSON) that is wrong.
pub fn parse_bytes(bytes: &[u8]) -> Result<Parsed, String> {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return Err("the file is saved as UTF-16; save it as UTF-8 text".to_owned());
    }
    let text = std::str::from_utf8(bytes).map_err(|e| {
        format!(
            "the file is not UTF-8 text (bad byte near position {})",
            e.valid_up_to()
        )
    })?;
    if text.contains('\0') {
        return Err("the file is not text (it holds a zero byte)".to_owned());
    }
    parse(text)
}

/// Parses the text of a lens file: JSON when its first character is `[`,
/// CSV otherwise.
///
/// # Errors
/// A plain message with the line (CSV) or item (JSON) that is wrong.
pub fn parse(text: &str) -> Result<Parsed, String> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    match text.trim_start().chars().next() {
        None => Err("the file is empty".to_owned()),
        Some('[') => parse_json(text),
        Some('{') => Err(
            "a JSON lens file is an array of objects: [{\"path\": ..., \"value\": ...}]".to_owned(),
        ),
        Some(_) => parse_csv(text),
    }
}

/// A clean repository-relative path with `/` separators.
fn clean_path(raw: &str) -> Result<String, &'static str> {
    let p = raw.trim().replace('\\', "/");
    let p = p.strip_prefix("./").unwrap_or(&p);
    if p.is_empty() {
        return Err("the path is empty");
    }
    if p.len() > MAX_PATH_BYTES {
        return Err("the path is too long");
    }
    if p.chars().any(char::is_control) {
        return Err("the path holds a control character");
    }
    let bytes = p.as_bytes();
    if p.starts_with('/')
        || (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic())
    {
        return Err("the path must be relative to the repository, not absolute");
    }
    for part in p.split('/') {
        match part {
            ".." => return Err("the path climbs out of the repository with \"..\""),
            "" => return Err("the path has an empty part (\"//\" or a trailing \"/\")"),
            _ => {}
        }
    }
    Ok(p.to_owned())
}

fn number(text: &str, what: &str) -> Result<f64, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    match t.parse::<f64>() {
        Ok(v) if v.is_finite() && v.abs() <= f64::from(f32::MAX) => Ok(v),
        _ => Err(format!(
            "the {what} \"{}\" is not a number (only numbers are supported)",
            shorten(t)
        )),
    }
}

fn shorten(s: &str) -> String {
    let mut out: String = s.chars().take(24).collect();
    if s.chars().count() > 24 {
        out.push('…');
    }
    out
}

/// One row, checked and stored. `place` names where it is, for errors.
fn add(
    out: &mut CustomValues,
    path: &str,
    value: &str,
    height: Option<&str>,
    place: &str,
) -> Result<(), String> {
    let at = |m: String| format!("{place}: {m}");
    let clean = clean_path(path).map_err(|m| at(m.to_owned()))?;
    let value = number(value, "value").map_err(&at)?;
    if value < 0.0 {
        return Err(at(format!(
            "the value {value} is below 0 (the lens shows values of 0 or more)"
        )));
    }
    let height = match height {
        Some(h) if !h.trim().is_empty() => {
            let h = number(h, "height").map_err(&at)?;
            if h < 0.0 {
                return Err(at(format!("the height {h} is below 0")));
            }
            Some(h as f32)
        }
        _ => None,
    };
    if out.len() >= MAX_ROWS {
        return Err(at(format!("more than {MAX_ROWS} rows")));
    }
    if !out.insert(&clean, value as f32, height) {
        return Err(at(format!("the path {} is listed twice", shorten(&clean))));
    }
    Ok(())
}

/// Splits CSV text into records of fields, each with the line it starts
/// on. Quoted fields may hold commas, doubled quotes and line breaks.
fn records(text: &str) -> Result<Vec<(usize, Vec<String>)>, String> {
    let mut out = Vec::new();
    let mut fields: Vec<String> = Vec::new();
    let mut field = String::new();
    let (mut line, mut start) = (1usize, 1usize);
    let mut quoted = false;
    let mut after_quote = false;
    let mut any = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => {
                    quoted = false;
                    after_quote = true;
                }
                '\n' => {
                    line += 1;
                    field.push('\n');
                }
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() && !after_quote => {
                quoted = true;
                any = true;
            }
            '"' => return Err(format!("line {line}: a quote in the middle of a value")),
            ',' => {
                if fields.len() >= 3 {
                    return Err(format!("line {start}: more than 3 columns"));
                }
                fields.push(std::mem::take(&mut field));
                after_quote = false;
                any = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                if fields.is_empty() && !after_quote && field.trim().is_empty() {
                    // A line of spaces is a blank line.
                    field.clear();
                    any = false;
                }
                if any || !field.is_empty() {
                    fields.push(std::mem::take(&mut field));
                    out.push((start, std::mem::take(&mut fields)));
                } else if !fields.is_empty() {
                    out.push((start, std::mem::take(&mut fields)));
                }
                after_quote = false;
                any = false;
                line += 1;
                start = line;
            }
            _ if after_quote => {
                if !c.is_whitespace() {
                    return Err(format!("line {line}: text after a closing quote"));
                }
            }
            _ => {
                field.push(c);
                any = true;
            }
        }
        if out.len() > MAX_ROWS + 1 {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
    }
    if quoted {
        return Err(format!("line {start}: a quoted value is never closed"));
    }
    if any || !field.is_empty() {
        fields.push(field);
        out.push((start, fields));
    }
    Ok(out)
}

fn parse_csv(text: &str) -> Result<Parsed, String> {
    let mut rows = records(text)?.into_iter();
    let Some((hline, header)) = rows.next() else {
        return Err("the file is empty".to_owned());
    };
    let names: Vec<String> = header.iter().map(|h| h.trim().to_lowercase()).collect();
    let has_height = match names.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["path", "value"] => false,
        ["path", "value", "height"] => true,
        _ => {
            return Err(format!(
                "line {hline}: the first row must name the columns path,value or path,value,height"
            ));
        }
    };
    let mut values = CustomValues::default();
    for (line, cells) in rows {
        if cells.len() != names.len() {
            return Err(format!(
                "line {line}: {} values, but the header has {} columns",
                cells.len(),
                names.len()
            ));
        }
        add(
            &mut values,
            &cells[0],
            &cells[1],
            cells.get(2).map(String::as_str),
            &format!("line {line}"),
        )?;
    }
    if values.is_empty() {
        return Err("the file has a header but no rows".to_owned());
    }
    Ok(Parsed { values, has_height })
}

fn parse_json(text: &str) -> Result<Parsed, String> {
    use serde_json::Value;
    let items: Vec<Value> = serde_json::from_str(text).map_err(|e| {
        format!(
            "not valid JSON: {} (line {}, column {})",
            e.to_string().split(" at line").next().unwrap_or("error"),
            e.line(),
            e.column()
        )
    })?;
    let mut values = CustomValues::default();
    let mut has_height = false;
    for (i, item) in items.iter().enumerate() {
        let place = format!("item {}", i + 1);
        let Value::Object(o) = item else {
            return Err(format!("{place}: expected an object with path and value"));
        };
        if let Some(k) = o
            .keys()
            .find(|k| !matches!(k.as_str(), "path" | "value" | "height"))
        {
            return Err(format!("{place}: unknown field \"{}\"", shorten(k)));
        }
        let Some(Value::String(path)) = o.get("path") else {
            return Err(format!("{place}: \"path\" must be text"));
        };
        let value = match o.get("value") {
            Some(Value::Number(n)) => n.to_string(),
            Some(_) => return Err(format!("{place}: \"value\" must be a number")),
            None => return Err(format!("{place}: \"value\" is missing")),
        };
        let height = match o.get("height") {
            None | Some(Value::Null) => None,
            Some(Value::Number(n)) => {
                has_height = true;
                Some(n.to_string())
            }
            Some(_) => return Err(format!("{place}: \"height\" must be a number")),
        };
        add(&mut values, path, &value, height.as_deref(), &place)?;
    }
    if values.is_empty() {
        return Err("the file has no rows".to_owned());
    }
    Ok(Parsed { values, has_height })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(text: &str) -> Parsed {
        parse(text).unwrap_or_else(|e| panic!("{e}"))
    }

    fn err(text: &str) -> String {
        parse(text).expect_err("should fail")
    }

    #[test]
    fn csv_with_and_without_height() {
        let p = ok("path,value\nsrc/a.rs,3\nsrc/b.rs,1.5\n");
        assert!(!p.has_height);
        assert_eq!(p.values.get(b"src/a.rs").unwrap().height, 3.0);
        assert_eq!(p.values.get(b"src/b.rs").unwrap().value, 1.5);
        let p = ok("\u{FEFF}Path, Value ,HEIGHT\r\nsrc\\a.rs,3,10\r\n\r\n./b.rs,4,\r\n");
        assert!(p.has_height);
        assert_eq!(p.values.get(b"src/a.rs").unwrap().height, 10.0);
        assert_eq!(p.values.get(b"b.rs").unwrap().height, 4.0);
    }

    #[test]
    fn csv_quotes() {
        let p = ok("path,value\n\"dir/a, b.rs\",2\n\"q\"\"x.rs\",1");
        assert_eq!(p.values.len(), 2);
        assert!(p.values.get(b"dir/a, b.rs").is_some());
        assert!(p.values.get(b"q\"x.rs").is_some());
    }

    #[test]
    fn json_array() {
        let p = ok(r#" [{"path":"a.rs","value":2,"height":5},{"path":"b/c.rs","value":0.5}] "#);
        assert!(p.has_height);
        assert_eq!(p.values.get(b"a.rs").unwrap().height, 5.0);
        assert_eq!(p.values.get(b"b/c.rs").unwrap().height, 0.5);
    }

    #[test]
    fn errors_name_the_line() {
        assert_eq!(err(""), "the file is empty");
        assert!(err("path,value\n").contains("no rows"));
        assert!(err("name,value\na,1").starts_with("line 1: the first row"));
        assert!(
            err("path,value\na.rs,1\nb.rs,x")
                .starts_with("line 3: the value \"x\" is not a number")
        );
        assert!(err("path,value\na.rs").starts_with("line 2: 1 values"));
        assert!(err("path,value\na.rs,1,2").starts_with("line 2: 3 values"));
        assert!(err("path,value\na.rs,\n").starts_with("line 2: the value is empty"));
        assert!(err("path,value\na.rs,NaN").contains("not a number"));
        assert!(err("path,value\na.rs,inf").contains("not a number"));
        assert!(err("path,value\na.rs,1e999").contains("not a number"));
        assert!(err("path,value\na.rs,1e39").contains("not a number"));
        assert!(err("path,value\na.rs,-1").contains("below 0"));
        assert!(err(&format!("path,value\n{}", ",".repeat(5000))).contains("more than 3 columns"));
        assert_eq!(ok("path,value\na.rs,1\n  \n").values.len(), 1);
        assert!(err("path,value,height\na.rs,1,-2").contains("below 0"));
        assert!(
            err("path,value\na.rs,1\na.rs,2").starts_with("line 3: the path a.rs is listed twice")
        );
        assert!(err("path,value\n\"a.rs,1").contains("never closed"));
        assert!(err("path,value\na\"b,1").contains("quote in the middle"));
        // A quoted value that holds a line break moves the next line number.
        assert!(err("path,value\na.rs,\"1\n\"\nc,x").starts_with("line 4:"));
        assert!(err("path,value\n\"a\nb\",1").starts_with("line 2: the path holds a control"));
    }

    #[test]
    fn json_errors() {
        assert!(err("[{\"path\":\"a\",\"value\":1},").contains("not valid JSON"));
        assert!(err("{\"path\":\"a\"}").contains("array of objects"));
        assert!(err("[1]").starts_with("item 1: expected an object"));
        assert!(err("[{\"path\":\"a\"}]").contains("\"value\" is missing"));
        assert!(err("[{\"path\":\"a\",\"value\":\"high\"}]").contains("must be a number"));
        assert!(err("[{\"path\":\"a\",\"value\":1,\"colour\":2}]").contains("unknown field"));
        assert!(err("[{\"path\":3,\"value\":1}]").contains("\"path\" must be text"));
        assert!(err("[]").contains("no rows"));
        let deep = "[".repeat(10_000);
        assert!(err(&deep).contains("not valid JSON"));
    }

    #[test]
    fn paths_stay_inside_the_repository() {
        for bad in [
            "/etc/passwd",
            "C:\\x.rs",
            "../x.rs",
            "a/../../x.rs",
            "a//b.rs",
            "a/",
            "..",
        ] {
            let e = err(&format!("path,value\n\"{bad}\",1"));
            assert!(e.starts_with("line 2: the path"), "{bad}: {e}");
        }
        assert!(err("path,value\n\"a\u{7}b\",1").contains("control character"));
        let long = "a".repeat(MAX_PATH_BYTES + 1);
        assert!(err(&format!("path,value\n{long},1")).contains("too long"));
    }

    #[test]
    fn formulas_are_only_text() {
        // Never evaluated: a formula as a path matches nothing; as a value
        // it is not a number.
        let p = ok("path,value\n=cmd|' /C calc'!A0,1\n+SUM(A1),2\n@x,3\n");
        assert_eq!(p.values.len(), 3);
        assert!(err("path,value\na.rs,=1+1").contains("not a number"));
    }

    #[test]
    fn row_limit() {
        let mut t = String::from("path,value\n");
        for i in 0..=MAX_ROWS {
            t.push_str(&format!("f{i},1\n"));
        }
        assert!(err(&t).contains("more than"));
    }

    #[test]
    fn bytes_must_be_utf8_text() {
        assert!(
            parse_bytes(&[0xFF, 0xFE, b'a', 0])
                .unwrap_err()
                .contains("UTF-16")
        );
        assert!(
            parse_bytes(b"path,value\na\xFF,1")
                .unwrap_err()
                .contains("not UTF-8")
        );
        assert!(
            parse_bytes(b"path,value\na\0,1")
                .unwrap_err()
                .contains("not text")
        );
        assert!(parse_bytes(b"path,value\na.rs,1").is_ok());
    }

    #[test]
    fn files_are_read_with_limits() {
        let d = std::env::temp_dir().join(format!("atlas-custom-lens-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("l.csv"), "path,value\na.rs,1\n").unwrap();
        assert_eq!(read_file("~/l.csv", Some(&d)).unwrap().values.len(), 1);
        assert!(
            read_file("l.csv", Some(&d))
                .unwrap_err()
                .contains("full path")
        );
        assert_eq!(
            read_file(d.join("l.csv").to_str().unwrap(), None)
                .unwrap()
                .values
                .len(),
            1
        );
        assert!(
            read_file("~/missing.csv", Some(&d))
                .unwrap_err()
                .contains("no such file")
        );
        assert!(read_file("  ", None).unwrap_err().contains("give the path"));
        assert!(
            read_file(d.to_str().unwrap(), None)
                .unwrap_err()
                .contains("not a file")
        );
        let big = std::fs::File::create(d.join("big.csv")).unwrap();
        big.set_len(MAX_BYTES + 1).unwrap();
        assert!(
            read_file("~/big.csv", Some(&d))
                .unwrap_err()
                .contains("larger than")
        );
        std::fs::remove_dir_all(&d).unwrap();
    }
}
