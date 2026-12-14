//! The M1 feature switches of the frame suite (#118): which of what M1 added
//! the measured workload has on. `--features all` is the M1 default;
//! `--features m0` reproduces the M0 workload on the same build, for a
//! like-for-like comparison; a comma list turns on exactly what it names.
//!
//! Pure and GPU-free: parsing, the render quality a set asks for and the
//! ablation variants are unit-tested here.

use atlas_render::{AntiAliasing, Bloom, RenderQuality, ThemeId};

/// Every name `--features` accepts in a list, in the order reports print them.
pub const FEATURE_NAMES: [&str; 12] = [
    "shapes",
    "floors",
    "labels",
    "theme-night",
    "theme-blueprint",
    "hdr",
    "msaa",
    "bloom",
    "fades",
    "pick",
    "2d",
    "ribbons",
];

/// What the M1 workload has on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureSet {
    /// The kind mix of the city (towers, halls, drums, spires...); off, every
    /// file is a tower, as in M0.
    pub shapes: bool,
    /// Facade floors from stand-in symbols (#107).
    pub floors: bool,
    /// Labels placed and drawn every frame (#111).
    pub labels: bool,
    /// HDR scene target and tone map (#113).
    pub hdr: bool,
    /// 4x MSAA (#113).
    pub msaa: bool,
    /// Bloom (#114); needs `hdr`, and Blueprint has none.
    pub bloom: bool,
    /// Cross-fades between levels of detail (#112); off, every change cuts.
    pub fades: bool,
    /// One pick request per frame at the screen centre (#109).
    pub pick: bool,
    /// A second measured pass over the path in the 2D map (#115).
    pub two_d: bool,
    /// 150 seeded highways drawn every frame with moving pulses (#437): the
    /// most a frame holds, at the cost of the ribbon pass's worst case.
    pub ribbons: bool,
    /// The theme the run draws in.
    pub theme: ThemeId,
}

impl FeatureSet {
    /// Everything M1 added, Night.
    pub const ALL: Self = Self {
        shapes: true,
        floors: true,
        labels: true,
        hdr: true,
        msaa: true,
        bloom: true,
        fades: true,
        pick: true,
        two_d: true,
        ribbons: true,
        theme: ThemeId::Night,
    };

    /// The M0 workload: boxes only, no floors, labels, HDR, MSAA, bloom,
    /// fades or picks, Night.
    pub const M0: Self = Self {
        shapes: false,
        floors: false,
        labels: false,
        hdr: false,
        msaa: false,
        bloom: false,
        fades: false,
        pick: false,
        two_d: false,
        ribbons: false,
        theme: ThemeId::Night,
    };

