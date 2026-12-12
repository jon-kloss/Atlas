// M0 keeps the console on Windows in every build so `--overlay-check` output
// is visible. Hiding it (`windows_subsystem = "windows"`) is for packaging.

fn main() {
    // Lossy only for the web map check: its flags are all ASCII.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // The M0 in-webview map comparison (#16) is a separate mode; without its
    // flags the shell below runs exactly as before.
    if atlas_app::WebmapOptions::wanted(&args) {
        match atlas_app::WebmapOptions::parse(&args) {
            Ok(options) => std::process::exit(atlas_app::run_webmap(options)),
            Err(message) if message == "help" => {
                println!("{}", atlas_app::WEBMAP_USAGE);
                return;
            }
            Err(message) => {
                eprintln!("atlas-app: {message}\n\n{}", atlas_app::WEBMAP_USAGE);
                std::process::exit(2);
            }
        }
    }
    let raw: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let options = match atlas_app::Options::parse_os(raw) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("atlas-app: {message}\n\n{}", atlas_app::USAGE);
            std::process::exit(2);
        }
    };
    if options.help {
        println!("{}\n\n{}", atlas_app::USAGE, atlas_app::WEBMAP_USAGE);
        return;
    }
    atlas_app::run(options);
}
