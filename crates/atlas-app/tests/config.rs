//! Checks on `tauri.conf.json` and `ui/` that keep the web layer safe and the
//! map out of the webview (SDD 18.8, story #11).

use std::path::{Path, PathBuf};

use serde_json::Value;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn config() -> Value {
    let text =
        std::fs::read_to_string(crate_dir().join("tauri.conf.json")).expect("read tauri.conf.json");
    serde_json::from_str(&text).expect("tauri.conf.json is JSON")
}

fn main_window(config: &Value) -> &Value {
    let windows = config["app"]["windows"].as_array().expect("app.windows");
    assert_eq!(windows.len(), 1, "exactly one window (SDD 18.8)");
    let w = &windows[0];
    assert_eq!(w["label"], "main");
    w
}

#[test]
fn one_transparent_decorated_window_created_by_the_shell() {
    let config = config();
    let w = main_window(&config);
    assert_eq!(
        w["transparent"], true,
        "the webview layer must be transparent"
    );
    assert_ne!(w["decorations"], false, "window decorations stay on");
    // The shell creates the window itself so it controls the order of the
    // map surface and the webview.
    assert_eq!(w["create"], false);
    assert!(
        w.get("url").is_none(),
        "the window loads the bundled app, never a set URL"
    );
}

/// SDD 17.6: the smallest window is 1024 by 640. `WindowBuilder::from_config`
/// applies `minWidth` and `minHeight` (tauri-runtime-wry), and the web layer's
/// `MIN_WINDOW` (ui/src/regions/inspectorSize.ts) names the same numbers.
#[test]
fn the_window_cannot_be_smaller_than_1024_by_640() {
    let config = config();
    let w = main_window(&config);
    assert_eq!(w["minWidth"], 1024);
    assert_eq!(w["minHeight"], 640);
    let ts = std::fs::read_to_string(crate_dir().join("../../ui/src/regions/inspectorSize.ts"))
        .expect("inspectorSize.ts");
    assert!(
        ts.contains("{ width: 1024, height: 640 }"),
        "MIN_WINDOW in inspectorSize.ts must match tauri.conf.json"
    );
}

fn csp_directives(csp: &str) -> Vec<(String, Vec<String>)> {
    csp.split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| {
            let mut parts = d.split_whitespace();
            let name = parts.next().unwrap().to_owned();
            (name, parts.map(str::to_owned).collect())
        })
        .collect()
}

fn assert_strict_csp(csp: &str, allowed_extra: &[&str]) {
    let directives = csp_directives(csp);
    let get = |name: &str| {
        directives
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(get("default-src"), Some(vec!["'self'".to_owned()]), "{csp}");
    assert_eq!(get("object-src"), Some(vec!["'none'".to_owned()]), "{csp}");
    for (name, sources) in &directives {
        for source in sources {
            let ok = matches!(source.as_str(), "'self'" | "'none'")
                || allowed_extra.contains(&source.as_str());
            assert!(ok, "{name} allows {source}: {csp}");
        }
    }
    for forbidden in [
        "'unsafe-inline'",
        "'unsafe-eval'",
        "*",
        "http:",
        "https:",
        "data:",
    ] {
        assert!(
            !csp.split_whitespace()
                .any(|t| t.trim_end_matches(';') == forbidden),
            "CSP contains {forbidden}: {csp}"
        );
    }
}

#[test]
fn content_security_policy_is_strict() {
    let config = config();
    let security = &config["app"]["security"];
    let csp = security["csp"].as_str().expect("app.security.csp is set");
    // Tauri's own IPC origins (`invoke` fetches `ipc://localhost` on macOS
    // and Linux, `http://ipc.localhost` on Windows), in connect-src only.
    let ipc = ["ipc:", "http://ipc.localhost"];
    assert_strict_csp(csp, &ipc);
    // The dev policy may also add the local Vite dev server's socket.
    let dev = security["devCsp"]
        .as_str()
        .expect("app.security.devCsp is set");
    assert_strict_csp(
        dev,
        &["ipc:", "http://ipc.localhost", "ws://localhost:5173"],
    );
    assert!(
        !csp.contains("ws:"),
        "production CSP has no WebSocket source: {csp}"
    );
    for policy in [csp, dev] {
        for (name, sources) in csp_directives(policy) {
            if name != "connect-src" {
                assert!(
                    !sources.iter().any(|s| ipc.contains(&s.as_str())),
                    "{name} allows IPC: {policy}"
                );
            } else {
                for s in ipc {
                    assert!(
                        sources.iter().any(|x| x == s),
                        "connect-src lacks {s}: {policy}"
                    );
                }
            }
        }
        // The WebSocket input transport is added at run time only when it
        // is selected (#12), never in the file.
        assert!(!policy.contains("127.0.0.1"), "{policy}");
        let ws: Vec<&str> = policy
            .split_whitespace()
            .filter(|t| t.starts_with("ws:") || t.starts_with("wss:"))
            .collect();
        assert!(
            ws.iter()
                .all(|t| t.trim_end_matches(';') == "ws://localhost:5173"),
            "no WebSocket source in tauri.conf.json beyond the dev server: {policy}"
        );
    }
    assert_ne!(
        security["dangerousDisableAssetCspModification"], true,
        "Tauri must keep adding nonces and hashes"
    );
}

/// Every whitespace-separated token in a config string that holds `://`.
fn collect_urls<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.extend(s.split_whitespace().filter(|t| t.contains("://"))),
        Value::Array(a) => a.iter().for_each(|x| collect_urls(x, out)),
        Value::Object(o) => o.values().for_each(|x| collect_urls(x, out)),
        _ => {}
    }
}

