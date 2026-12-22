use clap::Command as Cli;

fn help() {}
fn accounts() {}
fn create_user() {}
fn create() {}
fn ghost() {}

fn main() {
    let matches = Cli::new("tool")
        .subcommand(Cli::new("user")
            .subcommand(Cli::new("create")
                .visible_alias("add")
                .alias("new")))
        .subcommand(Cli::new("ghost"))
        .get_matches();
    match matches.subcommand() {
        Some(("user", user)) => match user.subcommand() {
            Some(("create", _)) => create_user(),
            None => accounts(),
            _ => {}
        },
        Some(("ghost", _)) => generated_dispatch!(ghost),
        Some(("undeclared", _)) => create(),
        None => help(),
        _ => {}
    }
}

fn unrelated() {
    let matches = Other::new("fake").subcommand(Other::new("ghost")).get_matches();
    match matches.subcommand() {
        Some(("ghost", _)) => ghost(),
        _ => {}
    }
}
