use atlas_bridge::{
    LaunchTemplate::{self, *},
    RowStatus, builtin_rows, row,
};

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn rows_match_sdd_13_2() {
    let want: Vec<(&str, LaunchTemplate, RowStatus)> = vec![
        (
            "vscode",
            Url("vscode://file/{path}:{line}:{column}".into()),
            RowStatus::Confirmed,
        ),
        (
            "cursor",
            Url("cursor://file/{path}:{line}:{column}".into()),
            RowStatus::Unverified,
        ),
        (
            "windsurf",
            Url("windsurf://file/{path}:{line}:{column}".into()),
            RowStatus::Unverified,
        ),
        (
            "zed",
            Command(s(&["zed", "{path}:{line}:{column}"])),
            RowStatus::Unverified,
        ),
        (
            "jetbrains",
            Command(s(&[
                "idea", "--line", "{line}", "--column", "{column}", "{path}",
            ])),
            RowStatus::Unverified,
        ),
        (
            "sublime",
            Command(s(&["subl", "{path}:{line}:{column}"])),
            RowStatus::Unverified,
        ),
        (
            "xcode",
            Command(s(&["xed", "--line", "{line}", "{path}"])),
            RowStatus::Unverified,
        ),
        (
            "emacs",
            Command(s(&["emacsclient", "-n", "+{line}:{column}", "{path}"])),
            RowStatus::Unverified,
        ),
        (
            "neovim",
            Terminal(s(&["nvim", "+{line}", "{path}"])),
            RowStatus::Unverified,
        ),
        (
            "helix",
            Terminal(s(&["hx", "{path}:{line}:{column}"])),
            RowStatus::Unverified,
        ),
        (
            "visualstudio",
            Command(s(&["devenv", "/Edit", "{path}"])),
            RowStatus::Unverified,
        ),
    ];
    assert_eq!(builtin_rows().len(), want.len());
    for (id, t, st) in want {
        let r = row(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(r.template, t, "{id}");
        assert_eq!(r.status, st, "{id}");
        assert!(r.detect.is_some(), "{id}");
    }
    let mut ids: Vec<_> = builtin_rows().iter().map(|r| &r.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 11);
}
