use std::path::Path;

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

use crate::{BridgeError, EditorRow, LaunchTemplate};

/// Where to open. `line` and `column` are 1-based; 0 is treated as 1.
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub path: &'a Path,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// A fully rendered launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Url(String),
    Command { program: String, args: Vec<String> },
}

const PLACEHOLDERS: [&str; 3] = ["{path}", "{line}", "{column}"];

/// Reject any `{...}` that is not a known placeholder, and any stray `{`.
pub(crate) fn validate_placeholders(row: &str, s: &str) -> Result<(), BridgeError> {
    let mut rest = s;
    while let Some(i) = rest.find(['{', '}']) {
        let tail = &rest[i..];
        match PLACEHOLDERS.iter().find(|p| tail.starts_with(**p)) {
            Some(p) => rest = &tail[p.len()..],
            None => {
                return Err(BridgeError::BadTemplate {
                    row: row.to_string(),
                    reason: format!("unknown placeholder or stray brace in `{s}`"),
                });
            }
        }
    }
    Ok(())
}

/// Characters left unescaped inside a path segment: everything except these.
const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'[')
    .add(b']')
    .add(b'|')
    .add(b'^')
    .add(b'\\')
    .add(b'&')
    .add(b'=')
    .add(b'+')
    .add(b';');

fn is_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')
}

/// Absolute on any system, judged from the text so a Windows path is
/// recognised on Linux too.
fn is_absolute_text(s: &str) -> bool {
    s.starts_with('/') || s.starts_with("\\\\") || is_drive(s)
}

fn url_path(path: &str) -> String {
    let windows = is_drive(path) || path.starts_with("\\\\");
    let mut norm = if windows {
        path.replace('\\', "/")
    } else {
        path.to_string()
    };
    if windows && !is_drive(&norm) {
        // UNC: one leading slash.
        norm = format!("/{}", norm.trim_start_matches('/'));
    }
    let mut out = String::new();
    if is_drive(&norm) {
        out.push('/');
    }
    for (i, seg) in norm.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        if i == 0 && is_drive(&norm) {
            out.push_str(seg); // keep `C:`
        } else {
            out.extend(utf8_percent_encode(seg, SEGMENT));
        }
    }
    out
}

