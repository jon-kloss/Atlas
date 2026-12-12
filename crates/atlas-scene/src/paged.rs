//! [`Paged`]: a vector in shared pages, so a copy that changes a few entries
//! copies only their pages. The arrays of the tiles above the anchor depth
//! use it: the root alone has one merged block per module, and an update
//! changes a handful of them.

use std::sync::Arc;

/// Entries per page.
const PAGE: usize = 4096;

/// A vector of `T` in pages of [`PAGE`] entries shared by `Arc`. Cloning is
/// cheap; [`Paged::set`] copies the one page it writes if it is shared.
#[derive(Clone, Debug)]
pub struct Paged<T> {
    pages: Vec<Arc<Vec<T>>>,
    len: usize,
}

impl<T> Default for Paged<T> {
    fn default() -> Self {
        Paged {
            pages: Vec::new(),
            len: 0,
        }
    }
}

impl<T: PartialEq> PartialEq for Paged<T> {
    fn eq(&self, o: &Paged<T>) -> bool {
        self.len == o.len
            && self
                .pages
                .iter()
                .zip(&o.pages)
                .all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

impl<T: Clone> Paged<T> {
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The entry at `i`, if any.
    #[must_use]
    pub fn get(&self, i: usize) -> Option<&T> {
        self.pages.get(i / PAGE).and_then(|p| p.get(i % PAGE))
    }

    /// Appends an entry.
    pub fn push(&mut self, v: T) {
        match self.pages.last_mut() {
            Some(p) if p.len() < PAGE => Arc::make_mut(p).push(v),
            _ => {
                let mut p = Vec::with_capacity(PAGE);
                p.push(v);
                self.pages.push(Arc::new(p));
            }
        }
        self.len += 1;
    }

    /// Overwrites entry `i`, copying its page first if another `Paged`
    /// shares it.
    ///
    /// # Panics
    /// If `i` is out of range.
    pub fn set(&mut self, i: usize, v: T) {
        Arc::make_mut(&mut self.pages[i / PAGE])[i % PAGE] = v;
    }

    /// Every entry, in order.
    pub fn iter(&self) -> impl Iterator<Item = &T> + '_ {
        self.pages.iter().flat_map(|p| p.iter())
    }

    /// Entries `range`, in order.
    pub fn range(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = &T> + '_ {
        let n = range.len();
        let start = range.start;
        self.pages
            .iter()
            .skip(start / PAGE)
            .flat_map(|p| p.iter())
            .skip(start % PAGE)
            .take(n)
    }

    /// A plain vector of every entry.
    #[must_use]
    pub fn to_vec(&self) -> Vec<T> {
        self.iter().cloned().collect()
    }

    /// Pages that are not shared with `other` (by index), or `None` when the
    /// two differ in length: then every page may differ.
    #[must_use]
    pub fn pages_unlike(&self, other: &Paged<T>) -> Option<Vec<std::ops::Range<usize>>> {
        if self.len != other.len {
            return None;
        }
        Some(
            self.pages
                .iter()
                .zip(&other.pages)
                .enumerate()
                .filter(|(_, (a, b))| !Arc::ptr_eq(a, b))
                .map(|(i, _)| i * PAGE..((i + 1) * PAGE).min(self.len))
                .collect(),
        )
    }
}

impl<T: Clone> std::ops::Index<usize> for Paged<T> {
    type Output = T;

    fn index(&self, i: usize) -> &T {
        &self.pages[i / PAGE][i % PAGE]
    }
}

impl<T: Clone> FromIterator<T> for Paged<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut p = Paged::default();
        for v in iter {
            p.push(v);
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_shares_all_but_the_pages_it_writes() {
        let a: Paged<u32> = (0..10_000).collect();
        assert_eq!(a.len(), 10_000);
        assert_eq!(a[9_999], 9_999);
        assert_eq!(
            a.range(4_090..4_100).copied().collect::<Vec<_>>(),
            (4_090..4_100).collect::<Vec<_>>()
        );
        let mut b = a.clone();
        b.set(5_000, 7);
        assert_eq!(b[5_000], 7);
        assert_eq!(a[5_000], 5_000);
        let unlike = b.pages_unlike(&a).unwrap();
        assert_eq!(unlike.len(), 1);
        assert_eq!(unlike[0], 4_096..8_192);
        assert_ne!(a, b);
        b.set(5_000, 5_000);
        assert_eq!(a, b);
        assert_eq!(a.to_vec().len(), 10_000);
        let c: Paged<u32> = (0..3).collect();
        assert_eq!(c.pages_unlike(&a), None);
        assert!(Paged::<u8>::default().is_empty());
    }
}
