//! OS-agnostic OpenGL 2D presenter shared by host window backends.
//! Loads GL 2.0+ entry points dynamically through a caller-supplied loader
//! closure (zero external crates, zero CPU/PC/DOS dependencies).

use crate::dine_surface::{DirtyRegion, PixelFormat, Surface, VideoFormat, VideoOverlay};
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE_2D: u32 = 0x0DE1;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE0: u32 = 0x84C0;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE1: u32 = 0x84C1;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE2: u32 = 0x84C2;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE_WRAP_S: u32 = 0x2802;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_TEXTURE_WRAP_T: u32 = 0x2803;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_CLAMP_TO_EDGE: i32 = 0x812F;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_NEAREST: i32 = 0x2600;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) const GL_LINEAR: i32 = 0x2601;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_COLOR_BUFFER_BIT: u32 = 0x0000_4000;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_TRIANGLE_STRIP: u32 = 0x0005;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_DEPTH_TEST: u32 = 0x0B71;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_BLEND: u32 = 0x0BE2;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_SCISSOR_TEST: u32 = 0x0C11;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_UNPACK_ROW_LENGTH: u32 = 0x0CF2;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_UNSIGNED_BYTE: u32 = 0x1401;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_FLOAT: u32 = 0x1406;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_UNSIGNED_SHORT_5_6_5: u32 = 0x8363;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_RED: u32 = 0x1903;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_RGB: u32 = 0x1907;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_RGBA: u32 = 0x1908;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_LUMINANCE: u32 = 0x1909;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_BGRA: u32 = 0x80E1;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_RGB8: i32 = 0x8051;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_RGBA8: i32 = 0x8058;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_R8: i32 = 0x8229;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_ARRAY_BUFFER: u32 = 0x8892;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_STATIC_DRAW: u32 = 0x88E4;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_FRAGMENT_SHADER: u32 = 0x8B30;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_VERTEX_SHADER: u32 = 0x8B31;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_COMPILE_STATUS: u32 = 0x8B81;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_LINK_STATUS: u32 = 0x8B82;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_INFO_LOG_LENGTH: u32 = 0x8B84;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_RENDERER: u32 = 0x1F01;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const GL_VERSION: u32 = 0x1F02;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const TAG_RGB32_OR_BGRX: u8 = 1;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const TAG_RGB565: u8 = 2;
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const TAG_INDEXED8: u8 = 3;

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const VERTEX_SHADER_SRC: &str = "\
#version 120
attribute vec2 a_pos;
attribute vec2 a_uv;
varying vec2 v_uv;
void main() {
    gl_Position = vec4(a_pos, 0.0, 1.0);
    v_uv = a_uv;
}
";

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const DIRECT_FRAG_SRC: &str = "\
#version 120
uniform sampler2D u_tex;
varying vec2 v_uv;
void main() {
    gl_FragColor = vec4(texture2D(u_tex, v_uv).rgb, 1.0);
}
";

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const INDEXED_FRAG_SRC: &str = "\
#version 120
uniform sampler2D u_tex;
uniform sampler2D u_palette;
varying vec2 v_uv;
void main() {
    float idx = texture2D(u_tex, v_uv).r;
    vec3 rgb = texture2D(u_palette, vec2((idx * 255.0 + 0.5) / 256.0, 0.5)).rgb;
    gl_FragColor = vec4(rgb, 1.0);
}
";

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const YUV_PLANAR_FRAG_SRC: &str = "\
#version 120
uniform sampler2D u_tex;
uniform sampler2D u_u;
uniform sampler2D u_v;
uniform sampler2D u_desktop;
uniform sampler2D u_colors;
uniform int u_key_mode;
uniform vec4 u_region;
varying vec2 v_uv;
void main() {
    if (u_key_mode != 0) {
        vec3 dst = texture2D(u_desktop, (gl_FragCoord.xy - u_region.xy) * u_region.zw).rgb;
        if (u_key_mode == 2)
            dst = texture2D(u_colors, vec2((dst.r * 255.0 + 0.5) / 256.0, 0.5)).rgb;
        if (dst.r < 0.999 || dst.g > 0.001 || dst.b < 0.999) {
            gl_FragColor = vec4(dst, 1.0);
            return;
        }
    }
    float y = texture2D(u_tex, v_uv).r;
    float u = texture2D(u_u, v_uv).r;
    float v = texture2D(u_v, v_uv).r;
    float c = max(y * 255.0 - 16.0, 0.0);
    float d = u * 255.0 - 128.0;
    float e = v * 255.0 - 128.0;
    vec3 rgb = vec3(
        (298.0 * c + 409.0 * e + 128.0) / 65280.0,
        (298.0 * c - 100.0 * d - 208.0 * e + 128.0) / 65280.0,
        (298.0 * c + 516.0 * d + 128.0) / 65280.0
    );
    gl_FragColor = vec4(clamp(rgb, 0.0, 1.0), 1.0);
}
";

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
const YUY2_FRAG_SRC: &str = "\
#version 120
uniform sampler2D u_tex;
uniform int u_width;
varying vec2 v_uv;
void main() {
    vec4 p = texture2D(u_tex, v_uv);
    float px = floor(v_uv.x * float(u_width));
    float y = (mod(px, 2.0) < 0.5) ? p.r : p.b;
    float u = p.g;
    float v = p.a;
    float c = max(y * 255.0 - 16.0, 0.0);
    float d = u * 255.0 - 128.0;
    float e = v * 255.0 - 128.0;
    vec3 rgb = vec3(
        (298.0 * c + 409.0 * e + 128.0) / 65280.0,
        (298.0 * c - 100.0 * d - 208.0 * e + 128.0) / 65280.0,
        (298.0 * c + 516.0 * d + 128.0) / 65280.0
    );
    gl_FragColor = vec4(clamp(rgb, 0.0, 1.0), 1.0);
}
";

