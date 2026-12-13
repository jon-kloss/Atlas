//! Every sentence the briefing and the tour say, as templates in one place
//! (story #366), so they can be reworded and later localised. A sentence is
//! never written by a model: it is a template filled with values, and every
//! value carries the stored fact it came from ([`Source`]).
//!
//! A template names its values as `{name}`; `{name:one|many}` picks a word
//! by whether the value is `1` (a plural form, so a count of one reads
//! "1 file"). [`render`] refuses a template
//! whose placeholders and values do not match one to one, so a value with
//! no source, or a placeholder with no value, cannot reach the output.

use atlas_core::NodeId;
use serde::Serialize;

/// A node the output points at: its id, and its repository path for people
/// reading the output (the empty string for the repository root).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct NodeRef {
    pub id: NodeId,
    pub path: String,
}

/// What a count counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CountOf {
    /// Live file nodes.
    Files,
    /// Unit nodes.
    Units,
    /// Top-level containers (districts).
    Districts,
    /// Code files of one language among all code files, as a percentage.
    LanguageShare,
    /// Files with a path of dependency edges to the node (reach, Likely or
    /// better).
    Dependants,
    /// Files the node has a dependency edge to.
    DirectDependencies,
    /// Parts of the repository those files are in (nearest unit, or the
    /// first folder below the root).
    DependencyAreas,
    /// Parts of the repository (as for `DependencyAreas`) a set of files
    /// is in.
    Areas,
    /// Files in one dependency cycle.
    CycleMembers,
    /// Files of one unit with a dependency edge into another.
    BoundaryFiles,
    /// Units whose manifest declares a package.
    DeclaringUnits,
    /// Distinct outside packages declared by manifests.
    DeclaredPackages,
    /// History rows (one file in one commit).
    FileChanges,
    /// Distinct author ids in history rows (never names).
    Authors,
    /// The most active author's share of file changes, as a percentage.
    TopAuthorShare,
}

/// The stored fact a value comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum Source {
    /// A node: its path or name.
    Node { node: NodeRef },
    /// A count over stored nodes, edges or history, within `scope` (the
    /// whole repository when `None`).
    Count {
        of: CountOf,
        #[serde(skip_serializing_if = "Option::is_none")]
        scope: Option<NodeRef>,
    },
    /// A field of a manifest file.
    Manifest { node: NodeRef, field: String },
    /// The kinds of manifest units hold (`Cargo.toml` makes a crate), at
    /// or under `scope`.
    ManifestKinds {
        #[serde(skip_serializing_if = "Option::is_none")]
        scope: Option<NodeRef>,
    },
    /// The language of stored file nodes (their `lang` column).
    Language,
    /// Commit times of the stored history, seconds since the epoch.
    History { since: i64, until: i64 },
}

/// One filled-in value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Value {
    pub name: &'static str,
    pub text: String,
    pub source: Source,
}

impl Value {
    pub fn new(name: &'static str, text: impl Into<String>, source: Source) -> Value {
        Value {
            name,
            text: text.into(),
            source,
        }
    }
}

/// One sentence: the template it came from, its values, and the text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Sentence {
    pub template: Template,
    pub values: Vec<Value>,
    pub text: String,
}

