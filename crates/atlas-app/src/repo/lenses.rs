//! The lens descriptions the interface shows (#135, #444): words and units
//! from the lens table (`atlas_scene::lens::defs`), real value ranges from
//! the open repository. Built on the repository thread; the interface reads
//! them with `list_lenses`.

use std::sync::Arc;

use atlas_api::{
    HeightRange, LegendClass, LegendEntry, LensHistory, LensInfo, LensScale, MAX_LEGEND_ENTRIES,
};
use atlas_core::NodeId;
use atlas_graph::Graph;
use atlas_scene::CustomValues;
use atlas_scene::from_graph::{LensExtras, OwnedSceneInput, lens_values_with};
use atlas_scene::lens::git::MAX_OWNERS;
use atlas_scene::{BuildingFlags, ClassColour, LegendScale};

use super::windows::GitData;

use super::{scene_lens, theme_ramps};

/// A coherent scene revision. The page requests only the ids it placed,
/// but calibration and class indices must match the full repository legend.
#[derive(Clone)]
pub(super) struct BlockSource {
    pub graph: Arc<Graph>,
    pub input: Arc<OwnedSceneInput>,
    pub custom: Option<Arc<CustomValues>>,
}

impl BlockSource {
    /// Read only the requested ids. Rendering maps absent measurements to
    /// zero, but a filter (especially NOT) must distinguish those states.
    pub(super) fn filter_rows(
        &self,
        ids: &[NodeId],
        lens: atlas_api::LensId,
        git: Option<&GitData>,
    ) -> Vec<atlas_api::frame::NodeRow> {
        use atlas_api::LensId;
        use atlas_core::{FileKind, MetricKey as Key, NodeFlags as Flags, NodeKind};
        use atlas_scene::from_graph::{file_class_with, file_value_with};

        let g = &self.graph;
        let scene = scene_lens(lens);
        let extras = LensExtras {
            git: git.map(|g| &g.values),
            custom: self.custom.as_deref(),
        };
        let incomplete = Flags::NOT_PARSED | Flags::STRUCTURE_ONLY | Flags::PARSE_ERRORS;
        ids.iter()
            .filter_map(|&id| {
                let ix = g.ix(id)?;
                self.input.building_of(ix)?;
                let has = |key| g.metric(key, ix).is_some();
                // A failed parse can still store an empty symbol list and
                // zero exports. Neither is evidence of an internal file.
                // Line counts, language and incoming edges are independent.
                let parsed = (g.flags(ix) & incomplete).is_empty();
                // Fan-in, cycle and unused rows are sparse. Reach is
                // written even for zero on every measured, parsed file.
                let measured = || parsed && has(Key::Reach);
                let asset = g.subkind(ix).file_kind(NodeKind::File) == Some(FileKind::Asset);
                let lines = || !asset && has(Key::Loc);
                let known = match lens {
                    LensId::Structure | LensId::Cycles => measured(),
                    LensId::Size | LensId::Language => lines(),
                    LensId::Dependencies => has(Key::FanIn) || measured(),
                    LensId::Unused => measured() && (!has(Key::Unused) || lines()),
                    LensId::Churn => git.is_some() && has(Key::CommitCount),
                    LensId::Age => git.is_some() && has(Key::FirstCommitTime),
                    LensId::Owners => has(Key::AuthorCount),
                    LensId::KnowledgeRisk => has(Key::TopAuthorLines),
                    LensId::Complexity => parsed && has(Key::MaxComplexity),
                    LensId::PublicApi => parsed && has(Key::ExportedCount),
                    LensId::Custom => extras.custom.is_some_and(|c| c.get(g.path(ix)).is_some()),
                };
                let class_known = match lens {
                    LensId::Language => true,
                    LensId::Cycles | LensId::Unused => measured(),
                    LensId::PublicApi => known,
                    // Owner names stay in the legend, never in saved rules.
                    _ => false,
                };
                let mut name = String::new();
                if class_known
                    && let atlas_scene::ColourDef::Classes { classes, .. } = scene.def().colour
                    && let Some(k) = file_class_with(g, ix, scene, extras)
                {
                    name = classes[usize::from(k)].name.to_owned();
                }
                Some(atlas_api::frame::NodeRow {
                    id: id.0,
                    kind: atlas_api::NodeKind::File,
                    flags: u8::from(known),
                    value: file_value_with(g, ix, scene, extras),
                    name,
                })
            })
            .collect()
    }

