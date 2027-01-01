//! OpenGL ES 2.0 backend for `draw::Canvas` (stable renders through OpenTK ES20 on ANGLE). It runs stable's own shaders, read from the user's
//! `osu!ui.dll` at runtime: `sh_Texture2D_vs` + `sh_Texture_fs` for every sprite/flat shape (flat shapes sample a 1x1 white texture),
//! `sh_Texture3D_vs` for slider bodies, which are drawn like stable does (NOTES "Slider body rendering"): a depth-tested cone mesh (path centre
//! z=1, edges z=0, depth LEQUAL) with the 128x1 gradient into an offscreen target, then composited as one quad at the body alpha.
//! Video frames arrive as YUV planes; each new one is converted into an RGBA texture once (`VideoGl`, stable's conversion in a shader of
//! ours, integer-exact), which is then drawn like any sprite.
//! HDR output (osmium's own, `Window::hdr`): the frame is drawn the same way (blending on gamma-encoded values, as stable's 8-bit target)
//! into a half-float target, where additive light can go past 1.0 instead of clipping, then written to the window as scRGB (`HDR_FS`).
#[cfg(target_os = "cafe")]
use crate::cafe::gl as glow;
use crate::draw::{Canvas, Cmd, PrepOp, Prepared, TexRef};
use crate::slider_body::{Rgba, TEX_W};
use crate::video::{Frame, YUV_FIX};
#[cfg(target_os = "wasi")]
use crate::web::gl as glow;
use glow::{HasContext, PixelUnpackData};
use osm_assets::{Image, Resources};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// A body target: framebuffer, colour texture, depth buffer, size.
type BodyTarget = (
    glow::Framebuffer,
    glow::Texture,
    glow::Renderbuffer,
    usize,
    usize,
);

/// A long slider body (Aspire's have up to hundreds of thousands of points) in a target of its own, kept with its depth from frame to
/// frame: while it snakes in it only gets longer, so each frame draws just the new part over what is there.
struct Growing {
    target: BodyTarget,
    path: Vec<(f32, f32)>,
    radius: f32,
    grad: [Rgba; TEX_W],
    last: u64,
}

impl Growing {
    /// Bodies with this many points get one, as long as there are fewer than `MAX` (a target is a whole screen).
    const POINTS: usize = 512;
    const MAX: usize = 8;

    /// The point to go on from when `path` is this one's path, grown or the same (its last point is where the snaking was cut).
    fn grown(&self, path: &[(f32, f32)], r: f32, grad: &[Rgba; TEX_W]) -> Option<usize> {
        let n = self.path.len() - 1;
        if self.radius != r || self.grad != *grad || path.len() <= n || path[..n] != self.path[..n]
        {
            return None;
        }
        let from = path[n - 1];
        let len = |p: (f32, f32)| (p.0 - from.0).hypot(p.1 - from.1);
        (path.len() > n + 1 || len(path[n]) >= len(self.path[n])).then_some(n - 1)
    }
}

struct Prog {
    id: glow::Program,
    proj: glow::UniformLocation,
}

pub struct Gpu {
    pub gl: glow::Context,
    p2: Prog,
    p3: Prog,
    /// `sh_Texture2D_vs` + `sh_Bloom_fs`, its `mag` / `alpha` / `redtint` / `hirange` uniforms, and the frame copy it samples (with its size)
    bloom: (Prog, [Option<glow::UniformLocation>; 4]),
    frame: Option<(glow::Texture, usize, usize)>,
    /// `Cmd::Warp`'s copy of the frame (and its size), swapped with `frame` so a blur in between can't overwrite it
    kept: Option<(glow::Texture, usize, usize)>,
    vbo: glow::Buffer,
    /// a slider body's mesh while it renders
    mesh_vbo: glow::Buffer,
    /// the frame's vertices (kept for its allocation)
    verts: Vec<f32>,
    /// frames drawn, and the size the programs' projection is set for
    frame_no: u64,
    proj_size: Option<(usize, usize)>,
    /// rendered slider bodies by `body_key`: their texture (once drawn two frames running) and the frame they were last drawn in
    bodies: HashMap<u64, (Option<glow::Texture>, u64)>,
    /// the images in use and where they live, for `prepare` here (None once a draw thread's presenting side owns it, `take_book`);
    /// the atlas pages' textures, and the images' own textures by `Arc` address
    book: Option<Book>,
    page_tex: Vec<glow::Texture>,
    own: HashMap<usize, glow::Texture, std::hash::BuildHasherDefault<PtrHash>>,
    white: glow::Texture,
    grad: glow::Texture,
    /// slider-body target: colour texture + 16-bit depth, sized to the frame
    body: Option<BodyTarget>,
    /// targets of long bodies still snaking in (see `Growing`)
    growing: Vec<Growing>,
    /// the draw list's current clip as a GL scissor box (x, y from the bottom, w, h), restored after a slider body's own scissor
    clip: Option<[i32; 4]>,
    /// YUV -> RGBA program (its plane sampler / size uniforms), and the current video's textures
    yuv: Option<(glow::Program, Option<glow::UniformLocation>)>,
    video: Option<VideoGl>,
    /// letterboxing: the game renders into this target (framebuffer, texture, size), which is then put on the window at an offset;
    /// `out` is the framebuffer the frame goes to (the target, or None = the window)
    game: Option<(glow::Framebuffer, glow::Texture, usize, usize)>,
    out: Option<glow::Framebuffer>,
    /// HDR output: the program writing the frame to the window as scRGB, and its peak uniform
    hdr: Option<Prog>,
    hdr_cap: Option<glow::UniformLocation>,
    hdr_dim: Option<glow::UniformLocation>,
    /// the SDR dimmed output (`DIM_FS`) and its factor uniform; whether the frame's target is half-float
    dim: Option<(Prog, Option<glow::UniformLocation>)>,
    game_float: bool,
    /// the hit object highlight boost (`Cmd::Boost`), its `u_Boost` uniform (None: no boost, objects drawn plainly)
    boost: Option<(Prog, Option<glow::UniformLocation>)>,
    /// `Cmd::Reveal`'s program and its `u_Progress` uniform (None: it didn't build here, nothing is drawn)
    reveal: Option<(Prog, [Option<glow::UniformLocation>; 2])>,
    /// offline renders' RGB -> YUV 4:2:0 pass (`read_yuv420`): its program and uniforms (frame size, plane), the Y / Cb / Cr targets
    /// and the frame size they were made for (None until first used; Err: the program didn't build here)
    to_yuv: Option<Result<ToYuv, ()>>,
    /// `Cmd::Dodge`'s program (None until first used; Err: it didn't build here)
    dodge: Option<Result<glow::Program, ()>>,
    /// `Cmd::Hold`'s copy of the frame and its size
    held: Option<(glow::Texture, usize, usize)>,
    /// `Cmd::Blur`'s program and scratch target (Err: the program didn't build here)
    blur: Option<Result<(glow::Program, Option<BlurTargets>), ()>>,
    /// the motion blur accumulator (`blend_yuv420`): half-float target, its texture, the weighted-copy program, its size (Err: no
    /// half-float render target or program here)
    accum: Option<
        Result<
            (
                glow::Framebuffer,
                glow::Texture,
                glow::Program,
                usize,
                usize,
            ),
            (),
        >,
    >,
}

/// The finished frame to the window as scRGB (linear, 1.0 = 80 nits) for a compositor whose reference white is 203 nits: a value `v`
/// is shown as the compositor shows `v` from an 8-bit sRGB window (gamma 2.2, 1.0 = SDR white), and past 1.0 brighter than SDR white.
/// A pixel brighter than the screen can show (`u_Cap`: its peak in scRGB) is scaled down as a whole, keeping its colour, instead of
/// each channel clipping on its own (which turns bright colours white).
const HDR_FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
varying vec4 v_Colour;
varying vec2 v_TexCoord;
uniform sampler2D m_Sampler;
uniform float u_Cap;
uniform float u_Dim;
void main(void) {
    vec3 c = pow(max(texture2D(m_Sampler, v_TexCoord).rgb, 0.0), vec3(2.2)) * (203.0 / 80.0 * u_Dim);
    float m = max(max(c.r, c.g), c.b);
    if (m > u_Cap) c *= u_Cap / m;
    gl_FragColor = vec4(c, 1.0);
}
";

/// osmium's hit object brightness (`Cmd::Boost`): hit objects and the cursor drawn with k times their light (the colour × k^(1/2.2), the
/// colours being gamma 2.2), into the half-float target where it isn't clipped; the frame is then dimmed by 1/k with the screen raised k
/// times (`brightness`), so they end at the screen's full light and everything else as it was.
const BOOST_FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
varying vec4 v_Colour;
varying vec2 v_TexCoord;
uniform sampler2D m_Sampler;
uniform float u_Boost;
void main(void) {
    vec4 c = v_Colour * texture2D(m_Sampler, v_TexCoord);
    gl_FragColor = vec4(c.rgb * pow(u_Boost, 1.0 / 2.2), c.a);
}
";
/// `Cmd::Reveal` (osu!(lazer)'s logo animation shader): the texture's red channel is when a texel appears, its green channel the alpha.
const REVEAL_FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
varying vec4 v_Colour;
varying vec2 v_TexCoord;
uniform sampler2D m_Sampler;
uniform float u_Progress;
uniform float u_Soft;
void main(void) {
    vec4 t = texture2D(m_Sampler, v_TexCoord);
    gl_FragColor = vec4(v_Colour.rgb, v_Colour.a * t.g * smoothstep(0.0, 1.0, (u_Progress - t.r) / u_Soft));
}
";
/// The finished frame to an SDR window dimmed (`set_frame_dim`; colours are gamma 2.2, so the light factor d is d^(1/2.2) on them) and
/// clamped; values past 1.0 (boosted hit objects) come out up to full.
const DIM_FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
varying vec4 v_Colour;
varying vec2 v_TexCoord;
uniform sampler2D m_Sampler;
uniform float u_DimG;
void main(void) {
    gl_FragColor = vec4(min(max(texture2D(m_Sampler, v_TexCoord).rgb, 0.0) * u_DimG, 1.0), 1.0);
}
";

/// The light the whole frame is drawn at (osmium's hit object brightness past 100 %: the screen is raised k times and the frame drawn at
/// 1/k, `brightness`), f32 bits; 1 = as is.
static FRAME_DIM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);
pub fn set_frame_dim(d: f32) {
    FRAME_DIM.store(
        d.clamp(0.01, 1.0).to_bits(),
        std::sync::atomic::Ordering::Relaxed,
    )
}
fn frame_dim() -> f32 {
    f32::from_bits(FRAME_DIM.load(std::sync::atomic::Ordering::Relaxed))
}

/// The screen's SDR white and peak luminance (cd/m², from the compositor: its preferred description's reference and target maximum), f32
/// bits; 0 until known.
static SCREEN_LUM: [std::sync::atomic::AtomicU32; 2] = [
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
];
pub fn set_screen_luminance(sdr_white: f32, peak: f32) {
    for (a, v) in SCREEN_LUM.iter().zip([sdr_white, peak]) {
        a.store(v.to_bits(), std::sync::atomic::Ordering::Relaxed)
    }
}
/// The screen's SDR white in nits, when the compositor said.
pub fn sdr_white_nits() -> Option<f32> {
    Some(f32::from_bits(
        SCREEN_LUM[0].load(std::sync::atomic::Ordering::Relaxed),
    ))
    .filter(|&n| n > 0.0)
}
/// HDR output: the screen's peak over its SDR white; infinite (no limit) until known.
pub fn hdr_headroom() -> f32 {
    let p = f32::from_bits(SCREEN_LUM[1].load(std::sync::atomic::Ordering::Relaxed));
    sdr_white_nits()
        .filter(|_| p > 0.0)
        .map_or(f32::INFINITY, |w| (p / w).max(1.0))
}

/// The frame's target: half-float (values past 1.0 kept) when HDR is on and the driver can render to it, else 8-bit.
unsafe fn target_texture(
    gl: &glow::Context,
    w: u32,
    h: u32,
    float: bool,
) -> (glow::Framebuffer, glow::Texture) {
    let f = gl.create_framebuffer().expect("fbo");
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
    if float {
        let t = texture(gl, 1, 1, None);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA16F as i32,
            w as i32,
            h as i32,
            0,
            glow::RGBA,
            glow::FLOAT,
            PixelUnpackData::Slice(None),
        );
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(t),
            0,
        );
        if gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE {
            return (f, t);
        }
        eprintln!("osmium: no half-float render target; HDR without highlights past SDR white");
        gl.delete_texture(t);
    }
    let t = texture(gl, w, h, None);
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(t),
        0,
    );
    (f, t)
}

