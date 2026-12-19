//! Platform-specific pointer capture while the game window has focus.
//!
//! On Linux/X11 we use XGrabPointer on minifb's own Xlib connection.
//! On Windows we use SetCapture + ClipCursor to the client area.
//! On macOS and other platforms this is a no-op; the cursor is still hidden
//! via minifb while the window is active and mouse coordinates are clamped.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::c_void;
    use libloading::Library;
    use minifb::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    /// Confines the X11 pointer to the game window so the mouse is "caught" by
    /// the window while it has focus. Uses minifb's own Xlib connection with
    /// owner-events enabled; minifb continues to receive normal mouse events.
    pub struct MouseGrab {
        _lib: Library,
        display: *mut c_void,
        window: u64,
        grab: unsafe extern "C" fn(*mut c_void, u64, i32, u32, i32, i32, u64, u64, u64) -> i32,
        ungrab: unsafe extern "C" fn(*mut c_void, u64),
        flush: unsafe extern "C" fn(*mut c_void) -> i32,
        grabbed: bool,
    }

    impl MouseGrab {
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
                type FGrab = unsafe extern "C" fn(*mut c_void, u64, i32, u32, i32, i32, u64, u64, u64) -> i32;
                type FUngrab = unsafe extern "C" fn(*mut c_void, u64);
                type FFlush = unsafe extern "C" fn(*mut c_void) -> i32;
                let grab: FGrab = *lib.get(b"XGrabPointer\0").ok()?;
                let ungrab: FUngrab = *lib.get(b"XUngrabPointer\0").ok()?;
                let flush: FFlush = *lib.get(b"XFlush\0").ok()?;
                Some(Self {
                    _lib: lib, display, window: window_xid,
                    grab, ungrab, flush, grabbed: false,
                })
            }
        }

        pub fn sync(&mut self, active: bool) {
            if active && !self.grabbed {
                unsafe {
                    // Same connection + owner_events=True: ButtonPress/Release
                    // are delivered to minifb's normal queue as before, while
                    // confine_to=window traps the pointer inside the window.
                    let r = (self.grab)(
                        self.display, self.window, 1,
                        0x4 | 0x8, // ButtonPressMask | ButtonReleaseMask
                        1, 1, // GrabModeAsync pointer/keyboard
                        self.window, 0, 0,
                    );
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
    }

    impl Drop for MouseGrab {
        fn drop(&mut self) {
            unsafe {
                if self.grabbed {
                    (self.ungrab)(self.display, 0);
                    (self.flush)(self.display);
                }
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
    }
}

pub use imp::MouseGrab;
