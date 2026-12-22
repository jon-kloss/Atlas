//! File-local resource evidence for the adapt stage (SDD 5.4, 6.1).
//!
//! A caller supplies the owning unit's repository-relative path as the
//! namespace, never a connection string. Replace the whole file's sites on
//! edit, including when the result is empty. Group by Resource across files
//! so schema, migration and client sites share the same table.

mod script;
mod sql;

use atlas_core::{Confidence, EdgeKind, Lang, NodeId, NodeKind, RepoPath};
use tree_sitter::Point;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Table,
    Topic,
    Queue,
    Env,
    Config,
}

impl Kind {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::Topic => "topic",
            Self::Queue => "queue",
            Self::Env => "env",
            Self::Config => "config",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Resource {
    pub context: RepoPath,
    pub kind: Kind,
    pub name: String,
}

impl Resource {
    pub fn qualified_name(&self) -> String {
        format!("{}:{}", self.kind.prefix(), self.name)
    }

    /// Candidate for first assignment only. Reuse an existing allocation
    /// (including collision salts) when projecting subsequent observations.
    pub fn initial_id(&self) -> NodeId {
        NodeId::derive(&self.context, &self.qualified_name(), NodeKind::Resource)
    }
}

/// The file owns the evidence even when it is the receiving endpoint.
/// Lines are one-based, byte columns zero-based as in atlas-graph.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    pub file: NodeId,
    pub line: u32,
    pub column: u32,
    pub resource: Resource,
    pub kind: EdgeKind,
    pub confidence: Confidence,
}

impl Site {
    /// Project onto the allocated resource id. The caller may narrow the
    /// code endpoint to a containing symbol using the site coordinates.
    pub fn endpoints(&self, resource: NodeId) -> (NodeId, NodeId) {
        if self.kind == EdgeKind::Receives {
            (resource, self.file)
        } else {
            (self.file, resource)
        }
    }
}

/// Extract only from SQL and supported script sources. No dotenv or
/// configuration file contents are read to resolve a key's value.
pub fn extract(context: &RepoPath, file: NodeId, path: &RepoPath, source: &str) -> Vec<Site> {
    let Some(name) = path.file_name().and_then(|s| std::str::from_utf8(s).ok()) else {
        return Vec::new();
    };
    if name == ".env" || name.starts_with(".env.") {
        return Vec::new();
    }
    let mut out = Evidence {
        context,
        file,
        sites: Vec::new(),
    };
    if name.ends_with(".sql") {
        sql::scan(source, Point::default(), &mut out);
    } else {
        let lang = Lang::from_path(name.as_ref());
        if matches!(lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript) {
            script::scan(source, lang, &mut out);
        }
    }
    out.sites.sort_unstable();
    out.sites.dedup();
    out.sites
}

struct Evidence<'a> {
    context: &'a RepoPath,
    file: NodeId,
    sites: Vec<Site>,
}

impl Evidence<'_> {
    fn push(&mut self, kind: Kind, name: &str, effect: EdgeKind, position: Point) {
        // Admit entire literal names only. Never salvage a prefix of a URL,
        // assignment, template or other expression for display.
        let valid = match kind {
            Kind::Table | Kind::Config => name.split('.').all(identifier),
            Kind::Env => identifier(name),
            Kind::Queue | Kind::Topic => {
                !name.is_empty()
                    && name.bytes().all(|b| {
                        b.is_ascii_alphanumeric()
                            || matches!(b, b'_' | b'-' | b'.')
                            || (kind == Kind::Topic && b == b'/')
                    })
            }
        };
        if valid {
            self.sites.push(Site {
                file: self.file,
                line: position.row as u32 + 1,
                column: position.column as u32,
                resource: Resource {
                    context: self.context.clone(),
                    kind,
                    name: name.into(),
                },
                kind: effect,
                confidence: Confidence::Likely,
            });
        }
    }
}

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.as_bytes()[0].is_ascii_digit()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
