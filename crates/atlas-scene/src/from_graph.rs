//! The scene's input from a real repository: the in-memory graph plus the
//! layout (SDD 18.1, 18.4).
//!
//! [`scene_input`] walks the layout's plots, finds each file in the graph
//! and gives [`FileIn`] its shape, badges and unit. Iteration follows the
//! layout's own order (plots sorted by module, then node id), never hash
//! order, so the same graph and layout always give the same input.
//!
//! Assumptions (decision 0028): the kind of a file is its `subkind`, and a
//! subkind that is not a file kind makes a tower; the `GENERATED`,
//! `VENDORED` and `MINIFIED` node flags make a ghost whatever the kind
//! (SDD 21). The unit of a file is the index of its district in
//! [`City::districts`]. A file with no line count has size 0 under the Size
//! lens, assets included: bytes and lines are not on one scale. Lens values
//! are read by the lens table ([`crate::lens::defs`]); a measure the graph
//! does not hold yet reads as 0.

use std::sync::Arc;

use atlas_core::{AtlasError, MetricKey, NodeFlags, NodeId, NodeKind, Result, SymbolKind};
use atlas_graph::memory::{Ix, SYMBOL_BIT};
use atlas_graph::{Graph, Store};
use atlas_layout::model::NONE;
use atlas_layout::{City, Layout};

use crate::floors::{FloorTable, SymbolIn, TableDiff};
use crate::input::{BuildingFlags, FileIn, Shape};
use crate::lens::custom::{CustomRow, CustomValues};
use crate::lens::{ColourDef, FileMetrics, GitValue, GitValues, Hues, LensId};
use crate::worker::{LensColour, LensInput, SceneSource};

/// Lines over which a file is "very large" (SDD 21).
pub const VERY_LARGE_LINES: u32 = 50_000;

/// A scene input built from the graph, and what was left out.
#[derive(Clone, Debug)]
pub struct OwnedSceneInput {
    pub source: SceneSource,
    /// Graph index of each file, parallel to `source.files`.
    pub graph_ix: Vec<Ix>,
    /// File nodes in the graph with no plot in the layout (not placed yet).
    pub files_without_plot: u32,
    /// Plots whose node is not a file in the graph. They are not in the city.
    pub plots_without_file: u32,
    by_ix: Vec<(Ix, u32)>,
}

impl OwnedSceneInput {
    /// The building index of the file at graph index `ix`.
    #[must_use]
    pub fn building_of(&self, ix: Ix) -> Option<u32> {
        let p = self.by_ix.binary_search_by_key(&ix, |&(g, _)| g).ok()?;
        Some(self.by_ix[p].1)
    }

    /// The borrowed input for the scene build.
    #[must_use]
    pub fn input(&self) -> crate::SceneInput<'_> {
        self.source.input()
    }

    /// After background measurement, replace just the two measured bits.
    /// The caller must have checked that file indexes still match the graph.
    #[must_use]
    pub fn refreshed_marks(&self, graph: &Graph) -> Option<Self> {
        let marks = measured_marks(graph, &self.graph_ix);
        let mask = BuildingFlags::HUB.0 | BuildingFlags::LANDMARK.0;
        if self
            .source
            .files
            .iter()
            .zip(&marks)
            .all(|(f, m)| f.flags.0 & mask == m.0)
        {
            return None;
        }
        let mut next = self.clone();
        for (file, mark) in Arc::make_mut(&mut next.source.files).iter_mut().zip(marks) {
            file.flags.0 = (file.flags.0 & !mask) | mark.0;
        }
        Some(next)
    }
}

fn ghost_flags() -> NodeFlags {
    NodeFlags::GENERATED | NodeFlags::VENDORED | NodeFlags::MINIFIED
}

/// Lines of a file for the Size lens and the very-large check.
fn lines_of(graph: &Graph, ix: Ix) -> Option<f64> {
    graph.metric(MetricKey::Loc, ix)
}