macro_rules! templates {
    ($($(#[$doc:meta])* $name:ident => $text:literal,)*) => {
        /// The templates, by name. The text of each is [`Template::text`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Template {
            $($(#[$doc])* $name,)*
        }

        impl Template {
            /// Every template.
            pub const ALL: &'static [Template] = &[$(Template::$name,)*];

            /// The English text, with `{name}` placeholders.
            pub const fn text(self) -> &'static str {
                match self {
                    $(Template::$name => $text,)*
                }
            }
        }
    };
}

templates! {
    // Parts.
    PartsUnits => "{files} {files:file|files} in {units} {unit_word}.",
    PartsNoUnits => "{files} {files:file|files}, with no package manifest.",
    LanguageMost => "Most code files are {lang} ({share}%).",
    LanguageLargest => "The largest language is {lang} ({share}% of code files).",
    // Front door.
    FrontDoorProgram => "The {name} program starts in {path} ({rule}).",
    FrontDoorLibrary => "The {name} library starts in {path} ({rule}).",
    // Landmarks and the heart.
    Landmark => "{count} {count:file depends|files depend} on {path}, directly or through others.",
    // Outside world.
    PackagesDeclared => "{count} outside {count:package is|packages are} declared in manifests.",
    PackageUse => "{package} is declared by {units} of {total} units.",
    // Where the action is.
    ActionPlace => "{place} had {changes} file {changes:change|changes} in the 90 days to {date}.",
    // Who to ask.
    AuthorsAll => "{authors} {authors:person has|people have} commits in the stored history.",
    AuthorsPlace => "{place}: {authors} {authors:person|people}; the most active made {share}% of its file changes.",
    // Watch out.
    CycleIn => "{size} files in {place} depend on each other in a loop.",
    CycleAcross => "{size} files across {parts} {parts:part|parts} of the repository depend on each other in a loop.",
    NoCycles => "No files depend on each other in a loop.",
    // Big picture.
    DocArchitecture => "An architecture document: {path}.",
    DocContributing => "A contributing guide: {path}.",
    DocFolder => "A documentation folder: {path}.",
    DocDecisions => "A folder of decision records: {path}.",
    // Boundaries.
    Boundary => "Nothing in {x} depends on {y}; {files} {files:file|files} in {y} {files:depends|depend} on {x}.",
    NoBoundaries => "No one-way boundary between units was found.",
    // Purpose lines.
    PurposeShape => "A {lang} {unit_word} with {files} {files:file|files}.",
    PurposeShapeNoCode => "A {unit_word} with {files} {files:file|files} and no code Atlas reads.",
    // Tour.
    StopCity => "{count} {count:district|districts}; the largest is {first}, with {files} {files:file|files}.",
    StopCityUnits => "{district} holds {count} {count:unit|units}; the largest is {first}, with {files} {files:file|files}.",
    StopPath => "{path} uses {count} {count:file|files} directly, in {parts} {parts:part|parts} of the repository.",
    StopPathNone => "{path} uses no other file directly.",
    StopWhereNext => "Pick where to go next.",
    // What is missing.
    MissingEdges => "No dependency edges are stored; index with links to see them.",
    MissingHistory => "No git history is stored; index with history to see it.",
    MissingGit => "This folder has no git history.",
    MissingReadme => "No README was found at the root.",
    MissingFrontDoor => "No program or library target was found in the manifests.",
    MissingPackages => "No outside packages are declared in the manifests Atlas reads.",
    MissingDocs => "No architecture document, docs folder or decision records were found.",
    MissingFiles => "The repository has no files.",
}

/// Why a template could not be filled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// A placeholder has no value.
    NoValue(Template, String),
    /// A value is not named by any placeholder.
    Unused(Template, &'static str),
    /// Two values share a name.
    Duplicate(Template, &'static str),
    /// A `{` has no closing `}`, or a plural form has no `|`.
    Unclosed(Template),
}

/// One `{...}` of a template: a value, or a plural form of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot<'t> {
    Value(&'t str),
    Plural {
        name: &'t str,
        one: &'t str,
        many: &'t str,
    },
}

impl<'t> Slot<'t> {
    pub fn name(self) -> &'t str {
        match self {
            Slot::Value(n) | Slot::Plural { name: n, .. } => n,
        }
    }
}

fn slot(inner: &str) -> Option<Slot<'_>> {
    match inner.split_once(':') {
        None => Some(Slot::Value(inner)),
        Some((name, forms)) => {
            let (one, many) = forms.split_once('|')?;
            Some(Slot::Plural { name, one, many })
        }
    }
}

/// The text between slots and the slots of a template, in order: `parts`
/// has one more element than `slots`.
pub fn parse(text: &str) -> Option<(Vec<&str>, Vec<Slot<'_>>)> {
    let mut parts = Vec::new();
    let mut slots = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        parts.push(&rest[..open]);
        let after = &rest[open + 1..];
        let close = after.find('}')?;
        slots.push(slot(&after[..close])?);
        rest = &after[close + 1..];
    }
    parts.push(rest);
    Some((parts, slots))
}

