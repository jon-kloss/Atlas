//! The table of lenses (SDD 9): one [`LensDef`] row per lens, holding its
//! words, its colour scale and the functions that read its values from the
//! graph. Everything else (the scene's values, the legend, the interface's
//! lens list and ranked files) is built from this table.
//!
//! # Adding a lens
//!
//! 1. Add a variant to [`LensId`] and to [`LensId::ALL`], in panel order.
//! 2. Add its row to [`DEFS`] at the same position (a test checks the
//!    order), with value functions over one file's metrics:
//!    `fn(&dyn FileMetrics) -> f32` for heights and ramps, `-> u8` for
//!    classes. [`FileMetrics`] keeps the table free of the graph, so it
//!    builds for WebAssembly too.
//! 3. Add the same variant to `atlas_api::LensId` and its arm in
//!    `atlas_app::repo::scene_lens`, regenerate the bindings
//!    (`cargo run -p atlas-app --example export-bindings`), and name the lens
//!    in `ui/src/strings.ts` (`overviewStrings.lensName`).
//! 4. Add a reference scene in `atlas-shots` (every lens has one).
//!
//! Heights, ramps and classes are drawn by the lens core ([`super`]) with no
//! further code. A lens that needs a new kind of colour scale adds a
//! [`ColourDef`] variant and its arms.
//!
//! Assumptions (decision 0028, story #444):
//! - Unused height is the file's lines of code when the file is unused or
//!   possibly unused, 0 otherwise: the app's graph holds no symbols, so the
//!   lines of unused symbols in a used file are not counted.
//! - Dependencies colours fan-out on the two-hue scale, few (the good end)
//!   to many (the bad end): SDD 9 asks for two hues where a scale has a good
//!   and a bad end.
//! - Constants and statics are never marked unused (QUESTIONS 45, #390).

use atlas_core::{Lang, MetricKey};

use super::git::{GitValue, LensHistory, OWNER_CLASSES, OWNER_NONE};
use super::{ClassColour, ClassDef};

/// The lenses, in the order the lens panel lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LensId {
    /// Colour = unit, height = reach.
    Structure,
    /// Colour and height = non-blank, non-comment lines of code.
    Size,
    /// Colour = fan-out, height = fan-in.
    Dependencies,
    /// Colour = member of a cycle or not, height = size of the cycle.
    Cycles,
    /// Colour = how sure Atlas is the file is dead, height = lines that
    /// could be removed.
    Unused,
    /// Colour = commits in the time window, height = lines changed in it.
    Churn,
    /// Colour = days since the last change, height = days since creation.
    Age,
    /// Colour = the author with the most lines by blame, height = number of
    /// authors.
    Owners,
    /// Colour = share of lines by one person, height = their lines.
    KnowledgeRisk,
    /// Colour = cyclomatic complexity of the file, height = its most
    /// complex function.
    Complexity,
    /// Colour = programming language, height = lines of code.
    Language,
    /// Colour = whether the file exports symbols, height = how many.
    PublicApi,
    /// Colour and height = the values of a file the user supplied.
    Custom,
}

impl LensId {
    pub const ALL: [LensId; 13] = [
        LensId::Structure,
        LensId::Size,
        LensId::Dependencies,
        LensId::Cycles,
        LensId::Unused,
        LensId::Churn,
        LensId::Age,
        LensId::Owners,
        LensId::KnowledgeRisk,
        LensId::Complexity,
        LensId::Language,
        LensId::PublicApi,
        LensId::Custom,
    ];

    /// The lens's row in [`DEFS`].
    #[must_use]
    pub const fn def(self) -> &'static LensDef {
        &DEFS[self as usize]
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        self.def().name
    }

    /// How the lens uses the Git history (#558).
    #[must_use]
    pub const fn history(self) -> LensHistory {
        match self {
            LensId::Churn => LensHistory::Window,
            LensId::Age => LensHistory::Commits,
            LensId::Owners | LensId::KnowledgeRisk => LensHistory::Blame,
            _ => LensHistory::None,
        }
    }
}

/// The stored metrics of one file, as the lens table reads them (the
/// desktop reads them from the graph, `crate::from_graph`).
pub trait FileMetrics {
    fn metric(&self, key: MetricKey) -> Option<f64>;
    /// A Git value that is not a stored metric ([`super::git`]); `None`
    /// where none was read (no history, or none handed over).
    fn git(&self, value: GitValue) -> Option<f64> {
        let _ = value;
        None
    }

