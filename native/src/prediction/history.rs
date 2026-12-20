use anyhow::{ensure, Result};
use std::collections::VecDeque;
pub struct History<T> {
    capacity: usize,
    values: VecDeque<T>,
}
impl<T> History<T> {
    pub fn new(capacity: usize) -> Result<Self> {
        ensure!(
            (1..=u32::MAX as usize).contains(&capacity),
            "Invalid history capacity"
        );
        Ok(Self {
            capacity,
            values: VecDeque::new(),
        })
    }
    pub fn push(&mut self, value: T) {
        if self.values.len() == self.capacity {
            self.values.pop_front();
        }
        self.values.push_back(value);
    }
    pub fn clear(&mut self) {
        self.values.clear();
    }
    pub(super) fn allow_more(&mut self, capacity: usize) {
        self.capacity = self.capacity.max(capacity);
    }
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.values.iter()
    }
}