/// `Cmd::Blur`'s vertices and op: a whole-target quad in clip space (the blur program takes positions as they are), then the result's
/// whole-frame quad drawn back up over the frame (the targets' row 0 is the bottom of the screen: flip v; they may reach a pixel
/// past the frame's right / top edge).
fn push_blur(ops: &mut Vec<Op>, verts: &mut Vec<f32>, s: f32, light: f32, w: usize, h: usize) {
    let q = |x: f32, y: f32| [x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let (a, b, c, d) = (q(-1.0, -1.0), q(1.0, -1.0), q(1.0, 1.0), q(-1.0, 1.0));
    ops.push(Op::Blur {
        sigma: s,
        first: (verts.len() / 8) as i32,
    });
    for x in [a, b, c, a, c, d] {
        verts.extend_from_slice(&x)
    }
    let k = blur_scale(s);
    let (um, vm) = (
        w as f32 / (w.div_ceil(k) * k) as f32,
        h as f32 / (h.div_ceil(k) * k) as f32,
    );
    let q = |x: f32, y: f32, u: f32, v: f32| [x, y, light, light, light, 1.0, u, v];
    let (fw, fh) = (w as f32, h as f32);
    let (a, b, c, d) = (
        q(0.0, 0.0, 0.0, vm),
        q(fw, 0.0, um, vm),
        q(fw, fh, um, 0.0),
        q(0.0, fh, 0.0, 0.0),
    );
    for x in [a, b, c, a, c, d] {
        verts.extend_from_slice(&x)
    }
}

/// How much `Cmd::Blur` shrinks the frame before blurring: by 2 once σ is 4 px or more (the blur hides the lost detail), else not.
/// Wider blurs shrink further, halving until σ is at most 4 px at the blur's resolution, so its taps (σ/4 apart) are never more than
/// a pixel apart there: wider apart they skip pixels, and fine regular detail (a halftone, thin stripes) comes through as a grid.
fn blur_scale(sigma: f32) -> usize {
    if sigma < 4.0 {
        return 1;
    }
    let mut k = 2;
    while sigma / k as f32 > 4.0 && k < 32 {
        k *= 2
    }
    k
}

/// `Cmd::Blur`'s two scratch targets (across, then down) at the blur's resolution, and the frame size they were made for.
#[derive(Clone)]
/// `chain`: the frame halved again and again down to the blur's resolution (each a clean 2x2 average of the one before).
struct BlurTargets {
    across: (glow::Framebuffer, glow::Texture),
    down: (glow::Framebuffer, glow::Texture),
    chain: Vec<(glow::Framebuffer, glow::Texture, usize, usize)>,
    w: usize,
    h: usize,
    scale: usize,
}

/// The offline renders' YUV pass (`Gpu::read_yuv420`).
struct ToYuv {
    prog: glow::Program,
    size: Option<glow::UniformLocation>,
    plane: Option<glow::UniformLocation>,
    linear: Option<glow::UniformLocation>,
    targets: Vec<(glow::Framebuffer, glow::Texture)>,
    at: (usize, usize),
}

/// RGB -> BT.709 limited-range YUV, 4 samples packed per output pixel (Y: a row's 4 neighbours; Cb / Cr: 4 neighbouring 2 × 2 blocks
/// averaged), rows top first; the frame texture's row 0 is its bottom. Same numbers as the export's CPU conversion (to rounding).
/// `u_Linear` 1: the frame holds linear light (the motion blur's accumulator), sRGB-encoded first.
const TO_YUV_FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
uniform sampler2D u_Frame; uniform vec2 u_Size; uniform float u_Plane; uniform float u_Linear;
vec3 encode(vec3 c) { c = clamp(c, 0.0, 1.0); return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); }
vec3 rgb(float x, float y) { vec3 c = texture2D(u_Frame, vec2(x + 0.5, u_Size.y - y - 0.5) / u_Size).rgb; return (u_Linear > 0.5 ? encode(c) : c) * 255.0; }
float luma(float x, float y) { return 16.0 + dot(rgb(x, y), vec3(0.182586, 0.614231, 0.062007)); }
float chroma(float cx, float cy) {
    vec3 c = rgb(2.0 * cx, 2.0 * cy) + rgb(2.0 * cx + 1.0, 2.0 * cy) + rgb(2.0 * cx, 2.0 * cy + 1.0) + rgb(2.0 * cx + 1.0, 2.0 * cy + 1.0);
    vec3 k = u_Plane < 1.5 ? vec3(-0.100644, -0.338572, 0.439216) : vec3(0.439216, -0.398942, -0.040274);
    return 128.0 + dot(c, k) / 4.0;
}
void main(void) {
    vec2 o = floor(gl_FragCoord.xy);
    vec4 v = u_Plane < 0.5 ? vec4(luma(4.0 * o.x, o.y), luma(4.0 * o.x + 1.0, o.y), luma(4.0 * o.x + 2.0, o.y), luma(4.0 * o.x + 3.0, o.y))
        : vec4(chroma(4.0 * o.x, o.y), chroma(4.0 * o.x + 1.0, o.y), chroma(4.0 * o.x + 2.0, o.y), chroma(4.0 * o.x + 3.0, o.y));
    gl_FragColor = floor(clamp(v, 0.0, 255.0) + 0.5) / 255.0;
}
";

/// The motion blur accumulator: a `w` × `h` half-float target (RGBA16F) and the program adding a frame texture × `u_Weight` into it, in
/// linear light (sRGB decoded), as a camera's exposure adds up light: a moving bright object leaves a streak as bright as the light it
/// spreads, not the darker one averaging the encoded values gives.
unsafe fn accum_target(
    gl: &glow::Context,
    w: usize,
    h: usize,
) -> Result<
    (
        glow::Framebuffer,
        glow::Texture,
        glow::Program,
        usize,
        usize,
    ),
    (),
> {
    const FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
uniform sampler2D u_Frame; uniform vec2 u_Size; uniform float u_Weight;
vec3 decode(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }
void main(void) { gl_FragColor = vec4(decode(texture2D(u_Frame, gl_FragCoord.xy / u_Size).rgb) * u_Weight, 1.0); }
";
    let prog = link(gl, YUV_VS, FS)
        .map_err(|e| eprintln!("osmium: motion blur shader: {e}; blending on the CPU"))?;
    let f = gl.create_framebuffer().map_err(drop)?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
    let t = texture(gl, 1, 1, None);
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA16F as i32,
        w as i32,
        h as i32,
        0,
        glow::RGBA,
        glow::FLOAT,
        PixelUnpackData::Slice(None),
    );
    // (read at texel centres only; half-float linear filtering is an extension of its own)
    for k in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, k, glow::NEAREST as i32)
    }
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(t),
        0,
    );
    if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
        eprintln!("osmium: no half-float render target; blending on the CPU");
        gl.delete_framebuffer(f);
        gl.delete_texture(t);
        gl.delete_program(prog);
        return Err(());
    }
    Ok((f, t, prog, w, h))
}

/// The playing video on the GPU: Y / U / V plane textures (updated in place), the RGBA texture they are converted into and its
/// framebuffer, and the frame last converted.
struct VideoGl {
    planes: [glow::Texture; 3],
    rgba: glow::Texture,
    fbo: glow::Framebuffer,
    w: u32,
    h: u32,
    frame: Arc<Frame>,
}

const YUV_VS: &str =
    "attribute vec2 m_Position;\nvoid main(void) { gl_Position = vec4(m_Position, 0.0, 1.0); }\n";

/// `video::yuv_to_rgb` per pixel of the w x h target: whole numbers in float (exact in highp), floor division for the shifts.
fn yuv_fs() -> String {
    let [ky, kr, kgu, kgv, kb] = YUV_FIX;
    format!(
        "#ifdef GL_ES\nprecision highp float;\n#endif
uniform sampler2D u_Y; uniform sampler2D u_U; uniform sampler2D u_V; uniform vec4 u_Size;
float texel(sampler2D s, vec2 at) {{ return floor(texture2D(s, at).r * 255.0 + 0.5); }}
void main(void) {{
    vec2 p = floor(gl_FragCoord.xy);
    vec2 c = (floor(p / 2.0) + 0.5) / u_Size.zw;
    float y = (texel(u_Y, (p + 0.5) / u_Size.xy) - 16.0) * {ky}.0;
    float cb = texel(u_U, c) - 128.0, cr = texel(u_V, c) - 128.0;
    vec3 add = vec3({kr}.0 * cr, -{kgu}.0 * cb - {kgv}.0 * cr, {kb}.0 * cb);
    gl_FragColor = vec4(clamp(floor((y + add + 512.0) / 1024.0), 0.0, 255.0) / 255.0, 1.0);
}}\n"
    )
}

/// The sprite shaders of a window opened before any game file exists (no resource stores given): this pair stands in for stable's.
const PLAIN_VS: &str = "attribute vec3 m_Position;\nattribute vec4 m_Colour;\nattribute vec2 m_TexCoord;\nuniform mat4 g_ProjMatrix;\nvarying vec4 v_Colour;\nvarying vec2 v_TexCoord;
void main(void) { gl_Position = g_ProjMatrix * vec4(m_Position.xy, 1.0, 1.0); v_Colour = m_Colour; v_TexCoord = m_TexCoord; }\n";
const PLAIN_FS: &str = "#ifdef GL_ES\nprecision mediump float;\n#endif\nvarying vec4 v_Colour;\nvarying vec2 v_TexCoord;\nuniform sampler2D m_Sampler;
void main(void) { gl_FragColor = v_Colour * texture2D(m_Sampler, v_TexCoord); }\n";

/// Stable's GLSL from the resource DLLs (`sh_<name>`), BOM stripped.
pub fn shader_source(res: &[&Resources], name: &str) -> Option<String> {
    let b = res.iter().find_map(|r| r.bytes(&format!("sh_{name}")))?;
    Some(String::from_utf8_lossy(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)).into_owned())
}

unsafe fn program(gl: &glow::Context, vs: &str, fs: &str) -> Result<Prog, String> {
    let p = link(gl, vs, fs)?;
    if let Some(s) = gl.get_uniform_location(p, "m_Sampler") {
        gl.uniform_1_i32(Some(&s), 0)
    }
    Ok(Prog {
        id: p,
        proj: gl
            .get_uniform_location(p, "g_ProjMatrix")
            .ok_or("no g_ProjMatrix")?,
    })
}

unsafe fn link(gl: &glow::Context, vs: &str, fs: &str) -> Result<glow::Program, String> {
    let p = gl.create_program()?;
    for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
        let s = gl.create_shader(kind)?;
        gl.shader_source(s, src);
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) {
            return Err(gl.get_shader_info_log(s));
        }
        gl.attach_shader(p, s);
    }
    // same attribute slots for both vertex layouts (stable binds them by name too)
    for (i, n) in ["m_Position", "m_Colour", "m_TexCoord"].iter().enumerate() {
        gl.bind_attrib_location(p, i as u32, n)
    }
    gl.link_program(p);
    if !gl.get_program_link_status(p) {
        return Err(gl.get_program_info_log(p));
    }
    gl.use_program(Some(p));
    Ok(p)
}

/// The texture cache's hasher: its keys are `Arc` addresses, already unique, so one multiply spreads them (every sprite of a frame
/// looks its image up; SipHash is a real share of that on a slow phone).
#[derive(Default)]
struct PtrHash(u64);
impl std::hash::Hasher for PtrHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for &x in b {
            self.0 = (self.0.rotate_left(8) ^ x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        }
    }
    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }
}

/// The images in use and their places, owned by whichever thread prepares frames (`prepare`); the GL side learns what changed from
/// each prepared frame (placements, frees), so the two never share a lock.
#[derive(Default)]
pub struct Book {
    entries: HashMap<usize, Entry, std::hash::BuildHasherDefault<PtrHash>>,
    pages: Vec<Page>,
    page_size: u32,
    /// frames prepared
    frame: u64,
}

/// An image in use: a clone (its address can't be reused while it is kept), the frame it was first drawn in, and its atlas place
/// (page, x, y of its padded copy, texture coordinates).
struct Entry {
    img: Arc<Image>,
    first: u64,
    atlas: Option<(usize, u32, u32, [f32; 4])>,
}

/// Atlas pages: small images (skin elements, cached text) packed into shared textures, so the sprites of a frame mostly come from a
/// few textures and consecutive ones batch into one draw call (a weak GPU's driver spends most of a frame on per-draw work otherwise).
/// Rows ("shelves") of images, each with a 1 px border copied from its edges: linear filtering then reads the same texels at an edge as
/// clamping its own texture would, so sprites look exactly as before. Images only move in once drawn in two different frames (text
/// rebuilt every frame would only churn the pages). A page is reused once nothing on it is in use.
// shortcut: freed space only comes back with a whole page; once every page is full, new images keep their own textures (correct, just
// unbatched); add compaction if long sessions show that
struct Atlas;

struct Page {
    shelves: Vec<Shelf>,
    top: u32,
    live: u32,
}
struct Shelf {
    y: u32,
    h: u32,
    x: u32,
}

impl Atlas {
    const PAGE: u32 = 2048;
    const MAX_PAGES: usize = 4;
    /// the largest side an image may have to go in (padding included)
    const MAX_SIDE: u32 = 512;

    /// Copies `img` with its copied edge into `page` at (x, y).
    unsafe fn upload(gl: &glow::Context, page: glow::Texture, img: &Image, x: u32, y: u32) {
        let (w, h) = (img.w + 2, img.h + 2);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for row in 0..h {
            let sy = row.saturating_sub(1).min(img.h - 1);
            for col in 0..w {
                let sx = col.saturating_sub(1).min(img.w - 1);
                let (d, s) = (
                    ((row * w + col) * 4) as usize,
                    ((sy * img.w + sx) * 4) as usize,
                );
                px[d..d + 4].copy_from_slice(&img.rgba[s..s + 4]);
            }
        }
        gl.bind_texture(glow::TEXTURE_2D, Some(page));
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            x as i32,
            y as i32,
            w as i32,
            h as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            PixelUnpackData::Slice(Some(&px)),
        );
    }
}

impl Book {
    /// A place for `img` in a page (the frame being prepared tells the GL side to copy its pixels there): page, x, y, texture coordinates.
    fn place(&mut self, img: &Image) -> Option<(usize, u32, u32, [f32; 4])> {
        let (w, h) = (img.w + 2, img.h + 2);
        if w > Atlas::MAX_SIDE
            || h > Atlas::MAX_SIDE
            || img.rgba.len() != (img.w * img.h * 4) as usize
            || img.w == 0
            || img.h == 0
        {
            return None;
        }
        let size = self.page_size;
        let found =
            (0..self.pages.len()).find_map(|p| self.pages[p].alloc(size, w, h).map(|xy| (p, xy)));
        let (p, (x, y)) = match found {
            Some(f) => f,
            None if self.pages.len() < Atlas::MAX_PAGES => {
                self.pages.push(Page {
                    shelves: vec![],
                    top: 0,
                    live: 0,
                });
                let p = self.pages.len() - 1;
                (p, self.pages[p].alloc(size, w, h)?)
            }
            None => return None,
        };
        self.pages[p].live += 1;
        let s = size as f32;
        Some((
            p,
            x,
            y,
            [
                (x + 1) as f32 / s,
                (y + 1) as f32 / s,
                (x + 1 + img.w) as f32 / s,
                (y + 1 + img.h) as f32 / s,
            ],
        ))
    }
}