/// Shape and badges of the file at `ix`.
fn shape_and_flags(graph: &Graph, ix: Ix) -> (Shape, BuildingFlags) {
    let nf = graph.flags(ix);
    let shape = if nf.bits() & ghost_flags().bits() != 0 {
        Shape::Ghost
    } else {
        graph
            .subkind(ix)
            .file_kind(NodeKind::File)
            .map_or(Shape::Tower, Shape::of)
    };
    let mut flags = BuildingFlags::EMPTY;
    if nf.contains(NodeFlags::PARSE_ERRORS) {
        flags |= BuildingFlags::PARSE_PROBLEM;
    }
    if nf.contains(NodeFlags::STRUCTURE_ONLY) {
        flags |= BuildingFlags::STRUCTURE_ONLY;
    }
    if nf.contains(NodeFlags::VERY_LARGE)
        || graph
            .metric(MetricKey::TotalLines, ix)
            .or_else(|| lines_of(graph, ix))
            .is_some_and(|l| l > f64::from(VERY_LARGE_LINES))
    {
        flags |= BuildingFlags::VERY_LARGE;
    }
    (shape, flags)
}

/// Landmarks per city (SDD 4.1).
const LANDMARKS: usize = 10;

/// Whether file `ix` is a hub: the measure stage stored a `Hub` value
/// (SDD 6.3).
fn is_hub(graph: &Graph, ix: Ix) -> bool {
    graph.metric(MetricKey::Hub, ix).is_some_and(|v| v > 0.0)
}

/// The hub files of `input`, by graph index, for
/// [`crate::ribbons::graph::table_from_graph`].
#[must_use]
pub fn hubs_of(graph: &Graph, input: &OwnedSceneInput) -> Vec<Ix> {
    input
        .graph_ix
        .iter()
        .copied()
        .filter(|&ix| is_hub(graph, ix))
        .collect()
}

/// Builds the scene input of `layout` over `graph`.
///
/// A plot whose node is not a live file in the graph is dropped from the
/// city and counted; a live file with no plot is skipped and counted.
#[must_use]
pub fn scene_input(graph: &Graph, layout: &Layout) -> OwnedSceneInput {
    let mut plots = Vec::with_capacity(layout.plots.len());
    let mut dropped = 0u32;
    for p in &layout.plots {
        // Plots are sorted by node: a second plot of one file is dropped.
        if plots
            .last()
            .is_some_and(|q: &atlas_layout::PlotRec| q.node == p.node)
        {
            dropped += 1;
            continue;
        }
        let is_file = graph
            .ix(p.node)
            .is_some_and(|ix| ix & SYMBOL_BIT == 0 && graph.kind(ix) == NodeKind::File);
        if is_file {
            plots.push(*p);
        } else {
            dropped += 1;
        }
    }
    let placed = plots.len();
    let filtered = Layout {
        extent: layout.extent,
        containers: layout.containers.clone(),
        plots,
        annexes: layout.annexes.clone(),
    };
    let city = City::from(&filtered);

    let mut files = Vec::with_capacity(city.buildings.len());
    let mut graph_ix = Vec::with_capacity(city.buildings.len());
    for (b, &node) in city.buildings.iter().zip(&city.building_nodes) {
        // Every plot kept above is a file, so the lookup succeeds.
        let ix = graph.ix(node).unwrap_or(NONE);
        let (shape, flags) = shape_and_flags(graph, ix);
        // A file whose module is unknown goes to the first district.
        let unit = city
            .modules
            .get(b.module as usize)
            .map(|m| m.parent)
            .filter(|&d| (d as usize) < city.districts.len())
            .unwrap_or(0);
        files.push(FileIn {
            node,
            shape,
            flags,
            unit,
        });
        graph_ix.push(ix);
    }
    for (file, mark) in files.iter_mut().zip(measured_marks(graph, &graph_ix)) {
        file.flags |= mark;
    }
    let file_count = graph
        .nodes()
        .filter(|&n| graph.kind(n) == NodeKind::File)
        .count();
    let unit_count = (city.districts.len() as u32).max(1);
    let mut by_ix: Vec<(Ix, u32)> = graph_ix
        .iter()
        .enumerate()
        .map(|(i, &g)| (g, i as u32))
        .collect();
    by_ix.sort_unstable();
    OwnedSceneInput {
        source: SceneSource {
            city: Arc::new(city),
            files: files.into(),
            unit_count,
        },
        graph_ix,
        files_without_plot: file_count.saturating_sub(placed) as u32,
        plots_without_file: dropped,
        by_ix,
    }
}

