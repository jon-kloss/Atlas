//! The parse cache contract (SDD 18.2): a key, a binary encoding of
//! [`FileParse`] and the [`ParseCache`] trait with an in-memory
//! implementation. The store-backed implementation lives in `atlas-index`.
//!
//! Symbols carry no node ids (ids are given after a lookup), so the same
//! content at two paths shares one entry.
//!
//! Encoding: little-endian; byte 0 is [`FORMAT`]; lengths are `u32`;
//! strings are a length and UTF-8 bytes; the last 8 bytes are an XXH3-64 of
//! everything before them. [`FileParse::decode`] returns `None` for any
//! inconsistency (wrong format, short, long, checksum, bad enum value,
//! parent or scope out of range), which callers treat as a miss.
//!
//! References follow the symbols: the imports, the references, then the
//! count of macro invocations. Enums are written by their pinned value
//! ([`ImportForm::value`], [`RefKind::value`]); a missing scope or alias is
//! [`NO_PARENT`] or a 0 flag.

use std::collections::HashMap;
use std::sync::Mutex;

use atlas_core::{
    FileRefs, Import, ImportForm, ImportedName, Lang, RefKind, Reference, SymbolKind,
};
use twox_hash::XxHash3_64;

use crate::{FileParse, LineCounts, ParseOutput, ParseProblem, Span, Symbol};

/// Version of the byte layout below. Part of nothing else: a change here
/// makes old payloads decode to `None`.
pub const FORMAT: u8 = 3;

const NO_PARENT: u32 = u32::MAX;
const TRAILER: usize = 8;
/// Smallest encoded symbol: two empty strings and every fixed field.
const MIN_SYMBOL: usize = 4 + 4 + 1 + 4 + 4 * 2 + 8 + 8 + 8 + 1 + 1 + 2;
/// Smallest encoded import: module, form, level, name count, scope, line.
const MIN_IMPORT: usize = 4 + 1 + 1 + 4 + 4 + 4;
/// Smallest encoded imported name: the name and the alias flag.
const MIN_NAME: usize = 4 + 1;
/// Smallest encoded reference: kind, name, qualifier, scope, line, column.
const MIN_REF: usize = 1 + 4 + 4 + 4 + 4 + 4;

/// What a cached parse is looked up by: the BLAKE3 of the file's bytes, the
/// language (the same bytes parse differently as `.ts` and `.tsx`) and the
/// fingerprint of everything else that shapes the result
/// ([`crate::Queries::fingerprint`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CacheKey {
    pub content_hash: [u8; 32],
    pub lang: Lang,
    pub fingerprint: u64,
}

/// A store of parse results. `get` returns `None` for a miss and for an
/// entry with another fingerprint. Callers must not `put` a timed-out parse
/// (see [`FileParse::cacheable`]).
pub trait ParseCache: Sync {
    fn get(&self, key: &CacheKey) -> Option<FileParse>;
    fn put(&self, key: &CacheKey, value: &FileParse);
}

/// Fingerprint and encoded payload.
type Entry = (u64, Vec<u8>);

/// A cache in memory, keyed like the store: one entry per (hash, language),
/// replaced when the fingerprint differs.
#[derive(Default)]
pub struct MemoryCache {
    map: Mutex<HashMap<([u8; 32], Lang), Entry>>,
}

