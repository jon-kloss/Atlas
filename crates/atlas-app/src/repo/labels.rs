//! Names in the exact array order of the scene batch that introduces them.
//! The driver builds them off the render thread. No graph lock or IO in a frame.

use std::sync::Arc;

use atlas_core::NodeId;
use atlas_graph::Graph;
use atlas_layout::City;
use atlas_scene::from_graph::{NameTable, OwnedSceneInput, names};
use atlas_scene::{Floor, LabelKind, LabelSource, LabelTarget};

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
        Box::new(Self {
            city: input.source.city.clone(),
            names: names(graph, input, overrides),
        })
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