/// Same order on open and remeasurement: positive reach, ties by path bytes.
fn measured_marks(graph: &Graph, graph_ix: &[Ix]) -> Vec<BuildingFlags> {
    let mut marks = vec![BuildingFlags::EMPTY; graph_ix.len()];
    let mut reach = Vec::new();
    for (i, &ix) in graph_ix.iter().enumerate() {
        if is_hub(graph, ix) {
            marks[i] |= BuildingFlags::HUB;
        }
        if let Some(r) = graph.metric(MetricKey::Reach, ix).filter(|&r| r > 0.0) {
            reach.push((r, i));
        }
    }
    if reach.len() > LANDMARKS {
        reach.select_nth_unstable_by(LANDMARKS - 1, |a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| graph.path(graph_ix[a.1]).cmp(graph.path(graph_ix[b.1])))
        });
        reach.truncate(LANDMARKS);
    }
    for (_, i) in reach {
        marks[i] |= BuildingFlags::LANDMARK;
    }
    marks
}

/// Per-file lens values of `lens`, one entry per building of `input`,
/// read with the value functions of its row in [`crate::lens::DEFS`]. A
/// metric the graph does not hold reads as 0 (so Structure is flat until the
/// connections are measured).
#[must_use]
pub fn lens_values(graph: &Graph, input: &OwnedSceneInput, lens: LensId) -> LensInput {
    lens_values_with(graph, input, lens, LensExtras::default())
}

/// What the lens table reads beside the graph: the Git values of the open
/// repository (#558) and the user's Custom lens file (#561). Either may be
/// missing; its values then read as none.
#[derive(Clone, Copy, Debug, Default)]
pub struct LensExtras<'a> {
    pub git: Option<&'a GitValues>,
    pub custom: Option<&'a CustomValues>,
}

/// [`lens_values`] with the values beside the graph: `extras.custom`
/// answers the Custom lens, matched to files by their path in the graph;
/// `extras.git` answers the Git lenses. Other lenses ignore them.
#[must_use]
pub fn lens_values_with(
    graph: &Graph,
    input: &OwnedSceneInput,
    lens: LensId,
    extras: LensExtras<'_>,
) -> LensInput {
    let def = lens.def();
    let file = |ix: Ix| OverlayFile {
        file: GraphFile(graph, ix),
        extras,
    };
    let each = |f: crate::lens::defs::ValueFn| -> Arc<[f32]> {
        input.graph_ix.iter().map(|&ix| f(&file(ix))).collect()
    };
    let height = each(def.height);
    let colour = match def.colour {
        ColourDef::Units => {
            LensColour::Category(input.source.files.iter().map(|f| f.unit).collect())
        }
        ColourDef::Height { .. } => LensColour::Height,
        ColourDef::Ramp {
            hues: Hues::One,
            value,
            ..
        } => LensColour::Sequential(each(value)),
        ColourDef::Ramp {
            hues: Hues::Two,
            value,
            ..
        } => LensColour::TwoHue(each(value)),
        ColourDef::Classes { classes, class } => LensColour::Classes(
            input.graph_ix.iter().map(|&ix| class(&file(ix))).collect(),
            classes,
        ),
    };
    LensInput {
        id: lens,
        height,
        colour,
    }
}

