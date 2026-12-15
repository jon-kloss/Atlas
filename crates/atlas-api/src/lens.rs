//! What the interface needs to explain a lens (#135, SDD 9 "Legend"): its
//! name, what colour and height mean, and the colour scale with real units.
//! The values come from the open repository (`list_lenses`); the words are
//! the Scene epic's.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::LensId;

/// The most category entries one legend carries. A repository can have
/// thousands of units; the rest are counted in [`LensScale::Categorical::more`].
pub const MAX_LEGEND_ENTRIES: usize = 64;

/// One category of a categorical scale: a unit. Its colour is the
/// category colour of its position in the list (SDD 4.4), so entry `i` has
/// the colour of unit `i`. The name is repository text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LegendEntry {
    pub name: String,
}

/// One class of a class scale.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LegendClass {
    pub name: String,
    /// `#RRGGBB`, the same in every theme; `None` is the theme's quiet
    /// colour (the low end of its ramp, `--ramp-low`).
    pub colour: Option<String>,
    /// Files in the class, generated and vendored files left out.
    pub files: u32,
}

/// How a lens colours the map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LensScale {
    /// One colour per unit. `entries` holds at most
    /// [`MAX_LEGEND_ENTRIES`] units, in unit order; `more` counts the units
    /// after them.
    #[serde(rename_all = "camelCase")]
    Categorical {
        entries: Vec<LegendEntry>,
        more: u32,
    },
    /// A ramp from the smallest to the largest real value, in `unit`.
    #[serde(rename_all = "camelCase")]
    Sequential { min: f64, max: f64, unit: String },
    /// A ramp through two hues, the low end good and the high end bad
    /// (SDD 9 "Colour scales"), from the smallest to the largest value.
    #[serde(rename_all = "camelCase")]
    TwoHue { min: f64, max: f64, unit: String },
    /// A few named classes, in scale order (Cycles: member or not; Unused:
    /// how sure).
    #[serde(rename_all = "camelCase")]
    Classes { classes: Vec<LegendClass> },
    /// No values yet: no repository is open, or it is still being indexed.
    None,
}

/// The smallest and largest height value of a lens, in `unit` (#564).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HeightRange {
    pub min: f64,
    pub max: f64,
    pub unit: String,
}

/// How a lens uses the Git history (#558): what the legend says while
/// there is none, and whether the time window applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LensHistory {
    /// The lens does not read the history.
    #[default]
    None,
    /// Commit times or counts over all time (Age).
    Commits,
    /// Commits inside the time window (Churn): the legend shows the
    /// window control.
    Window,
    /// Blamed lines over all time (Owners, Knowledge risk): values arrive
    /// once blame is read, and the time window does not apply.
    Blame,
}

/// A lens as the legend and the lens panel describe it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LensInfo {
    pub id: LensId,
    pub name: String,
    /// One sentence: what colour means.
    pub colour_means: String,
    /// One sentence: what height means.
    pub height_means: String,
    /// The range of the heights, once there are values.
    pub height_range: Option<HeightRange>,
    /// A caveat to show under the legend, when the lens has one.
    pub note: Option<String>,
    /// The values come from the connections between files: missing while
    /// they are not found, stale while `Snapshot.links.measuresCurrent` is
    /// false.
    pub uses_connections: bool,
    /// How the values come from the Git history (#558).
    pub history: LensHistory,
    pub scale: LensScale,
}

/// What loading a Custom lens file found (#561). The unknown paths are
/// counted against the open repository when the lens is built, and shown
/// in the lens's `note`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CustomLensLoaded {
    /// Rows read.
    pub rows: u32,
    /// The file has a height column.
    pub has_height: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_shape() {
        let info = LensInfo {
            id: LensId::Size,
            name: "Size".into(),
            colour_means: "c".into(),
            height_means: "h".into(),
            height_range: Some(HeightRange {
                min: 1.0,
                max: 900.0,
                unit: "lines".into(),
            }),
            note: None,
            uses_connections: false,
            history: LensHistory::None,
            scale: LensScale::Sequential {
                min: 1.0,
                max: 900.0,
                unit: "lines".into(),
            },
        };
        let v = serde_json::to_value(&info).unwrap();
        assert_eq!(
            v,
            json!({"id": "size", "name": "Size", "colourMeans": "c", "heightMeans": "h",
                   "heightRange": {"min": 1.0, "max": 900.0, "unit": "lines"},
                   "note": null, "usesConnections": false, "history": "none",
                   "scale": {"kind": "sequential", "min": 1.0, "max": 900.0, "unit": "lines"}})
        );
        assert_eq!(serde_json::from_value::<LensInfo>(v).unwrap(), info);
        let cat = LensScale::Categorical {
            entries: vec![LegendEntry {
                name: "core".into(),
            }],
            more: 3,
        };
        assert_eq!(
            serde_json::to_value(&cat).unwrap(),
            json!({"kind": "categorical", "entries": [{"name": "core"}], "more": 3})
        );
        assert_eq!(
            serde_json::to_value(LensScale::None).unwrap(),
            json!({"kind": "none"})
        );
        assert_eq!(
            serde_json::to_value(LensScale::TwoHue {
                min: 0.0,
                max: 4.0,
                unit: "files".into()
            })
            .unwrap(),
            json!({"kind": "twoHue", "min": 0.0, "max": 4.0, "unit": "files"})
        );
        let classes = LensScale::Classes {
            classes: vec![
                LegendClass {
                    name: "Not in a cycle".into(),
                    colour: None,
                    files: 9,
                },
                LegendClass {
                    name: "In a cycle".into(),
                    colour: Some("#D55E00".into()),
                    files: 2,
                },
            ],
        };
        let v = serde_json::to_value(&classes).unwrap();
        assert_eq!(
            v,
            json!({"kind": "classes", "classes": [
                {"name": "Not in a cycle", "colour": null, "files": 9},
                {"name": "In a cycle", "colour": "#D55E00", "files": 2}]})
        );
        assert_eq!(serde_json::from_value::<LensScale>(v).unwrap(), classes);
        assert_eq!(
            serde_json::to_value(LensId::Dependencies).unwrap(),
            json!("dependencies")
        );
        assert_eq!(
            serde_json::to_value(LensId::KnowledgeRisk).unwrap(),
            json!("knowledgeRisk")
        );
        assert_eq!(
            serde_json::to_value(LensHistory::Window).unwrap(),
            json!("window")
        );
        assert_eq!(
            serde_json::to_value(crate::TimeWindow::Days365).unwrap(),
            json!("days365")
        );
        assert_eq!(
            serde_json::to_value(crate::TimeWindow::default()).unwrap(),
            json!("days90")
        );
    }
}