#[test]
fn no_remote_origins() {
    let config = config();
    let mut tokens = Vec::new();
    collect_urls(&config, &mut tokens);
    assert!(!tokens.is_empty(), "the dev URL at least is a URL");
    for t in tokens {
        let t = t.trim_end_matches(';');
        let local = t.starts_with("http://localhost:")
            || t.starts_with("ws://localhost:")
            || t == "http://ipc.localhost";
        assert!(local, "remote origin in tauri.conf.json: {t}");
    }
    assert!(
        config["app"]["security"]
            .get("dangerousRemoteDomainIpcAccess")
            .is_none()
            && config["app"]["security"]["capabilities"]
                .as_array()
                .is_none_or(|c| c.is_empty()),
        "no IPC access for any origin in M0"
    );
    assert!(config["plugins"].as_object().is_none_or(|p| p.is_empty()));
}

#[test]
fn page_is_cross_origin_isolated() {
    // #12: without isolation WebKit rounds performance.now() to 1 ms.
    let config = config();
    let headers = &config["app"]["security"]["headers"];
    assert_eq!(headers["Cross-Origin-Opener-Policy"], "same-origin");
    assert_eq!(headers["Cross-Origin-Embedder-Policy"], "require-corp");
    let vite = std::fs::read_to_string(ui_dir().join("vite.config.ts")).expect("vite config");
    for h in [
        "\"Cross-Origin-Opener-Policy\": \"same-origin\"",
        "\"Cross-Origin-Embedder-Policy\": \"require-corp\"",
    ] {
        assert!(vite.contains(h), "the dev server sends {h} too");
    }
}

#[test]
fn production_build_loads_bundled_files() {
    let config = config();
    let dist = config["build"]["frontendDist"]
        .as_str()
        .expect("build.frontendDist is a local path");
    assert!(
        !dist.contains("://"),
        "frontendDist must be a folder: {dist}"
    );
    let resolved = crate_dir().join(dist);
    assert!(
        resolved.ends_with(Path::new("ui").join("dist")),
        "frontendDist points at ui/dist: {}",
        resolved.display()
    );
}

fn ui_dir() -> PathBuf {
    crate_dir().join("../../ui")
}

/// The M0 in-webview map comparison page (#16, decision 0016): loaded only
/// by `atlas-app --webmap` or `--bench webmap-frame`, never by the default
/// shell. `webmap_page_stays_separate` checks the default page cannot reach it.
fn is_webmap(path: &Path) -> bool {
    let ui = ui_dir().canonicalize().expect("ui dir");
    let Ok(rel) = path
        .canonicalize()
        .expect("ui path")
        .strip_prefix(&ui)
        .map(Path::to_path_buf)
    else {
        return false;
    };
    rel == Path::new("webmap.html") || rel.starts_with(Path::new("src").join("webmap"))
}

fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read ui dir") {
        let path = entry.expect("dir entry").path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            // Build output: dist/, and public/webmap/ (wasm-bindgen output
            // of `pnpm webmap:wasm`, not committed, #16).
            let generated = name == "webmap"
                && path.parent().and_then(Path::file_name) == Some("public".as_ref());
            if name != "node_modules" && name != "dist" && !generated {
                source_files(&path, out);
            }
        } else if [".ts", ".tsx", ".js", ".jsx", ".html", ".css", ".json"]
            .iter()
            .any(|ext| name.ends_with(ext))
            && name != "pnpm-lock.yaml"
        {
            out.push(path);
        }
    }
}