/// Fill `template` with `values`. Every slot needs a value of its name, and
/// every value must be named by a slot.
pub fn render(template: Template, values: Vec<Value>) -> Result<Sentence, RenderError> {
    let (parts, slots) = parse(template.text()).ok_or(RenderError::Unclosed(template))?;
    for (i, v) in values.iter().enumerate() {
        if values[..i].iter().any(|w| w.name == v.name) {
            return Err(RenderError::Duplicate(template, v.name));
        }
        if !slots.iter().any(|s| s.name() == v.name) {
            return Err(RenderError::Unused(template, v.name));
        }
    }
    let mut out = String::with_capacity(template.text().len() + 32);
    for (part, slot) in parts.iter().zip(&slots) {
        out.push_str(part);
        let v = values
            .iter()
            .find(|v| v.name == slot.name())
            .ok_or_else(|| RenderError::NoValue(template, slot.name().to_string()))?;
        match *slot {
            Slot::Value(_) => out.push_str(&v.text),
            Slot::Plural { one, many, .. } => out.push_str(if v.text == "1" { one } else { many }),
        }
    }
    out.push_str(parts.last().expect("one more part than slots"));
    Ok(Sentence {
        template,
        values,
        text: out,
    })
}

/// [`render`] for the templates and values this crate builds, which are
/// matched by construction and by the tests.
pub(crate) fn say(template: Template, values: Vec<Value>) -> Sentence {
    match render(template, values) {
        Ok(s) => s,
        Err(e) => panic!("briefing template {template:?} does not match its values: {e:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(of: CountOf) -> Source {
        Source::Count { of, scope: None }
    }

    #[test]
    fn every_template_parses_and_its_plurals_name_shown_values() {
        for &t in Template::ALL {
            let (_, slots) = parse(t.text()).expect("closed braces");
            let values: Vec<&str> = slots
                .iter()
                .filter_map(|s| match s {
                    Slot::Value(n) => Some(*n),
                    Slot::Plural { .. } => None,
                })
                .collect();
            for n in &values {
                assert!(!n.is_empty(), "{t:?}");
            }
            // A plural form refers to a value the template shows.
            for s in &slots {
                assert!(values.contains(&s.name()), "{t:?}: {s:?}");
            }
        }
    }

    #[test]
    fn plural_forms_follow_the_value() {
        let one = render(
            Template::PartsNoUnits,
            vec![Value::new("files", "1", count(CountOf::Files))],
        )
        .unwrap();
        assert_eq!(one.text, "1 file, with no package manifest.");
        let two = render(
            Template::PartsNoUnits,
            vec![Value::new("files", "2", count(CountOf::Files))],
        )
        .unwrap();
        assert_eq!(two.text, "2 files, with no package manifest.");
    }

    #[test]
    fn render_fills_values_in_place() {
        let s = render(
            Template::PartsUnits,
            vec![
                Value::new("files", "12", count(CountOf::Files)),
                Value::new("units", "3", count(CountOf::Units)),
                Value::new("unit_word", "crates", Source::ManifestKinds { scope: None }),
            ],
        )
        .unwrap();
        assert_eq!(s.text, "12 files in 3 crates.");
    }

    #[test]
    fn a_placeholder_without_a_value_is_refused() {
        let e = render(
            Template::PartsUnits,
            vec![
                Value::new("files", "12", count(CountOf::Files)),
                Value::new("units", "3", count(CountOf::Units)),
            ],
        )
        .unwrap_err();
        assert_eq!(
            e,
            RenderError::NoValue(Template::PartsUnits, "unit_word".into())
        );
    }

    #[test]
    fn an_unused_or_repeated_value_is_refused() {
        let e = render(
            Template::NoCycles,
            vec![Value::new("files", "1", count(CountOf::Files))],
        )
        .unwrap_err();
        assert_eq!(e, RenderError::Unused(Template::NoCycles, "files"));
        let e = render(
            Template::PartsNoUnits,
            vec![
                Value::new("files", "1", count(CountOf::Files)),
                Value::new("files", "2", count(CountOf::Files)),
            ],
        )
        .unwrap_err();
        assert_eq!(e, RenderError::Duplicate(Template::PartsNoUnits, "files"));
    }
}
