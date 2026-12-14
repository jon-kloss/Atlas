//! Checks the Rust frame code against `ui/src/api/frame.fixture.json`, the
//! file `ui/src/api/frame.test.ts` also reads. Run with
//! `ATLAS_WRITE_FIXTURE=1` to rewrite it after a deliberate layout change.

use atlas_api::NodeKind;
use atlas_api::frame::{
    BytesMeta, FileMeta, Frame, MinimapMeta, NodeListMeta, NodeRow, RectRow, SpanRow, SpansMeta,
    decode_node_list, decode_rects, decode_spans, encode_node_list, encode_rects, encode_spans,
};
use atlas_api::links::{
    Confidence, ConnectionGroup, Direction, EdgeKind, Grain, LinkRow, LinksMeta, LinksSummary,
    UnusedLevel, decode_links, encode_links,
};
use serde_json::{Value, json};

const PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../ui/src/api/frame.fixture.json"
);

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn row(id: u64, kind: NodeKind, flags: u8, value: f32, name: &str) -> NodeRow {
    NodeRow {
        id,
        kind,
        flags,
        value,
        name: name.into(),
    }
}

fn row_json(r: &NodeRow) -> Value {
    json!({
        "id": format!("{:016x}", r.id),
        "kind": serde_json::to_value(r.kind).unwrap(),
        "flags": r.flags,
        "value": r.value,
        "name": r.name,
    })
}

fn row_from_json(v: &Value) -> NodeRow {
    NodeRow {
        id: u64::from_str_radix(v["id"].as_str().unwrap(), 16).unwrap(),
        kind: serde_json::from_value(v["kind"].clone()).unwrap(),
        flags: v["flags"].as_u64().unwrap() as u8,
        value: v["value"].as_f64().unwrap() as f32,
        name: v["name"].as_str().unwrap().into(),
    }
}

fn link_row_json(r: &LinkRow) -> Value {
    json!({
        "id": format!("{:016x}", r.id),
        "kind": r.kind,
        "direction": r.direction,
        "edgeKind": r.edge_kind,
        "confidence": r.confidence,
        "depth": r.depth,
        "level": r.level,
        "count": r.count,
        "group": r.group,
        "line": r.line,
        "name": r.name,
        "path": r.path,
    })
}

fn link_row_from_json(v: &Value) -> LinkRow {
    fn field<T: serde::de::DeserializeOwned>(v: &Value, k: &str) -> T {
        serde_json::from_value(v[k].clone()).unwrap()
    }
    LinkRow {
        id: u64::from_str_radix(v["id"].as_str().unwrap(), 16).unwrap(),
        kind: field(v, "kind"),
        direction: field(v, "direction"),
        edge_kind: field(v, "edgeKind"),
        confidence: field(v, "confidence"),
        depth: field(v, "depth"),
        level: field(v, "level"),
        count: field(v, "count"),
        group: field(v, "group"),
        line: field(v, "line"),
        name: field(v, "name"),
        path: field(v, "path"),
    }
}

fn links_cases() -> Vec<Value> {
    let case = |name: &str, meta: LinksMeta, rows: Vec<LinkRow>| {
        json!({
            "name": name,
            "kind": "links",
            "meta": serde_json::to_value(&meta).unwrap(),
            "rows": rows.iter().map(link_row_json).collect::<Vec<_>>(),
            "hex": hex(&encode_links(&meta, &rows).unwrap()),
        })
    };
    let node = atlas_api::NodeRef {
        id: atlas_api::NodeId::from(atlas_core::NodeId(0x8000_0000_0000_0010)),
        kind: NodeKind::File,
        name: "größe.rs".into(),
        path: Some("src/größe.rs".into()),
    };
    let link = |id: u64, kind: NodeKind, name: &str, path: &str| {
        LinkRow::node(id, kind, name.into(), path.into())
    };
    let mut out_calls = link((1 << 53) + 1, NodeKind::Symbol, "日本語 😀", "src/b.rs");
    out_calls.direction = Some(Direction::Out);
    out_calls.edge_kind = Some(EdgeKind::Calls);
    out_calls.confidence = Some(Confidence::Resolved);
    out_calls.count = 3;
    out_calls.line = 42;
    let mut in_changes = link(u64::MAX, NodeKind::File, "<b>x</b>.py", "a/<b>x</b>.py");
    in_changes.direction = Some(Direction::In);
    in_changes.edge_kind = Some(EdgeKind::ChangesWith);
    in_changes.confidence = Some(Confidence::Possible);
    in_changes.count = 4_000_000_000;
    let mut unused = link(7, NodeKind::Symbol, "delta", "src/d.rs");
    unused.level = Some(UnusedLevel::PossiblyUnused);
    unused.depth = 255;
    unused.group = u32::MAX;
    unused.line = 9;
    vec![
        case(
            "links empty",
            LinksMeta {
                total: 0,
                grain: Grain::File,
                include_possible: false,
                summary: LinksSummary::Hubs { non_test_files: 0 },
            },
            vec![],
        ),
        case(
            "links connections with every field",
            LinksMeta {
                total: 5,
                grain: Grain::Symbol,
                include_possible: true,
                summary: LinksSummary::Connections {
                    node: node.clone(),
                    groups: vec![
                        ConnectionGroup {
                            direction: Direction::Out,
                            kind: EdgeKind::Calls,
                            confidence: Confidence::Resolved,
                            nodes: 1,
                            references: 3,
                        },
                        ConnectionGroup {
                            direction: Direction::In,
                            kind: EdgeKind::ChangesWith,
                            confidence: Confidence::Possible,
                            nodes: 1,
                            references: 4_000_000_000,
                        },
                    ],
                },
            },
            vec![
                out_calls,
                in_changes,
                unused,
                link(0, NodeKind::Region, "", ""),
            ],
        ),
    ]
}