impl Page {
    /// A `w` x `h` place: on the first shelf it fits (not much taller than it), else on a new shelf.
    fn alloc(&mut self, size: u32, w: u32, h: u32) -> Option<(u32, u32)> {
        if let Some(s) = self
            .shelves
            .iter_mut()
            .find(|s| h <= s.h && h * 4 >= s.h * 3 && s.x + w <= size)
        {
            s.x += w;
            return Some((s.x - w, s.y));
        }
        if self.top + h > size || w > size {
            return None;
        }
        self.shelves.push(Shelf {
            y: self.top,
            h,
            x: w,
        });
        self.top += h;
        Some((0, self.top - h))
    }

    fn release(&mut self) {
        self.live -= 1;
        if self.live == 0 {
            (self.shelves, self.top) = (vec![], 0)
        }
    }
}

/// The list's sprites and flat shapes as vertex batches (`Prepared`), its other commands left for the GL side. Runs on any thread: the
/// presenting one in the multi-threaded mode, so the GL thread only issues GL calls. An image used in an earlier frame too is given an
/// atlas place here when it fits; one with texture coordinates past its edges draws from its own texture (they need its clamping).
pub fn prepare(book: &mut Book, cv: &Canvas) -> Prepared {
    book.frame += 1;
    let frame = book.frame;
    let (mut place, mut freed) = (vec![], vec![]);
    // images nobody but the bookkeeping references any more (per-frame images, unloaded sprite sets; one in a frame still queued for
    // the GL side is referenced by its draw list): their textures go, atlas space comes back once a whole page is unused
    let Book { entries, pages, .. } = book;
    entries.retain(|key, e| {
        let keep = Arc::strong_count(&e.img) > 1;
        if !keep {
            freed.push(*key);
            if let Some((page, ..)) = e.atlas {
                pages[page].release()
            }
        }
        keep
    });
    for img in &cv.upload {
        book.entries
            .entry(Arc::as_ptr(img) as usize)
            .or_insert_with(|| Entry {
                img: img.clone(),
                first: frame,
                atlas: None,
            });
    }
    let mut verts: Vec<f32> = Vec::with_capacity(cv.cmds.len() * 48);
    let mut ops: Vec<PrepOp> = Vec::with_capacity(cv.cmds.len() / 4 + 8);
    let batch = |ops: &mut Vec<PrepOp>, verts: &Vec<f32>, tex: TexRef, additive: bool, n: usize| {
        let first = (verts.len() / 8 - n) as i32;
        match ops.last_mut() {
            Some(PrepOp::Quads {
                tex: t,
                additive: a,
                count,
                ..
            }) if (*t, *a) == (tex, additive) => *count += n as i32,
            _ => ops.push(PrepOp::Quads {
                tex,
                additive,
                first,
                count: n as i32,
            }),
        }
    };
    for (i, cmd) in cv.cmds.iter().enumerate() {
        match cmd {
            Cmd::Sprite {
                img,
                cx,
                cy,
                w: qw,
                h: qh,
                ang,
                uv,
                tint,
                alpha,
                additive,
            } => {
                let key = Arc::as_ptr(img) as usize;
                let e = book.entries.entry(key).or_insert_with(|| Entry {
                    img: img.clone(),
                    first: frame,
                    atlas: None,
                });
                let (first, placed) = (e.first, e.atlas);
                let placed = if placed.is_none() && first < frame {
                    let p = book.place(img);
                    if let Some(e) = book.entries.get_mut(&key) {
                        e.atlas = p
                    }
                    if let Some((page, x, y, _)) = p {
                        place.push((page, x, y, img.clone()))
                    }
                    p
                } else {
                    placed
                };
                let own = uv.iter().any(|c| !(0.0..=1.0).contains(c));
                let (tex, uv) = match placed {
                    // into the image's place in its atlas page
                    Some((p, .., r)) if !own => (
                        TexRef::Page(p),
                        [
                            r[0] + (r[2] - r[0]) * uv[0],
                            r[1] + (r[3] - r[1]) * uv[1],
                            r[0] + (r[2] - r[0]) * uv[2],
                            r[1] + (r[3] - r[1]) * uv[3],
                        ],
                    ),
                    _ => (TexRef::Own { key, cmd: i }, *uv),
                };
                // (most sprites aren't rotated: no trigonometry for them)
                let (sn, cs) = if *ang == 0.0 {
                    (0.0, 1.0)
                } else {
                    ang.sin_cos()
                };
                let corner = |s: f32, t: f32| {
                    let (lx, ly) = ((s - 0.5) * qw, (t - 0.5) * qh);
                    [
                        cx + lx * cs - ly * sn,
                        cy + lx * sn + ly * cs,
                        tint[0],
                        tint[1],
                        tint[2],
                        *alpha,
                        uv[0] + (uv[2] - uv[0]) * s,
                        uv[1] + (uv[3] - uv[1]) * t,
                    ]
                };
                let (a, b, c, d) = (
                    corner(0.0, 0.0),
                    corner(1.0, 0.0),
                    corner(1.0, 1.0),
                    corner(0.0, 1.0),
                );
                for x in [a, b, c, a, c, d] {
                    verts.extend_from_slice(&x)
                }
                batch(&mut ops, &verts, tex, *additive, 6);
            }
            Cmd::Tris {
                pts,
                rgb,
                alpha,
                additive,
            } => {
                for p in pts {
                    verts.extend_from_slice(&[
                        p.0,
                        p.1,
                        rgb[0] / 255.0,
                        rgb[1] / 255.0,
                        rgb[2] / 255.0,
                        *alpha,
                        0.5,
                        0.5,
                    ])
                }
                batch(&mut ops, &verts, TexRef::White, *additive, pts.len());
            }
            // (its image is tracked like a sprite's, so its texture goes with it)
            Cmd::Reveal { img, .. } => {
                book.entries
                    .entry(Arc::as_ptr(img) as usize)
                    .or_insert_with(|| Entry {
                        img: img.clone(),
                        first: frame,
                        atlas: None,
                    });
                ops.push(PrepOp::Cmd(i));
            }
            _ => ops.push(PrepOp::Cmd(i)),
        }
    }
    Prepared {
        verts,
        ops,
        cmds: cv.cmds.len(),
        place,
        preload: cv.upload.clone(),
        freed,
    }
}

unsafe fn texture(gl: &glow::Context, w: u32, h: u32, rgba: Option<&[u8]>) -> glow::Texture {
    let t = gl.create_texture().expect("texture");
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA as i32,
        w as i32,
        h as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        PixelUnpackData::Slice(rgba),
    );
    // LINEAR + clamp (TexParameter 9729); clamp also makes non-power-of-two sizes legal on ES 2.0
    for (k, v) in [
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
    }
    t
}

/// Column-major ortho: x 0..w -> -1..1, y 0..h -> 1..-1 (y down), z 0..1 -> 0..-1 (z=1, the path centre, is nearest).
fn ortho(w: usize, h: usize) -> [f32; 16] {
    [
        2.0 / w as f32,
        0.0,
        0.0,
        0.0,
        0.0,
        -2.0 / h as f32,
        0.0,
        0.0,
        0.0,
        0.0,
        -1.0,
        0.0,
        -1.0,
        1.0,
        0.0,
        1.0,
    ]
}

impl Gpu {
    /// `res`: the resource DLLs holding stable's shaders.
    /// `hdr`: the window takes scRGB (every frame then goes through `HDR_FS`).
    pub fn new(gl: glow::Context, res: &[&Resources], hdr: bool) -> Result<Self, String> {
        let src = |n: &str| {
            if res.is_empty() {
                Ok(if n.ends_with("_vs") {
                    PLAIN_VS
                } else {
                    PLAIN_FS
                }
                .to_string())
            } else {
                shader_source(res, n).ok_or(format!("shader sh_{n} not found in the DLLs"))
            }
        };
        unsafe {
            osm_assets::set_max_texture_size(
                gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(1) as u32
            );
            let fs = src("Texture_fs")?;
            let p2 = program(&gl, &src("Texture2D_vs")?, &fs)?;
            let p3 = program(&gl, &src("Texture3D_vs")?, &fs)?;
            let bp = program(&gl, &src("Texture2D_vs")?, &src("Bloom_fs")?)?;
            let bu =
                ["mag", "alpha", "redtint", "hirange"].map(|n| gl.get_uniform_location(bp.id, n));
            // (no program: the window would show linear light as gamma-encoded, so that is an error)
            let hdr = if hdr {
                Some(program(&gl, &src("Texture2D_vs")?, HDR_FS)?)
            } else {
                None
            };
            let hdr_cap = hdr
                .as_ref()
                .and_then(|p| gl.get_uniform_location(p.id, "u_Cap"));
            let hdr_dim = hdr
                .as_ref()
                .and_then(|p| gl.get_uniform_location(p.id, "u_Dim"));
            let dim = program(&gl, &src("Texture2D_vs")?, DIM_FS)
                .map_err(|e| eprintln!("osmium: dim shader: {e}"))
                .ok()
                .map(|p| {
                    let u = gl.get_uniform_location(p.id, "u_DimG");
                    (p, u)
                });
            let boost = program(&gl, &src("Texture2D_vs")?, BOOST_FS)
                .map_err(|e| eprintln!("osmium: boost shader: {e}"))
                .ok()
                .map(|p| {
                    let u = gl.get_uniform_location(p.id, "u_Boost");
                    (p, u)
                });
            let reveal = program(&gl, &src("Texture2D_vs")?, REVEAL_FS)
                .map_err(|e| eprintln!("osmium: reveal shader: {e}"))
                .ok()
                .map(|p| {
                    let u = ["u_Progress", "u_Soft"].map(|n| gl.get_uniform_location(p.id, n));
                    (p, u)
                });
            let white = texture(&gl, 1, 1, Some(&[255; 4]));
            let grad = texture(&gl, TEX_W as u32, 1, None);
            let vbo = gl.create_buffer()?;
            let mesh_vbo = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            // no YUV program (a driver rejecting it): video frames are converted on the CPU instead
            let yuv = link(&gl, YUV_VS, &yuv_fs())
                .map_err(|e| eprintln!("osmium: video shader: {e}; converting video on the CPU"))
                .ok()
                .map(|p| {
                    for (i, n) in ["u_Y", "u_U", "u_V"].iter().enumerate() {
                        gl.uniform_1_i32(gl.get_uniform_location(p, n).as_ref(), i as i32)
                    }
                    (p, gl.get_uniform_location(p, "u_Size"))
                });
            let page_size =
                Atlas::PAGE.min(gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(64) as u32);
            Ok(Self {
                gl,
                p2,
                p3,
                bloom: (bp, bu),
                frame: None,
                kept: None,
                vbo,
                mesh_vbo,
                verts: vec![],
                frame_no: 0,
                proj_size: None,
                bodies: HashMap::new(),
                book: Some(Book {
                    page_size,
                    ..Book::default()
                }),
                page_tex: vec![],
                own: HashMap::default(),
                white,
                grad,
                body: None,
                growing: vec![],
                clip: None,
                yuv,
                video: None,
                game: None,
                out: None,
                hdr,
                hdr_cap,
                hdr_dim,
                dim,
                game_float: false,
                boost,
                reveal,
                to_yuv: None,
                accum: None,
                blur: None,
                held: None,
                dodge: None,
            })
        }
    }

