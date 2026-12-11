//! `cargo run -p atlas-git --example info -- <folder>`
use std::path::Path;

fn main() {
    let Some(arg) = std::env::args().nth(1) else {
        eprintln!("usage: info <folder>");
        std::process::exit(2);
    };
    let root = Path::new(&arg);
    match atlas_git::open_detailed(root) {
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        Ok(atlas_git::Opened::NoGit(reason)) => {
            println!("no git: {reason}");
            println!("repo id: {}", atlas_git::repo_id(None, None, root));
        }
        Ok(atlas_git::Opened::Repo(repo)) => match repo.info() {
            Ok(info) => {
                println!("{info:#?}");
                println!("repo id: {}", atlas_git::repo_id(None, Some(&info), root));
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        },
    }
}