    pub(super) fn rows(
        &self,
        ids: &[NodeId],
        lens: atlas_api::LensId,
        theme: atlas_api::Theme,
        git: Option<&GitData>,
    ) -> Result<Vec<atlas_api::frame::NodeRow>, atlas_api::ApiError> {
        let values = lens_values_with(
            &self.graph,
            &self.input,
            scene_lens(lens),
            LensExtras {
                git: git.map(|g| &g.values),
                custom: self.custom.as_deref(),
            },
        );
        let values = values.values();
        let styles = atlas_scene::lens::BlockStyles::new(
            &self.input.input(),
            &values,
            theme_ramps(theme),
        )
        .map_err(|e| atlas_api::ApiError::new(atlas_api::ErrorCode::Internal, e.to_string()))?;
        // A save may remove a file between listing the ids and applying a
        // lens. Omit that id until the next layout arrives.
        Ok(ids
            .iter()
            .filter_map(|&id| {
                let building = self.input.building_of(self.graph.ix(id)?)?;
                let (height, colour) = styles.get(building)?;
                let flags = self.input.source.files.get(building as usize)?.flags;
                let marks = BuildingFlags::HUB | BuildingFlags::LANDMARK;
                Some(atlas_api::frame::NodeRow {
                    id: id.0,
                    kind: atlas_api::NodeKind::File,
                    flags: (flags.0 & marks.0) as u8,
                    value: height,
                    name: hex(colour),
                })
            })
            .collect())
    }
}

/// Every interface lens, in the lens table's order.
pub const LENSES: [atlas_api::LensId; 13] = [
    atlas_api::LensId::Structure,
    atlas_api::LensId::Size,
    atlas_api::LensId::Dependencies,
    atlas_api::LensId::Cycles,
    atlas_api::LensId::Unused,
    atlas_api::LensId::Churn,
    atlas_api::LensId::Age,
    atlas_api::LensId::Owners,
    atlas_api::LensId::KnowledgeRisk,
    atlas_api::LensId::Complexity,
    atlas_api::LensId::Language,
    atlas_api::LensId::PublicApi,
    atlas_api::LensId::Custom,
];

/// Every lens's words, with no values: what `list_lenses` answers until a
/// repository is ready.
#[must_use]
pub fn default_lenses() -> Vec<LensInfo> {
    LENSES
        .into_iter()
        .map(|id| info(id, LensScale::None, None))
        .collect()
}

/// How the interface describes a lens's use of the Git history (#558).
fn history(id: atlas_api::LensId) -> LensHistory {
    match scene_lens(id).history() {
        atlas_scene::lens::LensHistory::None => LensHistory::None,
        atlas_scene::lens::LensHistory::Commits => LensHistory::Commits,
        atlas_scene::lens::LensHistory::Window => LensHistory::Window,
        atlas_scene::lens::LensHistory::Blame => LensHistory::Blame,
    }
}

fn info(id: atlas_api::LensId, scale: LensScale, height_range: Option<HeightRange>) -> LensInfo {
    let def = scene_lens(id).def();
    LensInfo {
        id,
        name: def.name.to_owned(),
        colour_means: def.colour_means.to_owned(),
        height_means: def.height_means.to_owned(),
        height_range,
        note: def.note.map(str::to_owned).or_else(|| custom_note(id)),
        uses_connections: def.uses_connections,
        history: history(id),
        scale,
    }
}

/// What the Custom lens says before a file is loaded (#561).
const CUSTOM_HINT: &str =
    "No file loaded. Type \"custom lens\" in the search box to load a CSV or JSON file.";

fn custom_note(id: atlas_api::LensId) -> Option<String> {
    (id == atlas_api::LensId::Custom).then(|| CUSTOM_HINT.to_owned())
}

