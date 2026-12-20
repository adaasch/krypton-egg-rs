//! Window-manager metadata that minifb does not expose on X11: WM_CLASS.
//!
//! Taskbars and dock icons match windows to .desktop entries through
//! WM_CLASS; without it the window falls back to a generic icon even when the
//! desktop file and `_NET_WM_ICON` are set.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::c_void;
    use libloading::Library;
    use minifb::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    type FOpenDisplay = unsafe extern "C" fn(*const std::os::raw::c_char) -> *mut c_void;
    type FCloseDisplay = unsafe extern "C" fn(*mut c_void) -> i32;
    type FInternAtom = unsafe extern "C" fn(*mut c_void, *const std::os::raw::c_char, i32) -> u64;
    type FChangeProperty = unsafe extern "C" fn(
        *mut c_void, u64, u64, u64, i32, i32, *const u8, i32,
    ) -> i32;
    type FFlush = unsafe extern "C" fn(*mut c_void) -> i32;

    pub fn set_wm_class(window: &Window, instance: &str, class: &str) {
        let window_xid = match window.window_handle().ok().map(|h| h.as_raw()) {
            Some(RawWindowHandle::Xlib(h)) => h.window,
            _ => return,
        };
        if window_xid == 0 {
            return;
        }
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        unsafe {
            let Ok(lib) = Library::new("libX11.so.6") else { return; };
            let Ok(open_display) = lib.get::<FOpenDisplay>(b"XOpenDisplay\0") else { return; };
            let Ok(close_display) = lib.get::<FCloseDisplay>(b"XCloseDisplay\0") else { return; };
            let Ok(intern_atom) = lib.get::<FInternAtom>(b"XInternAtom\0") else { return; };
            let Ok(change_property) = lib.get::<FChangeProperty>(b"XChangeProperty\0") else { return; };
            let Ok(flush) = lib.get::<FFlush>(b"XFlush\0") else { return; };

            let display = open_display(std::ptr::null());
            if display.is_null() {
                return;
            }
            let wm_class = intern_atom(display, b"WM_CLASS\0".as_ptr() as _, 0);
            let string_atom = intern_atom(display, b"STRING\0".as_ptr() as _, 0);
            let mut bytes = Vec::with_capacity(instance.len() + class.len() + 2);
            bytes.extend_from_slice(instance.as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(class.as_bytes());
            bytes.push(0);
            if wm_class != 0 && string_atom != 0 {
                change_property(
                    display,
                    window_xid,
                    wm_class,
                    string_atom,
                    8,
                    0, // PropModeReplace
                    bytes.as_ptr(),
                    bytes.len() as i32,
                );
                flush(display);
            }
            close_display(display);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use minifb::Window;

    pub fn set_wm_class(_window: &Window, _instance: &str, _class: &str) {}
}

pub use imp::set_wm_class;
