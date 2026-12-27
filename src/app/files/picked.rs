//! Which items are selected. One bit for each, so that all of a hundred thousand cost nothing.

use crate::sys::folder::{DIR, Folder};
use std::collections::HashSet;

#[derive(Clone, Default)]
pub struct Picked {
    bits: Vec<u64>,
    n: usize,
    /// How large the files among them are together.
    pub bytes: u64,
}

impl Picked {
    pub fn len(&self) -> usize {
        self.n
    }

    pub fn has(&self, i: u32) -> bool {
        self.bits.get(i as usize / 64).is_some_and(|b| b >> (i % 64) & 1 == 1)
    }

    pub fn set(&mut self, f: &Folder, i: u32, on: bool) {
        let Some(item) = f.items.get(i as usize).filter(|_| self.has(i) != on) else { return };
        if self.bits.len() * 64 < f.items.len() {
            self.bits.resize(f.items.len().div_ceil(64), 0);
        }
        self.bits[i as usize / 64] ^= 1 << (i % 64);
        let bytes = if item.is(DIR) { 0 } else { item.size };
        if on {
            self.n += 1;
            self.bytes += bytes;
        } else {
            self.n -= 1;
            self.bytes -= bytes;
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.bits.iter().enumerate().flat_map(|(w, bits)| {
            let mut bits = *bits;
            std::iter::from_fn(move || {
                let i = (bits != 0).then(|| bits.trailing_zeros())?;
                bits &= bits - 1;
                Some(w as u32 * 64 + i)
            })
        })
    }

    /// Only those of these items.
    pub fn among(&self, f: &Folder, items: &[u32]) -> Self {
        let mut out = Self::default();
        if self.n > 0 {
            items.iter().filter(|i| self.has(**i)).for_each(|i| out.set(f, *i, true));
        }
        out
    }

    /// The same names in the folder as it is now.
    pub fn moved(&self, old: &Folder, new: &Folder) -> Self {
        let mut out = Self::default();
        if self.n > 0 {
            let names: HashSet<_> = self.iter().map(|i| old.whose(i as usize)).collect();
            (0..new.items.len()).filter(|i| names.contains(&new.whose(*i))).for_each(|i| out.set(new, i as u32, true));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{Folder, Picked};
    use std::ffi::OsStr;

    fn folder(names: &[&str]) -> Folder {
        let mut f = Folder::new("x".into());
        names.iter().for_each(|n| f.push(OsStr::new(""), OsStr::new(n), 0, 10, 0));
        f
    }

    #[test]
    fn a_selection_follows_its_files() {
        let names: Vec<String> = (0..200).map(|i| i.to_string()).collect();
        let f = folder(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let mut p = Picked::default();
        [0, 63, 64, 199, 199, 500].into_iter().for_each(|i| p.set(&f, i, true));
        assert_eq!((p.len(), p.bytes, p.iter().collect::<Vec<_>>()), (4, 40, vec![0, 63, 64, 199]));
        p.set(&f, 63, false);
        assert!(!p.has(63) && p.has(64) && !p.has(9999));
        let seen = p.among(&f, &[199, 3, 0]);
        assert_eq!((seen.len(), seen.bytes, seen.has(64)), (2, 20, false));
        let moved = p.moved(&f, &folder(&["new", "64", "199"]));
        assert_eq!(moved.iter().collect::<Vec<_>>(), [1, 2]);
    }
}
