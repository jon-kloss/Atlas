//! Names in the exact array order of the scene batch that introduces them.
//! The driver builds them off the render thread. No graph lock or IO in a frame.

use std::sync::Arc;

use atlas_core::NodeId;
use atlas_graph::Graph;
use atlas_layout::City;
use atlas_render::MapRenderer;
use atlas_scene::from_graph::{NameTable, OwnedSceneInput, names};
use atlas_scene::{ApplyError, DiffBatch, Floor, LabelKind, LabelSource, LabelTarget};

/// Install names only when their matching scene has been accepted. A batch
/// without new names keeps the labeler's slots, fades and focus.
pub fn apply_scene(
    map: &mut MapRenderer,
    batch: &DiffBatch,
    labels: Option<Box<RepoLabels>>,
    now_ms: f64,
) -> Result<(), ApplyError> {
    map.apply(batch, now_ms)?;
    if let Some(source) = labels {
        map.set_label_source(Some(source));
    }
    Ok(())
}

/// Release the previous repository's names as well as its geometry.
pub fn clear_scene(map: &mut MapRenderer) {
    map.set_label_source(None);
    map.clear();
}

pub struct RepoLabels {
    city: Arc<City>,
    names: NameTable,
}

impl RepoLabels {
    pub(super) fn new(
        graph: &Graph,
        input: &OwnedSceneInput,
        overrides: &[(NodeId, String)],
    ) -> Box<Self> {
        let city = input.source.city.clone();
        let mut names = names(graph, input, overrides);
        // Layout modules have their own ids. Each represents the directory
        // directly holding its files, even if the graph has no such node.
        for (module, name) in city.modules.iter().zip(&mut names.modules) {
            if name.is_empty()
                && module.child_count > 0
                && let Some(&ix) = input.graph_ix.get(module.first_child as usize)
                && let Some(dir) = graph.path(ix).rsplit(|&b| b == b'/').nth(1)
            {
                *name = String::from_utf8_lossy(dir).into_owned();
            }
        }
        Box::new(Self { city, names })
    }
}

impl LabelSource for RepoLabels {
    fn id(&self, kind: LabelKind, index: u32) -> u64 {
        let nodes = match kind {
            LabelKind::Region => &self.city.region_nodes,
            LabelKind::District => &self.city.district_nodes,
            LabelKind::Module => &self.city.module_nodes,
            _ => &self.city.building_nodes,
        };
        nodes.get(index as usize).map_or(0, |id| id.0)
    }

    fn text(&self, target: LabelTarget, out: &mut String) {
        let table = match target.kind {
            LabelKind::Region => &self.names.regions,
            LabelKind::District => &self.names.districts,
            LabelKind::Module => &self.names.modules,
            LabelKind::File | LabelKind::Landmark => &self.names.files,
            // The labeler supplies badges and hub text. File names must
            // never stand in for a floor's symbol, signature or line.
            _ => return,
        };
        if let Some(name) = table.get(target.index as usize) {
            out.push_str(name);
        }
    }

    // The renderer uses the floor strips sent with the scene.
    fn floors(&self, _file: u32, _out: &mut Vec<Floor>) {}
}
