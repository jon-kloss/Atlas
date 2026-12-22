//! Hand-labelled sites. All fixtures are data, including client imports.

use std::collections::BTreeSet;

use atlas_adapt::resource::{Kind, Resource, Site, extract};
use atlas_core::EdgeKind::{ConfiguredBy, Reads, Receives, Sends, Writes};
use atlas_core::{Confidence, EdgeKind, NodeId, NodeKind, RepoPath};

const SCHEMA: &str = include_str!("fixtures/resources/schema.sql");
const MIGRATION: &str = include_str!("fixtures/resources/migration.sql");
const CLIENT: &str = include_str!("fixtures/resources/client.ts");

fn sites(unit: &str, path: &str, text: &str) -> Vec<Site> {
    let path = RepoPath::try_from(path).unwrap();
    let file = NodeId::derive(&path, "", NodeKind::File);
    extract(&RepoPath::try_from(unit).unwrap(), file, &path, text)
}

fn check(path: &str, text: &str, expected: &[(u32, u32, EdgeKind, &str)]) {
    let file = NodeId::derive(&RepoPath::try_from(path).unwrap(), "", NodeKind::File);
    let unit = RepoPath::try_from("shop").unwrap();
    let actual = sites("shop", path, text);
    assert_eq!(actual.len(), expected.len(), "{actual:#?}");
    for (site, &(line, column, kind, name)) in actual.iter().zip(expected) {
        let id = NodeId::derive(&unit, name, NodeKind::Resource);
        assert_eq!(site.file, file);
        assert_eq!(site.resource.context, unit);
        assert_eq!(site.resource.qualified_name(), name);
        assert_eq!(site.resource.initial_id(), id);
        assert_eq!((site.line, site.column, site.kind), (line, column, kind));
        assert_eq!(site.confidence, Confidence::Likely);
        let endpoints = if kind == Receives {
            (id, file)
        } else {
            (file, id)
        };
        assert_eq!(site.endpoints(id), endpoints);
    }
}

#[test]
fn schema_migration_and_client_share_a_table_and_retain_every_site() {
    check(
        "schema.sql",
        SCHEMA,
        &[
            (2, 27, Writes, "table:sales.orders"),
            (6, 13, Writes, "table:archive.orders"),
        ],
    );
    check(
        "migration.sql",
        MIGRATION,
        &[
            (3, 4, Writes, "table:sales.orders"),
            (4, 7, Writes, "table:sales.orders"),
        ],
    );
    check(
        "client.ts",
        CLIENT,
        &[
            (6, 52, ConfiguredBy, "env:DATABASE_URL"),
            (8, 32, ConfiguredBy, "env:BROKER_URL"),
            (9, 14, ConfiguredBy, "config:orders.limit"),
            (12, 24, Writes, "table:sales.orders"),
            (13, 2, Sends, "queue:orders"),
            (14, 2, Sends, "topic:orders"),
            (16, 0, Receives, "queue:orders"),
            (17, 0, Receives, "topic:orders"),
            (18, 24, Reads, "table:sales.orders"),
        ],
    );
    let resources: BTreeSet<Resource> = [
        ("schema.sql", SCHEMA),
        ("migration.sql", MIGRATION),
        ("client.ts", CLIENT),
    ]
    .into_iter()
    .flat_map(|(path, text)| sites("shop", path, text))
    .map(|site| site.resource)
    .collect();
    assert_eq!(resources.len(), 7);
    let ids: BTreeSet<_> = resources.iter().map(Resource::initial_id).collect();
    assert_eq!(ids.len(), resources.len());
    for site in sites("warehouse", "worker.ts", CLIENT) {
        assert!(!ids.contains(&site.resource.initial_id()));
    }
}

#[test]
fn each_client_is_detected_by_its_own_bindings() {
    check(
        "pg/index.ts",
        include_str!("fixtures/resources/pg/index.ts"),
        &[
            (3, 22, Writes, "table:orders"),
            (4, 22, Writes, "table:orders"),
        ],
    );
    check(
        "bullmq/index.ts",
        include_str!("fixtures/resources/bullmq/index.ts"),
        &[
            (3, 0, Sends, "queue:events"),
            (4, 0, Receives, "queue:events"),
        ],
    );
    check(
        "mqtt/index.ts",
        include_str!("fixtures/resources/mqtt/index.ts"),
        &[
            (3, 0, Sends, "topic:sales/events"),
            (4, 0, Receives, "topic:sales/events"),
        ],
    );
    check(
        "config/index.ts",
        include_str!("fixtures/resources/config/index.ts"),
        &[(2, 0, ConfiguredBy, "config:app.port")],
    );
}

#[test]
fn default_arguments_read_keys_without_shadowing_the_global() {
    for path in ["start.js", "start.ts", "start.tsx"] {
        check(
            path,
            "function start(port = process.env.PORT) {}\nprocess.env.HOST;",
            &[
                (1, 34, ConfiguredBy, "env:PORT"),
                (2, 12, ConfiguredBy, "env:HOST"),
            ],
        );
    }
    check(
        "start.ts",
        "function f({key: process}) { return process.env.PORT; }",
        &[],
    );
}

#[test]
fn read_after_parentheses_and_preserve_same_line_sites() {
    check(
        "report.sql",
        "SELECT COUNT(*) FROM orders; DELETE FROM orders;",
        &[
            (1, 21, Reads, "table:orders"),
            (1, 41, Writes, "table:orders"),
        ],
    );
}

#[test]
fn dynamic_decoy_and_value_positions_are_not_names() {
    check("near.ts", include_str!("fixtures/resources/near.ts"), &[]);
    check("near.sql", include_str!("fixtures/resources/near.sql"), &[]);
    check(".env", "KEY=process.env.NOT_A_REFERENCE", &[]);
    check(".env.local.ts", "process.env.NOT_A_REFERENCE", &[]);
    check(
        "mock.js",
        "function f(process) { return process.env.LOCAL; }",
        &[],
    );
    check(
        "mock.ts",
        r#"import type { Worker } from "bullmq";
new Worker("type_only", run);"#,
        &[],
    );
    check(
        "mock.ts",
        r#"import { Worker } from "bullmq";
function f(Worker: any) { new Worker("shadowed", run); }"#,
        &[],
    );
}

#[test]
fn replace_the_consumers_evidence_after_a_rename_and_removal() {
    let before = "import { Worker } from 'bullmq';\nnew Worker('orders', run);";
    let after = before.replace("orders", "returns");
    check("jobs.js", before, &[(2, 0, Receives, "queue:orders")]);
    check("jobs.js", &after, &[(2, 0, Receives, "queue:returns")]);
    check("jobs.js", "import { Worker } from 'bullmq';", &[]);
    let updated = sites("shop", "jobs.js", &after);
    assert_eq!(updated, sites("shop", "jobs.js", &after));
    assert_eq!(updated[0].resource.kind, Kind::Queue);
}

#[test]
fn only_key_names_leave_the_extractor() {
    let text = "const a = process.env.PORT ?? 'placeholder'; const b = process.env.PORT;";
    let sites_before = sites("shop", "env.tsx", text);
    assert_eq!(sites_before.len(), 2);
    assert_eq!(
        sites_before,
        sites(
            "shop",
            "env.tsx",
            &text.replace("placeholder", "replacement")
        )
    );
    assert!(!format!("{sites_before:?}").contains("placeholder"));
    assert!(sites_before.iter().all(|s| s.resource.name == "PORT"));
}
