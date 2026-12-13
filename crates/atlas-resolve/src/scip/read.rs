//! Reading a SCIP index file into a compact form.
//!
//! The file is one protobuf `Index` message: metadata, then the documents,
//! then external symbols. It is decoded document by document so the peak is
//! one decoded document plus the compact form, not the whole message
//! (indexes of large repositories are hundreds of megabytes).

use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::path::Path;

use protobuf::CodedInputStream;
use scip::types::{Document, Metadata};

/// The largest index file read unless the caller raises it (2 GiB).
pub const DEFAULT_MAX_BYTES: u64 = 2 << 30;

/// Number of an interned global symbol in [`ScipIndex::symbols`].
pub type SymId = u32;

/// Why an index could not be read.
#[derive(Debug)]
pub enum ReadError {
    Io(std::io::Error),
    /// The file is larger than the limit.
    TooLarge {
        size: u64,
        limit: u64,
    },
    /// Not a SCIP index, or cut short.
    Decode(String),
    /// A document has an occurrence whose range is not 3 or 4 numbers.
    BadRange {
        path: String,
    },
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Io(e) => write!(f, "cannot read the SCIP index: {e}"),
            ReadError::TooLarge { size, limit } => write!(
                f,
                "the SCIP index is {size} bytes, over the limit of {limit} bytes"
            ),
            ReadError::Decode(e) => write!(
                f,
                "the file is not a readable SCIP index (truncated or another format): {e}"
            ),
            ReadError::BadRange { path } => {
                write!(f, "the SCIP index has a malformed range in {path}")
            }
        }
    }
}

impl std::error::Error for ReadError {}

/// The column unit of a document's ranges. Only used to order occurrences
/// on one line, never compared with Atlas byte columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Unspecified,
    Utf8,
    Utf16,
    Utf32,
}

/// The descriptor suffix of a symbol's last descriptor: what kind of thing
/// it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Suffix {
    /// A package, module, namespace or file (`/`).
    Namespace,
    /// A type: class, struct, trait, interface, enum (`#`).
    Type,
    /// A term: constant, field, variable (`.`).
    Term,
    /// A function or method (`().`).
    Method,
    TypeParameter,
    Parameter,
    Meta,
    Macro,
    /// Unspecified, or the symbol did not parse.
    Other,
}

impl Suffix {
    fn from_value(v: i32) -> Suffix {
        match v {
            1 => Suffix::Namespace,
            2 => Suffix::Type,
            3 => Suffix::Term,
            4 => Suffix::Method,
            5 => Suffix::TypeParameter,
            6 => Suffix::Parameter,
            7 => Suffix::Meta,
            9 => Suffix::Macro,
            _ => Suffix::Other,
        }
    }

    /// A stable lower-case name for reports.
    pub fn label(self) -> &'static str {
        match self {
            Suffix::Namespace => "namespace",
            Suffix::Type => "type",
            Suffix::Term => "term",
            Suffix::Method => "method",
            Suffix::TypeParameter => "type_parameter",
            Suffix::Parameter => "parameter",
            Suffix::Meta => "meta",
            Suffix::Macro => "macro",
            Suffix::Other => "other",
        }
    }
}

/// One global symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymInfo {
    /// The symbol string as the index has it.
    pub text: String,
    /// Name of the last descriptor (`area` in `... Shape#area().`).
    pub name: String,
    pub suffix: Suffix,
}

impl SymInfo {
    /// Parses a global symbol string. A string that does not parse keeps an
    /// empty name and [`Suffix::Other`]: it maps to nothing.
    pub fn parse(text: &str) -> SymInfo {
        let (name, suffix) = match scip::symbol::parse_symbol(text) {
            Ok(s) => match s.descriptors.last() {
                Some(d) => (d.name.clone(), Suffix::from_value(d.suffix.value())),
                None => (String::new(), Suffix::Other),
            },
            Err(_) => (String::new(), Suffix::Other),
        };
        SymInfo {
            text: text.to_string(),
            name,
            suffix,
        }
    }
}

/// One occurrence of a global symbol. Local symbols (`local N`) are dropped
/// on reading: they never leave their document, so they are never an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Occ {
    /// 1-based line of the start of the range.
    pub line: u32,
    /// 0-based start column in the document's [`Encoding`]; for ordering.
    pub col: u32,
    pub sym: SymId,
    /// The Definition role is set.
    pub definition: bool,
}

/// One document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doc {
    /// Path relative to the index root, as the index has it.
    pub path: String,
    pub language: String,
    pub encoding: Encoding,
    /// Occurrences of global symbols, ordered by line, column, symbol.
    pub occs: Vec<Occ>,
    /// Occurrences of local symbols, counted and dropped.
    pub locals: u64,
    /// BLAKE3 of the document's `text`, when the indexer stored it.
    pub text_hash: Option<[u8; 32]>,
}

/// Facts from the index metadata. The project root is kept for the caller
/// to check but is never written to a report (it is an absolute path).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexMeta {
    pub tool_name: String,
    pub tool_version: String,
    pub project_root: String,
}

/// A SCIP index in compact form: documents ordered by path, global symbols
/// interned.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScipIndex {
    pub meta: IndexMeta,
    pub docs: Vec<Doc>,
    pub symbols: Vec<SymInfo>,
    /// `(implementing, implemented)` pairs from the `is_implementation`
    /// relationships of global symbols, sorted and distinct. Empty when
    /// the indexer does not fill relationships.
    pub implementations: Vec<(SymId, SymId)>,
}

