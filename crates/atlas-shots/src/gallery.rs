//! `index.html`: every scene with its result, and for a scene that failed,
//! the reference and the difference beside it.

use std::fmt::Write as _;
use std::path::Path;

use crate::{Comparison, Report, SIZE, TOLERANCE};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The gallery page for `report`, image paths relative to it.
#[must_use]
pub fn html(report: &Report) -> String {
    let verdict = if report.passed() { "passed" } else { "FAILED" };
    let mut s = String::new();
    let _ = write!(
        s,
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>Atlas map screenshots</title><style>\
         body{{font:14px/1.4 system-ui,sans-serif;margin:16px;background:#f4f4f6;color:#111}}\
         figure{{margin:0 0 24px;padding:12px;background:#fff;border-radius:6px}}\
         figure.fail{{outline:3px solid #c00}}\
         .row{{display:flex;flex-wrap:wrap;gap:8px}}\
         .row div{{flex:1 1 320px;max-width:{w}px}}\
         img{{width:100%;height:auto;display:block}}\
         figcaption{{margin-top:6px}} code{{font-size:12px}}\
         </style></head><body>\n<h1>Atlas map screenshots: {verdict}</h1>\n\
         <p>Adapter: {adapter}{note}. {w}x{h} pixels. A scene matches when at most {share:.2}% of its \
         pixels differ from the reference by more than {thr} in some channel. In a difference \
         image, magenta is over that threshold and yellow under it.</p>\n",
        w = SIZE.0,
        h = SIZE.1,
        adapter = escape(&report.adapter),
        note = if report.compared {
            ""
        } else {
            " (not the reference adapter: only the sanity checks decide)"
        },
        share = TOLERANCE.max_share * 100.0,
        thr = TOLERANCE.pixel_threshold,
    );
    for o in &report.outcomes {
        let name = o.shot.scene.name;
        let class = if o.passed(report.compared) {
            ""
        } else {
            " class=\"fail\""
        };
        let _ = write!(
            s,
            "<figure id=\"{name}\"{class}><div class=\"row\">\
             <div><img src=\"{name}.png\" alt=\"{name}\"><small>drawn</small></div>"
        );
        if matches!(
            o.comparison,
            Comparison::Differs(_) | Comparison::WrongSize { .. }
        ) {
            let _ = write!(
                s,
                "<div><img src=\"failures/{name}.expected.png\" alt=\"reference\"><small>reference</small></div>"
            );
        }
        if matches!(o.comparison, Comparison::Differs(_)) {
            let _ = write!(
                s,
                "<div><img src=\"failures/{name}.diff.png\" alt=\"difference\"><small>difference</small></div>"
            );
        }
        let _ = write!(
            s,
            "</div><figcaption><b>{name}</b>: {title}<br><code>{cmp}</code><br>\
             {drawn}",
            title = escape(o.shot.scene.title),
            cmp = escape(&o.comparison.describe()),
            drawn = escape(&o.shot.drawn()),
        );
        for p in &o.problems {
            let _ = write!(s, "<br><b>Sanity:</b> {}", escape(p));
        }
        s += "</figcaption></figure>\n";
    }
    s += "</body></html>\n";
    s
}

/// Writes `index.html` into `out`.
///
/// # Errors
/// If the file cannot be written.
pub fn write(report: &Report, out: &Path) -> Result<(), String> {
    let path = out.join("index.html");
    std::fs::write(&path, html(report)).map_err(|e| format!("{}: {e}", path.display()))
}
