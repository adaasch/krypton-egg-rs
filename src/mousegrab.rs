//! Platform-specific pointer capture while the game window has focus.
//!
//! On Linux/X11 we use XGrabPointer on minifb's own Xlib connection.
//! On Windows we use SetCapture + ClipCursor to the client area.
//! On macOS and other platforms this is a no-op; the cursor is still hidden
//! via minifb while the window is active and mouse coordinates are clamped.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_char, c_void};
    use libloading::Library;
    use minifb::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const BUTTON_PRESS: i32 = 4;
    // XButtonEvent field offsets inside XEvent (LP64 layout).
    const OFF_WINDOW: usize = 32;
    const OFF_X: usize = 64;
    const OFF_Y: usize = 68;
    const OFF_BUTTON: usize = 84;

    fn debug_mouse() -> bool {
        std::env::var_os("KE_DEBUG_MOUSE").is_some()
    }

    pub(super) fn parse_button_press(ev: &[u8; 192]) -> Option<(u64, u32, i32, i32)> {
        let type_ = i32::from_ne_bytes([ev[0], ev[1], ev[2], ev[3]]);
        if type_ != BUTTON_PRESS {
            return None;
        }
        let window = u64::from_ne_bytes([
            ev[OFF_WINDOW], ev[OFF_WINDOW + 1], ev[OFF_WINDOW + 2], ev[OFF_WINDOW + 3],
            ev[OFF_WINDOW + 4], ev[OFF_WINDOW + 5], ev[OFF_WINDOW + 6], ev[OFF_WINDOW + 7],
        ]);
        let x = i32::from_ne_bytes([ev[OFF_X], ev[OFF_X + 1], ev[OFF_X + 2], ev[OFF_X + 3]]);
        let y = i32::from_ne_bytes([ev[OFF_Y], ev[OFF_Y + 1], ev[OFF_Y + 2], ev[OFF_Y + 3]]);
        let button = u32::from_ne_bytes([
            ev[OFF_BUTTON], ev[OFF_BUTTON + 1], ev[OFF_BUTTON + 2], ev[OFF_BUTTON + 3],
        ]);
        Some((window, button, x, y))
    }

    type FOpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type FCloseDisplay = unsafe extern "C" fn(*mut c_void) -> i32;
    type FDefaultRootWindow = unsafe extern "C" fn(*mut c_void) -> u64;
    type FTranslateCoordinates = unsafe extern "C" fn(
        *mut c_void, u64, u64, i32, i32, *mut i32, *mut i32, *mut u64,
    ) -> i32;
    type FPending = unsafe extern "C" fn(*mut c_void) -> i32;
    type FNextEvent = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;

    /// Pointer capture and button-press capture on a private Xlib connection.
    ///
    /// The private connection uses XGrabPointer (owner_events, confined to the
    /// window) while the window is active, plus XSelectInput for the inactive
    /// case.  That lets us drain every ButtonPress with its exact window
    /// coordinates instead of polling minifb's per-frame button state, which
    /// drops clicks shorter than a frame.
    pub struct MouseGrab {
        _lib: Library,
        display: *mut c_void,
        root: u64,
        window: u64,
        grab: unsafe extern "C" fn(*mut c_void, u64, i32, u32, i32, i32, u64, u64, u64) -> i32,
        ungrab: unsafe extern "C" fn(*mut c_void, u64),
        flush: unsafe extern "C" fn(*mut c_void) -> i32,
        pending: FPending,
        next_event: FNextEvent,
        translate: FTranslateCoordinates,
        close_display: FCloseDisplay,
        grabbed: bool,
    }

    impl MouseGrab {
        pub fn new(window: &Window) -> Option<Self> {
            if std::env::var_os("DISPLAY").is_none() {
                if debug_mouse() { eprintln!("[mouse] new: DISPLAY unset"); }
                return None;
            }
            let window_xid = match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Xlib(h) => h.window,
                other => {
                    if debug_mouse() { eprintln!("[mouse] new: unsupported handle {other:?}"); }
                    return None;
                }
            };
            if window_xid == 0 {
                if debug_mouse() { eprintln!("[mouse] new: zero xid"); }
                return None;
            }
            unsafe {
                let lib = Library::new("libX11.so.6").ok()?;
                let open_display: FOpenDisplay = *lib.get(b"XOpenDisplay\0").ok()?;
                let close_display: FCloseDisplay = *lib.get(b"XCloseDisplay\0").ok()?;
                let default_root: FDefaultRootWindow = *lib.get(b"XDefaultRootWindow\0").ok()?;
                let translate: FTranslateCoordinates = *lib.get(b"XTranslateCoordinates\0").ok()?;
                let pending: FPending = *lib.get(b"XPending\0").ok()?;
                let next_event: FNextEvent = *lib.get(b"XNextEvent\0").ok()?;
                type FGrab = unsafe extern "C" fn(*mut c_void, u64, i32, u32, i32, i32, u64, u64, u64) -> i32;
                type FUngrab = unsafe extern "C" fn(*mut c_void, u64);
                type FFlush = unsafe extern "C" fn(*mut c_void) -> i32;
                let grab: FGrab = *lib.get(b"XGrabPointer\0").ok()?;
                let ungrab: FUngrab = *lib.get(b"XUngrabPointer\0").ok()?;
                let flush: FFlush = *lib.get(b"XFlush\0").ok()?;

                let display = open_display(std::ptr::null());
                if display.is_null() {
                    if debug_mouse() { eprintln!("[mouse] new: XOpenDisplay failed"); }
                    return None;
                }
                let root = default_root(display);
                if root == 0 {
                    if debug_mouse() { eprintln!("[mouse] new: root=0"); }
                    (close_display)(display);
                    return None;
                }
                if debug_mouse() {
                    eprintln!("[mouse] new: ok xid={window_xid:#x} root={root:#x} display={display:?}");
                }
                flush(display);
                Some(Self {
                    _lib: lib, display, root, window: window_xid,
                    grab, ungrab, flush, pending, next_event, translate, close_display,
                    grabbed: false,
                })
            }
        }

        pub fn sync(&mut self, active: bool) {
            if active && !self.grabbed {
                unsafe {
                    // Grab on our own root window: selecting input on another
                    // client's window is not allowed (BadAccess), but a root
                    // grab with confine_to the game window is.  owner_events
                    // reports presses with root coordinates; poll_clicks
                    // translates them into the game window.
                    let r = (self.grab)(
                        self.display, self.root, 1,
                        0x4 | 0x8, // ButtonPressMask | ButtonReleaseMask
                        1, 1, // GrabModeAsync pointer/keyboard
                        self.window, 0, 0,
                    );
                    if debug_mouse() {
                        eprintln!("[mouse] XGrabPointer -> {r}");
                    }
                    if r == 0 {
                        self.grabbed = true;
                        (self.flush)(self.display);
                    }
                }
            } else if !active && self.grabbed {
                unsafe {
                    (self.ungrab)(self.display, 0);
                    (self.flush)(self.display);
                }
                self.grabbed = false;
            }
        }

        #[inline]
        pub fn is_grabbed(&self) -> bool {
            self.grabbed
        }

        /// Drain queued ButtonPress events, returning the last left and right
        /// click positions in window pixels.
        pub fn poll_clicks(&mut self) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
            let mut left = None;
            let mut right = None;
            unsafe {
                while (self.pending)(self.display) > 0 {
                    let mut ev = [0u8; 192];
                    (self.next_event)(self.display, ev.as_mut_ptr() as *mut c_void);
                    if debug_mouse() {
                        let ty = i32::from_ne_bytes([ev[0], ev[1], ev[2], ev[3]]);
                        eprintln!("[mouse] event type={ty}");
                    }
                    if let Some((win, button, x, y)) = parse_button_press(&ev) {
                        if debug_mouse() {
                            eprintln!("[mouse] press win={win:#x} button={button} x={x} y={y} self={:#x}", self.window);
                        }
                        if button != 1 && button != 3 {
                            continue;
                        }
                        let (wx, wy) = if win == self.window {
                            (x, y)
                        } else {
                            let mut tx = 0i32;
                            let mut ty = 0i32;
                            let mut child = 0u64;
                            (self.translate)(
                                self.display, win, self.window, x, y,
                                &mut tx, &mut ty, &mut child,
                            );
                            (tx, ty)
                        };
                        match button {
                            1 => left = Some((wx as f32, wy as f32)),
                            3 => right = Some((wx as f32, wy as f32)),
                            _ => {}
                        }
                    }
                }
            }
            (left, right)
        }
    }

    impl Drop for MouseGrab {
        fn drop(&mut self) {
            unsafe {
                if self.grabbed {
                    (self.ungrab)(self.display, 0);
                    (self.flush)(self.display);
                }
                (self.close_display)(self.display);
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use libloading::Library;
    use minifb::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    struct Rect { left: i32, top: i32, right: i32, bottom: i32 }

    #[repr(C)]
    struct Point { x: i32, y: i32 }

    type FSetCapture = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
    type FReleaseCapture = unsafe extern "system" fn() -> i32;
    type FGetClientRect = unsafe extern "system" fn(*mut c_void, *mut Rect) -> i32;
    type FClientToScreen = unsafe extern "system" fn(*mut c_void, *mut Point) -> i32;
    type FClipCursor = unsafe extern "system" fn(*const Rect) -> i32;

    /// Windows pointer capture: SetCapture routes mouse messages to the game
    /// window and ClipCursor confines the pointer to the client rectangle.
    pub struct MouseGrab {
        _lib: Library,
        hwnd: *mut c_void,
        set_capture: FSetCapture,
        release_capture: FReleaseCapture,
        get_client_rect: FGetClientRect,
        client_to_screen: FClientToScreen,
        clip_cursor: FClipCursor,
        grabbed: bool,
    }

    impl MouseGrab {
        pub fn new(window: &Window) -> Option<Self> {
            let hwnd = match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(h) => h.hwnd.get() as *mut c_void,
                _ => return None,
            };
            if hwnd.is_null() {
                return None;
            }
            unsafe {
                let lib = Library::new("user32.dll").ok()?;
                let set_capture: FSetCapture = *lib.get(b"SetCapture\0").ok()?;
                let release_capture: FReleaseCapture = *lib.get(b"ReleaseCapture\0").ok()?;
                let get_client_rect: FGetClientRect = *lib.get(b"GetClientRect\0").ok()?;
                let client_to_screen: FClientToScreen = *lib.get(b"ClientToScreen\0").ok()?;
                let clip_cursor: FClipCursor = *lib.get(b"ClipCursor\0").ok()?;
                Some(Self {
                    _lib: lib, hwnd, set_capture, release_capture,
                    get_client_rect, client_to_screen, clip_cursor, grabbed: false,
                })
            }
        }

        pub fn sync(&mut self, active: bool) {
            if active && !self.grabbed {
                unsafe {
                    (self.set_capture)(self.hwnd);
                    let mut rc = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                    if (self.get_client_rect)(self.hwnd, &mut rc) != 0 {
                        let mut tl = Point { x: 0, y: 0 };
                        let mut br = Point { x: rc.right, y: rc.bottom };
                        if (self.client_to_screen)(self.hwnd, &mut tl) != 0
                            && (self.client_to_screen)(self.hwnd, &mut br) != 0
                        {
                            let screen = Rect { left: tl.x, top: tl.y, right: br.x, bottom: br.y };
                            (self.clip_cursor)(&screen);
                        }
                    }
                    self.grabbed = true;
                }
            } else if !active && self.grabbed {
                unsafe {
                    (self.clip_cursor)(std::ptr::null());
                    (self.release_capture)();
                }
                self.grabbed = false;
            }
        }

        pub fn poll_clicks(&mut self) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
            (None, None)
        }

        #[inline]
        pub fn is_grabbed(&self) -> bool {
            self.grabbed
        }
    }

    impl Drop for MouseGrab {
        fn drop(&mut self) {
            unsafe {
                if self.grabbed {
                    (self.clip_cursor)(std::ptr::null());
                    (self.release_capture)();
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod imp {
    use minifb::Window;

    /// macOS (and other platforms): minifb hides the cursor, and mouse
    /// positions are clamped to the window by `read_raw`; no OS-level pointer
    /// confinement is performed.
    pub struct MouseGrab;

    impl MouseGrab {
        pub fn new(_window: &Window) -> Option<Self> { None }
        pub fn sync(&mut self, _active: bool) {}
        pub fn poll_clicks(&mut self) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
            (None, None)
        }
        #[inline]
        pub fn is_grabbed(&self) -> bool {
            false
        }
    }
}

pub use imp::MouseGrab;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::imp::parse_button_press;

    #[test]
    fn parses_button_press_fields() {
        let mut ev = [0u8; 192];
        ev[0..4].copy_from_slice(&4i32.to_ne_bytes());
        ev[32..40].copy_from_slice(&0x600021u64.to_ne_bytes());
        ev[64..68].copy_from_slice(&438i32.to_ne_bytes());
        ev[68..72].copy_from_slice(&165i32.to_ne_bytes());
        ev[84..88].copy_from_slice(&1u32.to_ne_bytes());
        assert_eq!(parse_button_press(&ev), Some((0x600021, 1, 438, 165)));
        ev[0..4].copy_from_slice(&5i32.to_ne_bytes());
        assert_eq!(parse_button_press(&ev), None);
    }
}