/// Single left-to-right pass; replaced text is never rescanned.
fn fill(template: &str, path: &str, line: u32, column: u32) -> String {
    let mut out = String::with_capacity(template.len() + path.len());
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(p) = PLACEHOLDERS.iter().find(|p| tail.starts_with(**p)) {
            match *p {
                "{path}" => out.push_str(path),
                "{line}" => out.push_str(&line.to_string()),
                _ => out.push_str(&column.to_string()),
            }
            rest = &tail[p.len()..];
        } else {
            out.push('{');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Render a row for a target. Never touches a shell.
pub fn render(row: &EditorRow, target: &Target) -> Result<Launch, BridgeError> {
    let text = target.path.to_string_lossy();
    if !is_absolute_text(&text) {
        return Err(BridgeError::NotAbsolute(text.into_owned()));
    }
    let line = target.line.unwrap_or(1).max(1);
    let column = target.column.unwrap_or(1).max(1);
    match &row.template {
        LaunchTemplate::Url(u) => {
            // The path starts with `/`; the template already has one before
            // `{path}`, so avoid a doubled slash.
            let u = match u.find("{path}") {
                Some(i) if u[..i].ends_with('/') => format!("{}{}", &u[..i - 1], &u[i..]),
                _ => u.clone(),
            };
            Ok(Launch::Url(fill(&u, &url_path(&text), line, column)))
        }
        LaunchTemplate::Command(c) => {
            let program = c[0].clone();
            let args = c[1..]
                .iter()
                .map(|a| fill(a, &text, line, column))
                .collect();
            Ok(Launch::Command { program, args })
        }
        LaunchTemplate::Terminal(_) => Err(BridgeError::Unsupported),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse_rows, row};

    fn go(id: &str, p: &str, l: Option<u32>, c: Option<u32>) -> Result<Launch, BridgeError> {
        render(
            row(id).unwrap(),
            &Target {
                path: Path::new(p),
                line: l,
                column: c,
            },
        )
    }
    fn url(id: &str, p: &str, l: Option<u32>, c: Option<u32>) -> String {
        match go(id, p, l, c).unwrap() {
            Launch::Url(u) => u,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn vscode_encodes_path() {
        assert_eq!(
            url("vscode", "/home/u/my repo/a#b.rs", Some(12), Some(3)),
            "vscode://file/home/u/my%20repo/a%23b.rs:12:3"
        );
    }

    #[test]
    fn windows_path() {
        assert_eq!(
            url("vscode", r"C:\src\app\main.rs", None, None),
            "vscode://file/C:/src/app/main.rs:1:1"
        );
    }

    #[test]
    fn encoding_cases() {
        assert_eq!(
            url("vscode", "/a/50%/q?.rs", Some(1), Some(1)),
            "vscode://file/a/50%25/q%3F.rs:1:1"
        );
        assert_eq!(
            url("vscode", "/a/é.rs", Some(1), Some(1)),
            "vscode://file/a/%C3%A9.rs:1:1"
        );
        assert_eq!(
            url("vscode", "/a/b.rs", Some(7), None),
            "vscode://file/a/b.rs:7:1"
        );
    }

    #[test]
    fn path_text_is_not_rescanned() {
        let u = url("vscode", "/a/{line}.rs", Some(5), Some(6));
        assert_eq!(u, "vscode://file/a/%7Bline%7D.rs:5:6");
        match go("zed", "/a/{line}.rs", Some(5), Some(6)).unwrap() {
            Launch::Command { args, .. } => assert_eq!(args, ["/a/{line}.rs:5:6"]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn hostile_paths_stay_one_argument() {
        for p in [
            "/a/it's \"q\";$(rm -rf x) `y`.rs",
            "/a/b c/d.rs",
            "/a/;&|.rs",
        ] {
            match go("jetbrains", p, Some(2), Some(3)).unwrap() {
                Launch::Command { program, args } => {
                    assert_eq!(program, "idea");
                    assert_eq!(args, ["--line", "2", "--column", "3", p]);
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn backslash_unc_and_zero() {
        assert_eq!(
            url("vscode", "/home/u/a\\b.rs", None, None),
            "vscode://file/home/u/a%5Cb.rs:1:1"
        );
        assert_eq!(
            url("vscode", r"\\srv\share\a.rs", Some(0), Some(0)),
            "vscode://file/srv/share/a.rs:1:1"
        );
        assert_eq!(
            url("vscode", "/a/x&y=z+;.rs", None, None),
            "vscode://file/a/x%26y%3Dz%2B%3B.rs:1:1"
        );
    }

    #[test]
    fn terminal_and_relative() {
        assert_eq!(
            go("neovim", "/a", None, None),
            Err(BridgeError::Unsupported)
        );
        assert!(matches!(
            go("vscode", "a/b.rs", None, None),
            Err(BridgeError::NotAbsolute(_))
        ));
        assert!(matches!(
            go("zed", "b.rs", None, None),
            Err(BridgeError::NotAbsolute(_))
        ));
    }

    #[test]
    fn bad_rows_name_the_row() {
        let unk =
            "[[editor]]\nid=\"x\"\nname=\"X\"\nstatus=\"unverified\"\ncommand=[\"x\",\"{file}\"]\n";
        let e = parse_rows(unk).unwrap_err().to_string();
        assert!(e.contains("`x`"), "{e}");
        let empty = "[[editor]]\nid=\"y\"\nname=\"Y\"\nstatus=\"unverified\"\ncommand=[]\n";
        let e = parse_rows(empty).unwrap_err().to_string();
        assert!(e.contains("`y`"), "{e}");
        let url = "[[editor]]\nid=\"z\"\nname=\"Z\"\nstatus=\"unverified\"\nurl=\"z://{path\"\n";
        assert!(parse_rows(url).unwrap_err().to_string().contains("`z`"));
    }
}
