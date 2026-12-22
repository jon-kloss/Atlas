//! Derived flow fixtures (#648), through the same call-site reads as the index.

use std::collections::BTreeMap;

use atlas_core::edge::CallRow;
use atlas_core::{Confidence, EdgeKind, Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::calls::{FileCalls, MAX_CALL_ROWS};
use atlas_graph::query::flow::{DerivedFlow, FlowQuery, Fold, MAX_STEPS, Stop};
use atlas_graph::{EdgeRow, NodeRow, SiteRow, Store};

const FILE: NodeId = NodeId(1000);
const OTHER: NodeId = NodeId(1001);
const DOCK: NodeId = NodeId(1002);

fn node(id: NodeId, kind: NodeKind) -> NodeRow {
    NodeRow {
        id,
        parent: None,
        kind,
        subkind: Subkind(0),
        name: format!("n{id}"),
        path: RepoPath::try_from(format!("n{id}").as_str()).unwrap(),
        file: None,
        start_line: 1,
        end_line: 6,
        lang: Lang::Rust,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

fn call(src: u64, dst: u64, column: u32) -> CallRow {
    CallRow {
        src: NodeId(src),
        dst: NodeId(dst),
        line: 2,
        column: Some(column),
        confidence: Confidence::Exact,
        projected_src: None,
    }
}

// Symbols 1..=n default to six lines in FILE. Give exceptions as
// (symbol, owning file, line count).
fn fixture(n: u64, exceptions: &[(u64, NodeId, u32)], rows: &[CallRow]) -> Store {
    let mut store = Store::in_memory().unwrap();
    let mut nodes = vec![
        node(FILE, NodeKind::File),
        node(OTHER, NodeKind::File),
        node(DOCK, NodeKind::External),
    ];
    for id in 1..=n {
        let mut symbol = node(NodeId(id), NodeKind::Symbol);
        let (_, file, lines) = exceptions
            .iter()
            .copied()
            .find(|&(i, _, _)| i == id)
            .unwrap_or((id, FILE, 6));
        symbol.parent = Some(file);
        symbol.file = Some(file);
        symbol.end_line = lines;
        nodes.push(symbol);
    }
    store.write(|tx| tx.upsert_nodes(&nodes)).unwrap();
    for file in [FILE, OTHER] {
        let mut edges = BTreeMap::new();
        let mut sites = Vec::new();
        let mut calls = Vec::new();
        for &c in rows {
            if !nodes.iter().any(|r| r.id == c.src && r.file == Some(file)) {
                continue;
            }
            let (src, dst, kind) = (c.src, c.dst, EdgeKind::Calls);
            let edge = edges.entry((src, dst)).or_insert(EdgeRow {
                src,
                dst,
                kind,
                confidence: c.confidence,
                count: 0,
            });
            edge.confidence = edge.confidence.max(c.confidence);
            edge.count += 1;
            sites.push(SiteRow {
                src,
                dst,
                kind,
                file,
                line: c.line,
            });
            calls.push(c);
        }
        let edges: Vec<_> = edges.into_values().collect();
        let evidence = FileCalls::new(calls, None);
        store
            .write(|tx| tx.replace_file_links(file, &edges, &sites, &evidence))
            .unwrap();
    }
    store
}

fn route(flow: &DerivedFlow) -> Vec<u64> {
    flow.steps.iter().map(|s| s.node.0).collect()
}

#[test]
fn an_import_alone_never_advances_the_spine() {
    let mut store = fixture(2, &[(2, OTHER, 6)], &[]);
    let import = EdgeRow {
        src: NodeId(1),
        dst: NodeId(2),
        kind: EdgeKind::Imports,
        confidence: Confidence::Exact,
        count: 1,
    };
    store.write(|tx| tx.upsert_edges(&[import])).unwrap();
    let flow = FlowQuery::new(1).derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1]);
    assert_eq!(flow.stop, Stop::NoCandidate);
    assert!(flow.steps[0].branches.is_empty());
}

#[test]
fn folds_keep_evidence_and_only_calls_advance() {
    let store = fixture(
        6,
        &[(2, FILE, 5), (4, FILE, 5), (5, OTHER, 6)],
        &[
            call(1, 2, 0),
            call(1, 2, 3),
            call(1, 3, 5),
            call(1, 4, 9),
            call(1, 6, 12),
            call(2, 3, 0), // local, still trivial
            call(4, 5, 0), // external to 4's file
            call(6, 5, 0), // logging regardless of size or outgoing calls
        ],
    );
    let mut query = FlowQuery::new(7);
    query.logging.insert(NodeId(6));
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1, 4, 5]);
    assert_eq!(flow.stop, Stop::NoCandidate);
    let root = &flow.steps[0];
    assert_eq!(root.next, Some(NodeId(4)));
    assert_eq!(root.branches, [NodeId(3)]);
    assert_eq!(
        root.folded,
        [(NodeId(2), Fold::ShortLocal), (NodeId(6), Fold::Logging)]
    );
    let sites = &root.calls.as_ref().unwrap().ordered;
    assert_eq!(sites.len(), 5);
    assert_eq!(sites[0].column, Some(0));
    assert_eq!(sites[1].column, Some(3));
    assert_eq!(sites[4].candidates[0].dst, NodeId(6));
    assert!(query.derive(&store, FILE).is_err());
    assert!(query.derive(&store, NodeId(99)).is_err());
}

