//! The web layer's theme tokens must not drift from the renderer's (SDD
//! 18.8): every SDD 4.4 colour token the CSS under `ui/src` defines as a hex
//! colour equals the `Theme` value. Night is the plain `:root` (or a
//! `[data-theme="night"]` selector); Blueprint is a selector naming
//! `blueprint`.
//!
//! Today `ui/src/styles.css` holds the Night ground, text, quiet text and
//! accent; the Blueprint set and the remaining tokens arrive with the design
//! tokens story (#126), and this test then covers them without change.

use std::path::{Path, PathBuf};

use atlas_render::{ThemeId, parse_hex};

/// One custom property found in a rule: the selector, name and value.
#[derive(Debug)]
struct Prop {
    selector: String,
    name: String,
    value: String,
}

fn css_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            css_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "css") {
            out.push(p);
        }
    }
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("*/") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Custom properties with the innermost selector they are declared under.
fn props(css: &str) -> Vec<Prop> {
    let css = strip_comments(css);
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut text = String::new();
    for ch in css.chars() {
        match ch {
            '{' => {
                // Inside an at-rule (`@media` and the like) a rule applies
                // only sometimes: not a theme's token set.
                let sel = text.trim().to_string();
                let inside_at = stack.iter().any(|s| s.starts_with('@'));
                stack.push(if inside_at { format!("@ {sel}") } else { sel });
                text.clear();
            }
            '}' | ';' => {
                if let (Some(sel), Some((name, value))) = (stack.last(), text.split_once(':')) {
                    let name = name.trim();
                    if let Some(name) = name.strip_prefix("--") {
                        out.push(Prop {
                            selector: sel.clone(),
                            name: name.to_string(),
                            value: value.trim().to_string(),
                        });
                    }
                }
                text.clear();
                if ch == '}' {
                    stack.pop();
                }
            }
            _ => text.push(ch),
        }
    }
    out
}

/// The theme a selector sets tokens for, if any: one of its comma-separated
/// parts is exactly `:root`, `:root[data-theme="night"]` or
/// `:root[data-theme="blueprint"]` (quotes and spacing aside).
fn theme_of(selector: &str) -> Option<ThemeId> {
    let mut found = None;
    for part in selector.split(',') {
        let p: String = part
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
            .collect::<String>()
            .to_ascii_lowercase();
        let id = match p.as_str() {
            ":root" | ":root[data-theme=night]" => ThemeId::Night,
            ":root[data-theme=blueprint]" => ThemeId::Blueprint,
            _ => continue,
        };
        found = Some(id);
    }
    found
}

#[test]
fn css_tokens_match_the_renderer() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src");
    let mut files = Vec::new();
    css_files(&ui, &mut files);
    assert!(!files.is_empty(), "no CSS under {}", ui.display());

    let mut checked = Vec::new();
    for file in &files {
        let css = std::fs::read_to_string(file).expect("read CSS");
        for p in props(&css) {
            let Some(id) = theme_of(&p.selector) else {
                continue;
            };
            let theme = id.theme();
            let Some((_, want)) = theme.tokens().into_iter().find(|(n, _)| *n == p.name) else {
                continue;
            };
            let Some(got) = parse_hex(&p.value) else {
                continue;
            };
            assert_eq!(
                got,
                want,
                "{}: {:?} --{} is {}, the renderer has #{:02X}{:02X}{:02X}",
                file.display(),
                id,
                p.name,
                p.value,
                want[0],
                want[1],
                want[2]
            );
            checked.push((id, p.name));
        }
    }
    println!("checked: {checked:?}");
    assert!(
        checked
            .iter()
            .any(|(id, name)| *id == ThemeId::Night && name == "ground"),
        "the Night ground token was not found in the CSS"
    );
}

#[test]
fn parser_reads_theme_blocks() {
    let css = r#"
/* comment { --ground: #000000; } */
:root, :root[data-theme="night"] { --ground: #070b18; --panel: rgba(1, 2, 3, 0.9); }
:root[data-theme="blueprint"] { --ground: #F4F1EA; }
.panel { --ground: #123456; }
:root:not([data-theme="blueprint"]) { --ground: #111111; }
.nightly { --ground: #222222; }
@media (prefers-color-scheme: light) { :root { --ground: #333333; } }
"#;
    let p = props(css);
    let found: Vec<(Option<ThemeId>, &str, &str)> = p
        .iter()
        .map(|p| (theme_of(&p.selector), p.name.as_str(), p.value.as_str()))
        .collect();
    assert_eq!(
        found,
        vec![
            (Some(ThemeId::Night), "ground", "#070b18"),
            (Some(ThemeId::Night), "panel", "rgba(1, 2, 3, 0.9)"),
            (Some(ThemeId::Blueprint), "ground", "#F4F1EA"),
            (None, "ground", "#123456"),
            (None, "ground", "#111111"),
            (None, "ground", "#222222"),
            (None, "ground", "#333333"),
        ]
    );
}
