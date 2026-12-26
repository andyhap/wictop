//! Deferred edits for `RefCell` state that may still be borrowed when a nested Win32 message arrives.
//!
//! Calls such as `SHAppBarMessage` or `SendMessage` process sent messages from other processes while they
//! wait, so the wndproc can be re-entered in the middle of a function that still holds a borrow. `borrow_mut`
//! on that path panics ("RefCell already borrowed") and, with `panic = "abort"`, kills wictop. This queue
//! holds edits that arrive while the value is borrowed and applies them later (via a posted message), in the
//! same order.

use std::cell::RefCell;

type Edit<T> = Box<dyn FnOnce(&mut T)>;

/// Result of one edit.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Applied {
    Changed,
    Unchanged,
    /// The value is borrowed: the edit is queued.
    Deferred,
}

pub struct EditQueue<T> {
    edits: RefCell<Vec<Edit<T>>>,
}

impl<T> Default for EditQueue<T> {
    fn default() -> Self {
        Self {
            edits: RefCell::new(Vec::new()),
        }
    }
}

impl<T: Clone + PartialEq> EditQueue<T> {
    /// Apply `edit` now if `cell` is free; queue it if borrowed.
    pub fn apply(&self, cell: &RefCell<T>, edit: Edit<T>) -> Applied {
        match cell.try_borrow_mut() {
            Ok(mut v) => {
                let before = v.clone();
                edit(&mut v);
                if *v != before {
                    Applied::Changed
                } else {
                    Applied::Unchanged
                }
            }
            Err(_) => {
                if let Ok(mut q) = self.edits.try_borrow_mut() {
                    q.push(edit);
                }
                Applied::Deferred
            }
        }
    }

    /// Take all deferred edits (arrival order).
    pub fn take(&self) -> Vec<Edit<T>> {
        self.edits
            .try_borrow_mut()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.edits.try_borrow().is_ok_and(|q| q.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_while_borrowed_is_deferred_not_panicking() {
        let cell = RefCell::new(vec![0]);
        let q = EditQueue::default();
        {
            let _held = cell.borrow(); // e.g. `draw`/`sync_monitors` holds a borrow
            assert_eq!(q.apply(&cell, Box::new(|v| v.push(1))), Applied::Deferred);
            assert_eq!(q.apply(&cell, Box::new(|v| v.push(2))), Applied::Deferred);
            assert!(!q.is_empty());
        }
        let mut changed = false;
        for e in q.take() {
            changed |= q.apply(&cell, e) == Applied::Changed;
        }
        assert!(changed);
        assert_eq!(*cell.borrow(), vec![0, 1, 2], "urutan dipertahankan");
        assert!(q.is_empty());
    }

    #[test]
    fn free_cell_applies_now_and_reports_change() {
        let cell = RefCell::new(5);
        let q = EditQueue::default();
        assert_eq!(q.apply(&cell, Box::new(|v| *v = 6)), Applied::Changed);
        assert_eq!(q.apply(&cell, Box::new(|v| *v = 6)), Applied::Unchanged);
        assert!(q.is_empty());
        let _w = cell.borrow_mut();
        assert_eq!(q.apply(&cell, Box::new(|v| *v = 7)), Applied::Deferred);
    }
}