/// The Custom lens's note once a file is loaded: how many of its paths
/// are not files of this repository (#561).
pub fn custom_loaded_note(
    graph: &Graph,
    input: &OwnedSceneInput,
    custom: &CustomValues,
) -> Option<String> {
    let mut known: std::collections::HashSet<&[u8]> = std::collections::HashSet::new();
    for &ix in &input.graph_ix {
        known.insert(graph.path(ix));
    }
    let unknown = custom.paths().filter(|p| !known.contains(p)).count();
    Some(match unknown {
        0 => format!(
            "All {} paths in the file are in this repository.",
            custom.len()
        ),
        n => format!(
            "{n} of {} paths in the file are not in this repository and are left out.",
            custom.len()
        ),
    })
}

/// Unit (district) names in unit order, at most [`MAX_LEGEND_ENTRIES`],
/// and the count left out. A district's name is the one the layout gave it
/// (`names`, as the map's labels use): a district the layout derived, such
/// as a first-level folder of the only unit, is not a node of the graph and
/// would otherwise have no name (#587).
fn unit_entries(
    graph: &Graph,
    input: &OwnedSceneInput,
    names: &[(NodeId, String)],
) -> (Vec<LegendEntry>, u32) {
    let nodes = &input.source.city.district_nodes;
    let entries = nodes
        .iter()
        .take(MAX_LEGEND_ENTRIES)
        .map(|&n| LegendEntry {
            name: district_name(graph, names, n),
        })
        .collect();
    (
        entries,
        u32::try_from(nodes.len().saturating_sub(MAX_LEGEND_ENTRIES)).unwrap_or(u32::MAX),
    )
}