fn generate() -> Value {
    let bytes_case = |name: &str, media: &str, payload: &[u8]| {
        let frame = Frame::new(
            BytesMeta {
                media_type: media.into(),
            },
            payload.to_vec(),
        );
        json!({
            "name": name,
            "kind": "bytes",
            "meta": {"mediaType": media},
            "payloadHex": hex(payload),
            "hex": hex(&frame.encode().unwrap()),
        })
    };
    let list_case = |name: &str, meta: NodeListMeta, rows: Vec<NodeRow>| {
        json!({
            "name": name,
            "kind": "nodeList",
            "meta": {"total": meta.total, "valueUnit": meta.value_unit},
            "rows": rows.iter().map(row_json).collect::<Vec<_>>(),
            "hex": hex(&encode_node_list(&meta, &rows).unwrap()),
        })
    };
    let spans_case = |name: &str, skipped: Option<&str>, rows: Vec<SpanRow>| {
        let names: Vec<String> = ["keyword", "string", "comment"].map(String::from).to_vec();
        let meta = SpansMeta {
            count: 0,
            skipped: skipped.map(String::from),
            class_names: names.clone(),
        };
        json!({
            "name": name,
            "kind": "spans",
            "meta": {"count": rows.len(), "skipped": skipped, "classNames": names},
            "rows": rows.iter().map(|r| json!([r.start, r.end, r.class])).collect::<Vec<_>>(),
            "hex": hex(&encode_spans(&meta, &rows).unwrap()),
        })
    };
    let rects_case = |name: &str, regions: bool, rows: Vec<RectRow>| {
        let meta = MinimapMeta {
            bounds: [0.0, -30.0, 100.0, 20.0],
            count: 0,
            generation: 7,
            regions,
            simplified: false,
        };
        json!({
            "name": name,
            "kind": "rects",
            "meta": {"bounds": meta.bounds, "count": rows.len(), "generation": 7,
                     "regions": regions, "simplified": false},
            "rows": rows.iter().map(|r| json!([r.x, r.y, r.w, r.h, r.category, r.kind])).collect::<Vec<_>>(),
            "hex": hex(&encode_rects(&meta, &rows).unwrap()),
        })
    };
    let rect = |x, y, w, h, category, kind| RectRow {
        x,
        y,
        w,
        h,
        category,
        kind,
    };
    let file_case = |name: &str, meta: FileMeta, text: &str| {
        json!({
            "name": name,
            "kind": "file",
            "meta": serde_json::to_value(&meta).unwrap(),
            "text": text,
            "hex": hex(&Frame::new(meta, text.as_bytes().to_vec()).encode().unwrap()),
        })
    };
    let file_meta = |binary: bool| FileMeta {
        node: atlas_api::NodeId::from(atlas_core::NodeId(0x8000_0000_0000_0007)),
        name: if binary { "logo.png" } else { "größe.rs" }.into(),
        len: if binary { 6_000_000.0 } else { 31.0 },
        lines: if binary { 0 } else { 2 },
        encoding: if binary {
            atlas_api::Encoding::Utf8
        } else {
            atlas_api::Encoding::Utf8Bom
        },
        line_ending: if binary {
            atlas_api::LineEnding::None
        } else {
            atlas_api::LineEnding::CrLf
        },
        read_only: binary.then_some(atlas_api::ReadOnlyReason::Binary),
        binary,
        has_text: !binary,
        text_limit: 64_000_000.0,
        disk_hash: "0123456789abcdef".repeat(4),
    };
    let span = |start, end, class| SpanRow { start, end, class };
    let list_meta = |total, unit: &str| NodeListMeta {
        total,
        value_unit: unit.into(),
    };
    json!({
        "_comment": "Written by crates/atlas-api/tests/frame_fixture.rs (ATLAS_WRITE_FIXTURE=1); read by it and by ui/src/api/frame.test.ts.",
        "cases": (vec![
            bytes_case("bytes empty", "application/octet-stream", &[]),
            bytes_case("bytes text with multi-byte characters", "text/utf-8",
                "fn größe() { /* 日本語 😀 */ }\n".as_bytes()),
            list_case("node list empty", list_meta(0, ""), vec![]),
            list_case("node list with ids above 2^53 and multi-byte names", list_meta(1234, "lines"), vec![
                row(0, NodeKind::Region, 0, 0.0, ""),
                row((1 << 53) + 1, NodeKind::File, 1, 1.25, "main.rs"),
                row(0x8000_0000_0000_0001, NodeKind::Symbol, 255, -0.5, "größe 日本語 😀"),
                row(u64::MAX, NodeKind::Resource, 128, 3.0e9, "<b>x</b>"),
            ]),
            // `list_ranked_files` (#139): path as the name, the lens value, and a
            // total that is more than the rows sent.
            list_case("node list of ranked files with a larger total", list_meta(20_001, "lines"), vec![
                row(0x8000_0000_0000_0010, NodeKind::File, 0, 12_345.0, "crates/größe/src/lib.rs"),
                row(7, NodeKind::File, 0, 40.0, "a/b.py"),
                row(9, NodeKind::File, 0, 0.0, "assets/<b>logo</b>.png"),
            ]),
            spans_case("spans empty and skipped", Some("file is over 400000 bytes"), vec![]),
            spans_case("spans with large offsets", None, vec![
                span(0, 6, 0),
                span(7, 12, 1),
                span(13, 40, 2),
                span(4_294_967_000, 4_294_967_295, 1),
            ]),
            rects_case("rects empty", false, vec![]),
            rects_case("rects districts", false, vec![
                rect(0.0, 0.0, 60.5, 50.0, 0, 1),
                rect(60.5, 0.25, 39.5, 20.0, 9, 1),
            ]),
            rects_case("rects regions", true, vec![rect(0.0, 0.0, 100.0, 50.0, 65535, 0)]),
            file_case("file with editor text", file_meta(false), "fn größe() {}\n// 😀\n"),
            file_case("file binary without text", file_meta(true), ""),
        ].into_iter().chain(links_cases()).collect::<Vec<_>>()),
    })
}

