//! Edit tertunda untuk state di `RefCell` yang bisa sedang dipinjam saat pesan Win32 masuk bersarang.
//!
//! Panggilan seperti `SHAppBarMessage` atau `SendMessage` memproses pesan kiriman (sent) dari proses lain
//! selagi menunggu, jadi wndproc bisa terpanggil lagi di tengah fungsi yang masih memegang pinjaman.
//! `borrow_mut` di jalur itu panic ("RefCell already borrowed") dan, dengan `panic = "abort"`, mematikan
//! wictop. Antrean ini menyimpan edit yang datang saat nilai sedang dipinjam, lalu menerapkannya nanti
//! (lewat pesan yang di-post) dengan urutan yang sama.

use std::cell::RefCell;

type Edit<T> = Box<dyn FnOnce(&mut T)>;

/// Hasil satu edit.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Applied {
    Changed,
    Unchanged,
    /// Nilai sedang dipinjam: edit diantrekan.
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
    /// Terapkan `edit` sekarang bila `cell` bebas; bila sedang dipinjam, antrekan.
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

    /// Ambil semua edit yang tertunda (urutan datang).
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
            let _held = cell.borrow(); // mis. `draw`/`sync_monitors` memegang pinjaman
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
