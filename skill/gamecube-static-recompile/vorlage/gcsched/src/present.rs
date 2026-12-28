//! Bildausgabe: zeichnet das Spielbild in echter Pixelauflösung des Fensters, wahlweise mit Filter,
//! und legt die Menüebene darüber. Eigenes wgpu-Gerät, damit der GX-Thread nie auf das Fenster wartet.

use minifb::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use std::sync::Arc;
use crate::gx::gpu::OutTex;
use crate::ui::Settings;

/// Fernsehgehäuse; die Nummern stehen so in settings.ini und in bezel.wgsl
pub const CASES: [&str; 4] = ["Aus", "Holz (70er)", "Silber (um 2000)", "Elben"];
pub const FILTERS: [&str; 4] = ["Aus (weich)", "Scharfe Pixel", "Röhre, fein", "Röhre, kräftig"];
const FMT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const RGBA: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Größe der Vorstufen des Röhrenfilters; die Zeilen sind so hoch wie die Zahl der Bildzeilen
const BEAM_W: u32 = 1280;
const HALO: (u32, u32) = (320, 240);
const LINEAR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
fn lines(filter: u8) -> u32 { if filter == 3 { 240 } else { 480 } }

const SHADER: &str = r#"
struct U { rect: vec4<f32>, mode: u32, frame: u32, win: vec2<u32>, scan: vec4<f32> };   // win = Fenstergröße in Pixeln, scan.x = Stärke der Bildzeilen 0..1, scan.y = 1: Leistungsanzeige im Gehäuse, scan.z = Gamma des Spielbilds (2.2 geteilt durch die Helligkeit)
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var img: texture_2d<f32>;
@group(0) @binding(2) var ovl: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;
@group(0) @binding(4) var bez: texture_2d<f32>;
@group(0) @binding(5) var beam: texture_2d<f32>;   // Vorstufen des Röhrenfilters, linear: Bildzeilen ...
@group(0) @binding(6) var halo: texture_2d<f32>;   // ... und Überstrahlen
const SRC = vec2<f32>(640.0, 480.0);

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
fn tap(uv: vec2<f32>) -> vec3<f32> { return textureSampleLevel(img, smp, uv, 0.0).rgb; }
fn lin(c: vec3<f32>) -> vec3<f32> { return pow(c, vec3<f32>(2.2)); }
fn lit(c: vec3<f32>) -> vec3<f32> { return pow(c, vec3<f32>(u.scan.z)); }   // wie lin, aber mit der eingestellten Helligkeit: nur für das Spielbild

// Pixelkanten bleiben scharf, werden aber über genau einen Bildschirmpixel geglättet
fn sharp(uv: vec2<f32>) -> vec3<f32> {
    let src = vec2<f32>(textureDimensions(img));
    let t = uv * src; let k = max(u.rect.zw / src, vec2<f32>(1.0));
    return tap((floor(t) + clamp((fract(t) - 0.5) * k + 0.5, vec2<f32>(0.0), vec2<f32>(1.0))) / src);
}

// Mittelwert über einen Bildpunkt der Vorlage (640x480), falls das Spiel intern höher aufgelöst zeichnet
fn area(uv: vec2<f32>) -> vec3<f32> {
    if (textureDimensions(img).x <= 640u) { return lit(tap(uv)); }
    let o = 0.25 / SRC;
    return (lit(tap(uv + o)) + lit(tap(uv - o)) + lit(tap(uv + vec2<f32>(o.x, -o.y))) + lit(tap(uv + vec2<f32>(-o.x, o.y)))) * 0.25;
}

// Vorstufen des Röhrenfilters. Sie hängen nur vom Spielbild ab und werden je Bild einmal klein berechnet statt für jeden Bildschirmpixel.
@fragment fn pre_beam(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / vec2<f32>(f32(BEAM_W), select(480.0, 240.0, u.mode == 3u)); let dx = vec2<f32>(0.55 / SRC.x, 0.0);
    return vec4<f32>(area(uv) * 0.5 + area(uv - dx) * 0.25 + area(uv + dx) * 0.25, 1.0);
}
@fragment fn pre_halo(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / vec2<f32>(f32(HALO_W), f32(HALO_H)); var g = vec3<f32>(0.0);
    for (var i = 0; i < 8; i++) { let a = f32(i) * 0.7854; g += lit(tap(uv + vec2<f32>(cos(a), sin(a)) * 4.5 / SRC)); }
    return vec4<f32>(g / 8.0, 1.0);
}