    /// Draw the list into a `window`-sized window with the frame's top-left at `at`, `size` px large there (letterboxing, or a frame
    /// stretched over the window: rendered into its own target, then put there over black); the plain `draw` when the frame fills the window.
    pub fn draw_in(
        &mut self,
        cv: &Canvas,
        window: (usize, usize),
        at: (i32, i32),
        size: (usize, usize),
    ) {
        // (a dimmed frame goes through the target too, half-float so the boosted whites survive until the dim)
        let dimmed = frame_dim() < 1.0 && self.dim.is_some();
        if window == (cv.w, cv.h) && at == (0, 0) && self.hdr.is_none() && !dimmed {
            if let Some((f, t, ..)) = self.game.take() {
                unsafe {
                    self.gl.delete_framebuffer(f);
                    self.gl.delete_texture(t)
                }
            }
            self.out = None;
            unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, None) }
            return self.draw(cv);
        }
        unsafe {
            let gl = &self.gl;
            let float = self.hdr.is_some() && !cv.sdr || dimmed;
            if !matches!(self.game, Some((.., w, h)) if (w, h) == (cv.w, cv.h))
                || self.game_float != float
            {
                if let Some((f, t, ..)) = self.game.take() {
                    gl.delete_framebuffer(f);
                    gl.delete_texture(t)
                }
                self.game_float = float;
                let (f, t) = target_texture(gl, cv.w as u32, cv.h as u32, float);
                self.game = Some((f, t, cv.w, cv.h));
            }
            let (f, ..) = self.game.unwrap();
            self.out = Some(f);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
        }
        self.draw(cv);
        let (f, t, ..) = self.game.unwrap();
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.viewport(0, 0, window.0 as i32, window.1 as i32);
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            let p = self
                .hdr
                .as_ref()
                .or(self.dim.as_ref().filter(|_| dimmed).map(|d| &d.0))
                .unwrap_or(&self.p2);
            gl.use_program(Some(p.id));
            gl.uniform_matrix_4_f32_slice(Some(&p.proj), false, &ortho(window.0, window.1));
            // (scRGB units: SDR white is 203 / 80)
            if self.hdr.is_some() {
                gl.uniform_1_f32(
                    self.hdr_cap.as_ref(),
                    (hdr_headroom() * 203.0 / 80.0).min(1e30),
                );
                gl.uniform_1_f32(self.hdr_dim.as_ref(), frame_dim())
            } else if let Some((_, u)) = self.dim.as_ref().filter(|_| dimmed) {
                gl.uniform_1_f32(u.as_ref(), frame_dim().powf(1.0 / 2.2))
            }
            self.proj_size = None;
            // the target's row 0 is the frame's bottom: flip v
            let (x0, y0, x1, y1) = (
                at.0 as f32,
                at.1 as f32,
                (at.0 + size.0 as i32) as f32,
                (at.1 + size.1 as i32) as f32,
            );
            let q = |x: f32, y: f32, u: f32, v: f32| [x, y, 1.0, 1.0, 1.0, 1.0, u, v];
            let (a, b, c, d) = (
                q(x0, y0, 0.0, 1.0),
                q(x1, y0, 1.0, 1.0),
                q(x1, y1, 1.0, 0.0),
                q(x0, y1, 0.0, 0.0),
            );
            gl.disable(glow::BLEND);
            let v = [a, b, c, a, c, d].concat();
            if self.hdr.is_some() || dimmed {
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                self.upload(&v, &[2, 4, 2]);
                gl.draw_arrays(glow::TRIANGLES, 0, 6)
            } else {
                self.tris2(t, &v, false)
            }
            gl.enable(glow::BLEND);
            // the target stays readable for a screenshot of the frame
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
        }
    }

    /// Draw the list into an 8-bit target of its own size and read it back: RGBA bytes as GL keeps them, bottom row first (offline
    /// renders; flipping is left to the consumer, off this thread).
    pub fn read_frame(&mut self, cv: &Canvas) -> Vec<u8> {
        self.read_frame_target(cv);
        let (w, h) = (cv.w, cv.h);
        let mut rgba = vec![0u8; w * h * 4];
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
            self.gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut rgba)),
            );
        }
        rgba
    }

    /// Draw the list and read it back as YUV 4:2:0 planes (BT.709 limited range, rows top first), converted on the GPU: 1.5 bytes a
    /// pixel to read instead of 4 and no CPU conversion. None: a width not a multiple of 8, an odd height or no shader here (use
    /// `read_frame`).
    pub fn read_yuv420(&mut self, cv: &Canvas) -> Option<Vec<u8>> {
        let (w, h) = (cv.w, cv.h);
        if w % 8 != 0 || h % 2 != 0 || !self.yuv_ready() {
            return None;
        }
        self.read_frame_target(cv);
        let frame = self.game.unwrap().1;
        self.yuv_pass(frame, w, h, false)
    }

    /// The YUV pass's program, made the first time; false: it doesn't build here.
    fn yuv_ready(&mut self) -> bool {
        if self.to_yuv.is_none() {
            self.to_yuv = Some(
                unsafe { link(&self.gl, YUV_VS, TO_YUV_FS) }
                    .map_err(|e| eprintln!("osmium: YUV shader: {e}; converting on the CPU"))
                    .map(|prog| unsafe {
                        let gl = &self.gl;
                        gl.use_program(Some(prog));
                        gl.uniform_1_i32(gl.get_uniform_location(prog, "u_Frame").as_ref(), 0);
                        let u = |n| gl.get_uniform_location(prog, n);
                        ToYuv {
                            prog,
                            size: u("u_Size"),
                            plane: u("u_Plane"),
                            linear: u("u_Linear"),
                            targets: vec![],
                            at: (0, 0),
                        }
                    }),
            );
        }
        self.to_yuv.as_ref().is_some_and(|t| t.is_ok())
    }

    /// Several lists drawn and summed with their `weights` (summing to 1) in a half-float target, then read back like `read_yuv420`:
    /// motion blur at full precision, one read-back a frame. None: no half-float render target here, or `read_yuv420`'s cases.
    pub fn blend_yuv420(&mut self, frames: &[(&Canvas, f32)]) -> Option<Vec<u8>> {
        let [(cv, _)] = frames else {
            return self.blend_many(frames);
        };
        self.read_yuv420(cv)
    }

    fn blend_many(&mut self, frames: &[(&Canvas, f32)]) -> Option<Vec<u8>> {
        let (w, h) = (frames.first()?.0.w, frames.first()?.0.h);
        if w % 8 != 0 || h % 2 != 0 || !self.yuv_ready() {
            return None;
        }
        unsafe {
            if self
                .accum
                .as_ref()
                .is_none_or(|a| a.as_ref().is_ok_and(|a| (a.3, a.4) != (w, h)))
            {
                if let Some(Ok((f, t, ..))) = self.accum.take() {
                    self.gl.delete_framebuffer(f);
                    self.gl.delete_texture(t)
                }
                self.accum = Some(accum_target(&self.gl, w, h));
            }
        }
        let Some(Ok((fbo, tex, prog, ..))) = self.accum else {
            return None;
        };
        for (i, (cv, weight)) in frames.iter().enumerate() {
            self.read_frame_target(cv);
            let frame = self.game.unwrap().1;
            unsafe {
                let gl = &self.gl;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                gl.viewport(0, 0, w as i32, h as i32);
                gl.disable(glow::SCISSOR_TEST);
                if i == 0 {
                    gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    gl.clear(glow::COLOR_BUFFER_BIT)
                }
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE);
                gl.use_program(Some(prog));
                gl.uniform_1_i32(gl.get_uniform_location(prog, "u_Frame").as_ref(), 0);
                gl.uniform_2_f32(
                    gl.get_uniform_location(prog, "u_Size").as_ref(),
                    w as f32,
                    h as f32,
                );
                gl.uniform_1_f32(gl.get_uniform_location(prog, "u_Weight").as_ref(), *weight);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(frame));
                let q = |x: f32, y: f32| [x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
                let (a, b, c, d) = (q(-1.0, -1.0), q(1.0, -1.0), q(1.0, 1.0), q(-1.0, 1.0));
                self.upload(&[a, b, c, a, c, d].concat(), &[2, 4, 2]);
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
                gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
                self.proj_size = None;
            }
        }
        self.yuv_pass(tex, w, h, true)
    }

    /// The YUV 4:2:0 planes of the `w` × `h` texture `frame` (row 0 its bottom; `linear`: linear light), converted on the GPU and read back.
    fn yuv_pass(
        &mut self,
        frame: glow::Texture,
        w: usize,
        h: usize,
        linear: bool,
    ) -> Option<Vec<u8>> {
        let mut out = vec![0u8; w * h * 3 / 2];
        unsafe {
            let gl = &self.gl;
            let Some(Ok(ty)) = self.to_yuv.as_mut() else {
                return None;
            };
            let sizes = [(w / 4, h), (w / 8, h / 2), (w / 8, h / 2)];
            if ty.at != (w, h) {
                for (f, t) in ty.targets.drain(..) {
                    gl.delete_framebuffer(f);
                    gl.delete_texture(t)
                }
                ty.targets = sizes
                    .iter()
                    .map(|&(tw, th)| target_texture(gl, tw as u32, th as u32, false))
                    .collect();
                ty.at = (w, h);
            }
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.use_program(Some(ty.prog));
            gl.uniform_2_f32(ty.size.as_ref(), w as f32, h as f32);
            gl.uniform_1_f32(ty.linear.as_ref(), if linear { 1.0 } else { 0.0 });
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(frame));
            let (prog_targets, plane) = (ty.targets.clone(), ty.plane);
            let q = |x: f32, y: f32| [x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            let (a, b, c, d) = (q(-1.0, -1.0), q(1.0, -1.0), q(1.0, 1.0), q(-1.0, 1.0));
            let mut at = 0;
            for (i, ((f, _), (tw, th))) in prog_targets.into_iter().zip(sizes).enumerate() {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                gl.viewport(0, 0, tw as i32, th as i32);
                gl.uniform_1_f32(plane.as_ref(), i as f32);
                self.upload(&[a, b, c, a, c, d].concat(), &[2, 4, 2]);
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
                gl.read_pixels(
                    0,
                    0,
                    tw as i32,
                    th as i32,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut out[at..at + tw * th * 4])),
                );
                at += tw * th * 4;
            }
            gl.enable(glow::BLEND);
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
            self.proj_size = None;
        }
        Some(out)
    }

    /// Draws the list into the 8-bit offline target (made / remade for its size) and leaves it bound.
    fn read_frame_target(&mut self, cv: &Canvas) {
        unsafe {
            if !matches!(self.game, Some((.., w, h)) if (w, h) == (cv.w, cv.h)) || self.game_float {
                if let Some((f, t, ..)) = self.game.take() {
                    self.gl.delete_framebuffer(f);
                    self.gl.delete_texture(t)
                }
                self.game_float = false;
                let (f, t) = target_texture(&self.gl, cv.w as u32, cv.h as u32, false);
                self.game = Some((f, t, cv.w, cv.h));
            }
            let (f, ..) = self.game.unwrap();
            self.out = Some(f);
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
        }
        self.draw(cv);
    }

    /// After `draw_in`: the window's framebuffer back as the read / draw target.
    pub fn unbind(&mut self) {
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, None) }
    }

    /// Draw the list into the current framebuffer (caller swaps).
    ///
    /// The whole frame's 2D vertices go to the GPU in one buffer; each run of quads with the same texture and blend is one draw call
    /// into it (GL keeps primitive order within a call), and state is only set when it changes.
    /// The bookkeeping `prepare` needs, handed to the thread that will prepare every frame from now on (the GL side keeps none).
    pub fn take_book(&mut self) -> Book {
        self.book.take().unwrap_or_default()
    }

    pub fn draw(&mut self, cv: &Canvas) {
        let (w, h) = (cv.w, cv.h);
        // the list's sprites as vertices: made by the presenting thread, else here
        let made;
        let pre = match &cv.prepared {
            Some(p) if p.cmds == cv.cmds.len() => p,
            _ => {
                let page_size = self.page_size();
                made = prepare(
                    self.book.get_or_insert_with(|| Book {
                        page_size,
                        ..Book::default()
                    }),
                    cv,
                );
                &made
            }
        };
        let gl = &self.gl;
        // the GL work the list carries: textures of images gone, images placed in the atlas (into their pages; their own textures go),
        // a load's images
        for key in &pre.freed {
            if let Some(t) = self.own.remove(key) {
                unsafe { gl.delete_texture(t) }
            }
        }
        // (the GPU done with earlier frames first: writing into a page they still sample makes a driver copy the whole page first, e.g.
        // a Mali-400 took 300-400 ms per write into a 2048² page, a visible freeze each time new images appeared; the wait is one
        // frame's GPU work, and only on frames that place something)
        if !pre.place.is_empty() {
            unsafe { gl.finish() }
        }
        for (page, x, y, img) in &pre.place {
            while self.page_tex.len() <= *page {
                let n = self.page_size();
                self.page_tex.push(unsafe { texture(gl, n, n, None) })
            }
            unsafe { Atlas::upload(gl, self.page_tex[*page], img, *x, *y) }
            if let Some(t) = self.own.remove(&(Arc::as_ptr(img) as usize)) {
                unsafe { gl.delete_texture(t) }
            }
        }
        for img in &pre.preload {
            self.own
                .entry(Arc::as_ptr(img) as usize)
                .or_insert_with(|| unsafe { texture(gl, img.w, img.h, Some(&img.rgba)) });
        }
        // before the frame: the conversion renders into its own target
        let video = cv.cmds.iter().find_map(|c| {
            if let Cmd::Video { frame, .. } = c {
                Some(frame.clone())
            } else {
                None
            }
        });
        let video_tex = video.map(|f| self.video_texture(&f));
        if video_tex.is_none() {
            if let Some(v) = self.video.take() {
                self.drop_video(v)
            }
        }
        self.frame_no += 1;
        let mut verts = std::mem::take(&mut self.verts);
        verts.clear();
        verts.extend_from_slice(&pre.verts);
        let mut ops: Vec<Op> = Vec::with_capacity(pre.ops.len());
        let quads = |ops: &mut Vec<Op>,
                     verts: &mut Vec<f32>,
                     tex: glow::Texture,
                     additive: bool,
                     v: &[[f32; 8]]| {
            let first = (verts.len() / 8) as i32;
            for x in v {
                verts.extend_from_slice(x)
            }
            match ops.last_mut() {
                Some(Op::Draw {
                    tex: t,
                    additive: a,
                    count,
                    ..
                }) if (*t, *a) == (tex, additive) => *count += v.len() as i32,
                _ => ops.push(Op::Draw {
                    tex,
                    additive,
                    first,
                    count: v.len() as i32,
                }),
            }
        };
        for op in &pre.ops {
            let i = match *op {
                PrepOp::Quads {
                    tex,
                    additive,
                    first,
                    count,
                } => {
                    let tex = match tex {
                        TexRef::White => self.white,
                        TexRef::Page(p) => self.page_tex[p],
                        TexRef::Own { key, cmd } => match (self.own.get(&key), &cv.cmds[cmd]) {
                            (Some(&t), _) => t,
                            (None, Cmd::Sprite { img, .. }) => {
                                let t = unsafe { texture(&self.gl, img.w, img.h, Some(&img.rgba)) };
                                self.own.insert(key, t);
                                t
                            }
                            _ => continue,
                        },
                    };
                    match ops.last_mut() {
                        Some(Op::Draw {
                            tex: t,
                            additive: a,
                            first: f,
                            count: c,
                        }) if (*t, *a) == (tex, additive) && *f + *c == first => *c += count,
                        _ => ops.push(Op::Draw {
                            tex,
                            additive,
                            first,
                            count,
                        }),
                    }
                    continue;
                }
                PrepOp::Cmd(i) => i,
            };
            // back-to-back bloom passes read the same frame (stable draws each of them from one render target)
            let capture = !(i > 0 && matches!(cv.cmds[i - 1], Cmd::Bloom { .. }));
            match &cv.cmds[i] {
                Cmd::Video {
                    cx,
                    cy,
                    w: qw,
                    h: qh,
                    tint,
                    alpha,
                    ..
                } => {
                    let Some(tex) = video_tex else { continue };
                    let q = |s: f32, t: f32| {
                        [
                            cx + (s - 0.5) * qw,
                            cy + (t - 0.5) * qh,
                            tint[0],
                            tint[1],
                            tint[2],
                            *alpha,
                            s,
                            t,
                        ]
                    };
                    let (a, b, c, d) = (q(0.0, 0.0), q(1.0, 0.0), q(1.0, 1.0), q(0.0, 1.0));
                    quads(&mut ops, &mut verts, tex, false, &[a, b, c, a, c, d]);
                }
                Cmd::Body {
                    path,
                    radius,
                    tex,
                    alpha,
                    tint,
                    additive,
                } => {
                    if path.is_empty() || *alpha <= 0.0 {
                        continue;
                    }
                    // only the body's bounds (+2 px for the edge texels) are cleared, drawn and composited: the rest of the target stays
                    // unused, so a weak GPU doesn't fill the whole screen twice per slider
                    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                    for &(x, y) in path {
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y))
                    }
                    let m = radius + 2.0;
                    let [x0, y0, x1, y1] = [
                        (x0 - m).floor().max(0.0),
                        (y0 - m).floor().max(0.0),
                        (x1 + m).ceil().min(w as f32),
                        (y1 + m).ceil().min(h as f32),
                    ];
                    if x0 >= x1 || y0 >= y1 {
                        continue;
                    }
                    let frame_no = self.frame_no;
                    if path.len() >= Growing::POINTS {
                        if let Some((slot, from, t)) = self.grow(path, *radius, tex, (w, h)) {
                            let new = &path[from.unwrap_or(0)..];
                            if !new.is_empty() {
                                ops.push(Op::Body {
                                    path: new,
                                    radius: *radius,
                                    grad: tex,
                                    bounds: [x0, y0, x1, y1],
                                    store: None,
                                    grow: Some((slot, from.is_none())),
                                });
                            }
                            let v = |x: f32, y: f32| {
                                let (r, g, b) = (tint[0], tint[1], tint[2]);
                                [x, y, r, g, b, *alpha, x / w as f32, 1.0 - y / h as f32]
                            };
                            let (a, b, c, d) = (v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1));
                            quads(&mut ops, &mut verts, t, *additive, &[a, b, c, a, c, d]);
                            continue;
                        }
                    }
                    let key = body_key(path, *radius, tex, (w, h));
                    let e = self.bodies.entry(key).or_insert((None, 0));
                    // a body drawn the frame before as well (not one still snaking in) keeps its pixels from now on
                    let store = e.0.is_none() && e.1 + 1 == frame_no;
                    e.1 = frame_no;
                    let kept = e.0;
                    let q = |x: f32, y: f32| match kept {
                        // its own texture covers just the bounds
                        Some(_) => [
                            x,
                            y,
                            tint[0],
                            tint[1],
                            tint[2],
                            *alpha,
                            (x - x0) / (x1 - x0),
                            1.0 - (y - y0) / (y1 - y0),
                        ],
                        // the shared target's row 0 is the bottom of the screen: flip v when compositing
                        None => [
                            x,
                            y,
                            tint[0],
                            tint[1],
                            tint[2],
                            *alpha,
                            x / w as f32,
                            1.0 - y / h as f32,
                        ],
                    };
                    let (a, b, c, d) = (q(x0, y0), q(x1, y0), q(x1, y1), q(x0, y1));
                    let target = match kept {
                        Some(t) => t,
                        None => {
                            let t = self.body_target(w, h);
                            ops.push(Op::Body {
                                path,
                                radius: *radius,
                                grad: tex,
                                bounds: [x0, y0, x1, y1],
                                store: store.then_some(key),
                                grow: None,
                            });
                            t
                        }
                    };
                    quads(&mut ops, &mut verts, target, *additive, &[a, b, c, a, c, d]);
                }
                Cmd::Bloom {
                    mag,
                    alpha,
                    redtint,
                    additive,
                } => {
                    // the copy's row 0 is the bottom of the screen: flip v
                    let q = |x: f32, y: f32, u: f32, v: f32| [x, y, 1.0, 1.0, 1.0, 1.0, u, v];
                    let (fw, fh) = (w as f32, h as f32);
                    let (a, b, c, d) = (
                        q(0.0, 0.0, 0.0, 1.0),
                        q(fw, 0.0, 1.0, 1.0),
                        q(fw, fh, 1.0, 0.0),
                        q(0.0, fh, 0.0, 0.0),
                    );
                    ops.push(Op::Bloom {
                        mag: *mag,
                        alpha: *alpha,
                        redtint: *redtint,
                        additive: *additive,
                        capture,
                        first: (verts.len() / 8) as i32,
                    });
                    for x in [a, b, c, a, c, d] {
                        verts.extend_from_slice(&x)
                    }
                }
                // GL's scissor box is from the bottom-left
                Cmd::Boost(k) => ops.push(Op::Boost(*k)),
                Cmd::Reveal {
                    img,
                    cx,
                    cy,
                    w: qw,
                    h: qh,
                    ang,
                    progress,
                    soft,
                    tint,
                    alpha,
                    quad,
                } => {
                    let tex =
                        *self
                            .own
                            .entry(Arc::as_ptr(img) as usize)
                            .or_insert_with(|| unsafe {
                                texture(&self.gl, img.w, img.h, Some(&img.rgba))
                            });
                    let (sin, cos) = ang.sin_cos();
                    // in perspective: a grid of small pieces, each flat (the texture coordinates stay even across one)
                    let (map, n) = (
                        quad.map(crate::draw::quad_map),
                        if quad.is_some() { 24usize } else { 1 },
                    );
                    let q = |s: f32, t: f32| {
                        let (px, py) = match &map {
                            Some(m) => crate::draw::quad_at(m, s, t),
                            None => {
                                let (x, y) = ((s - 0.5) * qw, (t - 0.5) * qh);
                                (cx + x * cos - y * sin, cy + x * sin + y * cos)
                            }
                        };
                        [px, py, tint[0], tint[1], tint[2], *alpha, s, t]
                    };
                    ops.push(Op::Reveal {
                        tex,
                        progress: *progress,
                        soft: soft.max(1e-5),
                        first: (verts.len() / 8) as i32,
                        count: (6 * n * n) as i32,
                    });
                    for j in 0..n {
                        for i in 0..n {
                            let (s0, t0, s1, t1) = (
                                i as f32 / n as f32,
                                j as f32 / n as f32,
                                (i + 1) as f32 / n as f32,
                                (j + 1) as f32 / n as f32,
                            );
                            let (a, b, c, d) = (q(s0, t0), q(s1, t0), q(s1, t1), q(s0, t1));
                            for x in [a, b, c, a, c, d] {
                                verts.extend_from_slice(&x)
                            }
                        }
                    }
                }
                Cmd::Keep { clear } => {
                    ops.push(Op::Keep);
                    if *clear {
                        ops.push(Op::Clear)
                    }
                }
                Cmd::Warp { quad, fade } => {
                    // the kept copy in perspective: a grid of small flat pieces (its row 0 is the bottom of the screen: flip v)
                    let (m, n) = (crate::draw::quad_map(*quad), 16usize);
                    let q = |s: f32, t: f32| {
                        let (x, y) = crate::draw::quad_at(&m, s, t);
                        [
                            x,
                            y,
                            1.0,
                            1.0,
                            1.0,
                            crate::draw::warp_alpha(*fade, t),
                            s,
                            1.0 - t,
                        ]
                    };
                    let first = (verts.len() / 8) as i32;
                    for j in 0..n {
                        let (t0, t1) = (j as f32 / n as f32, (j + 1) as f32 / n as f32);
                        // rows faded out entirely (most of a reflection) aren't drawn
                        if crate::draw::warp_alpha(*fade, t0) <= 0.0
                            && crate::draw::warp_alpha(*fade, t1) <= 0.0
                        {
                            continue;
                        }
                        for i in 0..n {
                            let (s0, s1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
                            let (a, b, c, d) = (q(s0, t0), q(s1, t0), q(s1, t1), q(s0, t1));
                            for x in [a, b, c, a, c, d] {
                                verts.extend_from_slice(&x)
                            }
                        }
                    }
                    ops.push(Op::Warp {
                        first,
                        count: (verts.len() / 8) as i32 - first,
                    });
                }
                Cmd::Dodge { rgb, alpha } => {
                    if *alpha > 0.0 {
                        // a whole-target quad in clip space, like the blur's
                        let q = |x: f32, y: f32| [x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
                        let (a, b, c, d) = (q(-1.0, -1.0), q(1.0, -1.0), q(1.0, 1.0), q(-1.0, 1.0));
                        ops.push(Op::Dodge {
                            rgb: rgb.map(|c| c / 255.0),
                            alpha: *alpha,
                            first: (verts.len() / 8) as i32,
                        });
                        for x in [a, b, c, a, c, d] {
                            verts.extend_from_slice(&x)
                        }
                    }
                }
                Cmd::Hold { additive } => ops.push(Op::Hold(*additive)),
                Cmd::Merge { alpha, additive } => {
                    // the held frame over the group, a whole-frame quad (the copy's row 0 is the bottom of the screen: flip v)
                    let k = if *additive { *alpha } else { 1.0 - *alpha };
                    let q = |x: f32, y: f32, u: f32, v: f32| [x, y, 1.0, 1.0, 1.0, k, u, v];
                    let (fw, fh) = (w as f32, h as f32);
                    let (a, b, c, d) = (
                        q(0.0, 0.0, 0.0, 1.0),
                        q(fw, 0.0, 1.0, 1.0),
                        q(fw, fh, 1.0, 0.0),
                        q(0.0, fh, 0.0, 0.0),
                    );
                    ops.push(Op::Merge {
                        additive: *additive,
                        first: (verts.len() / 8) as i32,
                    });
                    for x in [a, b, c, a, c, d] {
                        verts.extend_from_slice(&x)
                    }
                }
                Cmd::Blur(s, light) => {
                    if *s >= 0.3 {
                        push_blur(&mut ops, &mut verts, *s, *light, w, h)
                    } else if *light < 1.0 {
                        // too narrow to blur, only darkened: the frame × `light` (the clear's whole-frame quad), under the clip
                        let (fw, fh) = (w as f32, h as f32);
                        let q = |x: f32, y: f32| [x, y, 1.0, 1.0, 1.0, *light, 0.0, 0.0];
                        let (a, b, c, d) = (q(0.0, 0.0), q(fw, 0.0), q(fw, fh), q(0.0, fh));
                        ops.push(Op::Dim {
                            first: (verts.len() / 8) as i32,
                        });
                        for x in [a, b, c, a, c, d] {
                            verts.extend_from_slice(&x)
                        }
                    }
                }
                Cmd::Clip(r) => ops.push(Op::Clip(r.map(|[x0, y0, x1, y1]| {
                    [
                        x0 as i32,
                        (h as f32 - y1) as i32,
                        (x1 - x0) as i32,
                        (y1 - y0) as i32,
                    ]
                }))),
                Cmd::Sprite { .. } | Cmd::Tris { .. } => {}
            }
        }
        unsafe {
            let gl = &self.gl;
            gl.viewport(0, 0, w as i32, h as i32);
            let c = |sh: u32| ((cv.clear >> sh) & 255) as f32 / 255.0;
            gl.clear_color(c(16), c(8), c(0), 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            if self.proj_size != Some((w, h)) {
                let proj = ortho(w, h);
                for p in [&self.p2, &self.p3, &self.bloom.0]
                    .into_iter()
                    .chain(self.boost.as_ref().map(|b| &b.0))
                    .chain(self.reveal.as_ref().map(|r| &r.0))
                {
                    gl.use_program(Some(p.id));
                    gl.uniform_matrix_4_f32_slice(Some(&p.proj), false, &proj)
                }
                self.proj_size = Some((w, h));
            }
            gl.enable(glow::BLEND);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::SCISSOR_TEST);
            self.upload(&verts, &[2, 4, 2]);
            gl.active_texture(glow::TEXTURE0);
        }
        // what GL has set now: program, blend, texture (None: unknown)
        let mut state: (Option<glow::Program>, Option<bool>, Option<glow::Texture>) =
            (None, None, None);
        // the highlight boost in force (1: none)
        let mut boost = 1.0f32;
        for op in &ops {
            unsafe {
                let gl = &self.gl;
                match op {
                    Op::Draw {
                        tex,
                        additive,
                        first,
                        count,
                    } => {
                        let p = match &self.boost {
                            Some((p, _)) if boost > 1.0 => p.id,
                            _ => self.p2.id,
                        };
                        if state.0 != Some(p) {
                            gl.use_program(Some(p));
                            state.0 = Some(p)
                        }
                        // alpha (ZERO, ONE): the window must stay opaque; a compositor treats a < 1 as translucent premultiplied pixels
                        // (overbright on KDE/HDR desktops, the desktop shows through)
                        if state.1 != Some(*additive) {
                            gl.blend_func_separate(
                                glow::SRC_ALPHA,
                                if *additive {
                                    glow::ONE
                                } else {
                                    glow::ONE_MINUS_SRC_ALPHA
                                },
                                glow::ZERO,
                                glow::ONE,
                            );
                            state.1 = Some(*additive)
                        }
                        if state.2 != Some(*tex) {
                            gl.bind_texture(glow::TEXTURE_2D, Some(*tex));
                            state.2 = Some(*tex)
                        }
                        gl.draw_arrays(glow::TRIANGLES, *first, *count);
                    }
                    Op::Body {
                        path,
                        radius,
                        grad,
                        bounds,
                        store,
                        grow,
                    } => {
                        let kept =
                            self.body(w, h, path, *radius, grad, *bounds, store.is_some(), *grow);
                        if let (Some(k), Some(t)) = (store, kept) {
                            if let Some(e) = self.bodies.get_mut(k) {
                                e.0 = Some(t)
                            }
                        }
                        // back to the frame's vertices
                        self.attribs(self.vbo, &[2, 4, 2]);
                        state = (None, None, None);
                    }
                    Op::Bloom {
                        mag,
                        alpha,
                        redtint,
                        additive,
                        capture,
                        first,
                    } => {
                        self.bloom(w, h, *mag, *alpha, *redtint, *additive, *capture, *first);
                        state = (None, None, None);
                    }
                    Op::Clip(r) => {
                        self.clip = *r;
                        self.apply_clip()
                    }
                    Op::Hold(additive) => {
                        self.hold(w, h, *additive);
                        state = (None, None, None)
                    }
                    Op::Merge { additive, first } => {
                        if let Some((held, ..)) = self.held {
                            // over the group: the held frame at 1 - alpha; as light: the held frame plus the group x alpha
                            gl.use_program(Some(self.p2.id));
                            gl.disable(glow::SCISSOR_TEST);
                            if *additive {
                                gl.blend_func_separate(
                                    glow::ONE,
                                    glow::SRC_ALPHA,
                                    glow::ZERO,
                                    glow::ONE,
                                )
                            } else {
                                gl.blend_func_separate(
                                    glow::SRC_ALPHA,
                                    glow::ONE_MINUS_SRC_ALPHA,
                                    glow::ZERO,
                                    glow::ONE,
                                )
                            }
                            gl.bind_texture(glow::TEXTURE_2D, Some(held));
                            gl.draw_arrays(glow::TRIANGLES, *first, 6);
                            self.apply_clip();
                            state = (None, None, None);
                        }
                    }
                    Op::Blur { sigma, first } => {
                        self.blur(w, h, *sigma, *first);
                        state = (None, None, None)
                    }
                    Op::Keep => {
                        // the frame copied out and set aside, out of the blur's way (it copies into the other texture)
                        self.copy_frame(w, h);
                        std::mem::swap(&mut self.frame, &mut self.kept);
                    }
                    Op::Clear => {
                        gl.disable(glow::SCISSOR_TEST);
                        gl.clear_color(0.0, 0.0, 0.0, 1.0);
                        gl.clear(glow::COLOR_BUFFER_BIT);
                        self.apply_clip();
                    }
                    Op::Dim { first } => {
                        // the frame × the quad's alpha, under the clip
                        gl.use_program(Some(self.p2.id));
                        gl.blend_func_separate(glow::ZERO, glow::SRC_ALPHA, glow::ZERO, glow::ONE);
                        gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
                        gl.draw_arrays(glow::TRIANGLES, *first, 6);
                        self.apply_clip();
                        state = (None, None, None);
                    }
                    Op::Warp { first, count } => {
                        if let Some((copy, ..)) = self.kept {
                            let gl = &self.gl;
                            gl.disable(glow::SCISSOR_TEST);
                            gl.use_program(Some(self.p2.id));
                            gl.blend_func_separate(
                                glow::SRC_ALPHA,
                                glow::ONE_MINUS_SRC_ALPHA,
                                glow::ZERO,
                                glow::ONE,
                            );
                            gl.bind_texture(glow::TEXTURE_2D, Some(copy));
                            gl.draw_arrays(glow::TRIANGLES, *first, *count);
                            self.apply_clip();
                            state = (None, None, None);
                        }
                    }
                    Op::Dodge { rgb, alpha, first } => {
                        self.dodge(w, h, *rgb, *alpha, *first);
                        state = (None, None, None)
                    }
                    Op::Reveal {
                        tex,
                        progress,
                        soft,
                        first,
                        count,
                    } => {
                        if let Some((p, u)) = &self.reveal {
                            gl.use_program(Some(p.id));
                            gl.uniform_1_f32(u[0].as_ref(), *progress);
                            gl.uniform_1_f32(u[1].as_ref(), *soft);
                            gl.blend_func_separate(
                                glow::SRC_ALPHA,
                                glow::ONE_MINUS_SRC_ALPHA,
                                glow::ZERO,
                                glow::ONE,
                            );
                            gl.bind_texture(glow::TEXTURE_2D, Some(*tex));
                            gl.draw_arrays(glow::TRIANGLES, *first, *count);
                            state = (Some(p.id), Some(false), Some(*tex));
                        }
                    }
                    Op::Boost(k) => {
                        boost = *k;
                        if let (Some((p, u)), true) = (&self.boost, boost > 1.0) {
                            gl.use_program(Some(p.id));
                            gl.uniform_1_f32(u.as_ref(), boost);
                            state.0 = Some(p.id)
                        }
                    }
                }
            }
        }
        self.verts = verts;
        self.clip = None;
        unsafe { self.gl.disable(glow::SCISSOR_TEST) }
        let gl = &self.gl;
        // slider bodies not drawn this frame give their textures back
        let frame_no = self.frame_no;
        self.bodies.retain(|_, (t, last)| {
            let keep = *last == frame_no;
            if !keep {
                if let Some(t) = t.take() {
                    unsafe { gl.delete_texture(t) }
                }
            }
            keep
        });
        let (used, gone) = std::mem::take(&mut self.growing)
            .into_iter()
            .partition(|g| g.last == frame_no);
        self.growing = used;
        for g in Vec::<Growing>::from(gone) {
            self.delete_body_target(g.target)
        }
    }

    /// The atlas page side for this GL.
    fn page_size(&self) -> u32 {
        Atlas::PAGE.min(unsafe { self.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) }.max(64) as u32)
    }

    /// The RGBA texture of a video frame, converted on the GPU when it is a new frame (CPU fallback: an ordinary uploaded image).
    fn video_texture(&mut self, f: &Arc<Frame>) -> glow::Texture {
        let Some((prog, size)) = self.yuv else {
            if !self
                .video
                .as_ref()
                .is_some_and(|v| Arc::ptr_eq(&v.frame, f))
            {
                // only the newest frame's texture is kept: the cache entry of the previous one is dropped with its image
                let (img, gl) = (Arc::new(f.to_rgba()), &self.gl);
                let t = unsafe { texture(gl, img.w, img.h, Some(&img.rgba)) };
                if let Some(v) = self.video.take() {
                    self.drop_video(v)
                }
                self.video = Some(VideoGl {
                    planes: [t; 3],
                    rgba: t,
                    fbo: unsafe { gl.create_framebuffer().expect("fbo") },
                    w: f.w,
                    h: f.h,
                    frame: f.clone(),
                });
            }
            return self.video.as_ref().unwrap().rgba;
        };
        if self
            .video
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(&v.frame, f))
        {
            return self.video.as_ref().unwrap().rgba;
        }
        if self
            .video
            .as_ref()
            .is_some_and(|v| (v.w, v.h) != (f.w, f.h))
        {
            let v = self.video.take().unwrap();
            self.drop_video(v)
        }
        let (cw, ch) = Frame::chroma_size(f.w, f.h);
        let gl = &self.gl;
        unsafe {
            let fresh = self.video.is_none();
            // errors left by earlier calls, so the check below only sees this upload's (bounded: a lost context keeps reporting one)
            if fresh {
                for _ in 0..16 {
                    if gl.get_error() == glow::NO_ERROR {
                        break;
                    }
                }
            }
            let v = self.video.get_or_insert_with(|| {
                let plane = |w: u32, h: u32| {
                    let t = texture(gl, 1, 1, None);
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MIN_FILTER,
                        glow::NEAREST as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MAG_FILTER,
                        glow::NEAREST as i32,
                    );
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::LUMINANCE as i32,
                        w as i32,
                        h as i32,
                        0,
                        glow::LUMINANCE,
                        glow::UNSIGNED_BYTE,
                        PixelUnpackData::Slice(None),
                    );
                    t
                };
                let rgba = texture(gl, f.w, f.h, None);
                let fbo = gl.create_framebuffer().expect("fbo");
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(rgba),
                    0,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
                VideoGl {
                    planes: [plane(f.w, f.h), plane(cw, ch), plane(cw, ch)],
                    rgba,
                    fbo,
                    w: f.w,
                    h: f.h,
                    frame: f.clone(),
                }
            });
            v.frame = f.clone();
            // plane rows are not 4-byte aligned in general
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            for (i, (t, data)) in v.planes.iter().zip(f.planes()).enumerate() {
                let (pw, ph) = if i == 0 { (f.w, f.h) } else { (cw, ch) };
                gl.active_texture(glow::TEXTURE0 + i as u32);
                gl.bind_texture(glow::TEXTURE_2D, Some(*t));
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    pw as i32,
                    ph as i32,
                    glow::LUMINANCE,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(Some(data)),
                );
            }
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            // a driver without LUMINANCE textures (desktop core profiles): convert on the CPU from now on
            if fresh && gl.get_error() != glow::NO_ERROR {
                gl.active_texture(glow::TEXTURE0);
                eprintln!("osmium: no LUMINANCE textures; converting video on the CPU");
                self.yuv = None;
                let v = self.video.take().unwrap();
                self.drop_video(v);
                return self.video_texture(f);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(v.fbo));
            gl.viewport(0, 0, f.w as i32, f.h as i32);
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.use_program(Some(prog));
            gl.uniform_4_f32(size.as_ref(), f.w as f32, f.h as f32, cw as f32, ch as f32);
            let q = |x: f32, y: f32| [x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            let (a, b, c, d) = (q(-1.0, -1.0), q(1.0, -1.0), q(1.0, 1.0), q(-1.0, 1.0));
            let rgba = v.rgba;
            self.upload(&[a, b, c, a, c, d].concat(), &[2, 4, 2]);
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
            gl.active_texture(glow::TEXTURE0);
            rgba
        }
    }

    fn drop_video(&self, v: VideoGl) {
        let gl = &self.gl;
        unsafe {
            // the CPU fallback has no planes (they alias its one texture)
            if v.planes[0] != v.rgba {
                for t in v.planes {
                    gl.delete_texture(t)
                }
            }
            gl.delete_texture(v.rgba);
            gl.delete_framebuffer(v.fbo);
        }
    }

    /// 2D triangles, vertex = x y r g b a u v.
    fn tris2(&self, tex: glow::Texture, v: &[f32], additive: bool) {
        unsafe {
            let gl = &self.gl;
            gl.use_program(Some(self.p2.id));
            // alpha (ZERO, ONE): the window must stay opaque; a compositor treats a < 1 as translucent premultiplied pixels (overbright on
            // KDE/HDR desktops, the desktop shows through)
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                if additive {
                    glow::ONE
                } else {
                    glow::ONE_MINUS_SRC_ALPHA
                },
                glow::ZERO,
                glow::ONE,
            );
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            self.upload(v, &[2, 4, 2]);
            gl.draw_arrays(glow::TRIANGLES, 0, (v.len() / 8) as i32);
        }
    }

    /// `v` into the frame's vertex buffer, laid out as attributes of `sizes` floats.
    unsafe fn upload(&self, v: &[f32], sizes: &[i32]) {
        self.attribs(self.vbo, sizes);
        self.gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 4),
            glow::STREAM_DRAW,
        );
    }

    /// Bind `vbo` as the vertex source, laid out as attributes of `sizes` floats.
    unsafe fn attribs(&self, vbo: glow::Buffer, sizes: &[i32]) {
        let gl = &self.gl;
        let stride: i32 = sizes.iter().sum();
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let mut off = 0;
        for (i, &n) in sizes.iter().enumerate() {
            gl.enable_vertex_attrib_array(i as u32);
            gl.vertex_attrib_pointer_f32(i as u32, n, glow::FLOAT, false, stride * 4, off * 4);
            off += n;
        }
    }

    /// stable renders the frame into a target and draws it back through the bloom shader; here the finished part of the frame is copied out
    /// (`capture`; else the last copy is drawn again). Its full-frame quad is at vertex `first` of the frame's buffer.
    fn bloom(
        &mut self,
        w: usize,
        h: usize,
        mag: f32,
        alpha: f32,
        redtint: f32,
        additive: bool,
        capture: bool,
        first: i32,
    ) {
        unsafe {
            let gl = &self.gl;
            if !matches!(self.frame, Some((_, fw, fh)) if (fw, fh) == (w, h)) {
                if let Some((t, ..)) = self.frame.take() {
                    gl.delete_texture(t)
                }
                // RGB: ES 2.0 cannot copy an RGB window buffer into an RGBA texture (the shader sets alpha itself)
                let t = texture(gl, 1, 1, None);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGB as i32,
                    w as i32,
                    h as i32,
                    0,
                    glow::RGB,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(None),
                );
                self.frame = Some((t, w, h));
            }
            let (t, ..) = self.frame.unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            if capture {
                gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, w as i32, h as i32)
            }
            let (p, u) = &self.bloom;
            gl.use_program(Some(p.id));
            for (l, v) in u.iter().zip([mag, alpha, redtint]) {
                gl.uniform_1_f32(l.as_ref(), v)
            }
            gl.uniform_1_i32(u[3].as_ref(), 0);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                if additive {
                    glow::ONE
                } else {
                    glow::ONE_MINUS_SRC_ALPHA
                },
                glow::ZERO,
                glow::ONE,
            );
            gl.draw_arrays(glow::TRIANGLES, first, 6);
        }
    }

    /// The frame so far copied into the copy texture bloom uses (bound, on texture unit 0; scissoring off).
    fn copy_frame(&mut self, w: usize, h: usize) -> glow::Texture {
        self.copy_frame_part(w, h, [0, 0, w as i32, h as i32])
    }

    /// `copy_frame` of only `[x, y, w, h]` (GL px, from the bottom): the rest of the copy keeps what it had.
    fn copy_frame_part(&mut self, w: usize, h: usize, [px, py, pw, ph]: [i32; 4]) -> glow::Texture {
        unsafe {
            let gl = &self.gl;
            if !matches!(self.frame, Some((_, fw, fh)) if (fw, fh) == (w, h)) {
                if let Some((t, ..)) = self.frame.take() {
                    gl.delete_texture(t)
                }
                let t = texture(gl, 1, 1, None);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGB as i32,
                    w as i32,
                    h as i32,
                    0,
                    glow::RGB,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(None),
                );
                self.frame = Some((t, w, h));
            }
            let (copy, ..) = self.frame.unwrap();
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(copy));
            gl.disable(glow::SCISSOR_TEST);
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, px, py, px, py, pw, ph);
            copy
        }
    }

    /// `Cmd::Dodge`: the frame so far copied out, then drawn back colour-dodged by `rgb` (0..1) × `alpha`.
    fn dodge(&mut self, w: usize, h: usize, rgb: [f32; 3], alpha: f32, first: i32) {
        unsafe {
            if self.dodge.is_none() {
                const FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
uniform sampler2D u_Tex; uniform vec2 u_Size; uniform vec3 u_Colour; uniform float u_Alpha;
void main(void) {
    vec3 b = texture2D(u_Tex, gl_FragCoord.xy / u_Size).rgb;
    vec3 g = u_Colour * u_Alpha;
    gl_FragColor = vec4(min(b / max(1.0 - g, 1e-5), 1.0), 1.0);
}
";
                self.dodge = Some(
                    link(&self.gl, YUV_VS, FS).map_err(|e| eprintln!("osmium: dodge shader: {e}")),
                );
            }
            let Some(Ok(prog)) = self.dodge else { return };
            self.copy_frame(w, h);
            let gl = &self.gl;
            gl.disable(glow::BLEND);
            gl.use_program(Some(prog));
            gl.uniform_1_i32(gl.get_uniform_location(prog, "u_Tex").as_ref(), 0);
            gl.uniform_2_f32(
                gl.get_uniform_location(prog, "u_Size").as_ref(),
                w as f32,
                h as f32,
            );
            gl.uniform_3_f32(
                gl.get_uniform_location(prog, "u_Colour").as_ref(),
                rgb[0],
                rgb[1],
                rgb[2],
            );
            gl.uniform_1_f32(gl.get_uniform_location(prog, "u_Alpha").as_ref(), alpha);
            gl.draw_arrays(glow::TRIANGLES, first, 6);
            gl.enable(glow::BLEND);
        }
        self.apply_clip();
    }

    /// `Cmd::Hold`: the frame so far copied out for `Cmd::Merge` (`additive`: and cleared to black, the group is drawn as light).
    // shortcut: an 8-bit copy, so light past white (HDR output's boosted objects) under a group clips, as under bloom; a half-float copy if a group is ever drawn over those
    fn hold(&mut self, w: usize, h: usize, additive: bool) {
        unsafe {
            let gl = &self.gl;
            if !matches!(self.held, Some((_, hw, hh)) if (hw, hh) == (w, h)) {
                if let Some((t, ..)) = self.held.take() {
                    gl.delete_texture(t)
                }
                let t = texture(gl, 1, 1, None);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGB as i32,
                    w as i32,
                    h as i32,
                    0,
                    glow::RGB,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(None),
                );
                self.held = Some((t, w, h));
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
            gl.bind_texture(glow::TEXTURE_2D, self.held.map(|h| h.0));
            gl.disable(glow::SCISSOR_TEST);
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, w as i32, h as i32);
            if additive {
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT)
            }
        }
        self.apply_clip();
    }

    /// `Cmd::Blur`: only what the clip needs, at a reduced resolution once σ is wide enough not to show it (`blur_scale`): the frame
    /// copied out around the clip (σ x 3 each way), blurred across into a small target (bilinear taps average each 2x2 block on the
    /// way down), then down into a second one, then drawn back up under the clip (25 taps a pass, σ/4 px apart: ±3σ).
    fn blur(&mut self, w: usize, h: usize, sigma: f32, first: i32) {
        unsafe {
            if self.blur.is_none() {
                const FS: &str = "#ifdef GL_ES\nprecision highp float;\n#endif
uniform sampler2D u_Tex; uniform vec2 u_Size; uniform vec2 u_Step;
void main(void) {
    vec2 uv = gl_FragCoord.xy / u_Size;
    vec3 c = vec3(0.0); float sum = 0.0;
    for (int k = -12; k <= 12; k++) { float x = float(k) / 4.0; float wt = exp(-0.5 * x * x); c += texture2D(u_Tex, uv + u_Step * float(k)).rgb * wt; sum += wt; }
    gl_FragColor = vec4(c / sum, 1.0);
}
";
                self.blur = Some(
                    link(&self.gl, YUV_VS, FS)
                        .map_err(|e| eprintln!("osmium: blur shader: {e}"))
                        .map(|p| (p, None)),
                );
            }
            let Some(Ok((prog, targets))) = self.blur.as_mut() else {
                return;
            };
            let prog = *prog;
            let k = blur_scale(sigma);
            let (sw, sh) = (w.div_ceil(k), h.div_ceil(k));
            let gl = &self.gl;
            if !matches!(targets, Some(t) if (t.w, t.h, t.scale) == (w, h, k)) {
                if let Some(t) = targets.take() {
                    for (f, x) in [t.across, t.down]
                        .into_iter()
                        .chain(t.chain.into_iter().map(|(f, x, ..)| (f, x)))
                    {
                        gl.delete_framebuffer(f);
                        gl.delete_texture(x)
                    }
                }
                let chain = std::iter::successors(Some(2usize), |s| (*s < k).then_some(s * 2))
                    .filter(|_| k > 1)
                    .map(|s| {
                        let (cw, ch) = (w.div_ceil(s), h.div_ceil(s));
                        let (f, x) = target_texture(gl, cw as u32, ch as u32, false);
                        (f, x, cw, ch)
                    })
                    .collect();
                *targets = Some(BlurTargets {
                    across: target_texture(gl, sw as u32, sh as u32, false),
                    down: target_texture(gl, sw as u32, sh as u32, false),
                    chain,
                    w,
                    h,
                    scale: k,
                });
            }
            let t = targets.as_ref().unwrap();
            let (across, down) = (t.across, t.down);
            let chain: Vec<_> = t.chain.iter().copied().collect();
            // the area to blur (GL px, from the bottom) and how far the taps reach
            let [rx, ry, rw, rh] = self.clip.unwrap_or([0, 0, w as i32, h as i32]);
            let pad = (3.0 * sigma).ceil() as i32 + 2;
            let part = |x0: i32, y0: i32, x1: i32, y1: i32, (mw, mh): (i32, i32)| {
                let (x0, y0) = (x0.clamp(0, mw), y0.clamp(0, mh));
                [x0, y0, x1.clamp(0, mw) - x0, y1.clamp(0, mh) - y0]
            };
            let copy = self.copy_frame_part(
                w,
                h,
                part(
                    rx - pad,
                    ry - pad,
                    rx + rw + pad,
                    ry + rh + pad,
                    (w as i32, h as i32),
                ),
            );
            // the same area in the small targets, a texel of margin for the bilinear reads around it
            let ki = k as i32;
            let small = |x0: i32, y0: i32, x1: i32, y1: i32| {
                part(
                    x0.div_euclid(ki) - 1,
                    y0.div_euclid(ki) - 1,
                    x1 / ki + 2,
                    y1 / ki + 2,
                    (sw as i32, sh as i32),
                )
            };
            let gl = &self.gl;
            gl.disable(glow::BLEND);
            gl.enable(glow::SCISSOR_TEST);
            gl.use_program(Some(prog));
            gl.uniform_1_i32(gl.get_uniform_location(prog, "u_Tex").as_ref(), 0);
            // the copy halved down to the blur's resolution, each pixel one bilinear read at the corner its 2x2 source block shares
            // (no taps apart: u_Step 0); scissored to the area, a margin of pixels around it
            let (mut src, mut src_w, mut src_h) = (copy, w, h);
            for (i, &(f, x, cw, ch)) in chain.iter().enumerate() {
                let s = 2i32 << i;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                gl.viewport(0, 0, cw as i32, ch as i32);
                let sc = part(
                    (rx - pad).div_euclid(s) - 2,
                    (ry - pad).div_euclid(s) - 2,
                    (rx + rw + pad) / s + 3,
                    (ry + rh + pad) / s + 3,
                    (cw as i32, ch as i32),
                );
                gl.scissor(sc[0], sc[1], sc[2], sc[3]);
                gl.bind_texture(glow::TEXTURE_2D, Some(src));
                gl.uniform_2_f32(
                    gl.get_uniform_location(prog, "u_Size").as_ref(),
                    src_w as f32 / 2.0,
                    src_h as f32 / 2.0,
                );
                gl.uniform_2_f32(gl.get_uniform_location(prog, "u_Step").as_ref(), 0.0, 0.0);
                gl.draw_arrays(glow::TRIANGLES, first, 6);
                (src, src_w, src_h) = (x, cw, ch);
            }
            gl.viewport(0, 0, sw as i32, sh as i32);
            // u_Size: the small target's pixel → the source's texture coordinates; u_Step: σ/4 frame px in them
            let step = sigma / 4.0;
            let size0 = if chain.is_empty() {
                (w as f32 / k as f32, h as f32 / k as f32)
            } else {
                (sw as f32, sh as f32)
            };
            for (dst, src, size, st, sc) in [
                (
                    across.0,
                    src,
                    size0,
                    (step / if chain.is_empty() { w } else { sw * k } as f32, 0.0),
                    small(rx, ry - pad, rx + rw, ry + rh + pad),
                ),
                (
                    down.0,
                    across.1,
                    (sw as f32, sh as f32),
                    (0.0, step / (sh * k) as f32),
                    small(rx, ry, rx + rw, ry + rh),
                ),
            ] {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dst));
                gl.scissor(sc[0], sc[1], sc[2], sc[3]);
                gl.bind_texture(glow::TEXTURE_2D, Some(src));
                gl.uniform_2_f32(
                    gl.get_uniform_location(prog, "u_Size").as_ref(),
                    size.0,
                    size.1,
                );
                gl.uniform_2_f32(gl.get_uniform_location(prog, "u_Step").as_ref(), st.0, st.1);
                gl.draw_arrays(glow::TRIANGLES, first, 6);
            }
            // back up into the frame under the clip, one bilinear read a pixel
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
            gl.viewport(0, 0, w as i32, h as i32);
            gl.use_program(Some(self.p2.id));
            gl.bind_texture(glow::TEXTURE_2D, Some(down.1));
            gl.scissor(rx, ry, rw, rh);
            gl.draw_arrays(glow::TRIANGLES, first + 6, 6);
            gl.enable(glow::BLEND);
        }
        self.apply_clip();
    }

    /// The slider-body target (colour texture + 16-bit depth), sized to the frame.
    fn body_target(&mut self, w: usize, h: usize) -> glow::Texture {
        if !matches!(self.body, Some((.., bw, bh)) if (bw, bh) == (w, h)) {
            if let Some(b) = self.body.take() {
                self.delete_body_target(b)
            }
            self.body = Some(self.new_body_target(w, h));
        }
        self.body.unwrap().1
    }

    fn new_body_target(&self, w: usize, h: usize) -> BodyTarget {
        unsafe {
            let gl = &self.gl;
            let t = texture(gl, w as u32, h as u32, None);
            let f = gl.create_framebuffer().expect("fbo");
            let rb = gl.create_renderbuffer().expect("rb");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::DEPTH_COMPONENT16,
                w as i32,
                h as i32,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(t),
                0,
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(rb),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
            (f, t, rb, w, h)
        }
    }

    fn delete_body_target(&self, (f, t, rb, ..): BodyTarget) {
        unsafe {
            self.gl.delete_framebuffer(f);
            self.gl.delete_texture(t);
            self.gl.delete_renderbuffer(rb)
        }
    }

    /// The `Growing` target for a long body: its index, the point to draw on from (None: all of it, over a cleared target) and its
    /// texture. None: no room for another.
    fn grow(
        &mut self,
        path: &[(f32, f32)],
        r: f32,
        grad: &[Rgba; TEX_W],
        size: (usize, usize),
    ) -> Option<(usize, Option<usize>, glow::Texture)> {
        let last = self.frame_no;
        for (i, g) in self.growing.iter_mut().enumerate() {
            if (g.target.3, g.target.4) != size {
                continue;
            }
            if let Some(mut from) = g.grown(path, r, grad) {
                if g.path == path {
                    from = path.len()
                }
                g.path.truncate(from);
                g.path.extend_from_slice(&path[from..]);
                g.last = last;
                return Some((i, Some(from), g.target.1));
            }
        }
        if self.growing.len() >= Growing::MAX {
            return None;
        }
        let target = self.new_body_target(size.0, size.1);
        self.growing.push(Growing {
            target,
            path: path.to_vec(),
            radius: r,
            grad: *grad,
            last,
        });
        Some((self.growing.len() - 1, None, target.1))
    }

    /// Render a slider body's cone mesh into the body target, within `bounds` (screen px); `keep`: also returns a texture of its own
    /// with those pixels (the bounds only, row 0 at the bottom).
    fn body(
        &mut self,
        w: usize,
        h: usize,
        path: &[(f32, f32)],
        r: f32,
        grad: &[Rgba; TEX_W],
        bounds: [f32; 4],
        keep: bool,
        grow: Option<(usize, bool)>,
    ) -> Option<glow::Texture> {
        let (fbo, clear) = match grow {
            Some((slot, clear)) => (self.growing[slot].target.0, clear),
            None => {
                self.body_target(w, h);
                (self.body.unwrap().0, true)
            }
        };
        let mut kept = None;
        unsafe {
            let gl = &self.gl;
            let [bx0, by0, bx1, by1] = bounds;
            let (x, y, bw, bh) = (
                bx0 as i32,
                (h as f32 - by1) as i32,
                (bx1 - bx0) as i32,
                (by1 - by0) as i32,
            );
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(x, y, bw, bh);
            // gradient strip (built per combo colour)
            let px: Vec<u8> = grad
                .iter()
                .flat_map(|c| c.map(|v| v.round().clamp(0.0, 255.0) as u8))
                .collect();
            gl.bind_texture(glow::TEXTURE_2D, Some(self.grad));
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                TEX_W as i32,
                1,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                PixelUnpackData::Slice(Some(&px)),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            if clear {
                // (one that grows gets past today's bounds)
                if grow.is_some() {
                    gl.disable(glow::SCISSOR_TEST)
                }
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.clear_depth_f32(1.0);
                gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
                gl.enable(glow::SCISSOR_TEST)
            }
            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.use_program(Some(self.p3.id));
            let v = body_mesh(path, r, bounds);
            self.attribs(self.mesh_vbo, &[3, 4, 2]);
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 4),
                glow::STREAM_DRAW,
            );
            gl.draw_arrays(glow::TRIANGLES, 0, (v.len() / 9) as i32);
            if keep {
                let t = texture(gl, bw as u32, bh as u32, None);
                gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, x, y, bw, bh);
                kept = Some(t);
            }
            gl.disable(glow::DEPTH_TEST);
            gl.enable(glow::BLEND);
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.out);
        }
        self.apply_clip();
        kept
    }

    /// The draw list's clip back on the scissor (or off).
    fn apply_clip(&self) {
        unsafe {
            match self.clip {
                Some([x, y, w, h]) => {
                    self.gl.enable(glow::SCISSOR_TEST);
                    self.gl.scissor(x, y, w, h)
                }
                None => self.gl.disable(glow::SCISSOR_TEST),
            }
        }
    }
}