    /// The file's language (`Other` when the source has none).
    fn lang(&self) -> Lang {
        Lang::Other
    }

    /// The values the user's file gives the Custom lens for this file
    /// (story #561); `None` for a file the lens file does not name, and for
    /// every source that has no such file.
    fn custom(&self) -> Option<super::custom::CustomRow> {
        None
    }
}

/// The value functions of a row.
pub type ValueFn = fn(&dyn FileMetrics) -> f32;
/// The class function of a row.
pub type ClassFn = fn(&dyn FileMetrics) -> u8;

/// How many hues a ramp runs through (SDD 9 "Colour scales").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hues {
    /// One hue, dark to bright: more is neither good nor bad.
    One,
    /// Two hues: the low end is good, the high end bad.
    Two,
}

/// What colours a file under a lens.
#[derive(Clone, Copy, Debug)]
pub enum ColourDef {
    /// The unit the file belongs to (the Structure lens).
    Units,
    /// The height value, on the one-hue ramp, in `unit`.
    Height { unit: &'static str },
    /// A value of its own on a ramp, in `unit`.
    Ramp {
        unit: &'static str,
        hues: Hues,
        value: ValueFn,
    },
    /// One of a few named classes; `class` gives the index in `classes`.
    Classes {
        classes: &'static [ClassDef],
        class: ClassFn,
    },
}

/// One lens: its words for the interface and how its values are read.
#[derive(Clone, Copy, Debug)]
pub struct LensDef {
    pub id: LensId,
    pub name: &'static str,
    /// One sentence: what colour means.
    pub colour_means: &'static str,
    /// One sentence: what height means.
    pub height_means: &'static str,
    /// The unit of the height values, for the legend.
    pub height_unit: &'static str,
    pub colour: ColourDef,
    /// The height value of a file (SDD 4.1 turns it into a height).
    pub height: ValueFn,
    /// The values come from the measure stage (connections between files),
    /// so they can be missing or stale (`Snapshot.links`).
    pub uses_connections: bool,
    /// A caveat the legend always shows.
    pub note: Option<&'static str>,
}

fn metric(m: &dyn FileMetrics, key: MetricKey) -> f32 {
    m.metric(key).map_or(0.0, |v| v as f32)
}

fn lines(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::Loc)
}

fn reach(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::Reach)
}

fn fan_in(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::FanIn)
}

fn fan_out(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::FanOut)
}

fn cycle_size(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::CycleSize)
}

fn in_cycle(m: &dyn FileMetrics) -> u8 {
    u8::from(cycle_size(m) > 1.0)
}

/// 0 in use, 1 possibly unused, 2 unused: the stored `Unused` value.
fn unused_class(m: &dyn FileMetrics) -> u8 {
    match m.metric(MetricKey::Unused) {
        Some(v) if v >= 2.0 => 2,
        Some(v) if v >= 1.0 => 1,
        _ => 0,
    }
}

fn custom_value(m: &dyn FileMetrics) -> f32 {
    m.custom().map_or(0.0, |r| r.value)
}

fn custom_height(m: &dyn FileMetrics) -> f32 {
    m.custom().map_or(0.0, |r| r.height)
}

fn removable_lines(m: &dyn FileMetrics) -> f32 {
    if unused_class(m) > 0 { lines(m) } else { 0.0 }
}

fn file_complexity(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::FileComplexity)
}

fn max_complexity(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::MaxComplexity)
}

fn exported(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::ExportedCount)
}

fn exports_any(m: &dyn FileMetrics) -> u8 {
    u8::from(exported(m) > 0.0)
}

/// Index in [`LANGUAGE_CLASSES`].
fn language_class(m: &dyn FileMetrics) -> u8 {
    match m.lang() {
        Lang::Rust => 0,
        Lang::Python => 1,
        Lang::TypeScript | Lang::Tsx => 2,
        Lang::JavaScript => 3,
        Lang::Go => 4,
        Lang::C => 5,
        Lang::Cpp => 6,
        Lang::CSharp => 7,
        Lang::Java => 8,
        Lang::Other => 9,
    }
}

