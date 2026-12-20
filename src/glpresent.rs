//! GPU presentation through EGL + OpenGL ES 2 on the X11/XWayland window.
//!
//! The game's canvas is only 320x200/240, but the fullscreen window on a
//! HiDPI desktop is millions of pixels.  Scaling that on the CPU and shipping
//! a window-sized frame to the X server every frame is what made fullscreen
//! slow.  Instead this uploads the 320x200 canvas as a texture (a few hundred
//! KB) and lets the GPU stretch it to the letterboxed 4:3 rectangle.
//!
//! minifb stays in charge of the window and input; we only replace the pixel
//! transfer with `eglSwapBuffers`.  If EGL/GLES is unavailable the caller
//! falls back to the software paths.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_char, c_void, CString};
    use libloading::Library;
    use minifb::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    // ---- EGL constants ----
    const EGL_OPENGL_ES_API: i32 = 0x30A0;
    const EGL_SURFACE_TYPE: i32 = 0x3033;
    const EGL_WINDOW_BIT: i32 = 0x0004;
    const EGL_RENDERABLE_TYPE: i32 = 0x3040;
    const EGL_OPENGL_ES2_BIT: i32 = 0x0004;
    const EGL_RED_SIZE: i32 = 0x3024;
    const EGL_GREEN_SIZE: i32 = 0x3023;
    const EGL_BLUE_SIZE: i32 = 0x3022;
    const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
    const EGL_NONE: i32 = 0x3038;
    const EGL_PLATFORM_X11_KHR: i32 = 0x31D5;

    // ---- GLES2 constants ----
    const GL_VERTEX_SHADER: u32 = 0x8B31;
    const GL_FRAGMENT_SHADER: u32 = 0x8B30;
    const GL_COMPILE_STATUS: u32 = 0x8B81;
    const GL_LINK_STATUS: u32 = 0x8B82;
    const GL_TEXTURE_2D: u32 = 0x0DE1;
    const GL_RGBA: u32 = 0x1908;
    const GL_UNSIGNED_BYTE: u32 = 0x1401;
    const GL_FLOAT: u32 = 0x1406;
    const GL_NEAREST: i32 = 0x2600;
    const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
    const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
    const GL_TEXTURE_WRAP_S: u32 = 0x2802;
    const GL_TEXTURE_WRAP_T: u32 = 0x2803;
    const GL_CLAMP_TO_EDGE: i32 = 0x812F;
    const GL_ARRAY_BUFFER: u32 = 0x8892;
    const GL_STATIC_DRAW: u32 = 0x88E4;
    const GL_TRIANGLE_STRIP: u32 = 0x0005;
    const GL_COLOR_BUFFER_BIT: u32 = 0x4000;

    const VS_SRC: &str = "\
attribute vec2 a_pos;
attribute vec2 a_uv;
uniform vec4 u_rect; // x0, x1, y_top, y_bottom in NDC
varying vec2 v_uv;
void main() {
    float x = a_pos.x < 0.0 ? u_rect.x : u_rect.y;
    float y = a_pos.y > 0.0 ? u_rect.z : u_rect.w;
    gl_Position = vec4(x, y, 0.0, 1.0);
    v_uv = a_uv;
}
";

    // The canvas u32 pixel 0x00RRGGBB is uploaded as RGBA bytes, which on a
    // little-endian machine arrive as B,G,R,0; swap R/B back in the shader.
    const FS_SRC: &str = "\
precision mediump float;
varying vec2 v_uv;
uniform sampler2D u_tex;
void main() {
    vec4 c = texture2D(u_tex, v_uv);
    gl_FragColor = vec4(c.b, c.g, c.r, 1.0);
}
";

    // x, y, u, v for the four corners of a triangle strip: TL, TR, BL, BR.
    const QUAD: [f32; 16] = [
        -1.0, 1.0, 0.0, 0.0,
        1.0, 1.0, 1.0, 0.0,
        -1.0, -1.0, 0.0, 1.0,
        1.0, -1.0, 1.0, 1.0,
    ];

    type FEglGetDisplay = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type FEglGetPlatformDisplay =
        unsafe extern "C" fn(i32, *mut c_void, *const i32) -> *mut c_void;
    type FEglInitialize = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> i32;
    type FEglBindAPI = unsafe extern "C" fn(i32) -> i32;
    type FEglChooseConfig =
        unsafe extern "C" fn(*mut c_void, *const i32, *mut *mut c_void, i32, *mut i32) -> i32;
    type FEglCreateWindowSurface =
        unsafe extern "C" fn(*mut c_void, *mut c_void, u64, *const i32) -> *mut c_void;
    type FEglCreateContext =
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const i32) -> *mut c_void;
    type FEglMakeCurrent =
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> i32;
    type FEglSwapBuffers = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
    type FEglDestroySurface = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
    type FEglDestroyContext = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
    type FEglSwapInterval = unsafe extern "C" fn(*mut c_void, i32) -> i32;
    type FEglTerminate = unsafe extern "C" fn(*mut c_void) -> i32;

    type FViewport = unsafe extern "C" fn(i32, i32, i32, i32);
    type FClearColor = unsafe extern "C" fn(f32, f32, f32, f32);
    type FClear = unsafe extern "C" fn(u32);
    type FCreateShader = unsafe extern "C" fn(u32) -> u32;
    type FShaderSource =
        unsafe extern "C" fn(u32, i32, *const *const c_char, *const i32);
    type FCompileShader = unsafe extern "C" fn(u32);
    type FGetShaderiv = unsafe extern "C" fn(u32, u32, *mut i32);
    type FGetShaderInfoLog = unsafe extern "C" fn(u32, i32, *mut i32, *mut c_char);
    type FCreateProgram = unsafe extern "C" fn() -> u32;
    type FAttachShader = unsafe extern "C" fn(u32, u32);
    type FBindAttribLocation = unsafe extern "C" fn(u32, u32, *const c_char);
    type FLinkProgram = unsafe extern "C" fn(u32);
    type FGetProgramiv = unsafe extern "C" fn(u32, u32, *mut i32);
    type FGetProgramInfoLog = unsafe extern "C" fn(u32, i32, *mut i32, *mut c_char);
    type FGetUniformLocation = unsafe extern "C" fn(u32, *const c_char) -> i32;
    type FUseProgram = unsafe extern "C" fn(u32);
    type FGenTextures = unsafe extern "C" fn(i32, *mut u32);
    type FBindTexture = unsafe extern "C" fn(u32, u32);
    type FTexParameteri = unsafe extern "C" fn(u32, u32, i32);
    type FTexImage2D = unsafe extern "C" fn(
        u32, i32, i32, i32, i32, i32, u32, u32, *const c_void,
    );
    type FTexSubImage2D = unsafe extern "C" fn(
        u32, i32, i32, i32, i32, i32, u32, u32, *const c_void,
    );
    type FGenBuffers = unsafe extern "C" fn(i32, *mut u32);
    type FBindBuffer = unsafe extern "C" fn(u32, u32);
    type FBufferData = unsafe extern "C" fn(u32, isize, *const c_void, u32);
    type FEnableVertexAttribArray = unsafe extern "C" fn(u32);
    type FVertexAttribPointer =
        unsafe extern "C" fn(u32, i32, u32, u8, i32, *const c_void);
    type FUniform1i = unsafe extern "C" fn(i32, i32);
    type FUniform4f = unsafe extern "C" fn(i32, f32, f32, f32, f32);
    type FDrawArrays = unsafe extern "C" fn(u32, i32, i32);

    pub struct GpuPresenter {
        _libegl: Library,
        _libgles: Library,
        window_xid: u64,
        egl_display: *mut c_void,
        egl_config: *mut c_void,
        egl_surface: *mut c_void,
        egl_context: *mut c_void,
        pub w: usize,
        pub h: usize,
        egl_make_current: FEglMakeCurrent,
        egl_swap_buffers: FEglSwapBuffers,
        egl_create_window_surface: FEglCreateWindowSurface,
        egl_destroy_surface: FEglDestroySurface,
        egl_destroy_context: FEglDestroyContext,
        egl_terminate: FEglTerminate,
        gl_viewport: FViewport,
        gl_clear_color: FClearColor,
        gl_clear: FClear,
        gl_use_program: FUseProgram,
        gl_bind_texture: FBindTexture,
        gl_tex_image_2d: FTexImage2D,
        gl_tex_sub_image_2d: FTexSubImage2D,
        gl_uniform_4f: FUniform4f,
        gl_draw_arrays: FDrawArrays,
        program: u32,
        texture: u32,
        rect_loc: i32,
        tex_w: usize,
        tex_h: usize,
    }

    unsafe fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Option<T> {
        lib.get(name).ok().map(|s| *s)
    }

    impl GpuPresenter {
        pub fn new(window: &Window, width: usize, height: usize) -> Option<Self> {
            if width == 0 || height == 0 {
                return None;
            }
            let display_ptr = match window.display_handle().ok()?.as_raw() {
                RawDisplayHandle::Xlib(h) => h.display?.as_ptr(),
                _ => return None,
            };
            let window_xid = match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Xlib(h) => h.window,
                _ => return None,
            };
            if display_ptr.is_null() || window_xid == 0 {
                return None;
            }
            unsafe {
                let libegl = Library::new("libEGL.so.1").ok()?;
                let libgles = Library::new("libGLESv2.so.2").ok()?;

                let egl_get_display: FEglGetDisplay = load_sym(&libegl, b"eglGetDisplay\0")?;
                let egl_get_platform_display: Option<FEglGetPlatformDisplay> =
                    load_sym(&libegl, b"eglGetPlatformDisplay\0");
                let egl_initialize: FEglInitialize = load_sym(&libegl, b"eglInitialize\0")?;
                let egl_bind_api: FEglBindAPI = load_sym(&libegl, b"eglBindAPI\0")?;
                let egl_choose_config: FEglChooseConfig = load_sym(&libegl, b"eglChooseConfig\0")?;
                let egl_create_window_surface: FEglCreateWindowSurface =
                    load_sym(&libegl, b"eglCreateWindowSurface\0")?;
                let egl_create_context: FEglCreateContext =
                    load_sym(&libegl, b"eglCreateContext\0")?;
                let egl_make_current: FEglMakeCurrent = load_sym(&libegl, b"eglMakeCurrent\0")?;
                let egl_swap_buffers: FEglSwapBuffers = load_sym(&libegl, b"eglSwapBuffers\0")?;
                let egl_destroy_surface: FEglDestroySurface =
                    load_sym(&libegl, b"eglDestroySurface\0")?;
                let egl_destroy_context: FEglDestroyContext =
                    load_sym(&libegl, b"eglDestroyContext\0")?;
                let egl_swap_interval: FEglSwapInterval = load_sym(&libegl, b"eglSwapInterval\0")?;
                let egl_terminate: FEglTerminate = load_sym(&libegl, b"eglTerminate\0")?;

                let gl_viewport: FViewport = load_sym(&libgles, b"glViewport\0")?;
                let gl_clear_color: FClearColor = load_sym(&libgles, b"glClearColor\0")?;
                let gl_clear: FClear = load_sym(&libgles, b"glClear\0")?;
                let gl_create_shader: FCreateShader = load_sym(&libgles, b"glCreateShader\0")?;
                let gl_shader_source: FShaderSource = load_sym(&libgles, b"glShaderSource\0")?;
                let gl_compile_shader: FCompileShader = load_sym(&libgles, b"glCompileShader\0")?;
                let gl_get_shaderiv: FGetShaderiv = load_sym(&libgles, b"glGetShaderiv\0")?;
                let gl_get_shader_info_log: FGetShaderInfoLog =
                    load_sym(&libgles, b"glGetShaderInfoLog\0")?;
                let gl_create_program: FCreateProgram = load_sym(&libgles, b"glCreateProgram\0")?;
                let gl_attach_shader: FAttachShader = load_sym(&libgles, b"glAttachShader\0")?;
                let gl_bind_attrib_location: FBindAttribLocation =
                    load_sym(&libgles, b"glBindAttribLocation\0")?;
                let gl_link_program: FLinkProgram = load_sym(&libgles, b"glLinkProgram\0")?;
                let gl_get_programiv: FGetProgramiv = load_sym(&libgles, b"glGetProgramiv\0")?;
                let gl_get_program_info_log: FGetProgramInfoLog =
                    load_sym(&libgles, b"glGetProgramInfoLog\0")?;
                let gl_get_uniform_location: FGetUniformLocation =
                    load_sym(&libgles, b"glGetUniformLocation\0")?;
                let gl_use_program: FUseProgram = load_sym(&libgles, b"glUseProgram\0")?;
                let gl_gen_textures: FGenTextures = load_sym(&libgles, b"glGenTextures\0")?;
                let gl_bind_texture: FBindTexture = load_sym(&libgles, b"glBindTexture\0")?;
                let gl_tex_parameteri: FTexParameteri = load_sym(&libgles, b"glTexParameteri\0")?;
                let gl_tex_image_2d: FTexImage2D = load_sym(&libgles, b"glTexImage2D\0")?;
                let gl_tex_sub_image_2d: FTexSubImage2D =
                    load_sym(&libgles, b"glTexSubImage2D\0")?;
                let gl_gen_buffers: FGenBuffers = load_sym(&libgles, b"glGenBuffers\0")?;
                let gl_bind_buffer: FBindBuffer = load_sym(&libgles, b"glBindBuffer\0")?;
                let gl_buffer_data: FBufferData = load_sym(&libgles, b"glBufferData\0")?;
                let gl_enable_vertex_attrib_array: FEnableVertexAttribArray =
                    load_sym(&libgles, b"glEnableVertexAttribArray\0")?;
                let gl_vertex_attrib_pointer: FVertexAttribPointer =
                    load_sym(&libgles, b"glVertexAttribPointer\0")?;
                let gl_uniform_1i: FUniform1i = load_sym(&libgles, b"glUniform1i\0")?;
                let gl_uniform_4f: FUniform4f = load_sym(&libgles, b"glUniform4f\0")?;
                let gl_draw_arrays: FDrawArrays = load_sym(&libgles, b"glDrawArrays\0")?;

                // Explicit X11 platform: when WAYLAND_DISPLAY is also set,
                // eglGetDisplay() can mistake the Xlib Display* for a
                // wl_display* and pick the Wayland backend.
                let egl_display = match egl_get_platform_display {
                    Some(f) => f(EGL_PLATFORM_X11_KHR, display_ptr, std::ptr::null()),
                    None => egl_get_display(display_ptr),
                };
                if egl_display.is_null() {
                    return None;
                }
                let mut major = 0;
                let mut minor = 0;
                if egl_initialize(egl_display, &mut major, &mut minor) == 0 {
                    return None;
                }
                if egl_bind_api(EGL_OPENGL_ES_API) == 0 {
                    egl_terminate(egl_display);
                    return None;
                }
                let config_attribs = [
                    EGL_SURFACE_TYPE,
                    EGL_WINDOW_BIT,
                    EGL_RENDERABLE_TYPE,
                    EGL_OPENGL_ES2_BIT,
                    EGL_RED_SIZE,
                    8,
                    EGL_GREEN_SIZE,
                    8,
                    EGL_BLUE_SIZE,
                    8,
                    EGL_NONE,
                ];
                let mut configs = [std::ptr::null_mut::<c_void>(); 4];
                let mut num_configs = 0;
                if egl_choose_config(
                    egl_display,
                    config_attribs.as_ptr(),
                    configs.as_mut_ptr(),
                    4,
                    &mut num_configs,
                ) == 0
                    || num_configs < 1
                    || configs[0].is_null()
                {
                    egl_terminate(egl_display);
                    return None;
                }
                let config = configs[0];
                let egl_surface = egl_create_window_surface(
                    egl_display,
                    config,
                    window_xid,
                    std::ptr::null(),
                );
                if egl_surface.is_null() {
                    egl_terminate(egl_display);
                    return None;
                }
                let ctx_attribs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
                let egl_context = egl_create_context(
                    egl_display,
                    config,
                    std::ptr::null_mut(),
                    ctx_attribs.as_ptr(),
                );
                if egl_context.is_null() {
                    egl_destroy_surface(egl_display, egl_surface);
                    egl_terminate(egl_display);
                    return None;
                }
                if egl_make_current(egl_display, egl_surface, egl_surface, egl_context) == 0 {
                    egl_destroy_context(egl_display, egl_context);
                    egl_destroy_surface(egl_display, egl_surface);
                    egl_terminate(egl_display);
                    return None;
                }
                egl_swap_interval(egl_display, 0);

                // Compile shaders.
                let compile = |kind: u32, src: &str| -> Option<u32> {
                    let shader = gl_create_shader(kind);
                    if shader == 0 {
                        return None;
                    }
                    let csrc = CString::new(src).ok()?;
                    let ptr = csrc.as_ptr();
                    gl_shader_source(shader, 1, &ptr, std::ptr::null());
                    gl_compile_shader(shader);
                    let mut ok = 0;
                    gl_get_shaderiv(shader, GL_COMPILE_STATUS, &mut ok);
                    if ok == 0 {
                        let mut buf = [0u8; 512];
                        let mut len = 0;
                        gl_get_shader_info_log(shader, 512, &mut len, buf.as_mut_ptr() as *mut c_char);
                        let msg = String::from_utf8_lossy(&buf[..len.max(0) as usize]);
                        eprintln!("GLSL compile error: {}", msg);
                        return None;
                    }
                    Some(shader)
                };
                let vs = compile(GL_VERTEX_SHADER, VS_SRC)?;
                let fs = compile(GL_FRAGMENT_SHADER, FS_SRC)?;
                let program = gl_create_program();
                if program == 0 {
                    return None;
                }
                gl_attach_shader(program, vs);
                gl_attach_shader(program, fs);
                let a_pos = CString::new("a_pos").unwrap();
                let a_uv = CString::new("a_uv").unwrap();
                gl_bind_attrib_location(program, 0, a_pos.as_ptr());
                gl_bind_attrib_location(program, 1, a_uv.as_ptr());
                gl_link_program(program);
                let mut linked = 0;
                gl_get_programiv(program, GL_LINK_STATUS, &mut linked);
                if linked == 0 {
                    let mut buf = [0u8; 512];
                    let mut len = 0;
                    gl_get_program_info_log(program, 512, &mut len, buf.as_mut_ptr() as *mut c_char);
                    eprintln!(
                        "GLSL link error: {}",
                        String::from_utf8_lossy(&buf[..len.max(0) as usize])
                    );
                    return None;
                }
                let rect_name = CString::new("u_rect").unwrap();
                let tex_name = CString::new("u_tex").unwrap();
                let rect_loc = gl_get_uniform_location(program, rect_name.as_ptr());
                let tex_loc = gl_get_uniform_location(program, tex_name.as_ptr());
                if rect_loc < 0 || tex_loc < 0 {
                    return None;
                }

                // One quad, uploaded once.
                let mut vbo = 0u32;
                gl_gen_buffers(1, &mut vbo);
                gl_bind_buffer(GL_ARRAY_BUFFER, vbo);
                gl_buffer_data(
                    GL_ARRAY_BUFFER,
                    (QUAD.len() * 4) as isize,
                    QUAD.as_ptr() as *const c_void,
                    GL_STATIC_DRAW,
                );
                gl_enable_vertex_attrib_array(0);
                gl_enable_vertex_attrib_array(1);
                gl_vertex_attrib_pointer(0, 2, GL_FLOAT, 0, 16, std::ptr::null());
                gl_vertex_attrib_pointer(1, 2, GL_FLOAT, 0, 16, 8usize as *const c_void);

                // One texture, reused every frame.
                let mut texture = 0u32;
                gl_gen_textures(1, &mut texture);
                gl_bind_texture(GL_TEXTURE_2D, texture);
                gl_tex_parameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
                gl_tex_parameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
                gl_tex_parameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                gl_tex_parameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);

                gl_use_program(program);
                gl_uniform_1i(tex_loc, 0);

                Some(Self {
                    _libegl: libegl,
                    _libgles: libgles,
                    window_xid,
                    egl_display,
                    egl_config: config,
                    egl_surface,
                    egl_context,
                    w: width,
                    h: height,
                    egl_make_current,
                    egl_swap_buffers,
                    egl_create_window_surface,
                    egl_destroy_surface,
                    egl_destroy_context,
                    egl_terminate,
                    gl_viewport,
                    gl_clear_color,
                    gl_clear,
                    gl_use_program,
                    gl_bind_texture,
                    gl_tex_image_2d,
                    gl_tex_sub_image_2d,
                    gl_uniform_4f,
                    gl_draw_arrays,
                    program,
                    texture,
                    rect_loc,
                    tex_w: 0,
                    tex_h: 0,
                })
            }
        }

        /// Resize the EGL window surface when the window size changed.
        pub fn ensure_size(&mut self, width: usize, height: usize) -> bool {
            if width == 0 || height == 0 {
                return false;
            }
            if self.w == width && self.h == height {
                return true;
            }
            unsafe {
                (self.egl_make_current)(
                    self.egl_display,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                (self.egl_destroy_surface)(self.egl_display, self.egl_surface);
                let surface = (self.egl_create_window_surface)(
                    self.egl_display,
                    self.egl_config,
                    self.window_xid,
                    std::ptr::null(),
                );
                if surface.is_null() {
                                        return false;
                }
                self.egl_surface = surface;
                if (self.egl_make_current)(
                    self.egl_display,
                    self.egl_surface,
                    self.egl_surface,
                    self.egl_context,
                ) == 0
                {
                                        return false;
                }
                                self.w = width;
                self.h = height;
            }
            true
        }

        /// Upload the canvas as a texture and draw it letterboxed 4:3.
        pub fn present(&mut self, canvas: &[u32], canvas_w: usize, canvas_h: usize, rect: (usize, usize, usize, usize)) {
            let (rx, ry, rw, rh) = rect;
            let (win_w, win_h) = (self.w, self.h);
            unsafe {
                (self.gl_viewport)(0, 0, win_w as i32, win_h as i32);
                (self.gl_clear_color)(0.0, 0.0, 0.0, 1.0);
                (self.gl_clear)(GL_COLOR_BUFFER_BIT);
                (self.gl_use_program)(self.program);
                (self.gl_bind_texture)(GL_TEXTURE_2D, self.texture);
                // Re-specifying texture storage every frame (glTexImage2D)
                // can stall some GL drivers; allocate only when the canvas
                // size changes (200 vs 240 lines), otherwise update in place.
                if self.tex_w != canvas_w || self.tex_h != canvas_h {
                    (self.gl_tex_image_2d)(
                        GL_TEXTURE_2D,
                        0,
                        GL_RGBA as i32,
                        canvas_w as i32,
                        canvas_h as i32,
                        0,
                        GL_RGBA,
                        GL_UNSIGNED_BYTE,
                        canvas.as_ptr() as *const c_void,
                    );
                    self.tex_w = canvas_w;
                    self.tex_h = canvas_h;
                } else {
                    (self.gl_tex_sub_image_2d)(
                        GL_TEXTURE_2D,
                        0,
                        0,
                        0,
                        canvas_w as i32,
                        canvas_h as i32,
                        GL_RGBA,
                        GL_UNSIGNED_BYTE,
                        canvas.as_ptr() as *const c_void,
                    );
                }
                let x0 = 2.0 * rx as f32 / win_w as f32 - 1.0;
                let x1 = 2.0 * (rx + rw) as f32 / win_w as f32 - 1.0;
                let y_top = 1.0 - 2.0 * ry as f32 / win_h as f32;
                let y_bot = 1.0 - 2.0 * (ry + rh) as f32 / win_h as f32;
                (self.gl_uniform_4f)(self.rect_loc, x0, x1, y_top, y_bot);
                (self.gl_draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
                (self.egl_swap_buffers)(self.egl_display, self.egl_surface);
            }
        }
    }

    impl Drop for GpuPresenter {
        fn drop(&mut self) {
            unsafe {
                (self.egl_make_current)(
                    self.egl_display,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                (self.egl_destroy_context)(self.egl_display, self.egl_context);
                (self.egl_destroy_surface)(self.egl_display, self.egl_surface);
                (self.egl_terminate)(self.egl_display);
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use minifb::Window;

    pub struct GpuPresenter;

    impl GpuPresenter {
        pub fn new(_window: &Window, _width: usize, _height: usize) -> Option<Self> {
            None
        }
        pub fn ensure_size(&mut self, _width: usize, _height: usize) -> bool {
            false
        }
        pub fn present(&mut self, _canvas: &[u32], _canvas_w: usize, _canvas_h: usize, _rect: (usize, usize, usize, usize)) {}
    }
}

pub use imp::GpuPresenter;
