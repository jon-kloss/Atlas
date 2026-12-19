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
//! Each symbol ends with its complexity (a varint) and the symbols are
//! followed by the file's (a varint: 0 for none, else the value plus one).
//!
//! Error facts follow as a count and varint records, then references,
//! packed because they outnumber symbols
//! many times: every integer is an unsigned LEB128 varint; the strings
//! (modules, names, aliases, qualifiers) are written once each in a per-file
//! table and referred to by index; lines are zigzag deltas from the record
//! before. Then the imports, the references, the type bindings, the inline
//! modules (name, line as a delta, end line as lines after the start), the
//! mentions (string indexes) and the count of macro invocations. Enums are
//! written by their pinned value ([`ImportForm::value`],
//! [`RefKind::value`]); a missing scope or alias is
//! 0, anything else is its value plus one.

use std::collections::HashMap;
use std::sync::Mutex;

use atlas_core::failure::{ErrorFact, ErrorKind};
use atlas_core::{
    BindingKind, FileRefs, Import, ImportForm, ImportedName, Lang, ModuleSpan, RefKind, Reference,
    SymbolKind, TypeBinding,
};
use twox_hash::XxHash3_64;

use crate::{FileParse, LineCounts, ParseOutput, ParseProblem, Span, Symbol};

/// Version of the byte layout below. Part of nothing else: a change here
/// makes old payloads decode to `None`.
pub const FORMAT: u8 = 8;

const NO_PARENT: u32 = u32::MAX;
const TRAILER: usize = 8;
/// Smallest encoded symbol: two empty strings and every fixed field.
const MIN_SYMBOL: usize = 4 + 4 + 1 + 4 + 4 * 2 + 8 + 8 + 8 + 1 + 1 + 2 + 1;
/// Smallest encoded import: module, form, level, name count, scope, line.
const MIN_IMPORT: usize = 6;
/// Smallest encoded imported name: the name and the alias.
const MIN_NAME: usize = 2;
/// Smallest encoded reference: kind, name, qualifier, scope, line, column.
const MIN_REF: usize = 6;
/// Smallest encoded type binding: kind, name, type, type path, scope, line.
const MIN_BINDING: usize = 6;
/// Smallest encoded inline module: a string index and two lines.
const MIN_MODULE: usize = 3;
/// Smallest encoded mention: a string index.
const MIN_MENTION: usize = 1;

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
            put_var(out, u64::from(s.complexity));
        }
        // The file's complexity: 0 for none, else the value plus one.
        put_var(out, self.complexity.map_or(0, |c| u64::from(c) + 1));
        put_var(out, self.error_facts.len() as u64);
        for f in &self.error_facts {
            out.push(f.kind.value());
            for v in [f.symbol, f.function, f.handler] {
                put_var(out, opt_plus_one(v));
            }
            for n in [f.site, f.line, f.evidence.0, f.evidence.1] {
                put_var(out, n.into());
            }
        }
        encode_refs(&self.refs, self.macro_invocations, out);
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
                complexity: u32::try_from(r.var()?).ok()?,
            });
        }
        let complexity = match r.var()? {
            0 => None,
            c => Some(u32::try_from(c - 1).ok()?),
        };
        let n = r.len(8)?;
        let mut error_facts = Vec::with_capacity(n);
        for _ in 0..n {
            let kind = ErrorKind::from_value(r.u8()?)?;
            let symbol = r.optional_index(count as u64)?;
            let function = r.optional_index(outcome.bytes)?;
            let handler = r.optional_index(outcome.bytes)?;
            let site = u32::try_from(r.var()?).ok()?;
            let line = u32::try_from(r.var()?).ok()?;
            let evidence = (u32::try_from(r.var()?).ok()?, u32::try_from(r.var()?).ok()?);
            if u64::from(site) >= outcome.bytes
                || line == 0
                || evidence.0 >= evidence.1
                || u64::from(evidence.1) > outcome.bytes
            {
                return None;
            }
            error_facts.push(ErrorFact {
                symbol,
                function,
                handler,
                kind,
                site,
                line,
                evidence,
            });
        }
        let (refs, macro_invocations) = decode_refs(&mut r, count)?;
        if !r.0.is_empty() {
            return None;
        }
        Some(FileParse {
            symbols,
            outcome,
            has_test_marker,
            lines,
            problem,
            error_facts,
            refs,
            macro_invocations,
            complexity,
            text: crate::FileText::default(),
        })
    }
}