fn git(m: &dyn FileMetrics, v: GitValue) -> f32 {
    m.git(v).map_or(0.0, |v| v as f32)
}

fn window_commits(m: &dyn FileMetrics) -> f32 {
    git(m, GitValue::WindowCommits)
}

fn window_lines(m: &dyn FileMetrics) -> f32 {
    git(m, GitValue::WindowLines)
}

fn days_since_change(m: &dyn FileMetrics) -> f32 {
    git(m, GitValue::DaysSinceChange)
}

fn days_since_creation(m: &dyn FileMetrics) -> f32 {
    git(m, GitValue::DaysSinceCreation)
}

fn owner_class(m: &dyn FileMetrics) -> u8 {
    m.git(GitValue::Owner)
        .map_or(OWNER_NONE, |v| v.clamp(0.0, f64::from(OWNER_NONE)) as u8)
}

fn authors(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::AuthorCount)
}

/// Lines blamed to the author with the most lines.
fn top_author_lines(m: &dyn FileMetrics) -> f32 {
    metric(m, MetricKey::TopAuthorLines)
}

/// Percent of the blamed lines written by the author with the most.
fn top_author_share(m: &dyn FileMetrics) -> f32 {
    let all = metric(m, MetricKey::BlameLines);
    if all > 0.0 {
        (100.0 * top_author_lines(m) / all).min(100.0)
    } else {
        0.0
    }
}

/// Okabe-Ito vermilion: the colour of a finding (a cycle, dead code).
pub const FINDING: [u8; 3] = [0xD5, 0x5E, 0x00];
/// [`FINDING`] mixed half way to white: the weaker finding.
pub const WEAK_FINDING: [u8; 3] = [0xEA, 0xAE, 0x7F];

/// Cycles: not in a cycle, in one.
pub static CYCLE_CLASSES: [ClassDef; 2] = [
    ClassDef {
        name: "Not in a cycle",
        colour: ClassColour::Quiet,
    },
    ClassDef {
        name: "In a cycle",
        colour: ClassColour::Fixed(FINDING),
    },
];

/// Unused: in use, possibly unused (only uncertain connections reach it),
/// unused.
pub static UNUSED_CLASSES: [ClassDef; 3] = [
    ClassDef {
        name: "In use",
        colour: ClassColour::Quiet,
    },
    ClassDef {
        name: "Possibly unused",
        colour: ClassColour::Fixed(WEAK_FINDING),
    },
    ClassDef {
        name: "Unused",
        colour: ClassColour::Fixed(FINDING),
    },
];

/// Public API: nothing exported, exports symbols.
pub static PUBLIC_API_CLASSES: [ClassDef; 2] = [
    ClassDef {
        name: "Internal",
        colour: ClassColour::Quiet,
    },
    ClassDef {
        name: "Exports symbols",
        colour: ClassColour::Fixed([0x00, 0x72, 0xB2]),
    },
];

const fn lang_class(name: &'static str, rgb: [u8; 3]) -> ClassDef {
    ClassDef {
        name,
        colour: ClassColour::Fixed(rgb),
    }
}

/// Language: one class per language Atlas parses, then everything else.
/// The first seven colours are Okabe-Ito; the rest are darker mixes.
pub static LANGUAGE_CLASSES: [ClassDef; 10] = [
    lang_class("Rust", [0xE6, 0x9F, 0x00]),
    lang_class("Python", [0x00, 0x72, 0xB2]),
    lang_class("TypeScript", [0x56, 0xB4, 0xE9]),
    lang_class("JavaScript", [0xF0, 0xE4, 0x42]),
    lang_class("Go", [0x00, 0x9E, 0x73]),
    lang_class("C", [0xCC, 0x79, 0xA7]),
    lang_class("C++", [0x8A, 0x4F, 0x70]),
    lang_class("C#", [0x6A, 0x5A, 0xA8]),
    lang_class("Java", [0xA8, 0x4A, 0x1E]),
    ClassDef {
        name: "Other",
        colour: ClassColour::Quiet,
    },
];

