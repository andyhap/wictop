//! The pill's Shelf tab: a temporary shelf of file references.
//! Only paths (references) are stored; user files are never moved, modified or deleted.

use std::path::{Path, PathBuf};

use windows::core::{implement, HRESULT, HSTRING};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    DragFinish, DragQueryFileW, ILCreateFromPathW, ILFree, IShellFolder, SHBindToParent, HDROP,
};

pub const MAX_ITEMS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfItem {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

#[derive(Default)]
pub struct Shelf {
    pub items: Vec<ShelfItem>,
}

impl Shelf {
    pub fn add_path(&mut self, path: PathBuf) {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| path.display().to_string());
        let is_dir = path.is_dir();
        let key = path.to_string_lossy().to_ascii_lowercase();
        if let Some(pos) = self
            .items
            .iter()
            .position(|it| it.path.to_string_lossy().to_ascii_lowercase() == key)
        {
            let existing = self.items.remove(pos);
            self.items.insert(0, existing);
        } else {
            self.items.insert(0, ShelfItem { path, name, is_dir });
            self.items.truncate(MAX_ITEMS);
        }
    }

    /// Accepts files from a `WM_DROPFILES` message (only their paths are stored).
    pub fn accept_drop(&mut self, hdrop: HDROP) -> usize {
        // SAFETY: hdrop comes from WM_DROPFILES and is released with DragFinish.
        unsafe {
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            let mut added = 0usize;
            let mut buf = [0u16; 1024];
            for i in 0..count.min(MAX_ITEMS as u32) {
                let len = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                if len > 0 {
                    self.add_path(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                    added += 1;
                }
            }
            DragFinish(hdrop);
            added
        }
    }

    /// Removes a reference from the shelf (the file on disk is untouched).
    pub fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

#[implement(IDropSource)]
struct DropSource;

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(
        &self,
        escape_pressed: windows::core::BOOL,
        key_state: MODIFIERKEYS_FLAGS,
    ) -> HRESULT {
        if escape_pressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        // MK_LBUTTON = 0x0001: releasing the left button drops.
        if key_state.0 & 0x0001 == 0 {
            return DRAGDROP_S_DROP;
        }
        HRESULT(0)
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Drags a file out of the Shelf into another app (COPY / LINK only, never MOVE).
pub fn drag_out(path: &Path) -> bool {
    let wide = HSTRING::from(path.as_os_str());
    // SAFETY: the PIDL is freed with ILFree; COM/OLE is already initialized on the UI thread.
    unsafe {
        let pidl = ILCreateFromPathW(&wide);
        if pidl.is_null() {
            return false;
        }
        let mut child = std::ptr::null_mut();
        let data_obj: Option<IDataObject> = SHBindToParent::<IShellFolder>(pidl, Some(&mut child))
            .ok()
            .and_then(|folder| {
                let children = [child as *const _];
                folder
                    .GetUIObjectOf(windows::Win32::Foundation::HWND::default(), &children, None)
                    .ok()
            });
        ILFree(Some(pidl));
        let Some(data_obj) = data_obj else {
            return false;
        };
        let source: IDropSource = DropSource.into();
        let mut effect = DROPEFFECT::default();
        DoDragDrop(
            &data_obj,
            &source,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut effect,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_dedup_cap_remove_and_clear() {
        let mut s = Shelf::default();
        for i in 0..25 {
            s.add_path(PathBuf::from(format!(r"C:\tmp\file_{i}.txt")));
        }
        assert_eq!(s.items.len(), MAX_ITEMS);
        assert_eq!(s.items[0].name, "file_24.txt");
        // A duplicate moves to the front.
        s.add_path(PathBuf::from(r"C:\tmp\FILE_10.txt"));
        assert_eq!(s.items.len(), MAX_ITEMS);
        assert_eq!(s.items[0].name, "file_10.txt");
        s.remove(0);
        assert_eq!(s.items[0].name, "file_24.txt");
        s.clear();
        assert!(s.items.is_empty());
    }
}