/// One step of the frame's draw: a run of triangles from the frame's vertex buffer, or something that needs its own passes.
enum Op<'a> {
    Draw {
        tex: glow::Texture,
        additive: bool,
        first: i32,
        count: i32,
    },
    /// render this body into the body target (`store`: and keep its pixels under this key)
    Body {
        path: &'a [(f32, f32)],
        radius: f32,
        grad: &'a [Rgba; TEX_W],
        bounds: [f32; 4],
        store: Option<u64>,
        /// into this `Growing`'s target instead (cleared first?)
        grow: Option<(usize, bool)>,
    },
    Bloom {
        mag: f32,
        alpha: f32,
        redtint: f32,
        additive: bool,
        capture: bool,
        first: i32,
    },
    Clip(Option<[i32; 4]>),
    /// the highlight boost for the draws that follow (1: none)
    Boost(f32),
    /// `Cmd::Hold` (additive)
    Hold(bool),
    /// `Cmd::Merge`: the held frame's whole-frame quad at vertex `first`
    Merge {
        additive: bool,
        first: i32,
    },
    /// blur what's drawn so far (`Cmd::Blur`), its clip-space quad at vertex `first`
    Blur {
        sigma: f32,
        first: i32,
    },
    /// colour-dodge what's drawn so far (`Cmd::Dodge`), its clip-space quad at vertex `first`
    Dodge {
        rgb: [f32; 3],
        alpha: f32,
        first: i32,
    },
    /// `Cmd::Keep`: the frame copied into the kept texture
    Keep,
    /// `Cmd::Keep { clear: true }`: the frame cleared to black
    Clear,
    /// `Cmd::Blur` too narrow to blur but darkened: the frame × the alpha of the whole-frame quad at vertex `first`
    Dim {
        first: i32,
    },
    /// `Cmd::Warp`: the kept copy as `count` vertices from `first`
    Warp {
        first: i32,
        count: i32,
    },
    /// `Cmd::Reveal`: its quad at vertex `first`
    Reveal {
        tex: glow::Texture,
        progress: f32,
        soft: f32,
        first: i32,
        count: i32,
    },
}

