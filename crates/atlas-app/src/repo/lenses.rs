//! The lens descriptions the interface shows (#135): words from the Scene
//! epic's legend, real value ranges and unit names from the open
//! repository. Built on the repository thread; the interface reads them
//! with `list_lenses`.

use atlas_api::{LegendEntry, LensInfo, LensScale, MAX_LEGEND_ENTRIES};
use atlas_graph::Graph;
use atlas_scene::LegendScale;
use atlas_scene::from_graph::{OwnedSceneInput, lens_values};

use super::{scene_lens, theme_ramps};

/// The two M1 lenses' words (SDD 9), with no values: what `list_lenses`
/// answers until a repository is ready.
#[must_use]
pub fn default_lenses() -> Vec<LensInfo> {
    [atlas_api::LensId::Structure, atlas_api::LensId::Size]
        .into_iter()
        .map(|id| info(id, LensScale::None, None))
        .collect()
}

fn info(id: atlas_api::LensId, scale: LensScale, note: Option<&str>) -> LensInfo {
    let (name, colour, height) = match id {
        atlas_api::LensId::Structure => (
            "Structure",
            "Colour shows which unit a file belongs to.",
            "Height shows how many files depend on a file.",
        ),
        atlas_api::LensId::Size => (
            "Size",
            "Colour shows lines of code, from the Fewer end of the scale to the More end.",
            "Height shows lines of code.",
        ),
    };
    LensInfo {
        id,
        name: name.to_owned(),
        colour_means: colour.to_owned(),
        height_means: height.to_owned(),
        note: note.map(str::to_owned),
        scale,
    }
}

/// Unit (district) names in unit order, at most [`MAX_LEGEND_ENTRIES`],
/// and the count left out.
fn unit_entries(graph: &Graph, input: &OwnedSceneInput) -> (Vec<LegendEntry>, u32) {
    let nodes = &input.source.city.district_nodes;
    let entries = nodes
        .iter()
        .take(MAX_LEGEND_ENTRIES)
        .map(|&n| {
            let name = graph.ix(n).map_or_else(String::new, |ix| {
                let name = graph.name(ix);
                if name.is_empty() {
                    let last = graph.path(ix).rsplit(|&b| b == b'/').next().unwrap_or(&[]);
                    String::from_utf8_lossy(last).into_owned()
                } else {
                    name.to_owned()
                }
            });
            LegendEntry { name }
        })
        .collect();
    (
        entries,
        u32::try_from(nodes.len().saturating_sub(MAX_LEGEND_ENTRIES)).unwrap_or(u32::MAX),
    )
}

/// Both lenses over the city as it is now. Ghosts (generated, vendored and
/// minified files) are left out of the ranges, as in the scene's legend.
#[must_use]
pub fn lens_infos(graph: &Graph, input: &OwnedSceneInput) -> Vec<LensInfo> {
    let ramps = theme_ramps(atlas_api::Theme::Night);
    [atlas_api::LensId::Structure, atlas_api::LensId::Size]
        .into_iter()
        .map(|id| {
            let values = lens_values(graph, input, scene_lens(id));
            let Ok(legend) =
                atlas_scene::legend(scene_lens(id), &input.input(), &values.values(), ramps)
            else {
                return info(id, LensScale::None, None);
            };
            let scale = match legend.colour {
                LegendScale::Categories { .. } => {
                    let (entries, more) = unit_entries(graph, input);
                    LensScale::Categorical { entries, more }
                }
                LegendScale::Sequential { unit, min, max, .. } => LensScale::Sequential {
                    min: f64::from(min),
                    max: f64::from(max),
                    unit: unit.to_owned(),
                },
            };
            info(id, scale, legend.note)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::theme_ramps;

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
        }
    }
}