/// Every lens, in [`LensId`] order.
pub static DEFS: [LensDef; 13] = [
    LensDef {
        id: LensId::Structure,
        name: "Structure",
        colour_means: "Colour shows which unit a file belongs to.",
        height_means: "Height shows how many files depend on a file, directly or through others.",
        height_unit: "files that depend on it",
        colour: ColourDef::Units,
        height: reach,
        uses_connections: true,
        note: None,
    },
    LensDef {
        id: LensId::Size,
        name: "Size",
        colour_means: "Colour shows lines of code, from the Fewer end of the scale to the More end.",
        height_means: "Height shows lines of code.",
        height_unit: "lines",
        colour: ColourDef::Height { unit: "lines" },
        height: lines,
        uses_connections: false,
        note: None,
    },
    LensDef {
        id: LensId::Dependencies,
        name: "Dependencies",
        colour_means: "Colour shows how many files a file depends on, from few to many.",
        height_means: "Height shows how many files depend on a file.",
        height_unit: "files that depend on it",
        colour: ColourDef::Ramp {
            unit: "files it depends on",
            hues: Hues::Two,
            value: fan_out,
        },
        height: fan_in,
        uses_connections: true,
        note: None,
    },
    LensDef {
        id: LensId::Cycles,
        name: "Cycles",
        colour_means: "Colour shows whether a file is part of a dependency cycle.",
        height_means: "Height shows how many files are in its cycle.",
        height_unit: "files in the cycle",
        colour: ColourDef::Classes {
            classes: &CYCLE_CLASSES,
            class: in_cycle,
        },
        height: cycle_size,
        uses_connections: true,
        note: None,
    },
    LensDef {
        id: LensId::Unused,
        name: "Unused",
        colour_means: "Colour shows how sure Atlas is that nothing uses a file.",
        height_means: "Height shows the lines that could be removed.",
        height_unit: "lines that could be removed",
        colour: ColourDef::Classes {
            classes: &UNUSED_CLASSES,
            class: unused_class,
        },
        height: removable_lines,
        uses_connections: true,
        note: Some("Provisional until entry points exist (M3)."),
    },
    LensDef {
        id: LensId::Churn,
        name: "Churn",
        colour_means: "Colour shows how many commits changed a file in the time window.",
        height_means: "Height shows the lines added and removed in the time window.",
        height_unit: "lines changed",
        colour: ColourDef::Ramp {
            unit: "commits",
            hues: Hues::One,
            value: window_commits,
        },
        height: window_lines,
        uses_connections: false,
        note: Some("The time window counts back from today."),
    },
    LensDef {
        id: LensId::Age,
        name: "Age",
        colour_means: "Colour shows the days since a file last changed.",
        height_means: "Height shows the days since a file was added.",
        height_unit: "days since added",
        colour: ColourDef::Ramp {
            unit: "days since the last change",
            hues: Hues::One,
            value: days_since_change,
        },
        height: days_since_creation,
        uses_connections: false,
        note: Some("Days are counted back from today."),
    },
    LensDef {
        id: LensId::Owners,
        name: "Owners",
        colour_means: "Colour shows the person with the most lines in a file, by blame.",
        height_means: "Height shows how many people have changed a file.",
        height_unit: "authors",
        colour: ColourDef::Classes {
            classes: &OWNER_CLASSES,
            class: owner_class,
        },
        height: authors,
        uses_connections: false,
        note: Some("Uses every line as it is now; the time window does not apply."),
    },
    LensDef {
        id: LensId::KnowledgeRisk,
        name: "Knowledge risk",
        colour_means: "Colour shows the share of a file's lines written by one person, from shared to one person.",
        height_means: "Height shows the lines at risk if that person leaves.",
        height_unit: "lines by one person",
        colour: ColourDef::Ramp {
            unit: "% of lines by one person",
            hues: Hues::Two,
            value: top_author_share,
        },
        height: top_author_lines,
        uses_connections: false,
        note: Some("Uses every line as it is now; the time window does not apply."),
    },
    LensDef {
        id: LensId::Complexity,
        name: "Complexity",
        colour_means: "Colour shows the cyclomatic complexity of a file, from low to high.",
        height_means: "Height shows the complexity of the most complex function in the file.",
        height_unit: "complexity of its worst function",
        colour: ColourDef::Ramp {
            unit: "complexity",
            hues: Hues::Two,
            value: file_complexity,
        },
        height: max_complexity,
        uses_connections: false,
        note: Some("Counted for the languages Atlas reads functions in; others show zero."),
    },
    LensDef {
        id: LensId::Language,
        name: "Language",
        colour_means: "Colour shows the programming language of a file.",
        height_means: "Height shows lines of code.",
        height_unit: "lines",
        colour: ColourDef::Classes {
            classes: &LANGUAGE_CLASSES,
            class: language_class,
        },
        height: lines,
        uses_connections: false,
        note: None,
    },
    LensDef {
        id: LensId::PublicApi,
        name: "Public API",
        colour_means: "Colour shows whether a file exports symbols others can use.",
        height_means: "Height shows how many symbols a file exports.",
        height_unit: "exported symbols",
        colour: ColourDef::Classes {
            classes: &PUBLIC_API_CLASSES,
            class: exports_any,
        },
        height: exported,
        uses_connections: false,
        note: Some(
            "Counts exported symbols, members included; what counts as exported depends on the language.",
        ),
    },
    LensDef {
        id: LensId::Custom,
        name: "Custom",
        colour_means: "Colour shows the value your file gives a file, from low to high.",
        height_means: "Height shows the height your file gives a file, or its value when there is no height column.",
        height_unit: "your units",
        colour: ColourDef::Ramp {
            unit: "your units",
            hues: Hues::One,
            value: custom_value,
        },
        height: custom_height,
        uses_connections: false,
        note: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_in_id_order() {
        assert_eq!(DEFS.len(), LensId::ALL.len());
        for (i, id) in LensId::ALL.iter().enumerate() {
            assert_eq!(*id as usize, i, "{id:?}");
            assert_eq!(DEFS[i].id, *id, "row {i}");
            assert_eq!(id.def().id, *id);
        }
    }

    #[test]
    fn words_are_sentences() {
        for d in &DEFS {
            assert!(!d.name.is_empty());
            for s in [d.colour_means, d.height_means] {
                assert!(s.ends_with('.'), "{}: {s}", d.name);
            }
            assert!(!d.height_unit.is_empty());
        }
    }

    struct M(Vec<(MetricKey, f64)>);
    impl FileMetrics for M {
        fn metric(&self, key: MetricKey) -> Option<f64> {
            self.0.iter().find(|(k, _)| *k == key).map(|x| x.1)
        }
    }

    #[test]
    fn value_functions_read_the_measures() {
        let none = M(vec![(MetricKey::Loc, 30.0)]);
        for d in &DEFS {
            if d.uses_connections {
                assert_eq!((d.height)(&none), 0.0, "{}", d.name);
            }
        }
        let m = M(vec![
            (MetricKey::Loc, 30.0),
            (MetricKey::Reach, 9.0),
            (MetricKey::CycleSize, 3.0),
            (MetricKey::Unused, 2.0),
        ]);
        assert_eq!((LensId::Structure.def().height)(&m), 9.0);
        assert_eq!((LensId::Cycles.def().height)(&m), 3.0);
        assert_eq!((LensId::Unused.def().height)(&m), 30.0);
        let ColourDef::Classes { class, .. } = LensId::Unused.def().colour else {
            panic!()
        };
        assert_eq!((class(&m), class(&none)), (2, 0));
    }

    struct G(M, Vec<(GitValue, f64)>);
    impl FileMetrics for G {
        fn metric(&self, key: MetricKey) -> Option<f64> {
            self.0.metric(key)
        }
        fn git(&self, value: GitValue) -> Option<f64> {
            self.1.iter().find(|(k, _)| *k == value).map(|x| x.1)
        }
    }

    #[test]
    fn git_lenses_read_history_and_blame() {
        let m = G(
            M(vec![
                (MetricKey::AuthorCount, 3.0),
                (MetricKey::TopAuthorLines, 30.0),
                (MetricKey::BlameLines, 120.0),
            ]),
            vec![
                (GitValue::WindowCommits, 4.0),
                (GitValue::WindowLines, 90.0),
                (GitValue::DaysSinceChange, 2.0),
                (GitValue::DaysSinceCreation, 400.0),
                (GitValue::Owner, 1.0),
            ],
        );
        let ramp = |id: LensId| {
            let ColourDef::Ramp { value, .. } = id.def().colour else {
                panic!("{id:?}")
            };
            value(&m)
        };
        assert_eq!((LensId::Churn.def().height)(&m), 90.0);
        assert_eq!(ramp(LensId::Churn), 4.0);
        assert_eq!((LensId::Age.def().height)(&m), 400.0);
        assert_eq!(ramp(LensId::Age), 2.0);
        assert_eq!((LensId::Owners.def().height)(&m), 3.0);
        assert_eq!((LensId::KnowledgeRisk.def().height)(&m), 30.0);
        assert_eq!(ramp(LensId::KnowledgeRisk), 25.0);
        let ColourDef::Classes { class, classes } = LensId::Owners.def().colour else {
            panic!()
        };
        assert_eq!(class(&m), 1);
        // No history handed over: every value 0, every file not blamed.
        let none = M(vec![]);
        assert_eq!(class(&none), OWNER_NONE);
        assert_eq!(classes[usize::from(OWNER_NONE)].name, "Not blamed");
        for id in [LensId::Churn, LensId::Age, LensId::KnowledgeRisk] {
            assert_eq!((id.def().height)(&none), 0.0, "{id:?}");
            assert_eq!(ramp_of(id, &none), 0.0, "{id:?}");
        }
        assert_eq!(LensId::Churn.history(), LensHistory::Window);
        assert_eq!(LensId::Age.history(), LensHistory::Commits);
        assert_eq!(LensId::Owners.history(), LensHistory::Blame);
        assert_eq!(LensId::KnowledgeRisk.history(), LensHistory::Blame);
        assert_eq!(LensId::Size.history(), LensHistory::None);
    }

    fn ramp_of(id: LensId, m: &dyn FileMetrics) -> f32 {
        let ColourDef::Ramp { value, .. } = id.def().colour else {
            panic!("{id:?}")
        };
        value(m)
    }

    #[test]
    fn parser_lenses_read_their_metrics() {
        let m = M(vec![
            (MetricKey::FileComplexity, 20.0),
            (MetricKey::MaxComplexity, 9.0),
            (MetricKey::ExportedCount, 3.0),
            (MetricKey::Loc, 40.0),
        ]);
        assert_eq!((LensId::Complexity.def().height)(&m), 9.0);
        let ColourDef::Ramp { value, .. } = LensId::Complexity.def().colour else {
            panic!()
        };
        assert_eq!(value(&m), 20.0);
        assert_eq!((LensId::PublicApi.def().height)(&m), 3.0);
        let ColourDef::Classes { class, .. } = LensId::PublicApi.def().colour else {
            panic!()
        };
        assert_eq!(class(&m), 1);
        assert_eq!(class(&M(vec![(MetricKey::ExportedCount, 0.0)])), 0);
        assert_eq!(class(&M(vec![])), 0);
        assert_eq!((LensId::Language.def().height)(&m), 40.0);
    }

    #[test]
    fn language_classes_cover_every_language() {
        struct L(Lang);
        impl FileMetrics for L {
            fn metric(&self, _: MetricKey) -> Option<f64> {
                None
            }
            fn lang(&self) -> Lang {
                self.0
            }
        }
        let mut seen = std::collections::HashSet::new();
        for l in Lang::ALL {
            let c = usize::from(language_class(&L(l)));
            assert!(c < LANGUAGE_CLASSES.len(), "{l:?}");
            seen.insert(c);
        }
        assert_eq!(seen.len(), LANGUAGE_CLASSES.len(), "{seen:?}");
    }

    #[test]
    fn custom_reads_the_file_values() {
        struct C(Option<crate::lens::custom::CustomRow>);
        impl FileMetrics for C {
            fn metric(&self, _: MetricKey) -> Option<f64> {
                None
            }
            fn custom(&self) -> Option<crate::lens::custom::CustomRow> {
                self.0
            }
        }
        let d = LensId::Custom.def();
        let named = C(Some(crate::lens::custom::CustomRow {
            value: 3.0,
            height: 8.0,
        }));
        assert_eq!((d.height)(&named), 8.0);
        let ColourDef::Ramp { value, .. } = d.colour else {
            panic!()
        };
        assert_eq!(value(&named), 3.0);
        // A file the lens file does not name, and a source with no file.
        assert_eq!((d.height)(&C(None)), 0.0);
        assert_eq!((d.height)(&M(vec![])), 0.0);
    }

    #[test]
    fn the_weak_finding_is_lighter() {
        let sum = |c: [u8; 3]| c.iter().map(|&x| u32::from(x)).sum::<u32>();
        assert!(sum(WEAK_FINDING) > sum(FINDING));
    }
}