/// Builds a [`ScipIndex`] one decoded document at a time.
#[derive(Default)]
pub struct Builder {
    index: ScipIndex,
    ids: HashMap<String, SymId>,
}

impl Builder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn metadata(&mut self, m: &Metadata) {
        if let Some(t) = m.tool_info.as_ref() {
            self.index.meta.tool_name = t.name.clone();
            self.index.meta.tool_version = t.version.clone();
        }
        self.index.meta.project_root = m.project_root.clone();
    }

    fn intern(&mut self, s: &str) -> SymId {
        if let Some(&id) = self.ids.get(s) {
            return id;
        }
        let id = self.index.symbols.len() as SymId;
        self.index.symbols.push(SymInfo::parse(s));
        self.ids.insert(s.to_string(), id);
        id
    }

    /// Adds one document.
    pub fn document(&mut self, d: &Document) -> Result<(), ReadError> {
        let encoding = match d.position_encoding.value() {
            1 => Encoding::Utf8,
            2 => Encoding::Utf16,
            3 => Encoding::Utf32,
            _ => Encoding::Unspecified,
        };
        let mut occs = Vec::with_capacity(d.occurrences.len());
        let mut locals = 0;
        for o in &d.occurrences {
            if o.range.len() != 3 && o.range.len() != 4 {
                return Err(ReadError::BadRange {
                    path: d.relative_path.clone(),
                });
            }
            if o.range[0] < 0 || o.range[1] < 0 {
                return Err(ReadError::BadRange {
                    path: d.relative_path.clone(),
                });
            }
            if o.symbol.is_empty() {
                continue;
            }
            if scip::symbol::is_local_symbol(&o.symbol) {
                locals += 1;
                continue;
            }
            let sym = self.intern(&o.symbol);
            occs.push(Occ {
                line: o.range[0] as u32 + 1,
                col: o.range[1] as u32,
                sym,
                definition: o.symbol_roles & 1 != 0,
            });
        }
        occs.sort_unstable();
        for info in &d.symbols {
            if info.symbol.is_empty() || scip::symbol::is_local_symbol(&info.symbol) {
                continue;
            }
            for r in &info.relationships {
                if r.is_implementation
                    && !r.symbol.is_empty()
                    && !scip::symbol::is_local_symbol(&r.symbol)
                {
                    let a = self.intern(&info.symbol);
                    let b = self.intern(&r.symbol);
                    self.index.implementations.push((a, b));
                }
            }
        }
        let text_hash = (!d.text.is_empty()).then(|| *blake3::hash(d.text.as_bytes()).as_bytes());
        self.index.docs.push(Doc {
            path: d.relative_path.clone(),
            language: d.language.clone(),
            encoding,
            occs,
            locals,
            text_hash,
        });
        Ok(())
    }

    /// The finished index, documents ordered by path.
    pub fn finish(mut self) -> ScipIndex {
        self.index.docs.sort_by(|a, b| a.path.cmp(&b.path));
        self.index.implementations.sort_unstable();
        self.index.implementations.dedup();
        self.index
    }
}

impl ScipIndex {
    /// Reads an index file, refusing files over `max_bytes`.
    pub fn read(path: &Path, max_bytes: u64) -> Result<ScipIndex, ReadError> {
        let file = std::fs::File::open(path).map_err(ReadError::Io)?;
        let size = file.metadata().map_err(ReadError::Io)?.len();
        if size > max_bytes {
            return Err(ReadError::TooLarge {
                size,
                limit: max_bytes,
            });
        }
        Self::from_reader(&mut BufReader::with_capacity(1 << 20, file))
    }

    /// Reads an index from any reader.
    pub fn from_reader(r: &mut dyn Read) -> Result<ScipIndex, ReadError> {
        let dec = |e: protobuf::Error| ReadError::Decode(e.to_string());
        let mut is = CodedInputStream::new(r);
        let mut b = Builder::new();
        while let Some(tag) = is.read_raw_tag_or_eof().map_err(dec)? {
            let (field, wire) = (tag >> 3, tag & 7);
            match (field, wire) {
                (1, 2) => {
                    let m: Metadata = is.read_message().map_err(dec)?;
                    b.metadata(&m);
                }
                (2, 2) => {
                    let d: Document = is.read_message().map_err(dec)?;
                    b.document(&d)?;
                }
                _ => {
                    let w = protobuf::rt::WireType::new(wire)
                        .ok_or_else(|| ReadError::Decode(format!("bad wire type {wire}")))?;
                    is.skip_field(w).map_err(dec)?;
                }
            }
        }
        Ok(b.finish())
    }

    /// Builds an index from decoded documents (tests, tools).
    pub fn from_documents<'a>(
        meta: &Metadata,
        docs: impl IntoIterator<Item = &'a Document>,
    ) -> Result<ScipIndex, ReadError> {
        let mut b = Builder::new();
        b.metadata(meta);
        for d in docs {
            b.document(d)?;
        }
        Ok(b.finish())
    }

    /// The symbol behind an id.
    pub fn sym(&self, id: SymId) -> &SymInfo {
        &self.symbols[id as usize]
    }

    /// Total occurrences of global symbols.
    pub fn occurrences(&self) -> u64 {
        self.docs.iter().map(|d| d.occs.len() as u64).sum()
    }
}
