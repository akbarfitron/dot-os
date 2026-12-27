//! Native Nothing OS Replacement Apps (Zero-Electron, Direct2D/DComp, <25 MB RAM).

pub mod calculator;
pub mod files;
pub mod notes;

pub use calculator::NothingCalculator;
pub use files::{FileManagerAction, FileViewMode, NothingFileManager};
pub use notes::NothingNotes;

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd_new_owner: windows::Win32::Foundation::HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(
        u_format: u32,
        h_mem: windows::Win32::Foundation::HANDLE,
    ) -> windows::Win32::Foundation::HANDLE;
    fn CloseClipboard() -> i32;
}

/// Copies UTF-8 text to the Windows clipboard as `CF_UNICODETEXT`.
pub(crate) fn copy_to_windows_clipboard(text: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_UNICODETEXT: u32 = 13;

    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if OpenClipboard(HWND::default()) == 0 {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        let res = SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0));
        let _ = CloseClipboard();
        if res.is_invalid() {
            let _ = GlobalFree(hmem);
            return false;
        }
        true
    }
}
