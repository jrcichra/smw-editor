use std::time::Instant;

use itertools::{EitherOrBoth::*, Itertools};
use zstd::bulk;

pub trait Undo: Clone {
    fn from_bytes(bytes: Vec<u8>) -> Self;
    fn to_bytes(&self) -> Vec<u8>;
    fn size_bytes(&self) -> usize;
}

/// Most undo steps kept per editable document. Older steps are dropped from the
/// front so a long editing session cannot grow the stack without bound.
const MAX_UNDO_STEPS: usize = 200;

#[derive(Debug)]
pub struct UndoableData<Data: Undo> {
    data: Data,
    stack: UndoStack,
}

#[derive(Debug, Default)]
pub struct UndoStack {
    step_stack: Vec<UndoStep>,
    step_number: usize,
}

#[derive(Debug, Default)]
pub struct UndoStep {
    compressed_delta: Vec<u8>,
    delta_size: usize,
    old_size: usize,
    new_size: usize,
}

impl<Data: Undo> UndoableData<Data> {
    pub fn new(data: Data) -> Self {
        Self { data, stack: UndoStack::default() }
    }

    pub fn write<F, R>(&mut self, writer: F) -> R
    where
        F: FnOnce(&mut Data) -> R,
    {
        let old_data = self.data.clone();
        let result = writer(&mut self.data);
        let step = UndoStep::delta(&old_data.to_bytes(), &self.data.to_bytes());
        self.stack.push(step);
        result
    }

    pub fn read<F, R>(&self, reader: F) -> R
    where
        F: FnOnce(&Data) -> R,
    {
        reader(&self.data)
    }

    /// Direct mutable access for gesture-style edits: the caller snapshots
    /// `Data::clone()` before the gesture, mutates through this, and pushes
    /// one undo step with [`UndoableData::commit_change`] when the gesture
    /// ends (e.g. on pointer release), so a slider/color-picker drag is a
    /// single undo step instead of one per frame.
    pub fn data_mut(&mut self) -> &mut Data {
        &mut self.data
    }

    /// Push one undo step for a change that was already applied through
    /// [`UndoableData::data_mut`], given the pre-change snapshot. No-op steps
    /// (snapshot equal to current data) are skipped.
    pub fn commit_change(&mut self, before: &Data) {
        let before_bytes = before.to_bytes();
        let after_bytes = self.data.to_bytes();
        if before_bytes == after_bytes {
            return;
        }
        let step = UndoStep::delta(&before_bytes, &after_bytes);
        self.stack.push(step);
    }

    pub fn can_undo(&self) -> bool {
        self.stack.step_number > 0
    }

    pub fn can_redo(&self) -> bool {
        self.stack.step_number < self.stack.step_stack.len()
    }

    pub fn undo(&mut self) {
        if let Some(step) = self.stack.undo() {
            let old_data_bytes = self.data.to_bytes();
            let mut new_data_bytes = step.apply_delta(&old_data_bytes);
            new_data_bytes.resize(step.old_size, 0);
            self.data = Data::from_bytes(new_data_bytes);
        }
    }

    pub fn redo(&mut self) {
        if let Some(step) = self.stack.redo() {
            let old_data_bytes = self.data.to_bytes();
            let mut new_data_bytes = step.apply_delta(&old_data_bytes);
            new_data_bytes.resize(step.new_size, 0);
            self.data = Data::from_bytes(new_data_bytes);
        }
    }

    pub fn clear_stack(&mut self) {
        self.stack.step_stack.clear();
        self.stack.step_number = 0;
    }
}

impl UndoStack {
    pub fn push(&mut self, step: UndoStep) {
        self.step_stack.truncate(self.step_number);
        // Drop the oldest steps once the cap is reached, keeping the current
        // position anchored to the edit the user is actually on.
        if self.step_stack.len() >= MAX_UNDO_STEPS {
            let dropped = self.step_stack.len() + 1 - MAX_UNDO_STEPS;
            self.step_stack.drain(..dropped);
            self.step_number = self.step_number.saturating_sub(dropped);
        }
        self.step_number += 1;
        self.step_stack.push(step);
    }

    pub fn undo(&mut self) -> Option<&UndoStep> {
        (self.step_number > 0).then(|| {
            self.step_number -= 1;
            log::info!("Undo: {}", self.step_number);
            &self.step_stack[self.step_number]
        })
    }

    pub fn redo(&mut self) -> Option<&UndoStep> {
        (self.step_number < self.step_stack.len()).then(|| {
            self.step_number += 1;
            log::info!("Redo: {}", self.step_number);
            &self.step_stack[self.step_number - 1]
        })
    }
}

impl UndoStep {
    pub fn delta(old: &[u8], new: &[u8]) -> UndoStep {
        let time = Instant::now();
        let delta = old
            .iter()
            .zip_longest(new.iter())
            .map(|zipped| match zipped {
                Both(x, y) => *x ^ *y,
                Left(x) | Right(x) => *x,
            })
            .collect_vec();
        let compressed_delta = bulk::compress(&delta, 3).unwrap();
        log::info!("{:.3}ms, {:.1}kB", time.elapsed().as_secs_f64() * 1000.0, compressed_delta.len() as f64 / 1024.0);
        Self { compressed_delta, delta_size: delta.len(), old_size: old.len(), new_size: new.len() }
    }

    pub fn apply_delta(&self, from: &[u8]) -> Vec<u8> {
        let mut to = bulk::decompress(&self.compressed_delta, self.delta_size).unwrap();
        for zipped in to.iter_mut().zip_longest(from.iter()) {
            match zipped {
                Both(x, y) => *x ^= *y,
                _ => break,
            }
        }
        to
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Bag(Vec<u8>);

    impl Undo for Bag {
        fn from_bytes(bytes: Vec<u8>) -> Self {
            Bag(bytes)
        }
        fn to_bytes(&self) -> Vec<u8> {
            self.0.clone()
        }
        fn size_bytes(&self) -> usize {
            self.0.len()
        }
    }

    /// Undo must restore the exact pre-edit bytes, including a tail that is
    /// longer than the post-edit bytes.
    #[test]
    fn undo_after_shrinking_edit_restores_the_tail() {
        let mut u = UndoableData::new(Bag(vec![1, 2, 3, 4, 5, 6, 7, 8]));
        u.write(|d| d.0.truncate(4));
        assert_eq!(u.read(|d| d.0.clone()), vec![1, 2, 3, 4]);
        u.undo();
        assert_eq!(u.read(|d| d.0.clone()), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    }

    /// The stack is capped, and dropping old steps keeps redo anchored to the
    /// edit the user is actually on.
    #[test]
    fn stack_is_capped_and_stays_consistent() {
        let mut u = UndoableData::new(Bag(vec![0u8; 8]));
        for i in 0..(MAX_UNDO_STEPS + 50) {
            u.write(|d| d.0[0] = i as u8);
        }
        assert_eq!(u.stack.step_stack.len(), MAX_UNDO_STEPS);
        assert_eq!(u.stack.step_number, MAX_UNDO_STEPS);
        assert!(u.can_undo());
        assert!(!u.can_redo());
        u.undo();
        assert_eq!(u.read(|d| d.0[0]), (MAX_UNDO_STEPS + 48) as u8);
    }
}