// Wölbung des Glases: Bildschirmlage 0..1 -> Lage im Bild, -1..1
fn warp(uv: vec2<f32>) -> vec2<f32> {
    let c = uv * 2.0 - 1.0;
    var k = select(vec2<f32>(0.012, 0.018), vec2<f32>(0.028, 0.040), u.mode == 3u);
    if (u.frame == 2u) { k = select(vec2<f32>(0.0, 0.005), vec2<f32>(0.002, 0.011), u.mode == 3u); }   // Streifenröhre: senkrecht gerade, fast flach
    return c * (1.0 + c.yx * c.yx * k);
}
// Abstand zum Rand der Röhre in Bildschirmpixeln (innen negativ); mit Gehäuse sind die Ecken rund
fn tube(pos: vec2<f32>) -> f32 {
    let half = u.rect.zw * 0.5; var k = array<f32, 4>(0.0, 0.055, 0.016, 0.085); let r = u.rect.w * k[u.frame & 3u];
    let q = abs(warp((pos - u.rect.xy) / u.rect.zw)) * half - half + r;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Bildröhre: gewölbtes Glas, Zeilen mit helligkeitsabhängiger Strahlbreite, Streifenmaske, leichtes Überstrahlen
fn crt(uv0: vec2<f32>, px: vec2<f32>, strong: bool) -> vec3<f32> {
    let edge = clamp(-tube(px), 0.0, 1.0);               // Rand der Röhre weich ausblenden
    if (edge <= 0.0) { return vec3<f32>(0.0); }
    let lines = select(480.0, 240.0, strong);
    let c = warp(uv0);
    let uv = c * 0.5 + 0.5;
    let y = uv.y * lines; let first = floor(y - 0.5);
    let ppl = u.rect.w / lines;                          // Bildschirmpixel pro Zeile
    let depth = smoothstep(1.4, 3.0, ppl);               // zu kleine Fenster: Zeilen ausblenden statt Moiré
    var col = vec3<f32>(0.0);
    for (var i = 0; i < 2; i++) {
        let l = first + f32(i);
        let s = textureSampleLevel(beam, smp, vec2<f32>(uv.x, (l + 0.5) / lines), 0.0).rgb;
        // Strahlbreite in Zeilen: je schmaler, desto dunkler die Lücken; helle Stellen werden etwas breiter
        let w = mix(0.50, 0.15, u.scan.x) + 0.07 * clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
        let pk = s / (w * 2.5066);                       // Fläche 1: Helligkeit bleibt im Mittel erhalten ...
        let k2 = pk * pk; let amp = pk / sqrt(sqrt(1.0 + k2 * k2));   // ... außer in Spitzlichtern, sonst liefen die Lücken zu
        let d = vec3<f32>((y - 0.5 - l) / w);
        col += amp * exp(-0.5 * d * d);
    }
    if (depth < 1.0) { col = mix(lit(tap(uv)), col, depth); }
    col += textureSampleLevel(halo, smp, uv, 0.0).rgb * select(0.05, 0.09, strong);
    // Streifenmaske (Rot/Grün/Blau), Helligkeit im Mittel ausgeglichen
    let tri = max(3.0, round(u.rect.z / 800.0));
    let m = floor(fract(px.x / tri) * 3.0);
    let lo = mix(1.0, select(0.80, 0.62, strong), smoothstep(700.0, 1200.0, u.rect.z));
    let mask = vec3<f32>(select(lo, 1.0, m == 0.0), select(lo, 1.0, m == 1.0), select(lo, 1.0, m == 2.0)) * 3.0 / (1.0 + 2.0 * lo);
    col *= mask;
    col *= 1.0 - dot(c, c) * select(0.05, 0.10, strong);
    col *= edge;
    col = select(col, 0.8 + 0.2 * tanh((col - 0.8) / 0.2), col > vec3<f32>(0.8));   // Spitzlichter weich begrenzen
    return pow(max(col, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = (pos.xy - u.rect.xy) / u.rect.zw;
    var c = vec3<f32>(0.0);
    if (all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0))) {
        switch u.mode {
            case 1u: { c = pow(lit(sharp(uv)), vec3<f32>(1.0 / 2.2)); }
            case 2u: { c = crt(uv, pos.xy, false); }
            case 3u: { c = crt(uv, pos.xy, true); }
            default: { c = pow(lit(tap(uv)), vec3<f32>(1.0 / 2.2)); }
        }
    }
    if (u.frame > 0u) {
        let d = tube(pos.xy);
        if (d > -1.0) {
            // Gehäuse; die Blende spiegelt das Licht des Bildrands
            var b = lin(textureLoad(bez, vec2<i32>(pos.xy), 0).rgb);
            let t = d / u.rect.w / 0.034;
            if (t < 1.0) {
                let m = 1.0 - abs(1.0 - clamp(abs(warp(uv)), vec2<f32>(0.0), vec2<f32>(1.3)));   // am Rand gespiegelt
                let q = sign(uv - 0.5) * m * 0.5 + 0.5;
                var g = vec3<f32>(0.0);
                for (var i = 0; i < 8; i++) { let a = f32(i) * 0.7854 + 0.3; g += lit(tap(q + vec2<f32>(cos(a), sin(a)) * (6.0 + 16.0 * t) / SRC)); }
                b += g / 8.0 * 0.22 * pow(1.0 - max(t, 0.0), 2.0);
            }
            c = pow(lin(c) + b * clamp(d + 1.0, 0.0, 1.0), vec3<f32>(1.0 / 2.2));
        }
    }
    let o = textureLoad(ovl, vec2<i32>(pos.xy), 0);
    return vec4<f32>(o.rgb + c * (1.0 - o.a), 1.0);
}
"#;

fn shader() -> String { format!("const BEAM_W = {BEAM_W}; const HALO_W = {}; const HALO_H = {};\n{SHADER}{}", HALO.0, HALO.1, include_str!("bezel.wgsl")) }

#[link(name = "objc")]
extern "C" { fn sel_registerName(n: *const u8) -> *mut c_void; fn objc_msgSend(); }
#[repr(C)] struct Rect { x: f64, y: f64, w: f64, h: f64 }

/// Größe des Fensterinhalts in Bildschirmpixeln (Retina berücksichtigt)
fn pixel_size(view: *mut c_void) -> (u32, u32) {
    unsafe {
        let send = objc_msgSend as *const ();
        let ptr: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(send);
        let dbl: extern "C" fn(*mut c_void, *mut c_void) -> f64 = std::mem::transmute(send);
        let rect: extern "C" fn(*mut c_void, *mut c_void) -> Rect = std::mem::transmute(send);
        let win = ptr(view, sel_registerName(c"window".as_ptr() as *const u8));
        let k = if win.is_null() { 1.0 } else { dbl(win, sel_registerName(c"backingScaleFactor".as_ptr() as *const u8)) };
        let r = rect(view, sel_registerName(c"bounds".as_ptr() as *const u8));
        (((r.w * k).round() as u32).clamp(16, 8192), ((r.h * k).round() as u32).clamp(16, 8192))
    }
}

/// Grundform des Fensters in Punkten. Mit Gehäuse kommt an den Seiten Platz dazu.
fn base_size(st: &Settings) -> (f64, f64) {
    // GC_WINSIZE=<B>x<H>: feste Fenstergröße in Punkten (Testhilfe, z. B. für Vollbildformate)
    if let Some(v) = std::env::var("GC_WINSIZE").ok().and_then(|v| { let (a, b) = v.split_once('x')?; Some((a.parse().ok()?, b.parse().ok()?)) }) { return v; }
    match st.aspect { 1 => (854.0, 480.0), 0 if st.frame > 0 && st.filter >= 2 => (768.0, 480.0), _ => (640.0, 480.0) }
}

/// Lage des Spielbilds im Fenster und ob das Fernsehgehäuse gezeichnet wird (nur 4:3, Röhrenfilter und Platz an den Seiten)
fn layout(w: u32, h: u32, st: &Settings) -> ([f32; 4], bool) {
    let (w, h) = (w as f32, h as f32);
    let frame = st.frame > 0 && st.filter >= 2 && st.aspect == 0 && w / h > 1.42;
    let a = match st.aspect { 0 => 4.0 / 3.0, 1 => 16.0 / 9.0, _ => w / h };
    let ah = if frame { h * 0.94 } else { h };
    let (rw, rh) = if w / ah > a { ((ah * a).round(), ah.round()) } else { (w, (w / a).round()) };
    ([((w - rw) / 2.0).floor(), ((h - rh) / 2.0).floor(), rw, rh], frame)
}

/// Platz für die Leistungsanzeige im linken Seitenteil des Gehäuses (x, y, Breite, Höhe in Pixeln). Maße in Bildhöhen wie in bezel.wgsl.
/// `None` ohne Gehäuse oder wenn die Seiten zu schmal sind.
pub fn side_panel(w: u32, h: u32, st: &Settings) -> Option<[f32; 4]> {
    let (r, frame) = layout(w, h, st); if !frame { return None; }
    let k = r[3]; let (x, win) = (r[0] / k, h as f32 / k);
    let (x0, x1, bottom) = match st.frame {
        1 => (0.024, x - 0.050, win * 0.93 - 0.012),
        2 => (0.020, x - 0.062, win - 0.072),
        _ => { let e = x - 0.040; let a = ((e - 0.012) * 0.5).min(0.105); let m = (e + 0.010) * 0.5; (m - a * 0.92, m + a * 0.92, win - 0.022 - a * 1.6) }
    };
    let inset = if st.frame == 1 { 0.010 } else { 0.0 };
    let (x0, x1) = (x0 + inset, x1 - inset);
    if x1 - x0 < 0.062 { return None; }
    Some([x0 * k, win * 0.5 * k, (x1 - x0) * k, (bottom - win * 0.5) * k])
}
/// Seitenverhältnis des Spielbilds im Fenster
pub fn picture_aspect(w: u32, h: u32, st: &Settings) -> f32 { let r = layout(w, h, st).0; r[2] / r[3] }
/// Linker Rand des Spielbilds
pub fn picture_x(w: u32, h: u32, st: &Settings) -> f32 { layout(w, h, st).0[0] }

pub struct Presenter {
    view: *mut c_void, surface: wgpu::Surface<'static>, device: wgpu::Device, queue: wgpu::Queue, cfg: wgpu::SurfaceConfiguration,
    pipe: wgpu::RenderPipeline, bez_pipe: wgpu::RenderPipeline, beam_pipe: wgpu::RenderPipeline, halo_pipe: wgpu::RenderPipeline, bgl: wgpu::BindGroupLayout, pre_bgl: wgpu::BindGroupLayout, ubuf: wgpu::Buffer, samp: wgpu::Sampler,
    img: Arc<wgpu::Texture>, ovl: wgpu::Texture, bez: wgpu::Texture, bez_key: (u32, u32, u8, u8, bool), beam: wgpu::Texture, halo: wgpu::Texture, bind: wgpu::BindGroup, pre_bind: wgpu::BindGroup,
    frame: Option<Arc<OutTex>>, shared: Vec<(u64, Arc<wgpu::Texture>)>,
}

impl Presenter {
    /// `win` muss länger leben als der Presenter.
    pub fn new(win: &Window, st: &Settings) -> Result<Presenter, String> {
        let view = match win.window_handle().map_err(|e| e.to_string())?.as_raw() { RawWindowHandle::AppKit(h) => h.ns_view.as_ptr(), _ => return Err("kein AppKit-Fenster".into()) };
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::METAL, ..Default::default() });
        let target = unsafe { wgpu::SurfaceTargetUnsafe::from_window(win) }.map_err(|e| e.to_string())?;
        let surface = unsafe { inst.create_surface_unsafe(target) }.map_err(|e| e.to_string())?;
        // Gleiche Wahl wie im Renderer (gx/gpu.rs): Texturen lassen sich nur auf demselben Metal-Gerät teilen
        let ad = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: Some(&surface), force_fallback_adapter: false })).ok_or("keine GPU")?;
        let (device, queue) = pollster::block_on(ad.request_device(&wgpu::DeviceDescriptor::default(), None)).map_err(|e| e.to_string())?;
        let (w, h) = pixel_size(view);
        let cfg = wgpu::SurfaceConfiguration { usage: wgpu::TextureUsages::RENDER_ATTACHMENT, format: FMT, width: w, height: h, present_mode: if std::env::var("GC_NOVSYNC").is_ok() { wgpu::PresentMode::Immediate } else { wgpu::PresentMode::AutoVsync },
            desired_maximum_frame_latency: 2, alpha_mode: wgpu::CompositeAlphaMode::Auto, view_formats: vec![] };
        surface.configure(&device, &cfg);
        let m = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(shader().into()) });
        let tex = |b| wgpu::BindGroupLayoutEntry { binding: b, visibility: wgpu::ShaderStages::FRAGMENT, count: None,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } };
        let uni = wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None } };
        let sam = wgpu::BindGroupLayoutEntry { binding: 3, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[uni, tex(1), tex(2), sam, tex(4), tex(5), tex(6)] });
        let pre_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[uni, tex(1), sam] });
        let bez_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[uni] });
        let mk = |l: &wgpu::BindGroupLayout, fs, f: wgpu::TextureFormat| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[l], push_constant_ranges: &[] });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None, layout: Some(&pl),
                vertex: wgpu::VertexState { module: &m, entry_point: "vs", compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &m, entry_point: fs, compilation_options: Default::default(), targets: &[Some(f.into())] }), multiview: None, cache: None })
        };
        let (pipe, bez_pipe) = (mk(&bgl, "fs", FMT), mk(&bez_bgl, "bezel", RGBA));
        let (beam_pipe, halo_pipe) = (mk(&pre_bgl, "pre_beam", LINEAR), mk(&pre_bgl, "pre_halo", LINEAR));
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 48, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let samp = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let img = Arc::new(texture(&device, 640, 480, RGBA)); let ovl = texture(&device, w, h, RGBA); let bez = texture(&device, 1, 1, RGBA);
        let (beam, halo) = (texture(&device, BEAM_W, lines(st.filter), LINEAR), texture(&device, HALO.0, HALO.1, LINEAR));
        let bind = bind(&device, &bgl, &ubuf, &samp, &[(1, &img), (2, &ovl), (4, &bez), (5, &beam), (6, &halo)]); let pre_bind = self::bind(&device, &pre_bgl, &ubuf, &samp, &[(1, &img)]);
        Ok(Presenter { view, surface, device, queue, cfg, pipe, bez_pipe, beam_pipe, halo_pipe, bgl, pre_bgl, ubuf, samp, img, ovl, bez, bez_key: (0, 0, 0, 0, false), beam, halo, bind, pre_bind, frame: None, shared: Vec::new() })
    }

    fn rebind(&mut self) {
        self.bind = bind(&self.device, &self.bgl, &self.ubuf, &self.samp, &[(1, &self.img), (2, &self.ovl), (4, &self.bez), (5, &self.beam), (6, &self.halo)]);
        self.pre_bind = bind(&self.device, &self.pre_bgl, &self.ubuf, &self.samp, &[(1, &self.img)]);
    }

    /// Fenster auf die eingestellte Größe bringen. Im Vollbild bleibt alles, wie es ist.
    pub fn fit_window(&self, st: &Settings) {
        let (bw, bh) = base_size(st);
        unsafe {
            let send = objc_msgSend as *const ();
            let sel = |n: &std::ffi::CStr| sel_registerName(n.as_ptr() as *const u8);
            let ptr: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(send);
            let uint: extern "C" fn(*mut c_void, *mut c_void) -> u64 = std::mem::transmute(send);
            let rect: extern "C" fn(*mut c_void, *mut c_void) -> Rect = std::mem::transmute(send);
            let set: extern "C" fn(*mut c_void, *mut c_void, f64, f64) = std::mem::transmute(send);
            let call: extern "C" fn(*mut c_void, *mut c_void) = std::mem::transmute(send);
            let win = ptr(self.view, sel(c"window"));
            if win.is_null() || uint(win, sel(c"styleMask")) & (1 << 14) != 0 { return; }
            let mut k = st.scale as f64;
            let screen = ptr(win, sel(c"screen"));
            if !screen.is_null() { let v = rect(screen, sel(c"visibleFrame")); k = k.min(v.w / bw).min((v.h - 32.0) / bh); }   // 32 = Titelleiste
            // minifb rechnet die Titelleiste je nach Lage anders ein: setzen, nachmessen, Abweichung ausgleichen
            let (w, h) = ((bw * k).floor(), (bh * k).floor());
            set(win, sel(c"setContentSize:"), w, h);
            let r = rect(self.view, sel(c"bounds"));
            if (r.w, r.h) != (w, h) { set(win, sel(c"setContentSize:"), 2.0 * w - r.w, 2.0 * h - r.h); }
            call(win, sel(c"center"));
        }
    }

    /// Ist das Fenster im Vollbild von macOS (eigener Space, erlaubt den Spielmodus)?
    pub fn fullscreen(&self) -> bool {
        unsafe {
            let ptr: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
            let uint: extern "C" fn(*mut c_void, *mut c_void) -> u64 = std::mem::transmute(objc_msgSend as *const ());
            let win = ptr(self.view, sel_registerName(c"window".as_ptr() as *const u8));
            !win.is_null() && uint(win, sel_registerName(c"styleMask".as_ptr() as *const u8)) & (1 << 14) != 0
        }
    }
    pub fn toggle_fullscreen(&self) {
        unsafe {
            let ptr: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
            let set: extern "C" fn(*mut c_void, *mut c_void, u64) = std::mem::transmute(objc_msgSend as *const ());
            let act: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) = std::mem::transmute(objc_msgSend as *const ());
            let win = ptr(self.view, sel_registerName(c"window".as_ptr() as *const u8));
            if win.is_null() { return; }
            set(win, sel_registerName(c"setCollectionBehavior:".as_ptr() as *const u8), 1 << 7);   // FullScreenPrimary
            act(win, sel_registerName(c"toggleFullScreen:".as_ptr() as *const u8), std::ptr::null_mut());
        }
    }

    /// Aktuelle Größe in Pixeln; `true`, wenn sie sich seit dem letzten Aufruf geändert hat (Menüebene ist dann leer).
    pub fn resize(&mut self) -> (usize, usize, bool) {
        let (w, h) = pixel_size(self.view);
        let ch = (w, h) != (self.cfg.width, self.cfg.height);
        if ch {
            self.cfg.width = w; self.cfg.height = h; self.surface.configure(&self.device, &self.cfg);
            self.ovl = texture(&self.device, w, h, RGBA);
            self.rebind();
        }
        (w as usize, h as usize, ch)
    }

    /// Neues Spielbild: Der Renderer hat es fertig gezeichnet, es wird hier direkt aus derselben Metal-Textur gelesen.
    pub fn set_frame(&mut self, f: &Arc<OutTex>) {
        let img = match self.shared.iter().find(|(id, _)| *id == f.id) { Some((_, t)) => t.clone(), None => {
            let t = Arc::new(f.open(&self.device));
            if self.shared.len() >= 8 { self.shared.clear(); }
            self.shared.push((f.id, t.clone())); t } };
        self.img = img; self.rebind();
        // Das alte Bild erst freigeben, wenn die GPU es nicht mehr liest
        if let Some(old) = self.frame.replace(f.clone()) { self.queue.on_submitted_work_done(move || drop(old)); }
    }
    /// Bild aus dem Hauptspeicher (0x00RRGGBB): Software-Renderer und Tests
    pub fn set_pixels(&mut self, px: &[u32], w: u32, h: u32) {
        self.set_rgba(&px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect::<Vec<u8>>(), w, h);
    }
    pub fn set_rgba(&mut self, px: &[u8], w: u32, h: u32) {
        let t = texture(&self.device, w, h, RGBA);
        upload(&self.queue, &t, w, h, px);
        self.img = Arc::new(t); self.frame = None; self.rebind();
    }
    /// Menüebene in Fenstergröße, RGBA mit eingerechneter Deckkraft. Hochgeladen wird nur der Bereich `r` (x0, y0, x1, y1).
    pub fn set_overlay(&self, px: &[u8], r: [usize; 4]) {
        let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
        assert_eq!(px.len(), w * h * 4);
        if r[0] >= r[2] || r[1] >= r[3] { return; }
        let at = wgpu::ImageCopyTexture { texture: &self.ovl, mip_level: 0, origin: wgpu::Origin3d { x: r[0] as u32, y: r[1] as u32, z: 0 }, aspect: wgpu::TextureAspect::All };
        self.queue.write_texture(at, &px[(r[1] * w + r[0]) * 4..], wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(w as u32 * 4), rows_per_image: None },
            wgpu::Extent3d { width: (r[2] - r[0]) as u32, height: (r[3] - r[1]) as u32, depth_or_array_layers: 1 });
    }

    pub fn draw(&mut self, st: &Settings) {
        self.prepare(st);
        let t = match self.surface.get_current_texture() {
            Ok(t) => t,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => { self.surface.configure(&self.device, &self.cfg); return; }
            Err(_) => return,   // verdecktes Fenster o. Ä.: dieses Bild auslassen
        };
        let mut e = self.device.create_command_encoder(&Default::default());
        self.pass(&mut e, &t.texture, st);
        self.queue.submit([e.finish()]);
        t.present();
    }

    /// Uniforms setzen und bei Bedarf das Gehäuse neu zeichnen
    fn prepare(&mut self, st: &Settings) {
        let (w, h) = (self.cfg.width, self.cfg.height);
        let (r, frame) = layout(w, h, st);
        let mut b = [0u8; 48];
        for (i, v) in r.iter().enumerate() { b[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes()); }
        for (i, v) in [st.filter as u32, if frame { st.frame as u32 } else { 0 }, w, h].iter().enumerate() { b[16 + 4 * i..20 + 4 * i].copy_from_slice(&v.to_le_bytes()); }
        b[32..36].copy_from_slice(&(st.scan as f32 / 100.0).to_le_bytes());
        let panel = st.stats > 0 && side_panel(w, h, st).is_some();
        b[36..40].copy_from_slice(&(panel as u8 as f32).to_le_bytes());
        b[40..44].copy_from_slice(&(2.2 / (st.bright.max(1) as f32 / 100.0)).to_le_bytes());
        self.queue.write_buffer(&self.ubuf, 0, &b);
        if st.filter >= 2 && self.beam.height() != lines(st.filter) { self.beam = texture(&self.device, BEAM_W, lines(st.filter), LINEAR); self.rebind(); }
        let key = (w, h, st.filter, st.frame, panel);
        if !frame || self.bez_key == key { return; }
        self.bez_key = key;
        self.bez = texture(&self.device, w, h, RGBA);
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.bez_pipe.get_bind_group_layout(0), entries: &[wgpu::BindGroupEntry { binding: 0, resource: self.ubuf.as_entire_binding() }] });
        let mut e = self.device.create_command_encoder(&Default::default());
        fill(&mut e, &self.bez, &self.bez_pipe, &bg);
        self.queue.submit([e.finish()]);
        self.rebind();
    }

    fn pass(&self, e: &mut wgpu::CommandEncoder, t: &wgpu::Texture, st: &Settings) {
        if st.filter >= 2 { fill(e, &self.beam, &self.beam_pipe, &self.pre_bind); fill(e, &self.halo, &self.halo_pipe, &self.pre_bind); }
        fill(e, t, &self.pipe, &self.bind);
    }

    /// GPU-Zeit je Bild und Filter unabhängig vom Bildschirmtakt messen und jedes Ergebnis als PPM ablegen (Testhilfe)
    pub fn bench(&mut self, st: &Settings, dir: &str) {
        let t = texture(&self.device, self.cfg.width, self.cfg.height, FMT);
        for filter in 0..FILTERS.len() as u8 {
            let st = Settings { filter, ..st.clone() };
            let mut run = |n: u32| {
                let t0 = std::time::Instant::now();
                for _ in 0..n { self.prepare(&st); let mut e = self.device.create_command_encoder(&Default::default()); self.pass(&mut e, &t, &st); self.queue.submit([e.finish()]); }
                self.device.poll(wgpu::Maintain::Wait);
                t0.elapsed().as_secs_f64() * 1000.0 / n as f64
            };
            run(60);   // GPU auf vollen Takt bringen
            let mut v: Vec<f64> = (0..5).map(|_| run(60)).collect(); v.sort_by(f64::total_cmp);
            eprintln!("[PRESBENCH] {}x{} {:<16} {:.2} ms/Bild ({:.2}-{:.2})", self.cfg.width, self.cfg.height, FILTERS[filter as usize], v[2], v[0], v[4]);
            self.screenshot(&st, &format!("{dir}/f{filter}.ppm"));
        }
    }

    /// Das Fensterbild als PPM speichern (Testhilfe)
    pub fn screenshot(&mut self, st: &Settings, path: &str) {
        self.prepare(st);
        let (w, h) = (self.cfg.width, self.cfg.height); let bpr = (w * 4 + 255) & !255;
        let t = texture(&self.device, w, h, FMT);
        let b = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (bpr * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = self.device.create_command_encoder(&Default::default());
        self.pass(&mut e, &t, st);
        e.copy_texture_to_buffer(t.as_image_copy(), wgpu::ImageCopyBuffer { buffer: &b, layout: wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: None } }, t.size());
        self.queue.submit([e.finish()]);
        b.slice(..).map_async(wgpu::MapMode::Read, |_| {}); self.device.poll(wgpu::Maintain::Wait);
        let d = b.slice(..).get_mapped_range();
        let mut o = format!("P6\n{w} {h}\n255\n").into_bytes();
        for y in 0..h as usize { for x in 0..w as usize { let i = y * bpr as usize + 4 * x; o.extend_from_slice(&[d[i + 2], d[i + 1], d[i]]); } }
        let _ = std::fs::write(path, o);
    }
}