fn put_var(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn zigzag(d: i64) -> u64 {
    ((d << 1) ^ (d >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

/// The per-file string table of the references section.
#[derive(Default)]
struct Strings<'a> {
    list: Vec<&'a str>,
    index: HashMap<&'a str, u32>,
}

impl<'a> Strings<'a> {
    fn add(&mut self, s: &'a str) {
        if !self.index.contains_key(s) {
            self.index.insert(s, self.list.len() as u32);
            self.list.push(s);
        }
    }
    fn of(&self, s: &str) -> u64 {
        u64::from(self.index[s])
    }
}

fn opt_plus_one(v: Option<u32>) -> u64 {
    v.map_or(0, |v| u64::from(v) + 1)
}

fn encode_refs(refs: &FileRefs, macro_invocations: u32, out: &mut Vec<u8>) {
    let mut t = Strings::default();
    for i in &refs.imports {
        t.add(&i.module);
        for n in &i.names {
            t.add(&n.name);
            if let Some(a) = &n.alias {
                t.add(a);
            }
        }
    }
    for r in &refs.refs {
        t.add(&r.name);
        t.add(&r.qualifier);
    }
    for b in &refs.bindings {
        t.add(&b.name);
        t.add(&b.type_name);
        t.add(&b.type_qualifier);
    }
    for m in &refs.modules {
        t.add(&m.name);
    }
    for m in &refs.mentions {
        t.add(m);
    }
    put_var(out, t.list.len() as u64);
    for s in &t.list {
        put_var(out, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }
    put_var(out, refs.imports.len() as u64);
    let mut line = 0i64;
    for i in &refs.imports {
        put_var(out, t.of(&i.module));
        out.push(i.form.value());
        out.push(i.level);
        put_var(out, i.names.len() as u64);
        for n in &i.names {
            put_var(out, t.of(&n.name));
            put_var(out, n.alias.as_deref().map_or(0, |a| t.of(a) + 1));
        }
        put_var(out, opt_plus_one(i.scope));
        put_var(out, zigzag(i64::from(i.line) - line));
        line = i64::from(i.line);
    }
    put_var(out, refs.refs.len() as u64);
    let mut line = 0i64;
    for r in &refs.refs {
        out.push(r.kind.value());
        put_var(out, t.of(&r.name));
        put_var(out, t.of(&r.qualifier));
        put_var(out, opt_plus_one(r.scope));
        put_var(out, zigzag(i64::from(r.line) - line));
        line = i64::from(r.line);
        put_var(out, u64::from(r.col));
    }
    put_var(out, refs.bindings.len() as u64);
    let mut line = 0i64;
    for b in &refs.bindings {
        out.push(b.kind.value());
        put_var(out, t.of(&b.name));
        put_var(out, t.of(&b.type_name));
        put_var(out, t.of(&b.type_qualifier));
        put_var(out, opt_plus_one(b.scope));
        put_var(out, zigzag(i64::from(b.line) - line));
        line = i64::from(b.line);
    }
    put_var(out, refs.modules.len() as u64);
    let mut line = 0i64;
    for m in &refs.modules {
        put_var(out, t.of(&m.name));
        put_var(out, zigzag(i64::from(m.line) - line));
        put_var(out, u64::from(m.end_line.saturating_sub(m.line)));
        line = i64::from(m.line);
    }
    put_var(out, refs.mentions.len() as u64);
    for m in &refs.mentions {
        put_var(out, t.of(m));
    }
    put_var(out, u64::from(macro_invocations));
}

/// Decode what [`encode_refs`] wrote; scopes must be below `symbols`.
fn decode_refs(r: &mut Reader<'_>, symbols: usize) -> Option<(FileRefs, u32)> {
    let n = r.len(1)?;
    let mut table = Vec::with_capacity(n);
    for _ in 0..n {
        let k = r.var_usize()?;
        table.push(std::str::from_utf8(r.take(k)?).ok()?.to_owned());
    }
    let string = |r: &mut Reader<'_>| table.get(r.var_usize()?).cloned();
    let scope = |r: &mut Reader<'_>| match r.var_usize()? {
        0 => Some(None),
        s if s <= symbols => Some(Some(u32::try_from(s - 1).ok()?)),
        _ => None,
    };
    let next_line = |r: &mut Reader<'_>, line: &mut i64| {
        *line = line.checked_add(unzigzag(r.var()?))?;
        u32::try_from(*line).ok()
    };
    let n = r.len(MIN_IMPORT)?;
    let mut imports = Vec::with_capacity(n);
    let mut line = 0i64;
    for _ in 0..n {
        let module = string(r)?;
        let form = ImportForm::from_value(r.u8()?)?;
        let level = r.u8()?;
        let k = r.len(MIN_NAME)?;
        let mut names = Vec::with_capacity(k);
        for _ in 0..k {
            let name = string(r)?;
            let alias = match r.var_usize()? {
                0 => None,
                a => Some(table.get(a - 1)?.clone()),
            };
            names.push(ImportedName { name, alias });
        }
        imports.push(Import {
            module,
            form,
            level,
            names,
            scope: scope(r)?,
            line: next_line(r, &mut line)?,
        });
    }
    let n = r.len(MIN_REF)?;
    let mut refs = Vec::with_capacity(n);
    let mut line = 0i64;
    for _ in 0..n {
        refs.push(Reference {
            kind: RefKind::from_value(r.u8()?)?,
            name: string(r)?,
            qualifier: string(r)?,
            scope: scope(r)?,
            line: next_line(r, &mut line)?,
            col: u32::try_from(r.var()?).ok()?,
        });
    }
    let n = r.len(MIN_BINDING)?;
    let mut bindings = Vec::with_capacity(n);
    let mut line = 0i64;
    for _ in 0..n {
        bindings.push(TypeBinding {
            kind: BindingKind::from_value(r.u8()?)?,
            name: string(r)?,
            type_name: string(r)?,
            type_qualifier: string(r)?,
            scope: scope(r)?,
            line: next_line(r, &mut line)?,
        });
    }
    let n = r.len(MIN_MODULE)?;
    let mut modules = Vec::with_capacity(n);
    let mut line = 0i64;
    for _ in 0..n {
        let name = string(r)?;
        let start = next_line(r, &mut line)?;
        let end_line = start.checked_add(u32::try_from(r.var()?).ok()?)?;
        modules.push(ModuleSpan {
            name,
            line: start,
            end_line,
        });
    }
    let n = r.len(MIN_MENTION)?;
    let mut mentions = Vec::with_capacity(n);
    for _ in 0..n {
        mentions.push(string(r)?);
    }
    let macros = u32::try_from(r.var()?).ok()?;
    Some((
        FileRefs {
            imports,
            refs,
            bindings,
            modules,
            mentions,
        },
        macros,
    ))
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
    /// An unsigned LEB128 varint of at most 10 bytes; `None` past 64 bits.
    fn var(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            let part = u64::from(b & 0x7f);
            if i == 9 && part > 1 {
                return None;
            }
            v |= part << (7 * i);
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    fn var_usize(&mut self) -> Option<usize> {
        usize::try_from(self.var()?).ok()
    }
    fn optional_index(&mut self, limit: u64) -> Option<Option<u32>> {
        match self.var()? {
            0 => Some(None),
            i if i <= limit => Some(Some(u32::try_from(i - 1).ok()?)),
            _ => None,
        }
    }
    /// A count of items of at least `min` bytes each, checked against what
    /// is left.
    fn len(&mut self, min: usize) -> Option<usize> {
        let n = self.var_usize()?;
        (n <= self.0.len() / min.max(1)).then_some(n)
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
