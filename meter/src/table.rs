use std::{collections::HashMap, hash::Hash, ops::Index};

/// A map for tables of game data. A `HashMap` keeps up to half of its places free, which costs a
/// lot with large values. Here only the small index has free places. Nothing can be removed.
pub struct Table<K, V> {
    index: HashMap<K, u32>,
    rows: Vec<V>,
}
impl<K, V> Default for Table<K, V> {
    fn default() -> Self {
        Self {
            index: HashMap::new(),
            rows: Vec::new(),
        }
    }
}
impl<K: Eq + Hash, V> Table<K, V> {
    pub fn insert(&mut self, key: K, value: V) {
        let next = u32::try_from(self.rows.len()).expect("Game-data table limit");
        let row = *self.index.entry(key).or_insert(next);
        if row == next {
            self.rows.push(value);
        } else {
            self.rows[row as usize] = value;
        }
    }
    pub fn get(&self, key: &K) -> Option<&V> {
        self.index.get(key).map(|&row| &self.rows[row as usize])
    }
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.index.get(key).map(|&row| &mut self.rows[row as usize])
    }
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.rows.iter()
    }
    pub fn into_values(self) -> impl Iterator<Item = V> {
        self.rows.into_iter()
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// How many keys and how many values fit without growing.
    pub fn capacities(&self) -> (usize, usize) {
        (self.index.capacity(), self.rows.capacity())
    }
    pub fn reserve(&mut self, more: usize) {
        self.index.reserve(more);
        self.rows.reserve(more);
    }
    pub fn shrink_to_fit(&mut self) {
        self.index.shrink_to_fit();
        self.rows.shrink_to_fit();
    }
}
impl<K: Eq + Hash, V> Index<&K> for Table<K, V> {
    type Output = V;
    fn index(&self, key: &K) -> &V {
        self.get(key).expect("no entry found for key")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn works_like_a_hash_map() {
        let (mut table, mut map) = (Table::default(), HashMap::new());
        for step in 0..5000u32 {
            let key = step.wrapping_mul(2_654_435_761) % 1777;
            table.insert(key, step);
            map.insert(key, step);
            if let Some(value) = table.get_mut(&(step % 1777)) {
                *value += 1;
                *map.get_mut(&(step % 1777)).unwrap() += 1;
            }
            assert_eq!(table.len(), map.len());
        }
        table.shrink_to_fit();
        assert!((0..2000).all(|key| table.get(&key) == map.get(&key)));
        let (mut ours, mut theirs): (Vec<_>, Vec<_>) = (table.into_values().collect(), map.into_values().collect());
        ours.sort_unstable();
        theirs.sort_unstable();
        assert_eq!(ours, theirs);
    }
}