fn texture(d: &wgpu::Device, w: u32, h: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[] })
}
fn upload(q: &wgpu::Queue, t: &wgpu::Texture, w: u32, h: u32, px: &[u8]) {
    assert_eq!(px.len(), (w * h * 4) as usize);
    q.write_texture(t.as_image_copy(), px, wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None }, t.size());
}
/// Eine Textur mit einem Durchgang vollständig füllen
fn fill(e: &mut wgpu::CommandEncoder, t: &wgpu::Texture, pipe: &wgpu::RenderPipeline, bind: &wgpu::BindGroup) {
    let v = t.create_view(&Default::default());
    let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &v, resolve_target: None,
        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })], ..Default::default() });
    p.set_pipeline(pipe); p.set_bind_group(0, bind, &[]); p.draw(0..3, 0..1);
}
fn bind(d: &wgpu::Device, l: &wgpu::BindGroupLayout, u: &wgpu::Buffer, s: &wgpu::Sampler, tex: &[(u32, &wgpu::Texture)]) -> wgpu::BindGroup {
    let v: Vec<_> = tex.iter().map(|(b, t)| (*b, t.create_view(&Default::default()))).collect();
    let mut e = vec![wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() }, wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(s) }];
    e.extend(v.iter().map(|(b, v)| wgpu::BindGroupEntry { binding: *b, resource: wgpu::BindingResource::TextureView(v) }));
    d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: l, entries: &e })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shader_is_valid() {
        use wgpu::naga::{front::wgsl, valid::{Capabilities, ValidationFlags, Validator}};
        let src = shader(); let m = wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        if let Err(e) = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&m) { panic!("{}", e.emit_to_string(&src)); }
    }
    #[test]
    fn side_panel_lies_beside_the_picture() {
        for frame in 1..CASES.len() as u8 { for (w, h) in [(2940, 1846), (2850, 1782), (1920, 1080)] {
            let st = Settings { frame, filter: 3, aspect: 0, ..Settings::default() };
            let (r, _) = layout(w, h, &st); let p = side_panel(w, h, &st).unwrap();
            assert!(p[0] > 0.0 && p[2] > 0.06 * r[3] && p[0] + p[2] < r[0] && p[1] > 0.0 && p[1] + p[3] < h as f32, "{frame} {w}x{h}: {p:?} {r:?}");
        } }
    }
    #[test]
    fn no_side_panel_without_housing_or_room() {
        let st = Settings { frame: 2, filter: 3, aspect: 0, ..Settings::default() };
        assert_eq!(side_panel(2376, 1654, &st), None);                                    // Seiten zu schmal
        assert_eq!(side_panel(2940, 1846, &Settings { aspect: 2, ..st.clone() }), None);
        assert_eq!(side_panel(2940, 1846, &Settings { frame: 0, ..st.clone() }), None);
        assert_eq!(side_panel(2940, 1846, &Settings { filter: 0, ..st }), None);
    }
}
