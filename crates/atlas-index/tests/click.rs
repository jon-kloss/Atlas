mod commands;

const SOURCE: &str = include_str!("fixtures/click/cli.py");
const EXPECTED: &str = include_str!("fixtures/click/expected.txt");

#[test]
fn click_binds_the_decorated_definition_and_tracks_alias_edits() {
    commands::exercise(
        "cli.py",
        SOURCE,
        EXPECTED,
        &SOURCE.replace("click", "other"),
    );
}

#[test]
fn non_group_commands_cannot_register_children() {
    let source = SOURCE.replace("@root.group()", "@root.command()");
    let expected = EXPECTED
        .lines()
        .filter(|line| !line.contains("tool user ") || line.ends_with(" user_group"))
        .collect::<Vec<_>>()
        .join("\n");
    commands::inspect("cli.py", &source, &expected);
}
