mod commands;

const SOURCE: &str = include_str!("fixtures/clap/main.rs");
const EXPECTED: &str = include_str!("fixtures/clap/expected.txt");

#[test]
fn clap_pairs_builders_with_dispatch_and_tracks_alias_edits() {
    commands::exercise(
        "main.rs",
        SOURCE,
        EXPECTED,
        &SOURCE.replace("use clap::", "use other::"),
    );
}

#[test]
fn unaliased_import_and_qualified_constructor() {
    let plain = SOURCE.replace(" as Cli", "").replace("Cli::", "Command::");
    commands::inspect("main.rs", &plain, EXPECTED);
    let qualified = plain
        .replace("use clap::Command;", "")
        .replace("Command::", "clap::Command::");
    commands::inspect("main.rs", &qualified, EXPECTED);
}

#[test]
fn local_clap_namespace_is_not_the_framework() {
    let qualified = SOURCE
        .replace("use clap::Command as Cli;", "use other as clap;")
        .replace("Cli::", "clap::Command::");
    commands::inspect("main.rs", &qualified, "");
    commands::inspect("main.rs", &format!("mod clap {{}}\n{SOURCE}"), "");
}

#[test]
fn nested_match_on_an_unrelated_receiver_cannot_bind() {
    let source = SOURCE.replace("match user.", "match other.");
    commands::inspect("main.rs", &source, EXPECTED.lines().next().unwrap());
}