#[test]
fn rust_and_fixture_agree() {
    let want = generate();
    if std::env::var_os("ATLAS_WRITE_FIXTURE").is_some() {
        let mut text = serde_json::to_string_pretty(&want).unwrap();
        text.push('\n');
        std::fs::write(PATH, text).unwrap();
    }
    let got: Value = serde_json::from_str(&std::fs::read_to_string(PATH).unwrap()).unwrap();
    // Encoder side: what Rust writes is what the file holds.
    assert_eq!(
        got, want,
        "fixture is stale; run with ATLAS_WRITE_FIXTURE=1"
    );
    // Decoder side: the file's bytes decode to the file's description.
    for case in got["cases"].as_array().unwrap() {
        let bytes = unhex(case["hex"].as_str().unwrap());
        match case["kind"].as_str().unwrap() {
            "bytes" => {
                let f = Frame::<BytesMeta>::decode(&bytes).unwrap();
                assert_eq!(
                    f.meta.media_type,
                    case["meta"]["mediaType"].as_str().unwrap()
                );
                assert_eq!(hex(&f.payload), case["payloadHex"].as_str().unwrap());
            }
            "file" => {
                let f = Frame::<FileMeta>::decode(&bytes).unwrap();
                assert_eq!(serde_json::to_value(&f.meta).unwrap(), case["meta"]);
                assert_eq!(f.payload, case["text"].as_str().unwrap().as_bytes());
            }
            "rects" => {
                let (meta, rows) = decode_rects(&bytes).unwrap();
                assert_eq!(
                    u64::from(meta.count),
                    case["meta"]["count"].as_u64().unwrap()
                );
                assert_eq!(meta.generation, 7);
                let expect: Vec<RectRow> = case["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| RectRow {
                        x: r[0].as_f64().unwrap() as f32,
                        y: r[1].as_f64().unwrap() as f32,
                        w: r[2].as_f64().unwrap() as f32,
                        h: r[3].as_f64().unwrap() as f32,
                        category: r[4].as_u64().unwrap() as u16,
                        kind: r[5].as_u64().unwrap() as u8,
                    })
                    .collect();
                assert_eq!(rows, expect);
            }
            "links" => {
                let (meta, rows) = decode_links(&bytes).unwrap();
                assert_eq!(serde_json::to_value(&meta).unwrap(), case["meta"]);
                let expect: Vec<LinkRow> = case["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(link_row_from_json)
                    .collect();
                assert_eq!(rows, expect);
            }
            "spans" => {
                let (meta, rows) = decode_spans(&bytes).unwrap();
                assert_eq!(
                    u64::from(meta.count),
                    case["meta"]["count"].as_u64().unwrap()
                );
                assert_eq!(meta.skipped.as_deref(), case["meta"]["skipped"].as_str());
                let expect: Vec<SpanRow> = case["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| SpanRow {
                        start: r[0].as_u64().unwrap() as u32,
                        end: r[1].as_u64().unwrap() as u32,
                        class: r[2].as_u64().unwrap() as u8,
                    })
                    .collect();
                assert_eq!(rows, expect);
            }
            _ => {
                let (meta, rows) = decode_node_list(&bytes).unwrap();
                assert_eq!(
                    u64::from(meta.total),
                    case["meta"]["total"].as_u64().unwrap()
                );
                let expect: Vec<NodeRow> = case["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(row_from_json)
                    .collect();
                assert_eq!(rows, expect);
            }
        }
    }
}