#[test]
fn webgl_is_confined_to_the_block_workspace_and_the_comparison_page() {
    let mut files = Vec::new();
    source_files(&ui_dir(), &mut files);
    // The default page only; the web map comparison page is separate (#16).
    files.retain(|f| !is_webmap(f));
    assert!(
        files.iter().any(|f| f.ends_with("App.tsx")),
        "ui sources found: {files:?}"
    );
    let forbidden = [
        "<canvas",
        "HTMLCanvasElement",
        "OffscreenCanvas",
        "getContext(",
        "webgl",
        "WebGL",
        "navigator.gpu",
        "GPUCanvasContext",
        "\"three\"",
        "\"babylonjs\"",
    ];
    // The minimap (#134, SDD 10) draws the city's outline, not the map, on a
    // 2D canvas: its files, and the end-to-end test that reads its pixels,
    // may use the 2D canvas words; so may the highlight test, which reads
    // the minimap's marks (#348). Only the block scene uses Three.js.
    // Native and docked views must remain independent of that renderer.
    let flat_canvas = [
        "<canvas",
        "HTMLCanvasElement",
        "OffscreenCanvas",
        "getContext(",
    ];
    for file in files {
        let text = std::fs::read_to_string(&file).expect("read ui source");
        let path = file.to_string_lossy().replace('\\', "/");
        let minimap = path.contains("/src/regions/minimap/")
            || path.ends_with("/e2e/minimap.spec.ts")
            || path.ends_with("/e2e/highlight.spec.ts");
        for word in forbidden {
            if (file == ui_dir().join("package.json") && word == "\"three\"")
                || (file == ui_dir().join("src/workspace/scene.ts")
                    && matches!(word, "\"three\"" | "webgl" | "WebGL"))
                || (file == ui_dir().join("src/workspace/sceneRibbons.ts")
                    && matches!(word, "\"three\"" | "WebGL"))
                || (file == ui_dir().join("src/workspace/scenePlan.test.ts") && word == "\"three\"")
                || (file == ui_dir().join("src/strings/blocks.ts") && word == "WebGL")
            {
                continue;
            }
            if minimap && flat_canvas.contains(&word) {
                continue;
            }
            assert!(
                !text.contains(word),
                "{} contains {word}: web rendering belongs in the block workspace",
                file.display()
            );
        }
    }
}

#[test]
fn ui_page_is_transparent_and_uses_no_remote_resources() {
    let css = std::fs::read_to_string(ui_dir().join("src/styles.css")).expect("styles.css");
    assert!(
        css.contains("background: transparent"),
        "html, body, #root transparent"
    );
    for dir in ["src", "."] {
        let mut files = Vec::new();
        source_files(&ui_dir().join(dir), &mut files);
        for file in files {
            if file.ends_with("package.json") || file.ends_with("tsconfig.json") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            for remote in ["http://", "https://", "//fonts.", "@import url("] {
                assert!(
                    !text.contains(remote),
                    "{} references {remote}",
                    file.display()
                );
            }
        }
    }
}

/// The default page never loads the web map comparison (#16): no file of the
/// default page names it, and the shell's own window loads the default page.
#[test]
fn webmap_page_stays_separate() {
    let mut files = Vec::new();
    source_files(&ui_dir(), &mut files);
    let default_page: Vec<_> = files.iter().filter(|f| !is_webmap(f)).collect();
    assert!(
        default_page.iter().any(|f| f.ends_with("index.html")),
        "{default_page:?}"
    );
    for file in default_page {
        if file.ends_with("vite.config.ts") || file.ends_with("package.json") {
            // The build lists both pages; that loads neither.
            continue;
        }
        let text = std::fs::read_to_string(file).unwrap();
        assert!(
            !text.contains("webmap") && !text.contains("atlas_web"),
            "{} refers to the web map page",
            file.display()
        );
    }
    let shell = std::fs::read_to_string(crate_dir().join("src/shell.rs")).unwrap();
    assert!(
        !shell.contains("webmap"),
        "the default shell never opens the web map page"
    );
}

/// WebAssembly compilation is allowed only at run time in the web map mode
/// (#16, `atlas_app::allow_wasm`); the shell's own policy never allows it.
#[test]
fn config_never_allows_wasm_eval() {
    let text = std::fs::read_to_string(crate_dir().join("tauri.conf.json")).unwrap();
    assert!(
        !text.contains("wasm-unsafe-eval"),
        "tauri.conf.json allows wasm-unsafe-eval"
    );
    let config = config();
    let csp = config["app"]["security"]["csp"].as_str().unwrap();
    assert!(atlas_app::allow_wasm(csp).contains("'wasm-unsafe-eval'"));
}

/// The self-test's patch is drawn by `ui/` and looked for by the shell: the
/// colour and size in `styles.css` must be the ones the shell expects.
#[test]
fn self_test_patch_matches_the_shell() {
    let css = std::fs::read_to_string(ui_dir().join("src/styles.css")).expect("read styles.css");
    let start = css.find(".selftest-patch").expect(".selftest-patch rule");
    let rule = &css[start..start + css[start..].find('}').expect("rule end")];
    let [r, g, b] = atlas_app::PATCH_COLOUR;
    let colour = format!("background: #{r:02x}{g:02x}{b:02x};");
    assert!(rule.contains(&colour), "{colour} missing from {rule}");
    let side = format!("{}px", atlas_app::PATCH_CSS_PX);
    assert!(rule.contains(&format!("width: {side};")), "{rule}");
    assert!(rule.contains(&format!("height: {side};")), "{rule}");
    // Centred, so the shell's probe at the middle of the window hits it.
    for needle in [
        "position: fixed;",
        "left: 50%;",
        "top: 50%;",
        "translate(-50%, -50%)",
    ] {
        assert!(rule.contains(needle), "{needle} missing from {rule}");
    }
}