/// The display name of district `n`: the layout's, else the graph's name or
/// last path segment. Never empty for a district that exists.
fn district_name(graph: &Graph, names: &[(NodeId, String)], n: NodeId) -> String {
    if let Some((_, name)) = names.iter().find(|(id, _)| *id == n)
        && !name.is_empty()
    {
        return name.clone();
    }
    graph.ix(n).map_or_else(String::new, |ix| {
        let name = graph.name(ix);
        if name.is_empty() {
            let last = graph.path(ix).rsplit(|&b| b == b'/').next().unwrap_or(&[]);
            String::from_utf8_lossy(last).into_owned()
        } else {
            name.to_owned()
        }
    })
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Every lens over the city as it is now. Ghosts (generated, vendored and
/// minified files) are left out of the ranges, as in the scene's legend.
#[must_use]
pub fn lens_infos(
    graph: &Graph,
    input: &OwnedSceneInput,
    names: &[(NodeId, String)],
    custom: Option<&CustomValues>,
    custom_note: Option<&str>,
) -> Vec<LensInfo> {
    lens_infos_with(graph, input, names, custom, custom_note, None)
}

/// [`lens_infos`] with the Git values of the open repository (#558): the
/// Owners classes carry the names of the authors with a colour.
#[must_use]
pub fn lens_infos_with(
    graph: &Graph,
    input: &OwnedSceneInput,
    names: &[(NodeId, String)],
    custom: Option<&CustomValues>,
    custom_note: Option<&str>,
    git: Option<&GitData>,
) -> Vec<LensInfo> {
    let ramps = theme_ramps(atlas_api::Theme::Night);
    LENSES
        .into_iter()
        .map(|id| {
            let values = lens_values_with(
                graph,
                input,
                scene_lens(id),
                LensExtras {
                    git: git.map(|g| &g.values),
                    custom,
                },
            );
            let Ok(legend) =
                atlas_scene::legend(scene_lens(id), &input.input(), &values.values(), ramps)
            else {
                return info(id, LensScale::None, None);
            };
            let scale = match legend.colour {
                LegendScale::Categories { .. } => {
                    let (entries, more) = unit_entries(graph, input, names);
                    LensScale::Categorical { entries, more }
                }
                LegendScale::Sequential { unit, min, max, .. } => LensScale::Sequential {
                    min: f64::from(min),
                    max: f64::from(max),
                    unit: unit.to_owned(),
                },
                LegendScale::TwoHue { unit, min, max, .. } => LensScale::TwoHue {
                    min: f64::from(min),
                    max: f64::from(max),
                    unit: unit.to_owned(),
                },
                LegendScale::Classes(classes) => {
                    let owners = git.map_or(&[][..], |g| g.owners.as_slice());
                    let is_owners = id == atlas_api::LensId::Owners;
                    LensScale::Classes {
                        classes: classes
                            .into_iter()
                            .enumerate()
                            // Owners: author colours nobody has are left out.
                            .filter(|(i, _)| !is_owners || *i >= MAX_OWNERS || *i < owners.len())
                            .map(|(i, c)| LegendClass {
                                name: if is_owners && i < owners.len() {
                                    owners[i].name.clone()
                                } else {
                                    c.name.to_owned()
                                },
                                colour: match c.colour {
                                    ClassColour::Quiet => None,
                                    ClassColour::Fixed(rgb) => Some(hex(rgb)),
                                },
                                files: c.files,
                            })
                            .collect(),
                    }
                }
            };
            // A lens that reads the Git history has no range until the
            // history is there: before it, the heights are the clock's (#564).
            let height_range = (history(id) == LensHistory::None).then(|| HeightRange {
                min: f64::from(legend.min),
                max: f64::from(legend.max),
                unit: legend.height_unit.to_owned(),
            });
            let mut info = info(id, scale, height_range);
            if let (atlas_api::LensId::Custom, Some(_), Some(n)) = (id, custom, custom_note) {
                info.note = Some(n.to_owned());
            }
            info
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{LENSES, scene_lens, theme_ramps};

    /// The interface lists the lenses in the table's order, each once.
    #[test]
    fn lenses_follow_the_table() {
        let ids: Vec<_> = LENSES.iter().map(|&l| scene_lens(l)).collect();
        assert_eq!(ids, atlas_scene::LensId::ALL);
        let infos = super::default_lenses();
        assert_eq!(infos.len(), atlas_scene::DEFS.len());
        for (i, d) in infos.iter().zip(&atlas_scene::DEFS) {
            assert_eq!(i.name, d.name);
            assert_eq!(i.uses_connections, d.uses_connections);
        }
    }

    /// The legend bar's colour tokens are copies of the scene's ramp ends.
    #[test]
    fn legend_ramp_tokens_match_the_scene() {
        let css = include_str!("../../../../ui/src/styles/tokens.css");
        let hex = |c: [u8; 3]| format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
        for (theme, block) in [
            (
                atlas_api::Theme::Night,
                ":root,\n:root[data-theme=\"night\"] {",
            ),
            (
                atlas_api::Theme::Blueprint,
                ":root[data-theme=\"blueprint\"] {",
            ),
        ] {
            let start = css.find(block).expect("theme block");
            let body = &css[start..start + css[start..].find("}\n").unwrap()];
            let ramps = theme_ramps(theme);
            assert!(
                body.contains(&format!("--ramp-low: {};", hex(ramps.low))),
                "{theme:?}"
            );
            assert!(
                body.contains(&format!("--ramp-high: {};", hex(ramps.high))),
                "{theme:?}"
            );
            assert!(
                body.contains(&format!("--ramp2-low: {};", hex(ramps.two_low))),
                "{theme:?}"
            );
            assert!(
                body.contains(&format!("--ramp2-high: {};", hex(ramps.two_high))),
                "{theme:?}"
            );
        }
    }

    /// A district the layout derived (a first-level folder of the only
    /// unit) is not a graph node: its legend chip takes the layout's name,
    /// not an empty one (#587).
    #[test]
    fn a_derived_district_is_named_by_the_layout() {
        let graph = atlas_graph::synth::synth_graph(4, 1);
        let derived = atlas_core::NodeId(0x00de_ad00_beef_0001);
        assert!(graph.ix(derived).is_none());
        let names = vec![(derived, "src".to_owned())];
        assert_eq!(super::district_name(&graph, &names, derived), "src");
        // No layout name and no node: nothing to say, which the caller never sees.
        assert_eq!(super::district_name(&graph, &[], derived), "");
    }
}