    /// Parses `all`, `m0` or a comma list of [`FEATURE_NAMES`].
    ///
    /// # Errors
    /// An unknown or empty name, both themes, or `bloom` without `hdr`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let list = s.trim().to_ascii_lowercase();
        match list.as_str() {
            "all" => return Ok(Self::ALL),
            "m0" => return Ok(Self::M0),
            _ => {}
        }
        let mut set = Self::M0;
        let (mut night, mut blueprint) = (false, false);
        for name in list.split(',').map(str::trim) {
            match name {
                "shapes" => set.shapes = true,
                "floors" => set.floors = true,
                "labels" => set.labels = true,
                "theme-night" => night = true,
                "theme-blueprint" => blueprint = true,
                "hdr" => set.hdr = true,
                "msaa" => set.msaa = true,
                "bloom" => set.bloom = true,
                "fades" => set.fades = true,
                "pick" => set.pick = true,
                "2d" => set.two_d = true,
                "ribbons" => set.ribbons = true,
                "" => {
                    return Err(format!(
                        "invalid --features {s:?}: an empty name; use all, m0 or a comma list of {}",
                        FEATURE_NAMES.join(", ")
                    ));
                }
                other => {
                    return Err(format!(
                        "invalid --features name {other:?}: use all, m0 or a comma list of {}",
                        FEATURE_NAMES.join(", ")
                    ));
                }
            }
        }
        if night && blueprint {
            return Err("--features: theme-night and theme-blueprint exclude each other".into());
        }
        if blueprint {
            set.theme = ThemeId::Blueprint;
        }
        if set.bloom && !set.hdr {
            return Err("--features: bloom needs hdr".into());
        }
        Ok(set)
    }

    /// The render quality this set draws at, given the quality `--quality`
    /// asked for (`None`: the renderer's default). A set only takes things
    /// away: asking for `--quality low` with `--features all` still draws
    /// without HDR.
    #[must_use]
    pub fn quality(&self, asked: Option<RenderQuality>) -> RenderQuality {
        let mut q = asked.unwrap_or_default();
        if !self.hdr {
            q.hdr = false;
        }
        if !self.msaa {
            q.aa = AntiAliasing::Off;
        }
        if !self.bloom || !q.hdr {
            q.bloom = Bloom::Off;
        }
        q
    }

    /// `all`, `m0`, or the names that are on, comma separated.
    #[must_use]
    pub fn name(&self) -> String {
        if *self == Self::ALL {
            return "all".into();
        }
        if *self == Self::M0 {
            return "m0".into();
        }
        let flags = [
            self.shapes,
            self.floors,
            self.labels,
            self.theme == ThemeId::Night,
            self.theme == ThemeId::Blueprint,
            self.hdr,
            self.msaa,
            self.bloom,
            self.fades,
            self.pick,
            self.two_d,
            self.ribbons,
        ];
        let on: Vec<&str> = FEATURE_NAMES
            .iter()
            .zip(flags)
            // Night is the default and not worth naming on its own.
            .filter(|(n, on)| *on && **n != "theme-night")
            .map(|(n, _)| *n)
            .collect();
        if on.is_empty() {
            // Only reachable for Night with nothing on: the M0 set.
            "m0".into()
        } else {
            on.join(",")
        }
    }

    /// The part of a report file name that tells feature sets apart:
    /// `None` for `all`, so the default run is `<label>-frame.json`.
    #[must_use]
    pub fn file_variant(&self) -> Option<String> {
        if *self == Self::ALL {
            return None;
        }
        let full = self.name().replace(',', "-");
        if full.len() <= 32 {
            return Some(full);
        }
        // Too long for a file name: a prefix and a hash of the whole name,
        // so different sets never share a file.
        let hash = full.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        let prefix = full[..23].trim_end_matches('-');
        Some(format!("{prefix}-{:08x}", hash as u32))
    }

    /// The switches that are on, as `(name, set with that one off)`; the
    /// cost each one adds is the difference to the full run. `hdr` off takes
    /// bloom with it (bloom needs HDR).
    fn switch_offs(&self) -> Vec<(&'static str, Self)> {
        let mut out = Vec::new();
        let mut push = |name: &'static str, on: bool, f: fn(&mut Self)| {
            if on {
                let mut s = *self;
                f(&mut s);
                out.push((name, s));
            }
        };
        push("no-shapes", self.shapes, |s| s.shapes = false);
        push("no-floors", self.floors, |s| s.floors = false);
        push("no-labels", self.labels, |s| s.labels = false);
        push("no-hdr", self.hdr, |s| {
            s.hdr = false;
            s.bloom = false;
        });
        push("no-msaa", self.msaa, |s| s.msaa = false);
        push("no-bloom", self.bloom, |s| s.bloom = false);
        push("no-fades", self.fades, |s| s.fades = false);
        push("no-pick", self.pick, |s| s.pick = false);
        push("no-ribbons", self.ribbons, |s| s.ribbons = false);
        out
    }

    /// The runs `--ablate` makes beside this one: each switch off in turn,
    /// the other theme when this is Night, and the M0 workload. Every run
    /// leaves the 2D pass out (it is reported once, with the main run), and
    /// a run is left out when it would draw exactly what this one does (a
    /// switch already off at the quality asked for).
    #[must_use]
    pub fn ablations(&self, asked: Option<RenderQuality>) -> Vec<(String, Self)> {
        let mut all: Vec<(String, Self)> = self
            .switch_offs()
            .into_iter()
            .map(|(n, s)| (n.to_string(), s))
            .collect();
        if self.theme == ThemeId::Night {
            all.push((
                "blueprint".into(),
                Self {
                    theme: ThemeId::Blueprint,
                    ..*self
                },
            ));
        }
        if *self != Self::M0 {
            all.push(("m0".into(), Self::M0));
        }
        let base = Self {
            two_d: false,
            ..*self
        };
        all.into_iter()
            .map(|(n, s)| (n, Self { two_d: false, ..s }))
            .filter(|(_, s)| s.differs_from(&base) || s.quality(asked) != base.quality(asked))
            .collect()
    }

    /// Whether anything but the quality differs (the quality is compared
    /// separately, because a switch can be off in the set and in the quality
    /// asked for alike).
    fn differs_from(&self, other: &Self) -> bool {
        self.shapes != other.shapes
            || self.floors != other.floors
            || self.labels != other.labels
            || self.fades != other.fades
            || self.pick != other.pick
            || self.ribbons != other.ribbons
            || self.theme != other.theme
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_and_m0_parse_and_name_themselves() {
        assert_eq!(FeatureSet::parse("all"), Ok(FeatureSet::ALL));
        assert_eq!(FeatureSet::parse(" M0 "), Ok(FeatureSet::M0));
        assert_eq!(FeatureSet::ALL.name(), "all");
        assert_eq!(FeatureSet::M0.name(), "m0");
        assert_eq!(FeatureSet::ALL.file_variant(), None);
        assert_eq!(FeatureSet::M0.file_variant().as_deref(), Some("m0"));
    }

    #[test]
    fn a_list_turns_on_exactly_what_it_names() {
        let s = FeatureSet::parse("shapes, labels,hdr,bloom").unwrap();
        assert!(s.shapes && s.labels && s.hdr && s.bloom);
        assert!(!s.floors && !s.msaa && !s.fades && !s.pick && !s.two_d && !s.ribbons);
        assert_eq!(s.theme, ThemeId::Night);
        assert_eq!(s.name(), "shapes,labels,hdr,bloom");
        assert_eq!(s.file_variant().as_deref(), Some("shapes-labels-hdr-bloom"));
        let long = FeatureSet::parse("shapes,floors,labels,hdr,msaa,bloom,fades,pick").unwrap();
        let v = long.file_variant().unwrap();
        assert!(v.len() <= 32 && !v.ends_with('-'), "{v}");
        let longer =
            FeatureSet::parse("shapes,floors,labels,hdr,msaa,bloom,fades,pick,2d").unwrap();
        assert_ne!(longer.file_variant(), long.file_variant(), "no shared file");
        let r = FeatureSet::parse("shapes,ribbons").unwrap();
        assert!(r.ribbons && r.shapes && !r.pick);
        assert_eq!(r.name(), "shapes,ribbons");
        let bp = FeatureSet::parse("theme-blueprint,2d").unwrap();
        assert_eq!(bp.theme, ThemeId::Blueprint);
        assert!(bp.two_d);
        assert_eq!(bp.name(), "theme-blueprint,2d");
        // Every name in the table parses.
        for n in FEATURE_NAMES {
            assert!(FeatureSet::parse(&format!("hdr,{n}")).is_ok(), "{n}");
        }
    }

    #[test]
    fn bad_lists_say_what_is_allowed() {
        for bad in ["", "shapes,", "ALLL", "shapes,nope", "all,shapes", "bloom"] {
            let e = FeatureSet::parse(bad).unwrap_err();
            assert!(e.contains("--features"), "{bad}: {e}");
        }
        assert!(
            FeatureSet::parse("shapes,x")
                .unwrap_err()
                .contains("theme-blueprint")
        );
        assert!(
            FeatureSet::parse("theme-night,theme-blueprint")
                .unwrap_err()
                .contains("exclude")
        );
        assert!(FeatureSet::parse("bloom").unwrap_err().contains("hdr"));
    }

    #[test]
    fn the_set_only_takes_quality_away() {
        assert_eq!(FeatureSet::ALL.quality(None), RenderQuality::HIGH);
        assert_eq!(FeatureSet::M0.quality(None), RenderQuality::LOW);
        // --quality low with everything on stays low.
        assert_eq!(
            FeatureSet::ALL.quality(Some(RenderQuality::LOW)),
            RenderQuality::LOW
        );
        let hdr_only = FeatureSet::parse("hdr").unwrap().quality(None);
        assert!(hdr_only.hdr && hdr_only.aa == AntiAliasing::Off && hdr_only.bloom == Bloom::Off);
        let msaa_only = FeatureSet::parse("msaa").unwrap().quality(None);
        assert!(!msaa_only.hdr && msaa_only.aa == AntiAliasing::Msaa4);
        // bloom with hdr, no msaa
        let q = FeatureSet::parse("hdr,bloom").unwrap().quality(None);
        assert!(q.hdr && q.bloom == Bloom::Full && q.aa == AntiAliasing::Off);
    }

    #[test]
    fn ablations_switch_one_thing_off_each() {
        let names: Vec<String> = FeatureSet::ALL
            .ablations(None)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            names,
            [
                "no-shapes",
                "no-floors",
                "no-labels",
                "no-hdr",
                "no-msaa",
                "no-bloom",
                "no-fades",
                "no-pick",
                "no-ribbons",
                "blueprint",
                "m0"
            ]
        );
        for (n, s) in FeatureSet::ALL.ablations(None) {
            assert!(!s.two_d, "{n}: the 2D pass is reported once");
            let differing = [
                s.shapes != FeatureSet::ALL.shapes,
                s.floors != FeatureSet::ALL.floors,
                s.labels != FeatureSet::ALL.labels,
                s.hdr != FeatureSet::ALL.hdr,
                s.msaa != FeatureSet::ALL.msaa,
                s.bloom != FeatureSet::ALL.bloom,
                s.fades != FeatureSet::ALL.fades,
                s.pick != FeatureSet::ALL.pick,
                s.ribbons != FeatureSet::ALL.ribbons,
                s.theme != FeatureSet::ALL.theme,
            ]
            .into_iter()
            .filter(|d| *d)
            .count();
            match n.as_str() {
                "no-hdr" => assert_eq!(differing, 2, "hdr takes bloom with it"),
                "m0" => assert!(differing >= 8),
                _ => assert_eq!(differing, 1, "{n}"),
            }
            assert!(
                n.len() <= 32
                    && n.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            );
        }
    }

    #[test]
    fn ablations_skip_runs_that_change_nothing() {
        // At --quality low, hdr, msaa and bloom are already off.
        let names: Vec<String> = FeatureSet::ALL
            .ablations(Some(RenderQuality::LOW))
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        for gone in ["no-hdr", "no-msaa", "no-bloom"] {
            assert!(!names.contains(&gone.to_string()), "{gone}");
        }
        assert!(names.contains(&"no-labels".to_string()));
        // The M0 set has nothing to switch off and is not its own variant.
        assert!(FeatureSet::M0.ablations(None).len() <= 1);
        assert!(
            FeatureSet::M0
                .ablations(None)
                .iter()
                .all(|(n, _)| n == "blueprint")
        );
    }
}
