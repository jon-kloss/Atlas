//! Checks the Rust frame code against `ui/src/api/frame.fixture.json`, the
//! file `ui/src/api/frame.test.ts` also reads. Run with
//! `ATLAS_WRITE_FIXTURE=1` to rewrite it after a deliberate layout change.

use atlas_api::NodeKind;
use atlas_api::frame::{
    BytesMeta, Frame, NodeListMeta, NodeRow, decode_node_list, encode_node_list,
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
    let list_meta = |total, unit: &str| NodeListMeta {
        total,
        value_unit: unit.into(),
    };
    json!({
        "_comment": "Written by crates/atlas-api/tests/frame_fixture.rs (ATLAS_WRITE_FIXTURE=1); read by it and by ui/src/api/frame.test.ts.",
        "cases": [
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
        ],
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
