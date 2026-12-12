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
    /// No values yet: no repository is open, or it is still being indexed.
    None,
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
    /// A caveat to show under the legend, when the lens has one.
    pub note: Option<String>,
    pub scale: LensScale,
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
            note: None,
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
                   "note": null,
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
    }
}
