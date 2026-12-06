//! Plain-text clipboard write.
use windows::Win32::{
    Foundation::{GlobalFree, HANDLE},
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
};

pub fn set_text(text: &str) -> windows::core::Result<()> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: standard clipboard protocol. The global block is sized for `wide`,
    // filled while locked, and owned by the clipboard once SetClipboardData succeeds;
    // otherwise it is freed here. The clipboard is always closed again.
    unsafe {
        OpenClipboard(None)?;
        let result = (|| {
            EmptyClipboard()?;
            let block = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
            let target = GlobalLock(block) as *mut u16;
            if target.is_null() {
                let _ = GlobalFree(Some(block));
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
            let _ = GlobalUnlock(block);
            if let Err(error) = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(block.0)))
            {
                let _ = GlobalFree(Some(block));
                return Err(error);
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(test)]
mod tests {
    /// Writes to the real clipboard, so it only runs on request:
    /// `cargo test --lib clipboard -- --ignored`.
    #[test]
    #[ignore = "overwrites the user's clipboard"]
    fn writes_unicode_text() {
        super::set_text("support@salatikw.com · صلاتي").unwrap();
    }
}