impl MemoryCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.map.lock().map_or(0, |m| m.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl ParseCache for MemoryCache {
    fn get(&self, key: &CacheKey) -> Option<FileParse> {
        let map = self.map.lock().ok()?;
        let (fp, bytes) = map.get(&(key.content_hash, key.lang))?;
        if *fp != key.fingerprint {
            return None;
        }
        FileParse::decode(bytes)
    }

    fn put(&self, key: &CacheKey, value: &FileParse) {
        if !value.cacheable() {
            return;
        }
        let mut bytes = Vec::new();
        value.encode(&mut bytes);
        if let Ok(mut map) = self.map.lock() {
            map.insert((key.content_hash, key.lang), (key.fingerprint, bytes));
        }
    }
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

fn put_pair(out: &mut Vec<u8>, p: (u32, u32)) {
    put_u32(out, p.0);
    put_u32(out, p.1);
}

impl FileParse {
    /// A timed-out parse is a transient failure and must not be cached.
    pub fn cacheable(&self) -> bool {
        !self.outcome.timed_out && self.problem != Some(ParseProblem::TimedOut)
    }

    /// Append the encoding of `self` to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        let start = out.len();
        out.push(FORMAT);
        let o = &self.outcome;
        put_u32(out, o.symbols);
        out.push(
            u8::from(o.error_nodes)
                | u8::from(o.timed_out) << 1
                | u8::from(o.parsed) << 2
                | u8::from(o.too_deep) << 3,
        );
        out.extend_from_slice(&o.bytes.to_le_bytes());
        out.push(u8::from(self.has_test_marker));
        for n in [
            self.lines.total,
            self.lines.blank,
            self.lines.comment,
            self.lines.code,
        ] {
            put_u32(out, n);
        }
        match self.problem {
            None => out.push(0),
            Some(ParseProblem::SyntaxErrors { count, first_line }) => {
                out.push(1);
                put_u32(out, count);
                put_u32(out, first_line);
            }
            Some(ParseProblem::TimedOut) => out.push(2),
            Some(ParseProblem::TooDeep) => out.push(3),
            Some(ParseProblem::Unreadable) => out.push(4),
            Some(ParseProblem::TooLarge { bytes }) => {
                out.push(5);
                out.extend_from_slice(&bytes.to_le_bytes());
            }
            Some(ParseProblem::NoGrammar) => out.push(6),
        }
        put_u32(out, self.symbols.len() as u32);
        for s in &self.symbols {
            put_str(out, &s.name);
            put_str(out, &s.qualified);
            out.push(s.kind.value());
            put_u32(out, s.parent.unwrap_or(NO_PARENT));
            put_u32(out, s.start_line);
            put_u32(out, s.end_line);
            put_pair(out, s.bytes);
            put_pair(out, s.sig);
            put_pair(out, s.sig_lines);
            match &s.doc {
                None => out.push(0),
                Some(d) => {
                    out.push(1);
                    put_pair(out, d.bytes);
                    put_pair(out, d.lines);
                }
            }
            out.push(u8::from(s.exported) | u8::from(s.test) << 1);
            out.extend_from_slice(&s.ordinal.to_le_bytes());
        }
        put_u32(out, self.refs.imports.len() as u32);
        for i in &self.refs.imports {
            put_str(out, &i.module);
            out.push(i.form.value());
            out.push(i.level);
            put_u32(out, i.names.len() as u32);
            for n in &i.names {
                put_str(out, &n.name);
                match &n.alias {
                    None => out.push(0),
                    Some(a) => {
                        out.push(1);
                        put_str(out, a);
                    }
                }
            }
            put_u32(out, i.scope.unwrap_or(NO_PARENT));
            put_u32(out, i.line);
        }
        put_u32(out, self.refs.refs.len() as u32);
        for r in &self.refs.refs {
            out.push(r.kind.value());
            put_str(out, &r.name);
            put_str(out, &r.qualifier);
            put_u32(out, r.scope.unwrap_or(NO_PARENT));
            put_u32(out, r.line);
            put_u32(out, r.col);
        }
        put_u32(out, self.macro_invocations);
        let sum = XxHash3_64::oneshot(&out[start..]);
        out.extend_from_slice(&sum.to_le_bytes());
    }

    /// Decode what [`FileParse::encode`] wrote; `None` on any inconsistency.
    pub fn decode(bytes: &[u8]) -> Option<FileParse> {
        let body_len = bytes.len().checked_sub(TRAILER)?;
        let (body, trailer) = bytes.split_at(body_len);
        if XxHash3_64::oneshot(body).to_le_bytes() != trailer {
            return None;
        }
        let mut r = Reader(body);
        if r.u8()? != FORMAT {
            return None;
        }
        let symbols_found = r.u32()?;
        let flags = r.u8()?;
        if flags > 0b1111 {
            return None;
        }
        let outcome = ParseOutput {
            symbols: symbols_found,
            error_nodes: flags & 1 != 0,
            timed_out: flags & 2 != 0,
            parsed: flags & 4 != 0,
            too_deep: flags & 8 != 0,
            bytes: r.u64()?,
        };
        let has_test_marker = r.flag()?;
        let lines = LineCounts {
            total: r.u32()?,
            blank: r.u32()?,
            comment: r.u32()?,
            code: r.u32()?,
        };
        let problem = match r.u8()? {
            0 => None,
            1 => Some(ParseProblem::SyntaxErrors {
                count: r.u32()?,
                first_line: r.u32()?,
            }),
            2 => Some(ParseProblem::TimedOut),
            3 => Some(ParseProblem::TooDeep),
            4 => Some(ParseProblem::Unreadable),
            5 => Some(ParseProblem::TooLarge { bytes: r.u64()? }),
            6 => Some(ParseProblem::NoGrammar),
            _ => return None,
        };
        let count = r.u32()? as usize;
        if count > r.0.len() / MIN_SYMBOL {
            return None;
        }
        let mut symbols = Vec::with_capacity(count);
        for _ in 0..count {
            let name = r.string()?;
            let qualified = r.string()?;
            let kind = SymbolKind::from_value(r.u8()?)?;
            let parent = match r.u32()? {
                NO_PARENT => None,
                p if (p as usize) < count => Some(p),
                _ => return None,
            };
            let (start_line, end_line) = (r.u32()?, r.u32()?);
            let (bytes, sig, sig_lines) = (r.pair()?, r.pair()?, r.pair()?);
            let doc = if r.flag()? {
                Some(Span {
                    bytes: r.pair()?,
                    lines: r.pair()?,
                })
            } else {
                None
            };
            let bits = r.u8()?;
            if bits > 0b11 {
                return None;
            }
            symbols.push(Symbol {
                name,
                qualified,
                kind,
                parent,
                start_line,
                end_line,
                bytes,
                sig,
                sig_lines,
                doc,
                exported: bits & 1 != 0,
                test: bits & 2 != 0,
                ordinal: r.u16()?,
            });
        }
        let scope = |r: &mut Reader<'_>| match r.u32()? {
            NO_PARENT => Some(None),
            s if (s as usize) < count => Some(Some(s)),
            _ => None,
        };
        let n = r.u32()? as usize;
        if n > r.0.len() / MIN_IMPORT {
            return None;
        }
        let mut imports = Vec::with_capacity(n);
        for _ in 0..n {
            let module = r.string()?;
            let form = ImportForm::from_value(r.u8()?)?;
            let level = r.u8()?;
            let k = r.u32()? as usize;
            if k > r.0.len() / MIN_NAME {
                return None;
            }
            let mut names = Vec::with_capacity(k);
            for _ in 0..k {
                let name = r.string()?;
                let alias = if r.flag()? { Some(r.string()?) } else { None };
                names.push(ImportedName { name, alias });
            }
            imports.push(Import {
                module,
                form,
                level,
                names,
                scope: scope(&mut r)?,
                line: r.u32()?,
            });
        }
        let n = r.u32()? as usize;
        if n > r.0.len() / MIN_REF {
            return None;
        }
        let mut refs = Vec::with_capacity(n);
        for _ in 0..n {
            refs.push(Reference {
                kind: RefKind::from_value(r.u8()?)?,
                name: r.string()?,
                qualifier: r.string()?,
                scope: scope(&mut r)?,
                line: r.u32()?,
                col: r.u32()?,
            });
        }
        let macro_invocations = r.u32()?;
        if !r.0.is_empty() {
            return None;
        }
        Some(FileParse {
            symbols,
            outcome,
            has_test_marker,
            lines,
            problem,
            refs: FileRefs { imports, refs },
            macro_invocations,
        })
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Some(head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn flag(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn pair(&mut self) -> Option<(u32, u32)> {
        Some((self.u32()?, self.u32()?))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}
