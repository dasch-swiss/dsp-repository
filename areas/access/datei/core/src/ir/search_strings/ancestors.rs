//! Interned ancestor sets.
//!
//! An atom is an element name or a qualifier atom (`element@attr=value`);
//! a set is a sorted, duplicate-free list of atom ids. Both are numbered
//! densely in first-seen order. The caller owns the interner, so ids stay
//! stable across every view it is passed to.

use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct AncestorSets {
    atom_ids: HashMap<String, u32>,
    atoms: Vec<String>,
    set_ids: HashMap<Vec<u32>, u32>,
    sets: Vec<Vec<u32>>,
}

impl AncestorSets {
    /// Every atom, indexed by its id.
    pub fn atoms(&self) -> &[String] {
        &self.atoms
    }

    /// Every set as sorted atom ids, indexed by its id.
    pub fn sets(&self) -> &[Vec<u32>] {
        &self.sets
    }

    pub fn atom(&mut self, atom: &str) -> u32 {
        if let Some(&id) = self.atom_ids.get(atom) {
            return id;
        }
        let id = self.atoms.len() as u32;
        self.atoms.push(atom.to_string());
        self.atom_ids.insert(atom.to_string(), id);
        id
    }

    pub fn find_atom(&self, atom: &str) -> Option<u32> {
        self.atom_ids.get(atom).copied()
    }

    /// The id of the set holding `ids`; order and repeats do not matter.
    pub fn intern_ids(&mut self, mut ids: Vec<u32>) -> u32 {
        ids.sort_unstable();
        ids.dedup();
        if let Some(&id) = self.set_ids.get(&ids) {
            return id;
        }
        let id = self.sets.len() as u32;
        self.sets.push(ids.clone());
        self.set_ids.insert(ids, id);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intern(s: &mut AncestorSets, atoms: &[&str]) -> u32 {
        let ids = atoms.iter().map(|a| s.atom(a)).collect();
        s.intern_ids(ids)
    }

    #[test]
    fn sets_ignore_order_and_repeats() {
        let mut s = AncestorSets::default();
        let a = intern(&mut s, &["body", "p", "hi@rend=sup"]);
        let b = intern(&mut s, &["p", "hi@rend=sup", "body", "p"]);
        let c = intern(&mut s, &["body"]);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(s.atoms(), ["body", "p", "hi@rend=sup"]);
        assert_eq!(s.sets(), [vec![0, 1, 2], vec![0]]);
    }
}
