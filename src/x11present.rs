//! Fast X11 presentation through MIT-SHM.
//!
//! minifb's X11 backend pushes pixels with `XPutImage`, which copies the whole
//! window-sized frame over the Xlib socket on every present.  That is fine for
//! a window, but at fullscreen on a HiDPI/XWayland setup the frame is several
//! megabytes and the copy dominates the frame time.  If the X server supports
//! the MIT-SHM extension (XWayland and local Xorg both do) we put the same
//! window-sized image through shared memory instead, which is several times
//! faster.
//!
//! The caller still uses minifb for window management and input; only the
//! pixel transfer is replaced (`window.update()` processes events without
//! presenting).

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::c_void;
    use libloading::Library;
    use minifb::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    extern "C" {
        fn shmget(key: i32, size: usize, shmflg: i32) -> i32;
        fn shmat(shmid: i32, shmaddr: *const c_void, shmflg: i32) -> *mut c_void;
        fn shmdt(shmaddr: *const c_void) -> i32;
        fn shmctl(shmid: i32, cmd: i32, buf: *mut c_void) -> i32;
    }

    const IPC_PRIVATE: i32 = 0;
    const IPC_CREAT: i32 = 0o1000;
    const IPC_RMID: i32 = 0;

    /// Leading layout of Xlib's `XImage`; only the fields we use are named.
    /// `bits_per_pixel` ends at offset 52, the struct continues past that.
    #[repr(C)]
    struct XImage {
        width: i32,
        height: i32,
        xoffset: i32,
        format: i32,
        data: *mut c_void,
        byte_order: i32,
        bitmap_unit: i32,
        bitmap_bit_order: i32,
        bitmap_pad: i32,
        depth: i32,
        bytes_per_line: i32,
    }

    /// Xlib's `XShmSegmentInfo`.  Must live at a stable address because the
    /// XImage returned by `XShmCreateImage` keeps a pointer to it.
    #[repr(C)]
    struct XShmSegmentInfo {
        shmseg: u64,
        id: i32,
        _pad0: i32,
        shmaddr: *mut c_void,
        read_only: i32,
        _pad1: i32,
    }

    type FCreateGC = unsafe extern "C" fn(*mut c_void, u64, u64, *mut c_void) -> *mut c_void;
    type FFreeGC = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
    type FShmQueryExtension = unsafe extern "C" fn(*mut c_void) -> i32;
    type FShmCreateImage = unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        i32,
        i32,
        *mut c_void,
        *mut XShmSegmentInfo,
        u32,
        u32,
    ) -> *mut XImage;
    type FShmAttach = unsafe extern "C" fn(*mut c_void, *mut XShmSegmentInfo) -> i32;
    type FShmDetach = unsafe extern "C" fn(*mut c_void, *mut XShmSegmentInfo) -> i32;
    type FShmPutImage = unsafe extern "C" fn(
        *mut c_void,
        u64,
        *mut c_void,
        *mut XImage,
        i32,
        i32,
        i32,
        i32,
        u32,
        u32,
        i32,
    ) -> i32;
    type FDestroyImage = unsafe extern "C" fn(*mut XImage) -> i32;
    type FFlush = unsafe extern "C" fn(*mut c_void) -> i32;
    type FDefaultVisual = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
    type FDefaultScreen = unsafe extern "C" fn(*mut c_void) -> i32;
    type FDefaultDepth = unsafe extern "C" fn(*mut c_void, i32) -> i32;

    pub struct X11Shm {
        _libx11: Library,
        _libxext: Library,
        display: *mut c_void,
        window: u64,
        gc: *mut c_void,
        image: *mut XImage,
        shminfo: Box<XShmSegmentInfo>,
        shmid: i32,
        shmaddr: *mut c_void,
        pub w: usize,
        pub h: usize,
        stride: usize,
        f_shmdetach: FShmDetach,
        f_shmput: FShmPutImage,
        f_destroy: FDestroyImage,
        f_freegc: FFreeGC,
        f_flush: FFlush,
    }

    impl X11Shm {
        pub fn new(window: &Window, width: usize, height: usize) -> Option<Self> {
            if std::env::var_os("DISPLAY").is_none() || width == 0 || height == 0 {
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
                let x11 = Library::new("libX11.so.6").ok()?;
                let xext = Library::new("libXext.so.6").ok()?;
                let query_ext: FShmQueryExtension = *xext.get(b"XShmQueryExtension\0").ok()?;
                if query_ext(display) == 0 {
                    return None;
                }
                let create_gc: FCreateGC = *x11.get(b"XCreateGC\0").ok()?;
                let free_gc: FFreeGC = *x11.get(b"XFreeGC\0").ok()?;
                let shm_create_image: FShmCreateImage = *xext.get(b"XShmCreateImage\0").ok()?;
                let shm_attach: FShmAttach = *xext.get(b"XShmAttach\0").ok()?;
                let shm_detach: FShmDetach = *xext.get(b"XShmDetach\0").ok()?;
                let shm_put: FShmPutImage = *xext.get(b"XShmPutImage\0").ok()?;
                let destroy_image: FDestroyImage = *x11.get(b"XDestroyImage\0").ok()?;
                let flush: FFlush = *x11.get(b"XFlush\0").ok()?;
                let default_screen: FDefaultScreen = *x11.get(b"XDefaultScreen\0").ok()?;
                let default_visual: FDefaultVisual = *x11.get(b"XDefaultVisual\0").ok()?;
                let default_depth: FDefaultDepth = *x11.get(b"XDefaultDepth\0").ok()?;

                let screen = default_screen(display);
                let visual = default_visual(display, screen);
                let depth = default_depth(display, screen);
                let gc = create_gc(display, window_xid, 0, std::ptr::null_mut());
                if gc.is_null() {
                    return None;
                }

                let mut shminfo = Box::new(XShmSegmentInfo {
                    shmseg: 0,
                    id: 0,
                    _pad0: 0,
                    shmaddr: std::ptr::null_mut(),
                    read_only: 0,
                    _pad1: 0,
                });
                // format 2 == ZPixmap
                let image = shm_create_image(
                    display,
                    visual,
                    depth,
                    2,
                    std::ptr::null_mut(),
                    shminfo.as_mut(),
                    width as u32,
                    height as u32,
                );
                if image.is_null() {
                    free_gc(display, gc);
                    return None;
                }
                let bytes = ((*image).bytes_per_line as usize) * ((*image).height as usize);
                let shmid = shmget(IPC_PRIVATE, bytes, IPC_CREAT | 0o600);
                if shmid < 0 {
                    destroy_image(image);
                    free_gc(display, gc);
                    return None;
                }
                let addr = shmat(shmid, std::ptr::null(), 0);
                if addr.is_null() || addr == usize::MAX as *mut c_void {
                    shmctl(shmid, IPC_RMID, std::ptr::null_mut());
                    destroy_image(image);
                    free_gc(display, gc);
                    return None;
                }
                (*image).data = addr;
                shminfo.id = shmid;
                shminfo.shmaddr = addr;
                shminfo.read_only = 0;
                if shm_attach(display, shminfo.as_mut()) == 0 {
                    shmdt(addr as *const c_void);
                    shmctl(shmid, IPC_RMID, std::ptr::null_mut());
                    destroy_image(image);
                    free_gc(display, gc);
                    return None;
                }
                let stride = (*image).bytes_per_line as usize / 4;
                let total = stride * height;
                let buf = std::slice::from_raw_parts_mut(addr as *mut u32, total);
                buf.fill(0); // letterbox bars stay zero across frames
                Some(Self {
                    _libx11: x11,
                    _libxext: xext,
                    display,
                    window: window_xid,
                    gc,
                    image,
                    shminfo,
                    shmid,
                    shmaddr: addr,
                    w: width,
                    h: height,
                    stride,
                    f_shmdetach: shm_detach,
                    f_shmput: shm_put,
                    f_destroy: destroy_image,
                    f_freegc: free_gc,
                    f_flush: flush,
                })
            }
        }

        #[inline]
        pub fn stride(&self) -> usize {
            self.stride
        }

        #[inline]
        pub fn pixels(&mut self) -> &mut [u32] {
            unsafe {
                std::slice::from_raw_parts_mut(self.shmaddr as *mut u32, self.stride * self.h)
            }
        }

        #[inline]
        pub fn present(&self) {
            unsafe {
                (self.f_shmput)(
                    self.display,
                    self.window,
                    self.gc,
                    self.image,
                    0,
                    0,
                    0,
                    0,
                    self.w as u32,
                    self.h as u32,
                    0,
                );
                (self.f_flush)(self.display);
            }
        }
    }

    impl Drop for X11Shm {
        fn drop(&mut self) {
            unsafe {
                (self.f_shmdetach)(self.display, self.shminfo.as_mut());
                (self.f_destroy)(self.image);
                (self.f_freegc)(self.display, self.gc);
                shmdt(self.shmaddr as *const c_void);
                shmctl(self.shmid, IPC_RMID, std::ptr::null_mut());
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use minifb::Window;

    /// Unavailable outside Linux/X11: the caller falls back to minifb.
    pub struct X11Shm {
        pub w: usize,
        pub h: usize,
    }

    impl X11Shm {
        pub fn new(_window: &Window, _width: usize, _height: usize) -> Option<Self> {
            None
        }
        pub fn stride(&self) -> usize {
            0
        }
        pub fn pixels(&mut self) -> &mut [u32] {
            &mut []
        }
        pub fn present(&self) {}
    }
}

pub use imp::X11Shm;
