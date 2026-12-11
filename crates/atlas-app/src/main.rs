// M0 keeps the console on Windows in every build so `--overlay-check` output
// is visible. Hiding it (`windows_subsystem = "windows"`) is for packaging.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
    let options = match atlas_app::Options::parse(&args) {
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
