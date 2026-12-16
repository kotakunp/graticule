//! Dragging files out of the meter window into a DAW or file browser.

use std::path::PathBuf;

/// Starts an OS drag of `files` from the window under the cursor. Blocks until the drop on
/// Windows. Returns an error message when dragging isn't available.
pub fn drag_files(files: Vec<PathBuf>) -> Result<(), String> {
    #[cfg(windows)]
    {
        use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
        use std::num::NonZeroIsize;

        #[link(name = "user32")]
        extern "system" {
            fn GetActiveWindow() -> isize;
            fn GetForegroundWindow() -> isize;
        }

        struct Hwnd(NonZeroIsize);
        impl HasWindowHandle for Hwnd {
            fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
                let raw = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
                // SAFETY: the handle is a live window owned by this thread for the drag duration.
                Ok(unsafe { WindowHandle::borrow_raw(raw) })
            }
        }

        // SAFETY: plain Win32 queries without arguments.
        let hwnd = unsafe {
            let a = GetActiveWindow();
            if a != 0 {
                a
            } else {
                GetForegroundWindow()
            }
        };
        let hwnd = NonZeroIsize::new(hwnd).ok_or("No window to drag from")?;
        drag::start_drag(
            &Hwnd(hwnd),
            drag::DragItem::Files(files),
            drag::Image::Raw(Vec::new()),
            |_, _| {},
            drag::Options::default(),
        )
        .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = files;
        Err("Drag and drop is only available on Windows in this build; use Save instead".into())
    }
}

/// Opens a folder (or reveals a file) in the system file manager.
pub fn reveal(path: &std::path::Path) {
    let target = if path.is_file() { path.parent().unwrap_or(path) } else { path };
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(target).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(target).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(target).spawn();
}