#[test]
fn two_short_helpers_leave_only_the_handler_and_its_evidence() {
    // The #647 POST /orders shape. Neither validate nor persist has
    // outgoing calls. Calling into another file does not by itself
    // prevent the callee from folding into createOrder.
    let mut validate = call(1, 2, 16);
    validate.line = 8;
    validate.confidence = Confidence::Resolved;
    let mut persist = call(1, 3, 16);
    persist.line = 9;
    persist.confidence = Confidence::Resolved;
    let symbols = [(1, FILE, 11), (2, OTHER, 3), (3, OTHER, 3)];
    let store = fixture(3, &symbols, &[persist, validate]);
    let flow = FlowQuery::new(1).derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1]);
    assert_eq!(flow.stop, Stop::NoCandidate);
    let handler = &flow.steps[0];
    assert_eq!(handler.next, None);
    assert!(handler.branches.is_empty());
    assert_eq!(
        handler.folded,
        [(NodeId(2), Fold::ShortLocal), (NodeId(3), Fold::ShortLocal)]
    );
    let sites = &handler.calls.as_ref().unwrap().ordered;
    assert_eq!(sites[0].line, Some(8));
    assert_eq!(sites[1].line, Some(9));
    assert_eq!(sites[0].candidates[0].confidence, Confidence::Resolved);
    assert_eq!(sites[1].candidates[0].confidence, Confidence::Resolved);
}

#[test]
fn body_lines_exclude_multiline_signatures() {
    let rows = [call(1, 2, 0), call(1, 3, 4)];
    let store = fixture(3, &[(2, FILE, 9), (3, FILE, 9)], &rows);
    let mut query = FlowQuery::new(1);
    query.body_lines.insert(NodeId(2), 5);
    query.body_lines.insert(NodeId(3), 6);
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1, 3]);
    assert_eq!(flow.steps[0].folded, [(NodeId(2), Fold::ShortLocal)]);
}

#[test]
fn ambiguous_candidates_and_unknown_positions_keep_their_evidence() {
    let mut possible = call(1, 2, 9);
    possible.confidence = Confidence::Possible;
    let mut unknown = call(1, 4, 0);
    unknown.line = 0;
    unknown.column = None;
    let store = fixture(4, &[], &[unknown, call(1, 3, 9), possible]);
    let mut query = FlowQuery::new(11);
    let default = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&default), [1, 3]);
    assert_eq!(default.steps[0].branches, [NodeId(4)]);

    query.min_confidence = Confidence::Possible;
    let all = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&all), [1, 2]); // same coordinate, lower stable ID
    assert_eq!(all.steps[0].branches, [NodeId(3), NodeId(4)]);
    let calls = all.steps[0].calls.as_ref().unwrap();
    assert_eq!(calls.ordered.len(), 1);
    let candidates = &calls.ordered[0].candidates;
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0].confidence, Confidence::Possible);
    assert_eq!(candidates[1].confidence, Confidence::Exact);
    assert_eq!(calls.unordered[0].line, None);
    assert_eq!(calls.unordered[0].column, None);
    assert!(query.expand(&store, &default, 0, NodeId(4)).is_err());
}

#[test]
fn diamond_counts_once_and_source_position_breaks_the_tie() {
    // Four distinct symbols on each side. Summing paths would double
    // count 5 and pick 2 despite its later call site.
    let mut rows = [
        call(1, 2, 20),
        call(2, 3, 1),
        call(2, 4, 2),
        call(3, 5, 1),
        call(4, 5, 1),
        call(1, 6, 3),
        call(6, 7, 1),
        call(7, 8, 1),
        call(8, 9, 1),
    ];
    let query = FlowQuery::new(17);
    let store = fixture(9, &[], &rows);
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1, 6, 7, 8, 9]);
    assert_eq!(flow.revision, 17);
    let before = flow.clone();
    let branch = query.expand(&store, &flow, 0, NodeId(2)).unwrap();
    assert_eq!(route(&branch), [2, 3, 5]);
    assert_eq!(branch.steps[0].branches, [NodeId(4)]);
    assert_eq!(flow, before);
    assert!(query.expand(&store, &flow, 0, NodeId(6)).is_err());
    let stale = FlowQuery::new(18);
    assert!(stale.expand(&store, &flow, 0, NodeId(2)).is_err());
    rows.reverse();
    let reversed = fixture(9, &[], &rows);
    assert_eq!(flow, query.derive(&reversed, NodeId(1)).unwrap());
    assert_eq!(flow, query.derive(&store, NodeId(1)).unwrap());
}

