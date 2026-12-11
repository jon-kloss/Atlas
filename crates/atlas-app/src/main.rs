// M0 keeps the console on Windows in every build so `--overlay-check` output
// is visible. Hiding it (`windows_subsystem = "windows"`) is for packaging.

fn main() {
    let options = match atlas_app::Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("atlas-app: {message}\n\n{}", atlas_app::USAGE);
            std::process::exit(2);
        }
    };
    if options.help {
        println!("{}", atlas_app::USAGE);
        return;
    }
    atlas_app::run(options);
}