/// The height value of the file at `ix` under `lens`: what the lens's top
/// list ranks by.
#[must_use]
pub fn file_value(graph: &Graph, ix: Ix, lens: LensId) -> f32 {
    file_value_with(graph, ix, lens, LensExtras::default())
}

/// [`file_value`] with the values beside the graph (#558, #561).
#[must_use]
pub fn file_value_with(graph: &Graph, ix: Ix, lens: LensId, extras: LensExtras<'_>) -> f32 {
    (lens.def().height)(&OverlayFile {
        file: GraphFile(graph, ix),
        extras,
    })
}

/// The class index of the file at `ix` under a class lens; `None` for a
/// lens that does not colour by class.
#[must_use]
pub fn file_class(graph: &Graph, ix: Ix, lens: LensId) -> Option<u8> {
    file_class_with(graph, ix, lens, LensExtras::default())
}

/// [`file_class`] with the values beside the graph (#558, #561).
#[must_use]
pub fn file_class_with(graph: &Graph, ix: Ix, lens: LensId, extras: LensExtras<'_>) -> Option<u8> {
    match lens.def().colour {
        ColourDef::Classes { class, .. } => Some(class(&OverlayFile {
            file: GraphFile(graph, ix),
            extras,
        })),
        _ => None,
    }
}

/// A file of the graph with the Git values and the Custom lens file laid
/// over it.
struct OverlayFile<'a> {
    file: GraphFile<'a>,
    extras: LensExtras<'a>,
}

impl FileMetrics for OverlayFile<'_> {
    fn metric(&self, key: MetricKey) -> Option<f64> {
        self.file.metric(key)
    }

    fn lang(&self) -> atlas_core::Lang {
        self.file.lang()
    }

    fn git(&self, value: GitValue) -> Option<f64> {
        self.extras
            .git?
            .value(self.file.0.id(self.file.1), &self.file, value)
    }

    fn custom(&self) -> Option<CustomRow> {
        self.extras.custom?.get(self.file.0.path(self.file.1))
    }
}

/// One file of the graph, read by the lens table.
pub struct GraphFile<'a>(pub &'a Graph, pub Ix);

impl FileMetrics for GraphFile<'_> {
    fn metric(&self, key: MetricKey) -> Option<f64> {
        self.0.metric(key, self.1)
    }

    fn lang(&self) -> atlas_core::Lang {
        self.0.lang(self.1)
    }
}

/// Display names, parallel to the arrays of the city (SDD 18.1, for labels).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameTable {
    pub regions: Vec<String>,
    pub districts: Vec<String>,
    pub modules: Vec<String>,
    /// One per building, in [`City::buildings`] order.
    pub files: Vec<String>,
}

/// Names of every container and file of `input`. A district or region name
/// in `overrides` (sorted by node id, from the district plan) wins over the
/// graph's; a container the graph does not know gets its path's last
/// component, or an empty name.
#[must_use]
pub fn names(graph: &Graph, input: &OwnedSceneInput, overrides: &[(NodeId, String)]) -> NameTable {
    let city = &input.source.city;
    let mut sorted = overrides.to_vec();
    sorted.sort_by_key(|(n, _)| *n);
    let overrides = &sorted[..];
    let one = |id: NodeId| -> String {
        if let Ok(p) = overrides.binary_search_by_key(&id, |(n, _)| *n) {
            return overrides[p].1.clone();
        }
        let Some(ix) = graph.ix(id) else {
            return String::new();
        };
        let name = graph.name(ix);
        if !name.is_empty() {
            return name.to_owned();
        }
        let path = graph.path(ix);
        let last = path.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
        String::from_utf8_lossy(last).into_owned()
    };
    NameTable {
        regions: city.region_nodes.iter().map(|&n| one(n)).collect(),
        districts: city.district_nodes.iter().map(|&n| one(n)).collect(),
        modules: city.module_nodes.iter().map(|&n| one(n)).collect(),
        files: input
            .graph_ix
            .iter()
            .map(|&ix| {
                let name = graph.name(ix);
                if name.is_empty() {
                    let last = graph.path(ix).rsplit(|&b| b == b'/').next().unwrap_or(&[]);
                    String::from_utf8_lossy(last).into_owned()
                } else {
                    name.to_owned()
                }
            })
            .collect(),
    }
}

