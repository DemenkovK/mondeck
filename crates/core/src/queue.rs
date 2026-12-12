//! Pending DDC writes with coalescing.
//!
//! Dragging a slider produces far more values than a monitor can take: one
//! DDC write costs about 50 ms. The queue keeps only the latest value for
//! each monitor and VCP code, so the monitor ends up where the slider stopped
//! without replaying every step in between.

use std::collections::{HashMap, VecDeque};

use crate::action::WriteRequest;

#[derive(Debug, Default)]
pub struct WriteQueue {
    order: VecDeque<(String, u8)>,
    values: HashMap<(String, u8), (u16, Option<u8>)>,
}

impl WriteQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a write. A write that is already waiting for the same monitor and
    /// code keeps its place in the queue and takes the new value.
    pub fn push(&mut self, request: WriteRequest) {
        let slot = (request.key, request.code);
        let value = (request.value, request.source);
        if self.values.insert(slot.clone(), value).is_none() {
            self.order.push_back(slot);
        }
    }

    /// Takes the oldest pending write.
    pub fn pop(&mut self) -> Option<WriteRequest> {
        let slot = self.order.pop_front()?;
        let (value, source) = self.values.remove(&slot)?;
        Some(WriteRequest {
            key: slot.0,
            code: slot.1,
            value,
            source,
        })
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(key: &str, code: u8, value: u16) -> WriteRequest {
        WriteRequest {
            key: key.to_owned(),
            code,
            value,
            source: None,
        }
    }

    #[test]
    fn writes_come_out_in_order() {
        let mut queue = WriteQueue::new();
        queue.push(write("a", 0x10, 1));
        queue.push(write("a", 0x62, 2));
        queue.push(write("b", 0x10, 3));
        assert_eq!(queue.len(), 3);
        assert_eq!(queue.pop(), Some(write("a", 0x10, 1)));
        assert_eq!(queue.pop(), Some(write("a", 0x62, 2)));
        assert_eq!(queue.pop(), Some(write("b", 0x10, 3)));
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());
    }

    #[test]
    fn later_value_replaces_a_pending_one() {
        let mut queue = WriteQueue::new();
        for value in 0..50 {
            queue.push(write("a", 0x10, value));
        }
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.pop(), Some(write("a", 0x10, 49)));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn replaced_write_keeps_its_place() {
        let mut queue = WriteQueue::new();
        queue.push(write("a", 0x10, 1));
        queue.push(write("a", 0x62, 2));
        queue.push(write("a", 0x10, 9));
        assert_eq!(queue.pop(), Some(write("a", 0x10, 9)));
        assert_eq!(queue.pop(), Some(write("a", 0x62, 2)));
    }

    #[test]
    fn same_code_on_different_monitors_is_kept_apart() {
        let mut queue = WriteQueue::new();
        queue.push(write("a", 0x10, 1));
        queue.push(write("b", 0x10, 2));
        assert_eq!(queue.len(), 2);
    }

    #[test]
    fn a_write_can_be_queued_again_after_it_was_taken() {
        let mut queue = WriteQueue::new();
        queue.push(write("a", 0x10, 1));
        assert_eq!(queue.pop(), Some(write("a", 0x10, 1)));
        queue.push(write("a", 0x10, 2));
        assert_eq!(queue.pop(), Some(write("a", 0x10, 2)));
    }
}
