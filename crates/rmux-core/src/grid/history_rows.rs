//! Scrollback rows in small blocks, avoiding a pane-sized contiguous allocation.

use std::collections::VecDeque;
use std::ops::{Bound, Index, RangeBounds};

use super::GridLine;

const BLOCK_ROWS: usize = 256;

/// Only the first and last blocks may be partial. This keeps indexed screen
/// reads constant-time while normal scrolls never relocate all retained rows.
#[derive(Debug, Clone, Default)]
pub(super) struct HistoryRows {
    blocks: VecDeque<VecDeque<GridLine>>,
    len: usize,
}

impl PartialEq for HistoryRows {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

impl Eq for HistoryRows {}

impl HistoryRows {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn location(&self, index: usize) -> Option<(usize, usize)> {
        if index >= self.len {
            return None;
        }
        let first = self.blocks.front()?.len();
        Some(if index < first {
            (0, index)
        } else {
            let offset = index - first;
            (1 + offset / BLOCK_ROWS, offset % BLOCK_ROWS)
        })
    }

    pub(super) fn get(&self, index: usize) -> Option<&GridLine> {
        let (block, row) = self.location(index)?;
        self.blocks.get(block)?.get(row)
    }

    pub(super) fn back_mut(&mut self) -> Option<&mut GridLine> {
        self.blocks.back_mut()?.back_mut()
    }

    pub(super) fn push_back(&mut self, line: GridLine) {
        if self
            .blocks
            .back()
            .is_none_or(|block| block.len() == BLOCK_ROWS)
        {
            self.blocks.push_back(VecDeque::new());
        }
        self.blocks
            .back_mut()
            .expect("row block exists")
            .push_back(line);
        self.len += 1;
    }

    pub(super) fn pop_front(&mut self) -> Option<GridLine> {
        let block = self.blocks.front_mut()?;
        let line = block.pop_front()?;
        if block.is_empty() {
            self.blocks.pop_front();
        }
        self.len -= 1;
        Some(line)
    }

    pub(super) fn pop_back(&mut self) -> Option<GridLine> {
        let block = self.blocks.back_mut()?;
        let line = block.pop_back()?;
        if block.is_empty() {
            self.blocks.pop_back();
        }
        self.len -= 1;
        Some(line)
    }

    pub(super) fn remove(&mut self, index: usize) -> Option<GridLine> {
        let (block, row) = self.location(index)?;
        let line = self.blocks[block].remove(row)?;
        // Fill the hole from each following block to preserve O(1) indexing.
        for next in block + 1..self.blocks.len() {
            let first = self.blocks[next].pop_front().expect("nonempty row block");
            self.blocks[next - 1].push_back(first);
        }
        if self.blocks.back().is_some_and(VecDeque::is_empty) {
            self.blocks.pop_back();
        }
        self.len -= 1;
        Some(line)
    }

    pub(super) fn clear(&mut self) {
        *self = Self::new();
    }

    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = &GridLine> + ExactSizeIterator {
        self.range(..)
    }

    pub(super) fn iter_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut GridLine> {
        self.blocks.iter_mut().flat_map(|block| block.iter_mut())
    }

    pub(super) fn range(
        &self,
        range: impl RangeBounds<usize>,
    ) -> impl DoubleEndedIterator<Item = &GridLine> + ExactSizeIterator {
        let start = match range.start_bound() {
            Bound::Included(&value) => value,
            Bound::Excluded(&value) => value.checked_add(1).expect("range overflow"),
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(&value) => value.checked_add(1).expect("range overflow"),
            Bound::Excluded(&value) => value,
            Bound::Unbounded => self.len,
        };
        assert!(
            start <= end && end <= self.len,
            "history range out of bounds"
        );
        (start..end).map(|index| self.get(index).expect("row in range"))
    }
}

impl FromIterator<GridLine> for HistoryRows {
    fn from_iter<T: IntoIterator<Item = GridLine>>(iter: T) -> Self {
        let mut rows = Self::new();
        for row in iter {
            rows.push_back(row);
        }
        rows
    }
}

impl Index<usize> for HistoryRows {
    type Output = GridLine;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("history index out of bounds")
    }
}

#[cfg(test)]
mod tests;