/// What a rendered slider body depends on (path, radius, gradient, frame size), hashed (FNV-1a over the 32-bit words).
fn body_key(path: &[(f32, f32)], r: f32, grad: &[Rgba; TEX_W], size: (usize, usize)) -> u64 {
    let mut k = 0xcbf29ce484222325u64;
    let mut add = |v: u32| k = (k ^ v as u64).wrapping_mul(0x100000001b3);
    add(size.0 as u32);
    add(size.1 as u32);
    add(r.to_bits());
    add(path.len() as u32);
    for p in path {
        add(p.0.to_bits());
        add(p.1.to_bits())
    }
    for c in grad.iter().flatten() {
        add(c.to_bits())
    }
    k
}

/// Stable's slider cone mesh, vertex = x y z r g b a u v: per segment two quads from the centre line (z=1, u=1-1/128)
/// out to ±radius (z=0, u=0), plus a full fan at every path point for the round caps/joins (stable fans only the outer side of each turn, which
/// the depth test makes equivalent). A path that runs over itself (Sliderator's: thousands of points on a few hundred places) gets each
/// segment and point once: the same triangles again only change the rounding (1/255 on a few pixels).
/// Only what reaches into `bounds` (x0, y0, x1, y1): most of an Aspire slider can lie off the screen.
pub fn body_mesh(path: &[(f32, f32)], r: f32, bounds: [f32; 4]) -> Vec<f32> {
    const FAN: usize = 48; // 24 steps per half turn (π/24), as stable
    let uc = 1.0 - 1.0 / TEX_W as f32;
    // every point's fan turns through the same angles
    let fan: [(f32, f32); FAN + 1] = std::array::from_fn(|j| {
        let a = j as f32 * std::f32::consts::TAU / FAN as f32;
        (r * a.cos(), r * a.sin())
    });
    let [x0, y0, x1, y1] = [bounds[0] - r, bounds[1] - r, bounds[2] + r, bounds[3] + r];
    let inside = |a: (f32, f32), b: (f32, f32)| {
        a.0.max(b.0) >= x0 && a.0.min(b.0) <= x1 && a.1.max(b.1) >= y0 && a.1.min(b.1) <= y1
    };
    let bits = |p: (f32, f32)| (p.0.to_bits(), p.1.to_bits());
    let mut seen = HashSet::with_capacity(path.len());
    let points: Vec<_> = path
        .iter()
        .filter(|&&p| inside(p, p) && seen.insert(bits(p)))
        .collect();
    let mut drawn = HashSet::with_capacity(path.len());
    let mut v = Vec::with_capacity(points.len().min(Growing::POINTS * 4) * (12 + FAN * 3) * 9);
    let mut vert = |x: f32, y: f32, z: f32, u: f32| v.extend([x, y, z, 1.0, 1.0, 1.0, 1.0, u, 0.5]);
    for s in path.windows(2) {
        let (a, b) = (s[0], s[1]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let (ka, kb) = (bits(a), bits(b));
        if len == 0.0 || !inside(a, b) || !drawn.insert((ka.min(kb), ka.max(kb))) {
            continue;
        }
        let (nx, ny) = (-(b.1 - a.1) / len * r, (b.0 - a.0) / len * r);
        for k in [1.0, -1.0] {
            let (ea, eb) = ((a.0 + nx * k, a.1 + ny * k), (b.0 + nx * k, b.1 + ny * k));
            for (p, z) in [
                (ea, 0.0),
                (a, 1.0),
                (b, 1.0),
                (ea, 0.0),
                (b, 1.0),
                (eb, 0.0),
            ] {
                vert(p.0, p.1, z, if z == 1.0 { uc } else { 0.0 })
            }
        }
    }
    // a long body's joints fill just the outer side of their turn, as stable's do; its ends are round
    let points = if path.len() < Growing::POINTS {
        points
    } else {
        let mut clean: Vec<(f32, f32)> = Vec::with_capacity(path.len());
        for &p in path {
            if clean.last() != Some(&p) {
                clean.push(p)
            }
        }
        let mut turned = HashSet::with_capacity(clean.len());
        for s in clean.windows(3) {
            let (a, p, b) = (s[0], s[1], s[2]);
            let (ka, kb) = (bits(a), bits(b));
            if !inside(p, p) || !turned.insert((bits(p), ka.min(kb), ka.max(kb))) {
                continue;
            }
            use std::f32::consts::{FRAC_PI_2, PI, TAU};
            let from = (p.1 - a.1).atan2(p.0 - a.0);
            let turn = ((b.1 - p.1).atan2(b.0 - p.0) - from + PI).rem_euclid(TAU) - PI;
            let n = (turn.abs() / (TAU / FAN as f32)).ceil();
            let rim = |j: f32| {
                let a = from - FRAC_PI_2 * turn.signum() + turn * j / n;
                (p.0 + r * a.cos(), p.1 + r * a.sin())
            };
            for j in 0..n as usize {
                let (c, d) = (rim(j as f32), rim(j as f32 + 1.0));
                vert(p.0, p.1, 1.0, uc);
                vert(c.0, c.1, 0.0, 0.0);
                vert(d.0, d.1, 0.0, 0.0);
            }
        }
        [&path[0], &path[path.len() - 1]]
            .into_iter()
            .filter(|&&p| inside(p, p))
            .collect()
    };
    for &(x, y) in points {
        for w in fan.windows(2) {
            vert(x, y, 1.0, uc);
            vert(x + w[0].0, y + w[0].1, 0.0, 0.0);
            vert(x + w[1].0, y + w[1].1, 0.0, 0.0);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn body_mesh_counts() {
        const ALL: [f32; 4] = [-100.0, -100.0, 100.0, 100.0];
        // off the screen: a point far away costs nothing, a segment across it stays
        let far = super::body_mesh(&[(-900.0, 0.0), (900.0, 0.0)], 5.0, ALL);
        assert_eq!(far.len(), 12 * 9);
        // 1 segment: 2 quads (12 verts) + 2 fans of 48 tris (288 verts), 9 floats each
        assert_eq!(
            super::body_mesh(&[(0.0, 0.0), (10.0, 0.0)], 5.0, ALL).len(),
            (12 + 288) * 9
        );
        // a long straight one: the segments and two round ends, nothing at the joints
        let long: Vec<_> = (0..600).map(|i| (i as f32 * 0.1, 0.0)).collect();
        assert_eq!(
            super::body_mesh(&long, 5.0, ALL).len(),
            (599 * 12 + 288) * 9
        );
        // a right angle in it: a quarter of a fan, all on the outer side
        let bent: Vec<_> = (0..600)
            .map(|i| {
                if i < 300 {
                    (i as f32, 0.0)
                } else {
                    (299.0, i as f32 - 299.0)
                }
            })
            .collect();
        let v = super::body_mesh(&bent, 5.0, [-1e3, -1e3, 1e3, 1e3]);
        assert_eq!(v.len(), (599 * 12 + 12 * 3 + 288) * 9);
        assert!(v[599 * 12 * 9..][..12 * 27]
            .chunks(9)
            .all(|p| p[0] > 298.99 && p[1] < 0.01));
        // back over itself: nothing new to draw
        let (a, b) = ((0.0, 0.0), (10.0, 0.0));
        assert_eq!(
            super::body_mesh(&[a, b, b, a, b], 5.0, ALL),
            super::body_mesh(&[a, b], 5.0, ALL)
        );
        // the fan's rim, vertex by vertex: centre + r·(cos, sin) of each step's two angles
        let v = super::body_mesh(&[(3.0, 4.0)], 5.0, ALL);
        let ang = |j: usize| j as f32 * std::f32::consts::TAU / 48.0;
        for i in 0..48 {
            let rim = |j: usize| [3.0 + 5.0 * ang(j).cos(), 4.0 + 5.0 * ang(j).sin()];
            assert_eq!(
                (&v[i * 27 + 9..i * 27 + 11], &v[i * 27 + 18..i * 27 + 20]),
                (&rim(i)[..], &rim(i + 1)[..])
            );
        }
    }
}

#[cfg(test)]
mod prepare_tests {
    use super::*;

    fn sprite(img: &Arc<Image>, uv: [f32; 4]) -> Cmd {
        Cmd::Sprite {
            img: img.clone(),
            cx: 10.0,
            cy: 10.0,
            w: 4.0,
            h: 4.0,
            ang: 0.0,
            uv,
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        }
    }

    /// An image moves into the atlas on its second frame (the GL side is told where), sprites of one page batch together, texture
    /// coordinates past the edges keep the image's own texture, and an image no longer referenced is reported freed.
    #[test]
    fn atlas_bookkeeping() {
        let mut book = Book {
            page_size: 64,
            ..Book::default()
        };
        let (a, b) = (
            Arc::new(Image {
                w: 2,
                h: 2,
                rgba: vec![255; 16],
            }),
            Arc::new(Image {
                w: 3,
                h: 1,
                rgba: vec![9; 12],
            }),
        );
        let mut cv = Canvas::new(100, 100, 0);
        cv.cmds = vec![
            sprite(&a, [0.0, 0.0, 1.0, 1.0]),
            sprite(&b, [0.0, 0.0, 1.0, 1.0]),
        ];
        let p1 = prepare(&mut book, &cv);
        assert!(p1.place.is_empty());
        assert!(matches!(
            p1.ops.as_slice(),
            [
                PrepOp::Quads {
                    tex: TexRef::Own { .. },
                    count: 6,
                    ..
                },
                PrepOp::Quads {
                    tex: TexRef::Own { .. },
                    count: 6,
                    ..
                }
            ]
        ));
        let p2 = prepare(&mut book, &cv);
        assert_eq!(p2.place.len(), 2);
        assert_eq!(
            p2.ops,
            [PrepOp::Quads {
                tex: TexRef::Page(0),
                additive: false,
                first: 0,
                count: 12
            }]
        );
        // the first sprite's corners map into its padded place: (1, 1) .. (3, 3) of 64
        assert_eq!((p2.verts[6], p2.verts[7]), (1.0 / 64.0, 1.0 / 64.0));
        cv.cmds = vec![sprite(&a, [0.0, 0.0, 2.0, 1.0])];
        let p3 = prepare(&mut book, &cv);
        assert!(matches!(
            p3.ops.as_slice(),
            [PrepOp::Quads {
                tex: TexRef::Own { cmd: 0, .. },
                ..
            }]
        ));
        let key_b = Arc::as_ptr(&b) as usize;
        // (drawn frames are dropped; a frame's placements hold their images until the GL side copied them)
        drop((b, p1, p2, p3));
        let mut p4 = prepare(&mut book, &cv);
        assert_eq!(p4.freed, [key_b]);
        // a replaced frame's work goes first
        let mut old = Prepared {
            place: vec![(0, 5, 5, a.clone())],
            freed: vec![1],
            ..Prepared::default()
        };
        p4.take_work_of(&mut old);
        assert_eq!(
            (p4.place.len(), p4.freed.as_slice(), old.place.len()),
            (1, [1, key_b].as_slice(), 0)
        );
    }
}