/// Map a guest desktop overlay rectangle into OpenGL viewport coordinates.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn overlay_viewport(
    fw: i32,
    fh: i32,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    dst_x: usize,
    dst_y: usize,
    dst_w: usize,
    dst_h: usize,
) -> Option<(i32, i32, i32, i32)> {
    if fw <= 0 || fh <= 0 || vw <= 0 || vh <= 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let sx = f64::from(vw) / f64::from(fw);
    let sy = f64::from(vh) / f64::from(fh);
    let ox = vx + (dst_x as f64 * sx).round() as i32;
    let oy = vy + (dst_y as f64 * sy).round() as i32;
    let ow = (dst_x.saturating_add(dst_w) as f64 * sx).round() as i32 - (ox - vx);
    let oh = (dst_y.saturating_add(dst_h) as f64 * sy).round() as i32 - (oy - vy);
    if ow <= 0 || oh <= 0 {
        return None;
    }
    Some((ox, oy, ow, oh))
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoBackend {
    Auto,
    Gl,
    Gdi,
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn parse_video_backend(val: Option<&str>) -> VideoBackend {
    let Some(raw) = val else {
        return VideoBackend::Auto;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "gdi" | "software" | "sw" => VideoBackend::Gdi,
        "gl" | "opengl" | "gpu" => VideoBackend::Gl,
        _ => VideoBackend::Auto,
    }
}

/// Windows `wglGetProcAddress` may return small sentinel integers or `-1` on failure.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn wgl_proc_valid(ptr: *const c_void) -> bool {
    let addr = ptr as usize;
    !matches!(addr, 0 | 1 | 2 | 3) && addr != usize::MAX
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn parse_gl_major_version(version: &str) -> u32 {
    let trimmed = version.trim_start();
    let digits_len = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits_len == 0 {
        return 0;
    }
    trimmed[..digits_len].parse::<u32>().unwrap_or(0)
}

/// Convert a top-left Win32/surface viewport into OpenGL's bottom-left origin.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn gl_viewport(
    _client_w: i32,
    client_h: i32,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
) -> (i32, i32, i32, i32) {
    (
        vx,
        client_h.saturating_sub(vy.saturating_add(vh)),
        vw.max(0),
        vh.max(0),
    )
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn clamp_dirty_rows(height: usize, first: usize, count: usize) -> Option<(usize, usize)> {
    if count == 0 || first >= height {
        return None;
    }
    Some((first, count.min(height - first)))
}

/// Choose `(GL_UNPACK_ALIGNMENT, GL_UNPACK_ROW_LENGTH)` for a row stride in bytes.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn unpack_params(width: usize, stride: usize, bpp: usize) -> (i32, i32) {
    let packed_4 = width.saturating_mul(bpp).saturating_add(3) & !3;
    if stride == packed_4 {
        (4, 0)
    } else if bpp > 0 && stride % bpp == 0 {
        (1, (stride / bpp) as i32)
    } else {
        (1, 0)
    }
}

/// Select `GL_NEAREST` or `GL_LINEAR`. Indexed palette textures always use
/// `GL_NEAREST` so indices are never interpolated.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) fn screen_filter(
    indexed: bool,
    free_scaling: bool,
    fw: i32,
    fh: i32,
    vw: i32,
    vh: i32,
) -> i32 {
    if indexed {
        return GL_NEAREST;
    }
    let exact_int = !free_scaling
        && fw > 0
        && fh > 0
        && vw >= fw
        && vh >= fh
        && vw % fw == 0
        && vh % fh == 0;
    if exact_int {
        GL_NEAREST
    } else if free_scaling || (fw > 0 && fh > 0 && (vw < fw || vh < fh)) {
        GL_LINEAR
    } else {
        GL_NEAREST
    }
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
struct GlApi {
    // Core 1.1
    viewport: unsafe extern "system" fn(i32, i32, i32, i32),
    clear_color: unsafe extern "system" fn(f32, f32, f32, f32),
    clear: unsafe extern "system" fn(u32),
    disable: unsafe extern "system" fn(u32),
    gen_textures: unsafe extern "system" fn(i32, *mut u32),
    delete_textures: unsafe extern "system" fn(i32, *const u32),
    bind_texture: unsafe extern "system" fn(u32, u32),
    tex_parameter_i: unsafe extern "system" fn(u32, u32, i32),
    pixel_store_i: unsafe extern "system" fn(u32, i32),
    tex_image_2d: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    tex_sub_image_2d: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    draw_arrays: unsafe extern "system" fn(u32, i32, i32),
    get_string: unsafe extern "system" fn(u32) -> *const u8,
    get_error: unsafe extern "system" fn() -> u32,
    // GL 1.3+
    active_texture: unsafe extern "system" fn(u32),
    // GL 1.5+
    gen_buffers: unsafe extern "system" fn(i32, *mut u32),
    bind_buffer: unsafe extern "system" fn(u32, u32),
    buffer_data: unsafe extern "system" fn(u32, isize, *const c_void, u32),
    delete_buffers: unsafe extern "system" fn(i32, *const u32),
    // GL 2.0+
    create_shader: unsafe extern "system" fn(u32) -> u32,
    shader_source: unsafe extern "system" fn(u32, i32, *const *const c_char, *const i32),
    compile_shader: unsafe extern "system" fn(u32),
    get_shader_iv: unsafe extern "system" fn(u32, u32, *mut i32),
    get_shader_info_log: unsafe extern "system" fn(u32, i32, *mut i32, *mut c_char),
    delete_shader: unsafe extern "system" fn(u32),
    create_program: unsafe extern "system" fn() -> u32,
    attach_shader: unsafe extern "system" fn(u32, u32),
    link_program: unsafe extern "system" fn(u32),
    get_program_iv: unsafe extern "system" fn(u32, u32, *mut i32),
    get_program_info_log: unsafe extern "system" fn(u32, i32, *mut i32, *mut c_char),
    use_program: unsafe extern "system" fn(u32),
    delete_program: unsafe extern "system" fn(u32),
    get_uniform_location: unsafe extern "system" fn(u32, *const c_char) -> i32,
    uniform_4f: unsafe extern "system" fn(i32, f32, f32, f32, f32),
    uniform_1i: unsafe extern "system" fn(i32, i32),
    get_attrib_location: unsafe extern "system" fn(u32, *const c_char) -> i32,
    enable_vertex_attrib_array: unsafe extern "system" fn(u32),
    vertex_attrib_pointer: unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void),
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
impl GlApi {
    fn load(mut loader: impl FnMut(&str) -> *const c_void) -> Result<Self, String> {
        macro_rules! req {
            ($name:literal, $ty:ty) => {{
                let ptr = loader($name);
                if ptr.is_null() {
                    return Err(format!("missing OpenGL symbol {}", $name));
                }
                // Safety: caller's loader resolves the matching OpenGL symbol ABI.
                unsafe { std::mem::transmute::<*const c_void, $ty>(ptr) }
            }};
        }
        Ok(Self {
            viewport: req!("glViewport", unsafe extern "system" fn(i32, i32, i32, i32)),
            clear_color: req!("glClearColor", unsafe extern "system" fn(f32, f32, f32, f32)),
            clear: req!("glClear", unsafe extern "system" fn(u32)),
            disable: req!("glDisable", unsafe extern "system" fn(u32)),
            gen_textures: req!("glGenTextures", unsafe extern "system" fn(i32, *mut u32)),
            delete_textures: req!("glDeleteTextures", unsafe extern "system" fn(i32, *const u32)),
            bind_texture: req!("glBindTexture", unsafe extern "system" fn(u32, u32)),
            tex_parameter_i: req!("glTexParameteri", unsafe extern "system" fn(u32, u32, i32)),
            pixel_store_i: req!("glPixelStorei", unsafe extern "system" fn(u32, i32)),
            tex_image_2d: req!(
                "glTexImage2D",
                unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void)
            ),
            tex_sub_image_2d: req!(
                "glTexSubImage2D",
                unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void)
            ),
            draw_arrays: req!("glDrawArrays", unsafe extern "system" fn(u32, i32, i32)),
            get_string: req!("glGetString", unsafe extern "system" fn(u32) -> *const u8),
            get_error: req!("glGetError", unsafe extern "system" fn() -> u32),
            active_texture: req!("glActiveTexture", unsafe extern "system" fn(u32)),
            gen_buffers: req!("glGenBuffers", unsafe extern "system" fn(i32, *mut u32)),
            bind_buffer: req!("glBindBuffer", unsafe extern "system" fn(u32, u32)),
            buffer_data: req!(
                "glBufferData",
                unsafe extern "system" fn(u32, isize, *const c_void, u32)
            ),
            delete_buffers: req!("glDeleteBuffers", unsafe extern "system" fn(i32, *const u32)),
            create_shader: req!("glCreateShader", unsafe extern "system" fn(u32) -> u32),
            shader_source: req!(
                "glShaderSource",
                unsafe extern "system" fn(u32, i32, *const *const c_char, *const i32)
            ),
            compile_shader: req!("glCompileShader", unsafe extern "system" fn(u32)),
            get_shader_iv: req!("glGetShaderiv", unsafe extern "system" fn(u32, u32, *mut i32)),
            get_shader_info_log: req!(
                "glGetShaderInfoLog",
                unsafe extern "system" fn(u32, i32, *mut i32, *mut c_char)
            ),
            delete_shader: req!("glDeleteShader", unsafe extern "system" fn(u32)),
            create_program: req!("glCreateProgram", unsafe extern "system" fn() -> u32),
            attach_shader: req!("glAttachShader", unsafe extern "system" fn(u32, u32)),
            link_program: req!("glLinkProgram", unsafe extern "system" fn(u32)),
            get_program_iv: req!("glGetProgramiv", unsafe extern "system" fn(u32, u32, *mut i32)),
            get_program_info_log: req!(
                "glGetProgramInfoLog",
                unsafe extern "system" fn(u32, i32, *mut i32, *mut c_char)
            ),
            use_program: req!("glUseProgram", unsafe extern "system" fn(u32)),
            delete_program: req!("glDeleteProgram", unsafe extern "system" fn(u32)),
            get_uniform_location: req!(
                "glGetUniformLocation",
                unsafe extern "system" fn(u32, *const c_char) -> i32
            ),
            uniform_4f: req!("glUniform4f", unsafe extern "system" fn(i32, f32, f32, f32, f32)),
            uniform_1i: req!("glUniform1i", unsafe extern "system" fn(i32, i32)),
            get_attrib_location: req!(
                "glGetAttribLocation",
                unsafe extern "system" fn(u32, *const c_char) -> i32
            ),
            enable_vertex_attrib_array: req!(
                "glEnableVertexAttribArray",
                unsafe extern "system" fn(u32)
            ),
            vertex_attrib_pointer: req!(
                "glVertexAttribPointer",
                unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void)
            ),
        })
    }
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
struct ShaderProgram {
    program: u32,
    pos_loc: i32,
    uv_loc: i32,
    tex_loc: i32,
    palette_loc: i32,
    u_loc: i32,
    v_loc: i32,
    width_loc: i32,
    desktop_loc: i32,
    colors_loc: i32,
    key_mode_loc: i32,
    region_loc: i32,
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
fn gl_string(gl: &GlApi, name: u32) -> String {
    let ptr = unsafe { (gl.get_string)(name) };
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr.cast::<c_char>()) }
        .to_string_lossy()
        .into_owned()
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
fn compile_shader(gl: &GlApi, kind: u32, source: &str) -> Result<u32, String> {
    let csrc = CString::new(source).map_err(|_| "shader source contains NUL".to_string())?;
    let shader = unsafe { (gl.create_shader)(kind) };
    if shader == 0 {
        return Err("glCreateShader returned 0".to_string());
    }
    let ptr = csrc.as_ptr();
    let len = source.len() as i32;
    let mut status = 0i32;
    unsafe {
        (gl.shader_source)(shader, 1, &ptr, &len);
        (gl.compile_shader)(shader);
        (gl.get_shader_iv)(shader, GL_COMPILE_STATUS, &mut status);
    }
    if status == 0 {
        let mut log_len = 0i32;
        unsafe { (gl.get_shader_iv)(shader, GL_INFO_LOG_LENGTH, &mut log_len) };
        let cap = log_len.max(1) as usize;
        let mut buf = vec![0u8; cap];
        let mut written = 0i32;
        unsafe {
            (gl.get_shader_info_log)(shader, cap as i32, &mut written, buf.as_mut_ptr().cast());
            (gl.delete_shader)(shader);
        }
        buf.truncate(written.max(0) as usize);
        return Err(format!(
            "shader compile failed: {}",
            String::from_utf8_lossy(&buf).trim()
        ));
    }
    Ok(shader)
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
fn link_program(gl: &GlApi, vert_src: &str, frag_src: &str, indexed: bool) -> Result<ShaderProgram, String> {
    let vs = compile_shader(gl, GL_VERTEX_SHADER, vert_src)?;
    let fs = match compile_shader(gl, GL_FRAGMENT_SHADER, frag_src) {
        Ok(id) => id,
        Err(err) => {
            unsafe { (gl.delete_shader)(vs) };
            return Err(err);
        }
    };
    let program = unsafe { (gl.create_program)() };
    if program == 0 {
        unsafe {
            (gl.delete_shader)(vs);
            (gl.delete_shader)(fs);
        }
        return Err("glCreateProgram returned 0".to_string());
    }
    let mut status = 0i32;
    unsafe {
        (gl.attach_shader)(program, vs);
        (gl.attach_shader)(program, fs);
        (gl.link_program)(program);
        (gl.delete_shader)(vs);
        (gl.delete_shader)(fs);
        (gl.get_program_iv)(program, GL_LINK_STATUS, &mut status);
    }
    if status == 0 {
        let mut log_len = 0i32;
        unsafe { (gl.get_program_iv)(program, GL_INFO_LOG_LENGTH, &mut log_len) };
        let cap = log_len.max(1) as usize;
        let mut buf = vec![0u8; cap];
        let mut written = 0i32;
        unsafe {
            (gl.get_program_info_log)(program, cap as i32, &mut written, buf.as_mut_ptr().cast());
            (gl.delete_program)(program);
        }
        buf.truncate(written.max(0) as usize);
        return Err(format!(
            "program link failed: {}",
            String::from_utf8_lossy(&buf).trim()
        ));
    }
    let pos_loc = unsafe { (gl.get_attrib_location)(program, c"a_pos".as_ptr()) };
    let uv_loc = unsafe { (gl.get_attrib_location)(program, c"a_uv".as_ptr()) };
    let tex_loc = unsafe { (gl.get_uniform_location)(program, c"u_tex".as_ptr()) };
    let palette_loc = if indexed {
        unsafe { (gl.get_uniform_location)(program, c"u_palette".as_ptr()) }
    } else {
        -1
    };
    let u_loc = unsafe { (gl.get_uniform_location)(program, c"u_u".as_ptr()) };
    let v_loc = unsafe { (gl.get_uniform_location)(program, c"u_v".as_ptr()) };
    let width_loc = unsafe { (gl.get_uniform_location)(program, c"u_width".as_ptr()) };
    Ok(ShaderProgram {
        program,
        pos_loc,
        uv_loc,
        tex_loc,
        palette_loc,
        u_loc,
        v_loc,
        width_loc,
        desktop_loc: unsafe { (gl.get_uniform_location)(program, c"u_desktop".as_ptr()) },
        colors_loc: unsafe { (gl.get_uniform_location)(program, c"u_colors".as_ptr()) },
        key_mode_loc: unsafe { (gl.get_uniform_location)(program, c"u_key_mode".as_ptr()) },
        region_loc: unsafe { (gl.get_uniform_location)(program, c"u_region".as_ptr()) },
    })
}

/// Shared OpenGL 2D presenter. Caller guarantees the GL context is current
/// for every method call, including `destroy`.
#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
pub(crate) struct GlPresenter {
    gl: GlApi,
    direct: ShaderProgram,
    indexed: ShaderProgram,
    yuv_planar: Option<ShaderProgram>,
    yuy2: Option<ShaderProgram>,
    vbo: u32,
    screen_tex: u32,
    palette_tex: u32,
    overlay_y_tex: u32,
    overlay_u_tex: u32,
    overlay_v_tex: u32,
    overlay_key: Option<(u64, usize, usize, u8)>,
    use_r8: bool,
    tex_width: usize,
    tex_height: usize,
    tex_format_tag: u8,
    last_palette: Option<Box<[[u8; 4]; 256]>>,
    version: String,
    renderer: String,
}

#[cfg_attr(not(any(windows, all(unix, feature = "x11"), test)), allow(dead_code))]
impl GlPresenter {
    pub(crate) fn new(loader: impl FnMut(&str) -> *const c_void) -> Result<Self, String> {
        let gl = GlApi::load(loader)?;
        let version = gl_string(&gl, GL_VERSION);
        let renderer = gl_string(&gl, GL_RENDERER);
        let use_r8 = parse_gl_major_version(&version) >= 3;

        let direct = link_program(&gl, VERTEX_SHADER_SRC, DIRECT_FRAG_SRC, false)?;
        let indexed = match link_program(&gl, VERTEX_SHADER_SRC, INDEXED_FRAG_SRC, true) {
            Ok(p) => p,
            Err(err) => {
                unsafe { (gl.delete_program)(direct.program) };
                return Err(err);
            }
        };

        let quad: [f32; 16] = [
            -1.0,  1.0, 0.0, 0.0, // top-left -> row 0
            -1.0, -1.0, 0.0, 1.0, // bottom-left -> last row
             1.0,  1.0, 1.0, 0.0, // top-right -> row 0
             1.0, -1.0, 1.0, 1.0, // bottom-right -> last row
        ];
        let mut vbo = 0u32;
        let mut screen_tex = 0u32;
        let mut palette_tex = 0u32;
        let init_palette = [[0u8; 4]; 256];
        unsafe {
            (gl.gen_buffers)(1, &mut vbo);
            (gl.bind_buffer)(GL_ARRAY_BUFFER, vbo);
            (gl.buffer_data)(
                GL_ARRAY_BUFFER,
                std::mem::size_of_val(&quad) as isize,
                quad.as_ptr().cast(),
                GL_STATIC_DRAW,
            );

            (gl.gen_textures)(1, &mut screen_tex);
            (gl.bind_texture)(GL_TEXTURE_2D, screen_tex);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);

            (gl.gen_textures)(1, &mut palette_tex);
            (gl.bind_texture)(GL_TEXTURE_2D, palette_tex);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
            (gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, 4);
            (gl.pixel_store_i)(GL_UNPACK_ROW_LENGTH, 0);
            (gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA8,
                256,
                1,
                0,
                GL_BGRA,
                GL_UNSIGNED_BYTE,
                init_palette.as_ptr().cast(),
            );
            let _ = (gl.get_error)();
        }

        Ok(Self {
            gl,
            direct,
            indexed,
            yuv_planar: None,
            yuy2: None,
            vbo,
            screen_tex,
            palette_tex,
            overlay_y_tex: 0,
            overlay_u_tex: 0,
            overlay_v_tex: 0,
            overlay_key: None,
            use_r8,
            tex_width: 0,
            tex_height: 0,
            tex_format_tag: 0,
            last_palette: None,
            version,
            renderer,
        })
    }

    pub(crate) fn info(&self) -> (&str, &str) {
        (&self.version, &self.renderer)
    }

    #[allow(clippy::too_many_arguments)]
    fn upload_screen(
        &mut self,
        width: usize,
        height: usize,
        stride: usize,
        internal_format: i32,
        format: u32,
        ty: u32,
        bpp: usize,
        format_tag: u8,
        pixels: &[u8],
        dirty: DirtyRegion,
    ) {
        let (alignment, row_length) = unpack_params(width, stride, bpp);
        let reallocate = self.tex_width != width
            || self.tex_height != height
            || self.tex_format_tag != format_tag;
        unsafe {
            (self.gl.active_texture)(GL_TEXTURE0);
            (self.gl.bind_texture)(GL_TEXTURE_2D, self.screen_tex);
            if reallocate {
                (self.gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, alignment);
                (self.gl.pixel_store_i)(GL_UNPACK_ROW_LENGTH, row_length);
                (self.gl.tex_image_2d)(
                    GL_TEXTURE_2D,
                    0,
                    internal_format,
                    width as i32,
                    height as i32,
                    0,
                    format,
                    ty,
                    pixels.as_ptr().cast(),
                );
                self.tex_width = width;
                self.tex_height = height;
                self.tex_format_tag = format_tag;
            } else {
                match dirty {
                    DirtyRegion::None => {}
                    DirtyRegion::Full => {
                        (self.gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, alignment);
                        (self.gl.pixel_store_i)(GL_UNPACK_ROW_LENGTH, row_length);
                        (self.gl.tex_sub_image_2d)(
                            GL_TEXTURE_2D,
                            0,
                            0,
                            0,
                            width as i32,
                            height as i32,
                            format,
                            ty,
                            pixels.as_ptr().cast(),
                        );
                    }
                    DirtyRegion::Rows { first, count } => {
                        if let Some((y, h)) = clamp_dirty_rows(height, first, count) {
                            let offset = y * stride;
                            (self.gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, alignment);
                            (self.gl.pixel_store_i)(GL_UNPACK_ROW_LENGTH, row_length);
                            (self.gl.tex_sub_image_2d)(
                                GL_TEXTURE_2D,
                                0,
                                0,
                                y as i32,
                                width as i32,
                                h as i32,
                                format,
                                ty,
                                pixels[offset..].as_ptr().cast(),
                            );
                        }
                    }
                }
            }
        }
    }

    fn upload_palette(&mut self, palette: &[[u8; 4]; 256]) {
        if self
            .last_palette
            .as_deref()
            .is_some_and(|prev| prev == palette)
        {
            return;
        }
        unsafe {
            (self.gl.active_texture)(GL_TEXTURE1);
            (self.gl.bind_texture)(GL_TEXTURE_2D, self.palette_tex);
            (self.gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, 4);
            (self.gl.pixel_store_i)(GL_UNPACK_ROW_LENGTH, 0);
            (self.gl.tex_sub_image_2d)(
                GL_TEXTURE_2D,
                0,
                0,
                0,
                256,
                1,
                GL_BGRA,
                GL_UNSIGNED_BYTE,
                palette.as_ptr().cast(),
            );
        }
        if let Some(prev) = self.last_palette.as_deref_mut() {
            *prev = *palette;
        } else {
            self.last_palette = Some(Box::new(*palette));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        is_indexed: bool,
        fw: i32,
        fh: i32,
        cw: i32,
        ch: i32,
        vx: i32,
        vy: i32,
        vw: i32,
        vh: i32,
        free_scaling: bool,
    ) {
        let filter = screen_filter(is_indexed, free_scaling, fw, fh, vw, vh);
        let prog = if is_indexed {
            &self.indexed
        } else {
            &self.direct
        };
        let (gx, gy, gw, gh) = gl_viewport(cw, ch, vx, vy, vw, vh);
        let float_bytes = std::mem::size_of::<f32>();
        let stride = (4 * float_bytes) as i32;
        let uv_offset = (2 * float_bytes) as *const c_void;
        unsafe {
            (self.gl.disable)(GL_DEPTH_TEST);
            (self.gl.disable)(GL_BLEND);
            (self.gl.disable)(GL_SCISSOR_TEST);
            (self.gl.viewport)(0, 0, cw.max(0), ch.max(0));
            (self.gl.clear_color)(0.0, 0.0, 0.0, 1.0);
            (self.gl.clear)(GL_COLOR_BUFFER_BIT);
            (self.gl.viewport)(gx, gy, gw, gh);

            (self.gl.active_texture)(GL_TEXTURE0);
            (self.gl.bind_texture)(GL_TEXTURE_2D, self.screen_tex);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);

            if is_indexed {
                (self.gl.active_texture)(GL_TEXTURE1);
                (self.gl.bind_texture)(GL_TEXTURE_2D, self.palette_tex);
            }

            (self.gl.use_program)(prog.program);
            if prog.tex_loc >= 0 {
                (self.gl.uniform_1i)(prog.tex_loc, 0);
            }
            if is_indexed && prog.palette_loc >= 0 {
                (self.gl.uniform_1i)(prog.palette_loc, 1);
            }

            (self.gl.bind_buffer)(GL_ARRAY_BUFFER, self.vbo);
            if prog.pos_loc >= 0 {
                let loc = prog.pos_loc as u32;
                (self.gl.enable_vertex_attrib_array)(loc);
                (self.gl.vertex_attrib_pointer)(loc, 2, GL_FLOAT, 0, stride, ptr::null());
            }
            if prog.uv_loc >= 0 {
                let loc = prog.uv_loc as u32;
                (self.gl.enable_vertex_attrib_array)(loc);
                (self.gl.vertex_attrib_pointer)(loc, 2, GL_FLOAT, 0, stride, uv_offset);
            }
            (self.gl.draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present_surface(
        &mut self,
        surface: &Surface,
        cw: i32,
        ch: i32,
        vx: i32,
        vy: i32,
        vw: i32,
        vh: i32,
        free_scaling: bool,
    ) -> bool {
        let Some(required) = surface.height.checked_mul(surface.stride) else {
            return false;
        };
        if surface.width == 0
            || surface.height == 0
            || surface.stride == 0
            || surface.pixels.len() < required
        {
            return false;
        }
        let is_indexed = match &surface.format {
            PixelFormat::Bgrx8888 => {
                self.upload_screen(
                    surface.width,
                    surface.height,
                    surface.stride,
                    GL_RGBA8,
                    GL_BGRA,
                    GL_UNSIGNED_BYTE,
                    4,
                    TAG_RGB32_OR_BGRX,
                    &surface.pixels,
                    surface.dirty,
                );
                false
            }
            PixelFormat::Rgb565 => {
                self.upload_screen(
                    surface.width,
                    surface.height,
                    surface.stride,
                    GL_RGB8,
                    GL_RGB,
                    GL_UNSIGNED_SHORT_5_6_5,
                    2,
                    TAG_RGB565,
                    &surface.pixels,
                    surface.dirty,
                );
                false
            }
            PixelFormat::Indexed8 { palette } => {
                let (internal, format) = if self.use_r8 {
                    (GL_R8, GL_RED)
                } else {
                    (GL_LUMINANCE as i32, GL_LUMINANCE)
                };
                self.upload_screen(
                    surface.width,
                    surface.height,
                    surface.stride,
                    internal,
                    format,
                    GL_UNSIGNED_BYTE,
                    1,
                    TAG_INDEXED8,
                    &surface.pixels,
                    surface.dirty,
                );
                self.upload_palette(palette);
                true
            }
        };
        self.draw(
            is_indexed,
            surface.width as i32,
            surface.height as i32,
            cw,
            ch,
            vx,
            vy,
            vw,
            vh,
            free_scaling && !surface.overlay.as_ref().is_some_and(|ov| ov.format == VideoFormat::KeyedI420),
        );
        if let Some(ov) = surface.overlay.as_ref() {
            return self.present_overlay(ov, is_indexed, surface.width as i32, surface.height as i32, cw, ch, vx, vy, vw, vh);
        }
        true
    }

    fn ensure_overlay_textures(&mut self) {
        let init_tex = |slot: &mut u32| {
            if *slot == 0 {
                let mut id = 0u32;
                unsafe {
                    (self.gl.gen_textures)(1, &mut id);
                    (self.gl.bind_texture)(GL_TEXTURE_2D, id);
                    (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                    (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                    (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                    (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                }
                *slot = id;
            }
        };
        init_tex(&mut self.overlay_y_tex);
        init_tex(&mut self.overlay_u_tex);
        init_tex(&mut self.overlay_v_tex);
    }

    #[allow(clippy::too_many_arguments)]
    fn present_overlay(
        &mut self,
        ov: &VideoOverlay,
        indexed: bool,
        fw: i32,
        fh: i32,
        cw: i32,
        ch: i32,
        vx: i32,
        vy: i32,
        vw: i32,
        vh: i32,
    ) -> bool {
        if !ov.is_valid() {
            return false;
        }
        let Some((ox, oy, ow, oh)) = overlay_viewport(fw, fh, vx, vy, vw, vh, ov.dst_x, ov.dst_y, ov.dst_w, ov.dst_h) else {
            return false;
        };
        self.ensure_overlay_textures();
        let key = (ov.generation, ov.src_w, ov.src_h, ov.format.tag());
        let need_upload = self.overlay_key != Some(key);
        let prog = match ov.format {
            VideoFormat::I420 | VideoFormat::KeyedI420 | VideoFormat::Yv12 => {
                if self.yuv_planar.is_none() {
                    self.yuv_planar = link_program(&self.gl, VERTEX_SHADER_SRC, YUV_PLANAR_FRAG_SRC, false).ok();
                }
                let Some(prog) = self.yuv_planar.as_ref() else { return false; };
                if need_upload {
                    let (internal, fmt) = if self.use_r8 {
                        (GL_R8, GL_RED)
                    } else {
                        (GL_LUMINANCE as i32, GL_LUMINANCE)
                    };
                    let y_len = ov.src_w * ov.src_h;
                    let uv_w = ov.src_w / 2;
                    let uv_h = ov.src_h / 2;
                    let uv_len = uv_w * uv_h;
                    let (u_off, v_off) = if ov.format != VideoFormat::Yv12 {
                        (y_len, y_len + uv_len)
                    } else {
                        (y_len + uv_len, y_len)
                    };
                    unsafe {
                        (self.gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, 1);
                        (self.gl.pixel_store_i)(GL_UNPACK_ROW_LENGTH, 0);
                        (self.gl.active_texture)(GL_TEXTURE0);
                        (self.gl.bind_texture)(GL_TEXTURE_2D, self.overlay_y_tex);
                        (self.gl.tex_image_2d)(GL_TEXTURE_2D, 0, internal, ov.src_w as i32, ov.src_h as i32, 0, fmt, GL_UNSIGNED_BYTE, ov.data.as_ptr().cast());
                        (self.gl.active_texture)(GL_TEXTURE1);
                        (self.gl.bind_texture)(GL_TEXTURE_2D, self.overlay_u_tex);
                        (self.gl.tex_image_2d)(GL_TEXTURE_2D, 0, internal, uv_w as i32, uv_h as i32, 0, fmt, GL_UNSIGNED_BYTE, ov.data[u_off..].as_ptr().cast());
                        (self.gl.active_texture)(GL_TEXTURE2);
                        (self.gl.bind_texture)(GL_TEXTURE_2D, self.overlay_v_tex);
                        (self.gl.tex_image_2d)(GL_TEXTURE_2D, 0, internal, uv_w as i32, uv_h as i32, 0, fmt, GL_UNSIGNED_BYTE, ov.data[v_off..].as_ptr().cast());
                    }
                    self.overlay_key = Some(key);
                }
                prog
            }
            VideoFormat::Yuy2 => {
                if self.yuy2.is_none() {
                    self.yuy2 = link_program(&self.gl, VERTEX_SHADER_SRC, YUY2_FRAG_SRC, false).ok();
                }
                let Some(prog) = self.yuy2.as_ref() else { return false; };
                if need_upload {
                    unsafe {
                        (self.gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, 4);
                        (self.gl.pixel_store_i)(GL_UNPACK_ROW_LENGTH, 0);
                        (self.gl.active_texture)(GL_TEXTURE0);
                        (self.gl.bind_texture)(GL_TEXTURE_2D, self.overlay_y_tex);
                        (self.gl.tex_image_2d)(GL_TEXTURE_2D, 0, GL_RGBA8, (ov.src_w / 2) as i32, ov.src_h as i32, 0, GL_RGBA, GL_UNSIGNED_BYTE, ov.data.as_ptr().cast());
                    }
                    self.overlay_key = Some(key);
                }
                prog
            }
        };
        let (gx, gy, gw, gh) = gl_viewport(cw, ch, ox, oy, ow, oh);
        let float_bytes = std::mem::size_of::<f32>();
        let stride = (4 * float_bytes) as i32;
        let uv_offset = (2 * float_bytes) as *const c_void;
        unsafe {
            (self.gl.viewport)(gx, gy, gw, gh);
            (self.gl.active_texture)(GL_TEXTURE0);
            (self.gl.bind_texture)(GL_TEXTURE_2D, self.overlay_y_tex);
            if matches!(ov.format, VideoFormat::I420 | VideoFormat::KeyedI420 | VideoFormat::Yv12) {
                (self.gl.active_texture)(GL_TEXTURE1);
                (self.gl.bind_texture)(GL_TEXTURE_2D, self.overlay_u_tex);
                (self.gl.active_texture)(GL_TEXTURE2);
                (self.gl.bind_texture)(GL_TEXTURE_2D, self.overlay_v_tex);
            }
            (self.gl.use_program)(prog.program);
            if prog.tex_loc >= 0 { (self.gl.uniform_1i)(prog.tex_loc, 0); }
            if prog.u_loc >= 0 { (self.gl.uniform_1i)(prog.u_loc, 1); }
            if prog.v_loc >= 0 { (self.gl.uniform_1i)(prog.v_loc, 2); }
            if ov.format == VideoFormat::KeyedI420 {
                // Sample the existing desktop texture, never the host cursor.
                (self.gl.active_texture)(GL_TEXTURE0 + 3);
                (self.gl.bind_texture)(GL_TEXTURE_2D, self.screen_tex);
                (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
                (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
                (self.gl.active_texture)(GL_TEXTURE0 + 4);
                (self.gl.bind_texture)(GL_TEXTURE_2D, self.palette_tex);
                (self.gl.uniform_1i)(prog.desktop_loc, 3);
                (self.gl.uniform_1i)(prog.colors_loc, 4);
                (self.gl.uniform_1i)(prog.key_mode_loc, if indexed { 2 } else { 1 });
                (self.gl.uniform_4f)(prog.region_loc,
                    vx as f32, (ch - vy) as f32, 1.0 / vw as f32, -1.0 / vh as f32);
                (self.gl.active_texture)(GL_TEXTURE0);
            } else if prog.key_mode_loc >= 0 {
                (self.gl.uniform_1i)(prog.key_mode_loc, 0);
            }
            if prog.width_loc >= 0 { (self.gl.uniform_1i)(prog.width_loc, ov.src_w as i32); }
            (self.gl.bind_buffer)(GL_ARRAY_BUFFER, self.vbo);
            if prog.pos_loc >= 0 {
                let loc = prog.pos_loc as u32;
                (self.gl.enable_vertex_attrib_array)(loc);
                (self.gl.vertex_attrib_pointer)(loc, 2, GL_FLOAT, 0, stride, ptr::null());
            }
            if prog.uv_loc >= 0 {
                let loc = prog.uv_loc as u32;
                (self.gl.enable_vertex_attrib_array)(loc);
                (self.gl.vertex_attrib_pointer)(loc, 2, GL_FLOAT, 0, stride, uv_offset);
            }
            (self.gl.draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present_rgb32(
        &mut self,
        width: i32,
        height: i32,
        pixels: &[u32],
        dirty: bool,
        cw: i32,
        ch: i32,
        vx: i32,
        vy: i32,
        vw: i32,
        vh: i32,
        free_scaling: bool,
    ) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        let (w, h) = (width as usize, height as usize);
        let Some(count) = w.checked_mul(h) else {
            return false;
        };
        if pixels.len() < count {
            return false;
        }
        let bytes = unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), count * 4) };
        let region = if dirty {
            DirtyRegion::Full
        } else {
            DirtyRegion::None
        };
        self.upload_screen(
            w,
            h,
            w * 4,
            GL_RGBA8,
            GL_BGRA,
            GL_UNSIGNED_BYTE,
            4,
            TAG_RGB32_OR_BGRX,
            bytes,
            region,
        );
        self.draw(false, width, height, cw, ch, vx, vy, vw, vh, free_scaling);
        true
    }

    /// Delete all OpenGL objects. Safe to call more than once while the GL context is current.
    pub(crate) fn destroy(&mut self) {
        unsafe {
            if self.screen_tex != 0 {
                let tex = self.screen_tex;
                (self.gl.delete_textures)(1, &tex);
                self.screen_tex = 0;
            }
            if self.palette_tex != 0 {
                let tex = self.palette_tex;
                (self.gl.delete_textures)(1, &tex);
                self.palette_tex = 0;
            }
            for slot in [&mut self.overlay_y_tex, &mut self.overlay_u_tex, &mut self.overlay_v_tex] {
                if *slot != 0 {
                    let tex = *slot;
                    (self.gl.delete_textures)(1, &tex);
                    *slot = 0;
                }
            }
            if self.vbo != 0 {
                let vbo = self.vbo;
                (self.gl.delete_buffers)(1, &vbo);
                self.vbo = 0;
            }
            if self.direct.program != 0 {
                (self.gl.delete_program)(self.direct.program);
                self.direct.program = 0;
            }
            if self.indexed.program != 0 {
                (self.gl.delete_program)(self.indexed.program);
                self.indexed.program = 0;
            }
            if let Some(prog) = self.yuv_planar.take() {
                if prog.program != 0 {
                    (self.gl.delete_program)(prog.program);
                }
            }
            if let Some(prog) = self.yuy2.take() {
                if prog.program != 0 {
                    (self.gl.delete_program)(prog.program);
                }
            }
        }
        self.overlay_key = None;
        self.tex_width = 0;
        self.tex_height = 0;
        self.tex_format_tag = 0;
        self.last_palette = None;
    }
}

#[cfg(test)]
mod tests {
    unsafe extern "system" fn mock_uniform_4f(_: i32, _: f32, _: f32, _: f32, _: f32) {}
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn parse_video_backend_handles_aliases_and_defaults() {
        assert_eq!(parse_video_backend(None), VideoBackend::Auto);
        assert_eq!(parse_video_backend(Some("")), VideoBackend::Auto);
        assert_eq!(parse_video_backend(Some("auto")), VideoBackend::Auto);
        assert_eq!(parse_video_backend(Some("unknown")), VideoBackend::Auto);
        assert_eq!(parse_video_backend(Some("gdi")), VideoBackend::Gdi);
        assert_eq!(parse_video_backend(Some(" SOFTWARE ")), VideoBackend::Gdi);
        assert_eq!(parse_video_backend(Some("sw")), VideoBackend::Gdi);
        assert_eq!(parse_video_backend(Some("gl")), VideoBackend::Gl);
        assert_eq!(parse_video_backend(Some("OpenGL")), VideoBackend::Gl);
        assert_eq!(parse_video_backend(Some("gpu")), VideoBackend::Gl);
    }

    #[test]
    fn wgl_proc_valid_filters_sentinels() {
        assert!(!wgl_proc_valid(ptr::null()));
        assert!(!wgl_proc_valid(1usize as *const c_void));
        assert!(!wgl_proc_valid(2usize as *const c_void));
        assert!(!wgl_proc_valid(3usize as *const c_void));
        assert!(!wgl_proc_valid(usize::MAX as *const c_void));
        assert!(wgl_proc_valid(0x1000usize as *const c_void));
    }

    #[test]
    fn parse_gl_major_version_extracts_leading_digits() {
        assert_eq!(parse_gl_major_version("4.6.0 NVIDIA"), 4);
        assert_eq!(parse_gl_major_version("3.1 Mesa 24.0"), 3);
        assert_eq!(parse_gl_major_version("2.1 Compatibility"), 2);
        assert_eq!(parse_gl_major_version(" 1.1.0"), 1);
        assert_eq!(parse_gl_major_version(""), 0);
        assert_eq!(parse_gl_major_version("unknown"), 0);
    }

    #[test]
    fn gl_viewport_flips_y_from_top_left_to_bottom_left() {
        assert_eq!(gl_viewport(1280, 720, 160, 120, 640, 480), (160, 120, 640, 480));
        assert_eq!(gl_viewport(1000, 700, 33, 0, 933, 700), (33, 0, 933, 700));
        assert_eq!(gl_viewport(1000, 700, 10, 50, 400, 300), (10, 350, 400, 300));
        assert_eq!(gl_viewport(640, 480, 0, 0, -5, -10), (0, 490, 0, 0));
    }

    #[test]
    fn clamp_dirty_rows_bounds_to_height() {
        assert_eq!(clamp_dirty_rows(100, 0, 0), None);
        assert_eq!(clamp_dirty_rows(100, 100, 5), None);
        assert_eq!(clamp_dirty_rows(100, 120, 5), None);
        assert_eq!(clamp_dirty_rows(100, 10, 20), Some((10, 20)));
        assert_eq!(clamp_dirty_rows(100, 90, 25), Some((90, 10)));
    }

    #[test]
    fn unpack_params_selects_alignment_and_row_length() {
        assert_eq!(unpack_params(640, 640 * 4, 4), (4, 0));
        assert_eq!(unpack_params(3, 8, 2), (4, 0));
        assert_eq!(unpack_params(3, 4, 1), (4, 0));
        assert_eq!(unpack_params(10, 32, 2), (1, 16));
        assert_eq!(unpack_params(10, 31, 2), (1, 0));
    }

    #[test]
    fn screen_filter_keeps_indexed_nearest_and_scales_rgb_correctly() {
        assert_eq!(screen_filter(true, true, 320, 200, 900, 560), GL_NEAREST);
        assert_eq!(screen_filter(true, false, 320, 200, 640, 400), GL_NEAREST);
        assert_eq!(screen_filter(false, false, 640, 480, 1280, 960), GL_NEAREST);
        assert_eq!(screen_filter(false, true, 640, 480, 1280, 960), GL_LINEAR);
        assert_eq!(screen_filter(false, false, 640, 480, 320, 240), GL_LINEAR);
        assert_eq!(screen_filter(false, false, 640, 480, 1000, 750), GL_NEAREST);
    }

    #[test]
    fn mock_gl_presenter_tracks_uploads_palette_dedup_and_cleanup() {
        #[derive(Default)]
        struct MockState {
            next_tex: u32,
            next_buf: u32,
            next_shader: u32,
            next_prog: u32,
            active_unit: u32,
            bound_tex: u32,
            tex_images: Vec<(u32, i32, i32, i32, u32, u32)>,
            tex_sub_images: Vec<(u32, i32, i32, i32, i32, u32, u32, usize)>,
            deleted_textures: Vec<u32>,
            deleted_buffers: Vec<u32>,
            deleted_programs: Vec<u32>,
            draws: usize,
            version: &'static [u8],
        }

        thread_local! {
            static MOCK: RefCell<MockState> = RefCell::new(MockState::default());
        }

        unsafe extern "system" fn m_viewport(_x: i32, _y: i32, _w: i32, _h: i32) {}
        unsafe extern "system" fn m_clear_color(_r: f32, _g: f32, _b: f32, _a: f32) {}
        unsafe extern "system" fn m_clear(_mask: u32) {}
        unsafe extern "system" fn m_disable(_cap: u32) {}
        unsafe extern "system" fn m_gen_textures(n: i32, out: *mut u32) {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                for i in 0..n {
                    st.next_tex += 1;
                    *out.add(i as usize) = st.next_tex;
                }
            });
        }
        unsafe extern "system" fn m_delete_textures(n: i32, ids: *const u32) {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                for i in 0..n {
                    st.deleted_textures.push(*ids.add(i as usize));
                }
            });
        }
        unsafe extern "system" fn m_bind_texture(_target: u32, tex: u32) {
            MOCK.with(|s| s.borrow_mut().bound_tex = tex);
        }
        unsafe extern "system" fn m_tex_param(_target: u32, _pname: u32, _param: i32) {}
        unsafe extern "system" fn m_pixel_store(_pname: u32, _param: i32) {}
        unsafe extern "system" fn m_tex_image_2d(
            _target: u32,
            _level: i32,
            internal: i32,
            w: i32,
            h: i32,
            _border: i32,
            fmt: u32,
            ty: u32,
            _pixels: *const c_void,
        ) {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                let tex = st.bound_tex;
                st.tex_images.push((tex, internal, w, h, fmt, ty));
            });
        }
        unsafe extern "system" fn m_tex_sub_image_2d(
            _target: u32,
            _level: i32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            fmt: u32,
            ty: u32,
            pixels: *const c_void,
        ) {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                let tex = st.bound_tex;
                st.tex_sub_images
                    .push((tex, x, y, w, h, fmt, ty, pixels as usize));
            });
        }
        unsafe extern "system" fn m_draw_arrays(_mode: u32, _first: i32, _count: i32) {
            MOCK.with(|s| s.borrow_mut().draws += 1);
        }
        unsafe extern "system" fn m_get_string(name: u32) -> *const u8 {
            if name == GL_VERSION {
                MOCK.with(|s| s.borrow().version.as_ptr())
            } else {
                c"MockGL".as_ptr().cast()
            }
        }
        unsafe extern "system" fn m_get_error() -> u32 {
            0
        }
        unsafe extern "system" fn m_active_texture(unit: u32) {
            MOCK.with(|s| s.borrow_mut().active_unit = unit);
        }
        unsafe extern "system" fn m_gen_buffers(n: i32, out: *mut u32) {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                for i in 0..n {
                    st.next_buf += 1;
                    *out.add(i as usize) = st.next_buf;
                }
            });
        }
        unsafe extern "system" fn m_bind_buffer(_target: u32, _buf: u32) {}
        unsafe extern "system" fn m_buffer_data(
            _target: u32,
            _size: isize,
            _data: *const c_void,
            _usage: u32,
        ) {
        }
        unsafe extern "system" fn m_delete_buffers(n: i32, ids: *const u32) {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                for i in 0..n {
                    st.deleted_buffers.push(*ids.add(i as usize));
                }
            });
        }
        unsafe extern "system" fn m_create_shader(_kind: u32) -> u32 {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                st.next_shader += 1;
                st.next_shader
            })
        }
        unsafe extern "system" fn m_shader_source(
            _s: u32,
            _c: i32,
            _src: *const *const c_char,
            _len: *const i32,
        ) {
        }
        unsafe extern "system" fn m_compile_shader(_s: u32) {}
        unsafe extern "system" fn m_get_shader_iv(_s: u32, pname: u32, out: *mut i32) {
            *out = if pname == GL_COMPILE_STATUS { 1 } else { 0 };
        }
        unsafe extern "system" fn m_get_shader_info_log(
            _s: u32,
            _cap: i32,
            len: *mut i32,
            _buf: *mut c_char,
        ) {
            *len = 0;
        }
        unsafe extern "system" fn m_delete_shader(_s: u32) {}
        unsafe extern "system" fn m_create_program() -> u32 {
            MOCK.with(|s| {
                let mut st = s.borrow_mut();
                st.next_prog += 1;
                st.next_prog
            })
        }
        unsafe extern "system" fn m_attach_shader(_p: u32, _s: u32) {}
        unsafe extern "system" fn m_link_program(_p: u32) {}
        unsafe extern "system" fn m_get_program_iv(_p: u32, pname: u32, out: *mut i32) {
            *out = if pname == GL_LINK_STATUS { 1 } else { 0 };
        }
        unsafe extern "system" fn m_get_program_info_log(
            _p: u32,
            _cap: i32,
            len: *mut i32,
            _buf: *mut c_char,
        ) {
            *len = 0;
        }
        unsafe extern "system" fn m_use_program(_p: u32) {}
        unsafe extern "system" fn m_delete_program(p: u32) {
            MOCK.with(|s| s.borrow_mut().deleted_programs.push(p));
        }
        unsafe extern "system" fn m_get_uniform_location(_p: u32, _n: *const c_char) -> i32 {
            1
        }
        unsafe extern "system" fn m_uniform_1i(_loc: i32, _v: i32) {}
        unsafe extern "system" fn m_get_attrib_location(_p: u32, _n: *const c_char) -> i32 {
            0
        }
        unsafe extern "system" fn m_enable_vertex_attrib_array(_loc: u32) {}
        unsafe extern "system" fn m_vertex_attrib_pointer(
            _loc: u32,
            _sz: i32,
            _ty: u32,
            _norm: u8,
            _stride: i32,
            _ptr: *const c_void,
        ) {
        }

        let loader = |name: &str| -> *const c_void {
            match name {
                "glViewport" => m_viewport as *const c_void,
                "glClearColor" => m_clear_color as *const c_void,
                "glClear" => m_clear as *const c_void,
                "glDisable" => m_disable as *const c_void,
                "glGenTextures" => m_gen_textures as *const c_void,
                "glDeleteTextures" => m_delete_textures as *const c_void,
                "glBindTexture" => m_bind_texture as *const c_void,
                "glTexParameteri" => m_tex_param as *const c_void,
                "glPixelStorei" => m_pixel_store as *const c_void,
                "glTexImage2D" => m_tex_image_2d as *const c_void,
                "glTexSubImage2D" => m_tex_sub_image_2d as *const c_void,
                "glDrawArrays" => m_draw_arrays as *const c_void,
                "glGetString" => m_get_string as *const c_void,
                "glGetError" => m_get_error as *const c_void,
                "glActiveTexture" => m_active_texture as *const c_void,
                "glGenBuffers" => m_gen_buffers as *const c_void,
                "glBindBuffer" => m_bind_buffer as *const c_void,
                "glBufferData" => m_buffer_data as *const c_void,
                "glDeleteBuffers" => m_delete_buffers as *const c_void,
                "glCreateShader" => m_create_shader as *const c_void,
                "glShaderSource" => m_shader_source as *const c_void,
                "glCompileShader" => m_compile_shader as *const c_void,
                "glGetShaderiv" => m_get_shader_iv as *const c_void,
                "glGetShaderInfoLog" => m_get_shader_info_log as *const c_void,
                "glDeleteShader" => m_delete_shader as *const c_void,
                "glCreateProgram" => m_create_program as *const c_void,
                "glAttachShader" => m_attach_shader as *const c_void,
                "glLinkProgram" => m_link_program as *const c_void,
                "glGetProgramiv" => m_get_program_iv as *const c_void,
                "glGetProgramInfoLog" => m_get_program_info_log as *const c_void,
                "glUseProgram" => m_use_program as *const c_void,
                "glDeleteProgram" => m_delete_program as *const c_void,
                "glGetUniformLocation" => m_get_uniform_location as *const c_void,
                "glUniform4f" => mock_uniform_4f as *const c_void,
                "glUniform1i" => m_uniform_1i as *const c_void,
                "glGetAttribLocation" => m_get_attrib_location as *const c_void,
                "glEnableVertexAttribArray" => m_enable_vertex_attrib_array as *const c_void,
                "glVertexAttribPointer" => m_vertex_attrib_pointer as *const c_void,
                _ => ptr::null(),
            }
        };

        // Missing symbol returns descriptive error.
        let err = GlPresenter::new(|name| {
            if name == "glCreateShader" {
                ptr::null()
            } else {
                loader(name)
            }
        });
        assert!(err.is_err());

        MOCK.with(|s| {
            *s.borrow_mut() = MockState {
                version: b"3.3 Core\0",
                ..MockState::default()
            };
        });
        let mut presenter = GlPresenter::new(loader).expect("mock GL init");
        assert_eq!(presenter.info(), ("3.3 Core", "MockGL"));
        assert!(presenter.use_r8);

        // First Indexed8 frame allocates screen texture (GL_R8/GL_RED) and uploads palette once.
        let mut palette = Box::new([[0u8; 4]; 256]);
        palette[1] = [10, 20, 30, 0];
        let mut surface = Surface {
            width: 4,
            height: 6,
            stride: 4,
            format: PixelFormat::Indexed8 {
                palette: palette.clone(),
            },
            pixels: vec![0u8; 24],
            dirty: DirtyRegion::Full,
            overlay: None,
        };
        assert!(presenter.present_surface(&surface, 80, 60, 0, 0, 80, 60, false));
        MOCK.with(|s| {
            let st = s.borrow();
            // Initial palette allocation + first screen allocation.
            assert_eq!(st.tex_images.len(), 2);
            assert_eq!(st.tex_images[1], (1, GL_R8, 4, 6, GL_RED, GL_UNSIGNED_BYTE));
            // Palette uploaded once (tex 2).
            assert_eq!(st.tex_sub_images.len(), 1);
            assert_eq!(st.tex_sub_images[0].0, 2);
        });

        // DirtyRegion::None with same palette skips both screen and palette uploads.
        surface.dirty = DirtyRegion::None;
        assert!(presenter.present_surface(&surface, 80, 60, 0, 0, 80, 60, false));
        MOCK.with(|s| {
            let st = s.borrow();
            assert_eq!(st.tex_images.len(), 2);
            assert_eq!(st.tex_sub_images.len(), 1);
            assert_eq!(st.draws, 2);
        });

        // DirtyRegion::Rows uploads only the slice starting at row 2 (offset 8).
        surface.dirty = DirtyRegion::Rows { first: 2, count: 3 };
        let expected_ptr = unsafe { surface.pixels.as_ptr().add(8) as usize };
        assert!(presenter.present_surface(&surface, 80, 60, 0, 0, 80, 60, false));
        MOCK.with(|s| {
            let st = s.borrow();
            assert_eq!(st.tex_sub_images.len(), 2);
            let sub = st.tex_sub_images[1];
            assert_eq!((sub.0, sub.1, sub.2, sub.3, sub.4), (1, 0, 2, 4, 3));
            assert_eq!(sub.7, expected_ptr);
        });

        // Changing the palette re-uploads palette texture without reallocating screen texture.
        palette[2] = [40, 50, 60, 0];
        surface.format = PixelFormat::Indexed8 { palette };
        surface.dirty = DirtyRegion::None;
        assert!(presenter.present_surface(&surface, 80, 60, 0, 0, 80, 60, false));
        MOCK.with(|s| {
            let st = s.borrow();
            assert_eq!(st.tex_images.len(), 2);
            assert_eq!(st.tex_sub_images.len(), 3);
            assert_eq!(st.tex_sub_images[2].0, 2);
        });

        // Format change to Rgb565 triggers glTexImage2D with GL_RGB8 / GL_RGB / GL_UNSIGNED_SHORT_5_6_5.
        let rgb565 = Surface {
            width: 4,
            height: 6,
            stride: 8,
            format: PixelFormat::Rgb565,
            pixels: vec![0u8; 48],
            dirty: DirtyRegion::Full,
            overlay: None,
        };
        assert!(presenter.present_surface(&rgb565, 80, 60, 0, 0, 80, 60, true));
        MOCK.with(|s| {
            let st = s.borrow();
            assert_eq!(st.tex_images.len(), 3);
            assert_eq!(
                st.tex_images[2],
                (1, GL_RGB8, 4, 6, GL_RGB, GL_UNSIGNED_SHORT_5_6_5)
            );
        });

        // destroy deletes all handles idempotently.
        presenter.destroy();
        presenter.destroy();
        MOCK.with(|s| {
            let st = s.borrow();
            assert_eq!(st.deleted_textures, vec![1, 2]);
            assert_eq!(st.deleted_buffers, vec![1]);
            assert_eq!(st.deleted_programs, vec![1, 2]);
        });
    }

    #[test]
    fn overlay_viewport_scales_and_rejects_empty_rects() {
        assert_eq!(overlay_viewport(320, 200, 10, 20, 640, 400, 16, 10, 80, 50), Some((42, 40, 160, 100)));
        assert_eq!(overlay_viewport(320, 200, 0, 0, 320, 200, 0, 0, 0, 10), None);
        assert_eq!(overlay_viewport(0, 200, 0, 0, 320, 200, 0, 0, 10, 10), None);
    }

    #[test]
    fn mock_gl_presenter_uploads_dedups_and_destroys_yuv_overlays() {
        #[derive(Default)]
        struct St {
            next_tex: u32,
            next_buf: u32,
            next_shader: u32,
            next_prog: u32,
            bound_tex: u32,
            tex_images: Vec<(u32, i32, i32, i32, u32)>,
            deleted_textures: Vec<u32>,
            deleted_programs: Vec<u32>,
            draws: usize,
        }
        thread_local! { static S: RefCell<St> = RefCell::new(St::default()); }
        unsafe extern "system" fn noop_4i(_a: i32, _b: i32, _c: i32, _d: i32) {}
        unsafe extern "system" fn noop_4f(_a: f32, _b: f32, _c: f32, _d: f32) {}
        unsafe extern "system" fn noop_1u(_a: u32) {}
        unsafe extern "system" fn noop_2i(_a: i32, _b: i32) {}
        unsafe extern "system" fn noop_3u(_a: u32, _b: u32, _c: i32) {}
        unsafe extern "system" fn noop_buf(_t: u32, _s: isize, _d: *const c_void, _u: u32) {}
        unsafe extern "system" fn noop_sub(_t: u32, _l: i32, _x: i32, _y: i32, _w: i32, _h: i32, _f: u32, _ty: u32, _p: *const c_void) {}
        unsafe extern "system" fn noop_src(_s: u32, _c: i32, _p: *const *const c_char, _l: *const i32) {}
        unsafe extern "system" fn noop_log(_s: u32, _c: i32, l: *mut i32, _b: *mut c_char) { *l = 0; }
        unsafe extern "system" fn noop_iv(_s: u32, _p: u32, o: *mut i32) { *o = 1; }
        unsafe extern "system" fn noop_ptr(_l: u32, _s: i32, _t: u32, _n: u8, _st: i32, _p: *const c_void) {}
        unsafe extern "system" fn gen_t(n: i32, out: *mut u32) {
            S.with(|s| { let mut st = s.borrow_mut(); for i in 0..n { st.next_tex += 1; *out.add(i as usize) = st.next_tex; } });
        }
        unsafe extern "system" fn del_t(n: i32, ids: *const u32) {
            S.with(|s| { let mut st = s.borrow_mut(); for i in 0..n { st.deleted_textures.push(*ids.add(i as usize)); } });
        }
        unsafe extern "system" fn bind_t(_t: u32, id: u32) { S.with(|s| s.borrow_mut().bound_tex = id); }
        unsafe extern "system" fn tex_img(_t: u32, _l: i32, int: i32, w: i32, h: i32, _b: i32, fmt: u32, _ty: u32, _p: *const c_void) {
            S.with(|s| { let mut st = s.borrow_mut(); let id = st.bound_tex; st.tex_images.push((id, int, w, h, fmt)); });
        }
        unsafe extern "system" fn draw(_m: u32, _f: i32, _c: i32) { S.with(|s| s.borrow_mut().draws += 1); }
        unsafe extern "system" fn get_s(name: u32) -> *const u8 {
            if name == GL_VERSION { c"3.3".as_ptr().cast() } else { c"Mock".as_ptr().cast() }
        }
        unsafe extern "system" fn get_e() -> u32 { 0 }
        unsafe extern "system" fn gen_b(n: i32, out: *mut u32) {
            S.with(|s| { let mut st = s.borrow_mut(); for i in 0..n { st.next_buf += 1; *out.add(i as usize) = st.next_buf; } });
        }
        unsafe extern "system" fn bind_b(_t: u32, _b: u32) {}
        unsafe extern "system" fn del_b(_n: i32, _p: *const u32) {}
        unsafe extern "system" fn mk_sh(_k: u32) -> u32 { S.with(|s| { let mut st = s.borrow_mut(); st.next_shader += 1; st.next_shader }) }
        unsafe extern "system" fn mk_pr() -> u32 { S.with(|s| { let mut st = s.borrow_mut(); st.next_prog += 1; st.next_prog }) }
        unsafe extern "system" fn att(_p: u32, _s: u32) {}
        unsafe extern "system" fn del_pr(p: u32) { S.with(|s| s.borrow_mut().deleted_programs.push(p)); }
        unsafe extern "system" fn loc(_p: u32, _n: *const c_char) -> i32 { 1 }
        let loader = |name: &str| -> *const c_void {
            match name {
                "glViewport" => noop_4i as *const c_void,
                "glClearColor" => noop_4f as *const c_void,
                "glClear" | "glDisable" | "glActiveTexture" | "glDeleteShader" | "glLinkProgram" | "glUseProgram" | "glEnableVertexAttribArray" => noop_1u as *const c_void,
                "glGenTextures" => gen_t as *const c_void,
                "glDeleteTextures" => del_t as *const c_void,
                "glBindTexture" => bind_t as *const c_void,
                "glTexParameteri" => noop_3u as *const c_void,
                "glUniform4f" => mock_uniform_4f as *const c_void,
                "glPixelStorei" | "glUniform1i" => noop_2i as *const c_void,
                "glTexImage2D" => tex_img as *const c_void,
                "glTexSubImage2D" => noop_sub as *const c_void,
                "glDrawArrays" => draw as *const c_void,
                "glGetString" => get_s as *const c_void,
                "glGetError" => get_e as *const c_void,
                "glGenBuffers" => gen_b as *const c_void,
                "glBindBuffer" => bind_b as *const c_void,
                "glBufferData" => noop_buf as *const c_void,
                "glDeleteBuffers" => del_b as *const c_void,
                "glCreateShader" => mk_sh as *const c_void,
                "glShaderSource" => noop_src as *const c_void,
                "glCompileShader" => noop_1u as *const c_void,
                "glGetShaderiv" | "glGetProgramiv" => noop_iv as *const c_void,
                "glGetShaderInfoLog" | "glGetProgramInfoLog" => noop_log as *const c_void,
                "glCreateProgram" => mk_pr as *const c_void,
                "glAttachShader" => att as *const c_void,
                "glDeleteProgram" => del_pr as *const c_void,
                "glGetUniformLocation" | "glGetAttribLocation" => loc as *const c_void,
                "glVertexAttribPointer" => noop_ptr as *const c_void,
                _ => ptr::null(),
            }
        };
        S.with(|s| *s.borrow_mut() = St::default());
        let mut p = GlPresenter::new(loader).unwrap();
        let mut s = Surface {
            width: 8, height: 8, stride: 32,
            format: PixelFormat::Bgrx8888, pixels: vec![0; 256], dirty: DirtyRegion::Full,
            overlay: Some(VideoOverlay {
                format: VideoFormat::I420, src_w: 4, src_h: 4,
                dst_x: 1, dst_y: 1, dst_w: 4, dst_h: 4,
                data: vec![128; 24], generation: 1,
            }),
        };
        assert!(p.present_surface(&s, 80, 80, 0, 0, 80, 80, false));
        let uploaded_after_first = S.with(|st| (st.borrow().tex_images.len(), st.borrow().draws));
        // palette(1) + screen(1) + Y/U/V(3) = 5, draws = 2 (desktop + overlay)
        assert_eq!(uploaded_after_first, (5, 2));

        // Same generation skips re-uploading Y/U/V textures while still drawing both quads.
        s.dirty = DirtyRegion::None;
        assert!(p.present_surface(&s, 80, 80, 0, 0, 80, 80, false));
        assert_eq!(S.with(|st| (st.borrow().tex_images.len(), st.borrow().draws)), (5, 4));

        // Keying uses the existing desktop texture, including pointer-only updates.
        s.overlay.as_mut().unwrap().format = VideoFormat::KeyedI420;
        assert!(p.present_surface(&s, 80, 80, 0, 0, 80, 80, false));
        assert_eq!(S.with(|st| st.borrow().draws), 6);

        // Switch to YUY2 with new generation uploads packed half-width RGBA texture.
        s.overlay = Some(VideoOverlay {
            format: VideoFormat::Yuy2, src_w: 4, src_h: 4,
            dst_x: 0, dst_y: 0, dst_w: 8, dst_h: 8,
            data: vec![128; 32], generation: 2,
        });
        assert!(p.present_surface(&s, 80, 80, 0, 0, 80, 80, false));
        S.with(|st| {
            let st = st.borrow();
            assert_eq!(st.tex_images.len(), 9);
            assert_eq!(st.tex_images[8], (3, GL_RGBA8, 2, 4, GL_RGBA));
        });

        p.destroy();
        S.with(|st| {
            let st = st.borrow();
            assert_eq!(st.deleted_textures, vec![1, 2, 3, 4, 5]);
            assert_eq!(st.deleted_programs, vec![1, 2, 3, 4]);
        });
    }
}