#[test]
fn hubs_are_branches_even_when_the_only_candidate() {
    let rows = [call(1, 2, 1), call(2, 3, 1), call(1, 4, 4), call(5, 2, 1)];
    let store = fixture(5, &[(2, OTHER, 6)], &rows);
    let mut query = FlowQuery::new(1);
    query.hub_files.insert(OTHER);
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1, 4]);
    assert_eq!(flow.steps[0].branches, [NodeId(2)]);
    let only = query.derive(&store, NodeId(5)).unwrap();
    assert_eq!(route(&only), [5]);
    assert_eq!(only.stop, Stop::NoCandidate);
    let branch = query.expand(&store, &only, 0, NodeId(2)).unwrap();
    assert_eq!(route(&branch), [2, 3]);
}

#[test]
fn cycles_stop_on_the_repeat_including_across_a_fork() {
    let query = FlowQuery::new(1);
    let store = fixture(1, &[], &[call(1, 1, 0)]);
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1, 1]);
    assert_eq!(flow.stop, Stop::Repeated);

    let rows = [call(1, 2, 0), call(2, 1, 0), call(1, 3, 2), call(3, 1, 0)];
    let store = fixture(3, &[], &rows);
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1, 2, 1]);
    assert_eq!(flow.stop, Stop::Repeated);
    let branch = query.expand(&store, &flow, 0, NodeId(3)).unwrap();
    assert_eq!(route(&branch), [3, 1]);
    assert_eq!(branch.stop, Stop::Repeated);
}

#[test]
fn docks_and_step_cap_are_explicit_terminals() {
    let query = FlowQuery::new(1);
    let store = fixture(1, &[], &[call(1, DOCK.0, 0)]);
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1, DOCK.0]);
    assert_eq!(flow.stop, Stop::Dock);

    let rows: Vec<_> = (1..45).map(|i| call(i, i + 1, 0)).collect();
    let store = fixture(45, &[], &rows);
    let flow = query.derive(&store, NodeId(1)).unwrap();
    assert_eq!(flow.steps.len(), MAX_STEPS);
    assert_eq!(flow.steps[39].node, NodeId(40));
    assert_eq!(flow.stop, Stop::StepLimit);
}

#[test]
fn a_capped_subtree_cannot_silently_decide_a_fork() {
    let mut rows = vec![call(1, 2, 1), call(1, 3, 2)];
    rows.extend((0..=MAX_CALL_ROWS).map(|i| call(2, 4, i as u32)));
    let store = fixture(4, &[], &rows);
    let flow = FlowQuery::new(1).derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1]);
    assert_eq!(flow.stop, Stop::Truncated(NodeId(2)));

    // Even without a contest, locality is unknown when only the first
    // MAX_CALL_ROWS calls of a short callee are known to stay in its file.
    rows.remove(1);
    let store = fixture(4, &[(2, FILE, 5)], &rows);
    let flow = FlowQuery::new(1).derive(&store, NodeId(1)).unwrap();
    assert_eq!(route(&flow), [1]);
    assert_eq!(flow.stop, Stop::Truncated(NodeId(2)));
}

#[test]
fn exact_dispatch_still_only_derives_a_possible_path() {
    // Observe a cache hit in a test double. The larger miss subtree wins
    // on the static graph. No repository code or trace loader is involved.
    fn handler(hit: bool, trace: &mut Vec<u64>) {
        trace.push(1);
        if hit {
            trace.push(2);
        } else {
            trace.extend([3, 4]);
        }
    }
    let mut observed = Vec::new();
    handler(true, &mut observed);
    let store = fixture(4, &[], &[call(1, 2, 0), call(1, 3, 4), call(3, 4, 0)]);
    let flow = FlowQuery::new(1).derive(&store, NodeId(1)).unwrap();
    assert_eq!(observed, [1, 2]);
    assert_eq!(route(&flow), [1, 3, 4]);
    assert_ne!(route(&flow), observed);
    assert_eq!(flow.steps[0].branches, [NodeId(2)]);
}
