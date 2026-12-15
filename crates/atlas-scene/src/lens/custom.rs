//! The values of the Custom lens (SDD 9, story #561): one colour value and
//! one height value for each of a set of repository paths, supplied by the
//! user from a file. The file is parsed by the desktop app
//! (`atlas_app::repo::custom_lens`); this module only holds the result and
//! answers for a path, so it builds for WebAssembly too.

use std::collections::HashMap;

/// The values of one path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CustomRow {
    /// Colours the file.
    pub value: f32,
    /// Raises the file: the file's `height` column, or the value (never
    /// below 0) when the file has none.
    pub height: f32,
}

/// The Custom lens's values, by repository-relative path (`/` separators,
/// as the graph stores them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomValues {
    rows: HashMap<Box<[u8]>, CustomRow>,
}

impl CustomValues {
    /// Adds a path's values. Returns false (and keeps the first) when the
    /// path is already there.
    pub fn insert(&mut self, path: &str, value: f32, height: Option<f32>) -> bool {
        let row = CustomRow {
            value,
            height: height.unwrap_or_else(|| value.max(0.0)),
        };
        match self.rows.entry(path.as_bytes().into()) {
            std::collections::hash_map::Entry::Occupied(_) => false,
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(row);
                true
            }
        }
    }

    /// The values of the file at `path` (bytes of the graph's path).
    #[must_use]
    pub fn get(&self, path: &[u8]) -> Option<CustomRow> {
        self.rows.get(path).copied()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Every path, in no particular order.
    pub fn paths(&self) -> impl Iterator<Item = &[u8]> {
        self.rows.keys().map(|k| &**k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_defaults_to_the_value() {
        let mut c = CustomValues::default();
        assert!(c.insert("a.rs", 4.0, None));
        assert!(c.insert("b.rs", -3.0, None));
        assert!(c.insert("c.rs", 2.0, Some(9.0)));
        assert!(!c.insert("a.rs", 7.0, None), "a repeated path is refused");
        assert_eq!(c.get(b"a.rs").unwrap().value, 4.0);
        assert_eq!(c.get(b"b.rs").unwrap().height, 0.0);
        assert_eq!(c.get(b"c.rs").unwrap().height, 9.0);
        assert_eq!(c.get(b"zzz"), None);
        assert_eq!(c.len(), 3);
    }
}