/// Graph indexes of the files at or under `container`.
fn files_under(graph: &Graph, container: Ix) -> Vec<Ix> {
    let mut out = Vec::new();
    let mut stack = vec![container];
    while let Some(n) = stack.pop() {
        if graph.kind(n) == NodeKind::File {
            out.push(n);
        }
        stack.extend_from_slice(graph.children(n));
    }
    out.sort_unstable();
    out
}

/// Use one granularity of container per graph (districts, say): groups of
/// overlapping containers share floors. Files whose floors are already
/// stored are left alone.
///
/// Loads the symbols of every file under `district` into the graph and
/// stores their floors in `floors`, keyed by building index. Returns the
/// words that changed (empty if nothing did).
///
/// # Errors
/// The store failed, `district` is not in the graph, or the floor table is
/// full.
pub fn load_symbols(
    graph: &mut Graph,
    store: &Store,
    input: &OwnedSceneInput,
    district: NodeId,
    floors: &mut FloorTable,
) -> Result<TableDiff> {
    let unit = graph
        .ix(district)
        .filter(|&ix| ix & SYMBOL_BIT == 0)
        .ok_or_else(|| AtlasError::Invalid(format!("no node {:016x}", district.0)))?;
    graph.load_symbols(store, unit)?;
    for file in files_under(graph, unit) {
        let Some(building) = input.building_of(file) else {
            continue;
        };
        if floors.strip_of(building) != 0 {
            continue;
        }
        let Some(syms) = graph.symbols_of(file) else {
            continue;
        };
        let mut list: Vec<Ix> = syms.collect();
        list.sort_by_key(|&s| (graph.start_line(s), graph.end_line(s), graph.id(s)));
        let ins: Vec<SymbolIn> = list
            .iter()
            .map(|&s| SymbolIn {
                node: graph.id(s),
                start_line: graph.start_line(s),
                end_line: graph.end_line(s),
                parent_class: graph
                    .parent(s)
                    .filter(|p| {
                        graph
                            .subkind(*p)
                            .symbol_kind(NodeKind::Symbol)
                            .is_some_and(|k| {
                                matches!(
                                    k,
                                    SymbolKind::Class
                                        | SymbolKind::Struct
                                        | SymbolKind::Trait
                                        | SymbolKind::Interface
                                )
                            })
                    })
                    .and_then(|p| list.iter().position(|&x| x == p))
                    .map(|i| i as u32),
            })
            .collect();
        let total = graph
            .metric(MetricKey::TotalLines, file)
            .map_or(0, |v| v as u32)
            .max(ins.iter().map(|s| s.end_line).max().unwrap_or(0));
        floors
            .insert(building, &ins, total)
            .map_err(|_| AtlasError::Invalid("floor table full".into()))?;
    }
    Ok(floors.take_diff().unwrap_or_default())
}

/// Drops the symbols that [`load_symbols`] loaded for `district`, and the
/// floors of its files.
pub fn unload_symbols(
    graph: &mut Graph,
    input: &OwnedSceneInput,
    district: NodeId,
    floors: &mut FloorTable,
) {
    let Some(unit) = graph.ix(district).filter(|&ix| ix & SYMBOL_BIT == 0) else {
        return;
    };
    floors.remove_all(
        files_under(graph, unit)
            .into_iter()
            .filter_map(|f| input.building_of(f)),
    );
    graph.unload_symbols(unit);
}
