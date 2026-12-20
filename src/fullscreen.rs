//! Fullscreen toggle (F key).
//!
//! On Linux/X11 (XWayland included) we ask the window manager to switch the
//! game window in and out of fullscreen with an EWMH `_NET_WM_STATE` client
//! message, using the same Xlib connection minifb owns.  On other platforms
//! and on the Wayland backend this is a no-op (minifb exposes no fullscreen
//! API there).

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_char, c_void};
    use libloading::Library;
    use minifb::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    const CLIENT_MESSAGE: i32 = 33;
    const SUBSTRUCTURE_REDIRECT_MASK: i64 = 0x10_0000;
    const SUBSTRUCTURE_NOTIFY_MASK: i64 = 0x8_0000;
    const XA_ATOM: u64 = 4;
    const NET_WM_STATE_ADD: u64 = 1;
    const NET_WM_STATE_REMOVE: u64 = 0;

    /// XEvent is 192 bytes on 64-bit Linux; XClientMessageEvent is its first
    /// 96 bytes.  We lay out only the fields we touch and keep the rest zeroed.
    #[repr(C)]
    struct XClientMessageEvent {
        type_: i32,
        _pad0: i32,
        serial: u64,
        send_event: i32,
        _pad1: i32,
        display: *mut c_void,
        window: u64,
        message_type: u64,
        format: i32,
        _pad2: i32,
        data: [u64; 5],
        _tail: [u64; 12],
    }

    type FInternAtom = unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> u64;
    type FSendEvent = unsafe extern "C" fn(*mut c_void, u64, i32, i64, *mut c_void) -> i32;
    type FFlush = unsafe extern "C" fn(*mut c_void) -> i32;
    type FGetWindowProperty = unsafe extern "C" fn(
        *mut c_void,
        u64,
        u64,
        i64,
        i64,
        i32,
        u64,
        *mut u64,
        *mut i32,
        *mut u64,
        *mut u64,
        *mut *mut u8,
    ) -> i32;
    type FFree = unsafe extern "C" fn(*mut c_void) -> i32;

    pub struct Fullscreen {
        _lib: Library,
        display: *mut c_void,
        root: u64,
        window: u64,
        send_event: FSendEvent,
        flush: FFlush,
        get_window_property: FGetWindowProperty,
        free: FFree,
        net_wm_state: u64,
        net_wm_state_fullscreen: u64,
        is_fullscreen: bool,
    }

    impl Fullscreen {
        pub fn new(window: &Window) -> Option<Self> {
            if std::env::var_os("DISPLAY").is_none() {
                return None;
            }
            let display = match window.display_handle().ok()?.as_raw() {
                RawDisplayHandle::Xlib(h) => h.display?.as_ptr(),
                _ => return None,
            };
            let window_xid = match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Xlib(h) => h.window,
                _ => return None,
            };
            if window_xid == 0 {
                return None;
            }
            unsafe {
                let lib = Library::new("libX11.so.6").ok()?;
                let intern_atom: FInternAtom = *lib.get(b"XInternAtom\0").ok()?;
                let send_event: FSendEvent = *lib.get(b"XSendEvent\0").ok()?;
                let flush: FFlush = *lib.get(b"XFlush\0").ok()?;
                let get_window_property: FGetWindowProperty = *lib.get(b"XGetWindowProperty\0").ok()?;
                let free: FFree = *lib.get(b"XFree\0").ok()?;
                let default_root: unsafe extern "C" fn(*mut c_void) -> u64 =
                    *lib.get(b"XDefaultRootWindow\0").ok()?;

                let net_wm_state = intern_atom(display, c"_NET_WM_STATE".as_ptr(), 0);
                let net_wm_state_fullscreen =
                    intern_atom(display, c"_NET_WM_STATE_FULLSCREEN".as_ptr(), 0);
                if net_wm_state == 0 || net_wm_state_fullscreen == 0 {
                    return None;
                }
                let root = default_root(display);
                if root == 0 {
                    return None;
                }
                Some(Self {
                    _lib: lib, display, root, window: window_xid, send_event, flush,
                    get_window_property, free, net_wm_state, net_wm_state_fullscreen,
                    is_fullscreen: false,
                })
            }
        }

        /// Ask the window manager for the current fullscreen state of our
        /// window via `_NET_WM_STATE`.  Falls back to the tracked flag if the
        /// property cannot be read.
        fn query_fullscreen(&self) -> bool {
            unsafe {
                let mut actual_type: u64 = 0;
                let mut actual_format: i32 = 0;
                let mut nitems: u64 = 0;
                let mut bytes_after: u64 = 0;
                let mut prop: *mut u8 = std::ptr::null_mut();
                let status = (self.get_window_property)(
                    self.display, self.window, self.net_wm_state, 0, 64, 0, XA_ATOM,
                    &mut actual_type, &mut actual_format, &mut nitems, &mut bytes_after,
                    &mut prop,
                );
                if status != 0 || prop.is_null() {
                    return self.is_fullscreen;
                }
                let mut found = false;
                if actual_format == 32 && actual_type == XA_ATOM {
                    // format 32 properties come back as an array of C `long`s (64-bit here)
                    let atoms = std::slice::from_raw_parts(prop as *const u64, nitems as usize);
                    found = atoms.contains(&self.net_wm_state_fullscreen);
                }
                (self.free)(prop as *mut c_void);
                found
            }
        }

        /// Toggle fullscreen.  Returns the state after the request.
        pub fn toggle(&mut self) -> bool {
            let currently = self.query_fullscreen();
            let action = if currently { NET_WM_STATE_REMOVE } else { NET_WM_STATE_ADD };
            let mut ev = XClientMessageEvent {
                type_: CLIENT_MESSAGE,
                _pad0: 0,
                serial: 0,
                send_event: 1,
                _pad1: 0,
                display: self.display,
                window: self.window,
                message_type: self.net_wm_state,
                format: 32,
                _pad2: 0,
                data: [action, self.net_wm_state_fullscreen, 1, 0, 0],
                _tail: [0; 12],
            };
            unsafe {
                (self.send_event)(
                    self.display,
                    self.root,
                    0,
                    SUBSTRUCTURE_REDIRECT_MASK | SUBSTRUCTURE_NOTIFY_MASK,
                    &mut ev as *mut XClientMessageEvent as *mut c_void,
                );
                (self.flush)(self.display);
            }
            self.is_fullscreen = !currently;
            self.is_fullscreen
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use minifb::Window;

    /// No-op on platforms where minifb has no fullscreen backend hook.
    pub struct Fullscreen;

    impl Fullscreen {
        pub fn new(_window: &Window) -> Option<Self> { None }
        pub fn toggle(&mut self) -> bool { false }
    }
}

pub use imp::Fullscreen;
