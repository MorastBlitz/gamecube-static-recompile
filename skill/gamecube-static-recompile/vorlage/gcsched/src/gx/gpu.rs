//! GPU-Backend (wgpu/Metal): zeichnet die bereits transformierten Dreiecke in einen EFB (Rgba8 + Depth32F).
//! TEV-Konfigurationen werden zu WGSL-Fragment-Shadern übersetzt und pro Konfiguration gecacht.

use super::raster::{Tex, TevSetup};
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);
impl std::hash::Hasher for FxHasher {
    #[inline] fn finish(&self) -> u64 { self.0 }
    #[inline] fn write(&mut self, bytes: &[u8]) { for &b in bytes { self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95); } }
    #[inline] fn write_u8(&mut self, i: u8) { self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95); }
    #[inline] fn write_u32(&mut self, i: u32) { self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95); }
    #[inline] fn write_u64(&mut self, i: u64) { self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95); }
    #[inline] fn write_usize(&mut self, i: usize) { self.write_u64(i as u64); }
}
pub type FxBuild = std::hash::BuildHasherDefault<FxHasher>;
pub type HashMap<K, V> = std::collections::HashMap<K, V, FxBuild>;
use std::sync::Arc;

pub const EFB_W: u32 = 640;
pub const EFB_H: u32 = 528;
pub const UNI_FLOATS: usize = 72;          // 288 Byte
const UNI_STRIDE: u64 = 512;               // Vielfaches von 256
const VBUF_WORDS: usize = 12 << 20;        // 48 MB
const IBUF_LEN: usize = 3 << 20;
const UBUF_SLOTS: usize = 16_000;

#[derive(Clone, Hash, PartialEq, Eq)]
struct PipeKey { tev: u64, blend: u32, zmode: u32, cull: u32, ntc: u32 }

struct Cmd { key: PipeKey, tex: [u32; 8], samp: [u8; 8], uoff: u64, istart: u32, icount: u32, scissor: [u32; 4] }

struct TexEntry { _tex: wgpu::Texture, view: wgpu::TextureView, w: u32, h: u32, last_use: u64 }

struct CopyEntry { addr: u32, w: u32, h: u32, fmt: u32, sig: u64, id: u32 }

/// Fertiges Bild. Das Fenster öffnet dieselbe Metal-Textur auf seinem eigenen Gerät (present.rs), ohne Umweg über den Hauptspeicher.
pub struct OutTex { pub id: u64, raw: metal::Texture, tex: wgpu::Texture, rb: wgpu::Buffer, pub w: u32, pub h: u32 }
unsafe impl Send for OutTex {}
unsafe impl Sync for OutTex {}
impl OutTex {
    /// Dieselbe Metal-Textur auf einem (anderen) wgpu-Gerät öffnen. Es muss auf derselben GPU liegen.
    pub fn open(&self, d: &wgpu::Device) -> wgpu::Texture { open_raw(&self.raw, d, self.w, self.h) }
}
fn open_raw(raw: &metal::Texture, d: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
    use wgpu::hal::{api::Metal, metal::Device as HalDevice, CopyExtent};
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let desc = wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: OUT_USAGE, view_formats: &[] };
    unsafe { d.create_texture_from_hal::<Metal>(HalDevice::texture_from_raw(raw.clone(), format, metal::MTLTextureType::D2, 1, 1, CopyExtent { width: w, height: h, depth: 1 }), &desc) }
}
const OUT_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::COPY_SRC).union(wgpu::TextureUsages::TEXTURE_BINDING);
/// `px` (0x00RRGGBB) ist nur ohne Fenster oder für Bildschirmfotos gefüllt.
#[derive(Clone)]
pub struct Frame { pub tex: Option<Arc<OutTex>>, pub px: Vec<u32>, pub w: u32, pub h: u32 }

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    efb_color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    bgl: wgpu::BindGroupLayout,
    pl: wgpu::PipelineLayout,
    vbuf: wgpu::Buffer,
    ubuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    /// Vertices des laufenden Durchgangs: Position 4xf32, Farbe 4xu8, `ntc` Texturkoordinaten 2xf32
    pub verts: Vec<u32>,
    pub idx: Vec<u32>,
    last: Option<(Arc<TevSetup>, [u32; 6])>,   // Zustand des letzten Befehls
    uni: Vec<u8>,
    cmds: Vec<Cmd>,
    shader_src: HashMap<u64, String>,
    shaders: HashMap<u64, wgpu::ShaderModule>,
    pipelines: HashMap<PipeKey, wgpu::RenderPipeline>,
    samplers: Vec<wgpu::Sampler>,
    textures: HashMap<u32, TexEntry>,
    by_ptr: HashMap<usize, (u32, Arc<Tex>)>,
    next_id: u32,
    binds: HashMap<([u32; 8], [u8; 8]), wgpu::BindGroup>,
    copies: Vec<CopyEntry>,
    clear: Option<([f32; 4], f32)>,
    frame: u64,
    // Präsentation / Kopien
    full_pl: wgpu::RenderPipeline,
    full_bgl: wgpu::BindGroupLayout,
    full_ubuf: wgpu::Buffer,
    copy_ub: wgpu::Buffer,
    copy_bg: Option<wgpu::BindGroup>,
    full_samp: wgpu::Sampler,
    copy_pipes: HashMap<u32, wgpu::RenderPipeline>,
    /// Interne Auflösung als Vielfaches von 640x528
    scale: u32,
    outs: Vec<Arc<OutTex>>,
    pub st_add: u64, pub st_cmds: u64, pub st_flush: u64, pub st_verts: u64, pub st_pipes: u64, pub st_binds: u64, pub t_flush: f64, pub t_wbuf: f64, pub t_present: f64, pub t_copy: f64,
    pend: Option<(Arc<OutTex>, wgpu::SubmissionIndex, bool)>,
}

fn bytes_of<T>(v: &[T]) -> &[u8] { unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) } }

const FULL_WGSL: &str = r#"
struct P { r: vec4<f32>, o: vec4<f32>, m: vec4<f32> };   // r = Quellrechteck (x,y,w,h) in EFB-Pixeln, m.x = Format
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;
struct O { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> O {
  var xy = array<vec2<f32>,3>(vec2<f32>(-1.0,-1.0), vec2<f32>(3.0,-1.0), vec2<f32>(-1.0,3.0));
  var o: O; let v = xy[i]; o.pos = vec4<f32>(v, 0.0, 1.0);
  o.uv = vec2<f32>((v.x + 1.0) * 0.5, (1.0 - v.y) * 0.5); return o;
}
@fragment fn fs(i: O) -> @location(0) vec4<f32> {
  let px = vec2<f32>(p.r.x + i.uv.x * p.r.z, p.r.y + i.uv.y * p.r.w);
  // p.o = Schrittweite zwischen den Abtastpunkten (EFB-Pixel) und ihre Anzahl je Richtung
  let n = max(i32(p.o.z), 1); var c = vec4<f32>(0.0);
  for (var y = 0; y < n; y++) { for (var x = 0; x < n; x++) {
    let d = (vec2<f32>(f32(x), f32(y)) - f32(n - 1) * 0.5) * p.o.xy;
    c += textureSampleLevel(src, smp, (px + d) / vec2<f32>(640.0, 528.0), 0.0);
  } }
  c /= f32(n * n);
  let f = u32(p.m.x);
  let lum = clamp((66.0 * c.r + 129.0 * c.g + 25.0 * c.b) * 255.0 / 256.0 / 255.0 + 16.0 / 255.0, 0.0, 1.0);
  if (f == 1u || f == 0u) { c = vec4<f32>(lum, lum, lum, lum); }
  else if (f == 2u || f == 3u) { c = vec4<f32>(lum, lum, lum, c.a); }
  else if (f == 4u) { c = vec4<f32>(c.rgb, 1.0); }
  else if (f == 99u) { c = vec4<f32>(c.rgb, 1.0); }
  return c;
}
"#;

impl Gpu {
    pub fn new() -> Option<Gpu> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::METAL, ..Default::default() });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false }))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gc"), required_features: wgpu::Features::empty(), required_limits: wgpu::Limits::default(), memory_hints: wgpu::MemoryHints::Performance,
        }, None)).ok()?;
        eprintln!("[GPU] {}", adapter.get_info().name);

        let scale = crate::RES.load(std::sync::atomic::Ordering::Relaxed).clamp(1, 4);
        let (efb_color_view, depth_view) = Self::make_efb(&device, scale);

        // Haupt-Bindgruppe: Uniform (dynamisch) + 8 Texturen + 8 Sampler
        let mut ents = vec![wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: std::num::NonZeroU64::new((UNI_FLOATS * 4) as u64) }, count: None }];
        for i in 0..8u32 {
            ents.push(wgpu::BindGroupLayoutEntry { binding: 1 + i, visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None });
            ents.push(wgpu::BindGroupLayoutEntry { binding: 9 + i, visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None });
        }
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &ents });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&bgl], push_constant_ranges: &[] });

        let vbuf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (VBUF_WORDS * 4) as u64, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ibuf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (IBUF_LEN * 4) as u64, usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: UNI_STRIDE * UBUF_SLOTS as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });

        // Sampler: Index = wrap_s*6 + wrap_t*2 + linear
        let mut samplers = Vec::new();
        for ws in 0..3u32 { for wt in 0..3u32 { for lin in 0..2u32 {
            let am = |w: u32| match w { 1 => wgpu::AddressMode::Repeat, 2 => wgpu::AddressMode::MirrorRepeat, _ => wgpu::AddressMode::ClampToEdge };
            let f = if lin == 1 { wgpu::FilterMode::Linear } else { wgpu::FilterMode::Nearest };
            samplers.push(device.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: am(ws), address_mode_v: am(wt), address_mode_w: wgpu::AddressMode::ClampToEdge, mag_filter: f, min_filter: f, mipmap_filter: wgpu::FilterMode::Nearest, ..Default::default() }));
        } } }

        // Vollbild-Pipeline (Präsentation und EFB->Textur)
        let full_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
            wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
        ] });
        let full_pll = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&full_bgl], push_constant_ranges: &[] });
        let full_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(FULL_WGSL.into()) });
        let full_pl = Self::full_pipeline(&device, &full_pll, &full_mod, wgpu::TextureFormat::Rgba8Unorm);
        let copy_ub = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 256, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let full_ubuf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 256, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let full_samp = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });

        let mut g = Gpu {
            device, queue, efb_color_view, depth_view, bgl, pl, vbuf, ibuf, ubuf, last: None,
            verts: Vec::with_capacity(1 << 20), idx: Vec::with_capacity(1 << 18), uni: Vec::new(), cmds: Vec::new(),
            shader_src: HashMap::default(), shaders: HashMap::default(), pipelines: HashMap::default(), samplers,
            textures: HashMap::default(), by_ptr: HashMap::default(), next_id: 1, binds: HashMap::default(), copies: Vec::new(),
            clear: Some(([0.0, 0.0, 0.0, 1.0], 1.0)), frame: 0,
            full_pl, full_bgl, full_ubuf, copy_ub, copy_bg: None, full_samp, copy_pipes: HashMap::default(), scale, outs: Vec::new(), pend: None, st_add: 0, st_cmds: 0, st_flush: 0, st_verts: 0, st_pipes: 0, st_binds: 0, t_flush: 0.0, t_wbuf: 0.0, t_present: 0.0, t_copy: 0.0,
        };
        // Platzhalter-Textur (id 0): 1x1 weiß
        let dummy = g.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
        g.queue.write_texture(wgpu::ImageCopyTexture { texture: &dummy, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }, &[255, 255, 255, 255],
            wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) }, wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 });
        let view = dummy.create_view(&Default::default());
        g.textures.insert(0, TexEntry { _tex: dummy, view, w: 1, h: 1, last_use: u64::MAX });
        Some(g)
    }

    fn full_pipeline(device: &wgpu::Device, pll: &wgpu::PipelineLayout, m: &wgpu::ShaderModule, fmt: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: Some(pll),
            vertex: wgpu::VertexState { module: m, entry_point: "vs", compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(), depth_stencil: None, multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: m, entry_point: "fs", compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: fmt, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None, cache: None })
    }

    // ------------------------------------------------------------ Texturen

    fn new_texture(&mut self, w: u32, h: u32, data: Option<&[u8]>, rt: bool) -> u32 {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | if rt { wgpu::TextureUsages::RENDER_ATTACHMENT } else { wgpu::TextureUsages::empty() };
        let tex = self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage, view_formats: &[] });
        if let Some(d) = data {
            self.queue.write_texture(wgpu::ImageCopyTexture { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }, d,
                wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        }
        let view = tex.create_view(&Default::default());
        let id = self.next_id; self.next_id += 1;
        self.textures.insert(id, TexEntry { _tex: tex, view, w, h, last_use: self.frame });
        id
    }

    /// GPU-Textur für eine dekodierte Textur (wird pro Arc einmal hochgeladen).
    pub fn texture_for(&mut self, t: &Arc<Tex>) -> u32 {
        let key = Arc::as_ptr(t) as usize;
        if let Some((id, _)) = self.by_ptr.get(&key) { let id = *id; if let Some(e) = self.textures.get_mut(&id) { e.last_use = self.frame; } return id; }
        let id = self.new_texture(t.w as u32, t.h as u32, Some(bytes_of(&t.px)), false);
        self.by_ptr.insert(key, (id, t.clone()));
        id
    }

    pub fn tex_dims(&self, id: u32) -> (u32, u32) { self.textures.get(&id).map(|e| (e.w, e.h)).unwrap_or((1, 1)) }

    /// Eine EFB-Kopie mit dieser Adresse/Größe/Format, falls das RAM seither unverändert ist.
    pub fn find_copy(&mut self, addr: u32, w: u32, h: u32, fmt: u32, sig: u64) -> Option<u32> {
        let i = self.copies.iter().rposition(|c| c.addr == addr && c.w == w && c.h == h && c.fmt == fmt)?;
        if self.copies[i].sig != sig { self.copies.remove(i); return None; }
        let id = self.copies[i].id;
        if let Some(e) = self.textures.get_mut(&id) { e.last_use = self.frame; }
        Some(id)
    }

    // ------------------------------------------------------------ Zeichnen

    pub fn clear(&mut self, color: [f32; 4], depth: f32) { self.clear = Some((color, depth)); }

    /// Platz für ein Primitiv schaffen (notfalls den Durchgang vorzeitig abschicken).
    pub fn reserve(&mut self, words: usize, idx: usize) {
        if self.verts.len() + words + 32 > VBUF_WORDS || self.idx.len() + idx > IBUF_LEN || (self.uni.len() as u64 / UNI_STRIDE) as usize + 1 >= UBUF_SLOTS { self.flush(); }
    }

    /// Füllt bis zum nächsten Vielfachen von `stride` auf; liefert den Index des nächsten Vertex.
    pub fn align_verts(&mut self, stride: usize) -> u32 {
        let n = self.verts.len().div_ceil(stride);
        self.verts.resize(n * stride, 0);
        n as u32
    }

    #[inline]
    pub fn same_state(&self, su: &Arc<TevSetup>, key: &[u32; 6]) -> bool { matches!(&self.last, Some((s, k)) if Arc::ptr_eq(s, su) && k == key) }

    /// Neuer Zustand. `st` = blend, zmode, cull und Scissor-Register; Letztere stecken aufbereitet in `scissor`.
    pub fn begin_cmd(&mut self, su: &Arc<TevSetup>, st: [u32; 6], tex: [u32; 8], samp: [u8; 8], scissor: [u32; 4]) {
        let tev = su.gpu_key();
        if !self.shader_src.contains_key(&tev) { self.shader_src.insert(tev, su.gen_wgsl()); }
        let key = PipeKey { tev, blend: st[0] & 0xFFFB, zmode: st[1] & 0x1F, cull: st[2], ntc: su.ntc as u32 };
        let uni = su.gpu_uniforms(); let ub = bytes_of(&uni);
        let last_u = self.cmds.last().map(|l| l.uoff as usize).filter(|&o| self.uni[o..o + ub.len()] == *ub);
        let uoff = last_u.map(|o| o as u64).unwrap_or_else(|| {
            let o = self.uni.len(); self.uni.extend_from_slice(ub); self.uni.resize(o + UNI_STRIDE as usize, 0); o as u64
        });
        self.last = Some((su.clone(), st));
        if let Some(l) = self.cmds.last() { if l.uoff == uoff && l.key == key && l.tex == tex && l.samp == samp && l.scissor == scissor { return; } }
        self.cmds.push(Cmd { key, tex, samp, uoff, istart: self.idx.len() as u32, icount: 0, scissor });
    }

    /// `n` neu angehängte Indizes gehören zum laufenden Befehl.
    #[inline]
    pub fn extend_cmd(&mut self, n: u32, verts: u64) { self.st_add += 1; self.st_verts += verts; self.cmds.last_mut().unwrap().icount += n; }

    fn make_pipeline(&mut self, k: &PipeKey) {
        if self.pipelines.contains_key(k) { return; }
        let t0 = std::time::Instant::now();
        if !self.shaders.contains_key(&k.tev) {
            let src = self.shader_src.get(&k.tev).cloned().unwrap_or_default();
            let m = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
            self.shaders.insert(k.tev, m);
        }
        let m = &self.shaders[&k.tev];
        let (blend, zmode) = (k.blend, k.zmode);
        let bf = |f: u32, src_side: bool| match f {
            0 => wgpu::BlendFactor::Zero, 1 => wgpu::BlendFactor::One,
            2 => if src_side { wgpu::BlendFactor::Dst } else { wgpu::BlendFactor::Src },
            3 => if src_side { wgpu::BlendFactor::OneMinusDst } else { wgpu::BlendFactor::OneMinusSrc },
            4 => wgpu::BlendFactor::SrcAlpha, 5 => wgpu::BlendFactor::OneMinusSrcAlpha,
            6 => wgpu::BlendFactor::DstAlpha, _ => wgpu::BlendFactor::OneMinusDstAlpha };
        let logic = if blend & 2 != 0 && blend & 1 == 0 { (blend >> 12) & 15 } else { 3 };
        let blend_state = if logic != 3 {
            let one = |op| { let c = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: op }; Some(wgpu::BlendState { color: c, alpha: c }) };
            match logic {
                0 => { let c = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add }; Some(wgpu::BlendState { color: c, alpha: c }) }
                1 => one(wgpu::BlendOperation::Min),   // AND (fuer 0/255-Masken exakt)
                7 => one(wgpu::BlendOperation::Max),   // OR
                _ => None,
            }
        } else if blend & 1 != 0 {
            let op = if blend & 0x800 != 0 { wgpu::BlendOperation::ReverseSubtract } else { wgpu::BlendOperation::Add };
            let c = wgpu::BlendComponent { src_factor: bf((blend >> 8) & 7, true), dst_factor: bf((blend >> 5) & 7, false), operation: op };
            Some(wgpu::BlendState { color: c, alpha: c })
        } else { None };
        let mut mask = wgpu::ColorWrites::empty();
        let noop = logic == 5;
        if !noop && blend & 0x8 != 0 { mask |= wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE; }
        if !noop && blend & 0x10 != 0 { mask |= wgpu::ColorWrites::ALPHA; }
        let zen = zmode & 1 != 0;
        let cmpf = if zen { match (zmode >> 1) & 7 { 0 => wgpu::CompareFunction::Never, 1 => wgpu::CompareFunction::Less, 2 => wgpu::CompareFunction::Equal, 3 => wgpu::CompareFunction::LessEqual,
            4 => wgpu::CompareFunction::Greater, 5 => wgpu::CompareFunction::NotEqual, 6 => wgpu::CompareFunction::GreaterEqual, _ => wgpu::CompareFunction::Always } } else { wgpu::CompareFunction::Always };
        let mut attrs = vec![
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 16, shader_location: 1 },
        ];
        for t in 0..k.ntc { attrs.push(wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 20 + 8 * t as u64, shader_location: 2 + t }); }
        // GX: Vorderseite = im Uhrzeigersinn bei y nach unten, also gegen den Uhrzeigersinn bei y nach oben
        let cull_mode = match k.cull { 1 => Some(wgpu::Face::Front), 2 => Some(wgpu::Face::Back), _ => None };
        let p = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: Some(&self.pl),
            vertex: wgpu::VertexState { module: m, entry_point: "vs", compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout { array_stride: 20 + 8 * k.ntc as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs }] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: zmode & 0x10 != 0, depth_compare: cmpf, stencil: Default::default(), bias: Default::default() }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: m, entry_point: "fs", compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: blend_state, write_mask: mask })] }),
            multiview: None, cache: None });
        self.pipelines.insert(k.clone(), p);
        if crate::gx_flag("GC_FRAMELOG") { eprintln!("[PIPE] {} {:.1} ms", self.pipelines.len(), t0.elapsed().as_secs_f64() * 1e3); }
    }

    fn make_bind(&mut self, tex: [u32; 8], samp: [u8; 8]) {
        if self.binds.contains_key(&(tex, samp)) { return; }
        let mut ents: Vec<wgpu::BindGroupEntry> = Vec::with_capacity(17);
        ents.push(wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &self.ubuf, offset: 0, size: std::num::NonZeroU64::new((UNI_FLOATS * 4) as u64) }) });
        for i in 0..8 {
            let e = self.textures.get(&tex[i]).unwrap_or(&self.textures[&0]);
            ents.push(wgpu::BindGroupEntry { binding: 1 + i as u32, resource: wgpu::BindingResource::TextureView(&e.view) });
            ents.push(wgpu::BindGroupEntry { binding: 9 + i as u32, resource: wgpu::BindingResource::Sampler(&self.samplers[samp[i] as usize]) });
        }
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.bgl, entries: &ents });
        self.binds.insert((tex, samp), bg);
    }

    pub fn flush(&mut self) {
        let t0 = std::time::Instant::now();
        self.flush_inner();
        self.t_flush += t0.elapsed().as_secs_f64();
    }
    fn flush_inner(&mut self) {
        if self.cmds.is_empty() && self.clear.is_none() { return; }
        self.st_flush += 1; self.st_cmds += self.cmds.len() as u64;
        if !self.cmds.is_empty() {
            let tw = std::time::Instant::now();
            self.queue.write_buffer(&self.vbuf, 0, bytes_of(&self.verts));
            self.queue.write_buffer(&self.ibuf, 0, bytes_of(&self.idx));
            self.queue.write_buffer(&self.ubuf, 0, &self.uni);
            self.t_wbuf += tw.elapsed().as_secs_f64();
            let keys: Vec<(PipeKey, [u32; 8], [u8; 8])> = self.cmds.iter().map(|c| (c.key.clone(), c.tex, c.samp)).collect();
            for (k, t, s) in keys { self.make_pipeline(&k); self.make_bind(t, s); }
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let (cl, dl) = match self.clear.take() {
                Some((c, d)) => (wgpu::LoadOp::Clear(wgpu::Color { r: c[0] as f64, g: c[1] as f64, b: c[2] as f64, a: c[3] as f64 }), wgpu::LoadOp::Clear(d)),
                None => (wgpu::LoadOp::Load, wgpu::LoadOp::Load) };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &self.efb_color_view, resolve_target: None, ops: wgpu::Operations { load: cl, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &self.depth_view, depth_ops: Some(wgpu::Operations { load: dl, store: wgpu::StoreOp::Store }), stencil_ops: None }),
                timestamp_writes: None, occlusion_query_set: None });
            pass.set_vertex_buffer(0, self.vbuf.slice(..));
            pass.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            let (mut last_pipe, mut last_bind): (Option<&PipeKey>, Option<([u32; 8], [u8; 8])>) = (None, None);
            for c in &self.cmds {
                if c.icount == 0 { continue; }
                if last_pipe != Some(&c.key) { pass.set_pipeline(&self.pipelines[&c.key]); last_pipe = Some(&c.key); }
                let bk = (c.tex, c.samp); let _ = &last_bind; last_bind = Some(bk);
                pass.set_bind_group(0, &self.binds[&bk], &[c.uoff as u32]);
                let s = self.scale; pass.set_scissor_rect(c.scissor[0] * s, c.scissor[1] * s, c.scissor[2].max(1) * s, c.scissor[3].max(1) * s);
                pass.draw_indexed(c.istart..c.istart + c.icount, 0, 0..1);
            }
        }
        self.queue.submit(Some(enc.finish()));
        self.verts.clear(); self.idx.clear(); self.uni.clear(); self.cmds.clear(); self.last = None;
    }

    // ------------------------------------------------------------ Kopien und Anzeige

    /// EFB-Ausschnitt in eine GPU-Textur (GXCopyTex). `sig` = Signatur des Ziel-RAMs. Liefert true, wenn die Textur neu ist.
    pub fn copy_to_texture(&mut self, rect: [u32; 4], dst: (u32, u32), fmt: u32, addr: u32, sig: u64) -> bool {
        self.flush();
        // Verkleinerte und kleine Kopien sind Stufen von Weichzeichnern (Leuchten): Das Spiel tastet sie im Abstand von
        // Originalpixeln ab, also müssen sie Originalgröße haben. Nur große 1:1-Kopien behalten die interne Auflösung.
        let s = if rect[2] == dst.0 && dst.0 >= 256 { self.scale } else { 1 };
        // Mittelung über die Quellpixel: jeder Abtastpunkt erfasst bilinear 2x2, bei ungeradem Verhältnis genau einen
        let r = self.scale * rect[2].div_ceil(dst.0) / s; let n = if r % 2 == 1 { r } else { r / 2 };
        let step = [rect[2] as f32 / dst.0 as f32 / n as f32, rect[3] as f32 / dst.1 as f32 / n as f32];
        // Gleiche Adresse und Groesse: dieselbe GPU-Textur (und Id, damit Bind-Groups gueltig bleiben) neu beschreiben
        let reuse = self.copies.iter().find(|c| c.addr == addr && c.w == dst.0 && c.h == dst.1 && self.textures.get(&c.id).is_some_and(|t| t.w == dst.0 * s)).map(|c| c.id);
        let id = match reuse { Some(i) => { if let Some(e) = self.textures.get_mut(&i) { e.last_use = self.frame; } i } None => self.new_texture(dst.0 * s, dst.1 * s, None, true) };
        let ubuf = [rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32, step[0], step[1], n as f32, 0.0, fmt as f32, 0.0, 0.0, 0.0];
        self.queue.write_buffer(&self.copy_ub, 0, bytes_of(&ubuf));   // write_buffer wirkt vor dem naechsten submit: Wiederverwendung ist reihenfolgesicher
        if !self.copy_pipes.contains_key(&0) {
            let m = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(FULL_WGSL.into()) });
            let pll = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&self.full_bgl], push_constant_ranges: &[] });
            let p = Self::full_pipeline(&self.device, &pll, &m, wgpu::TextureFormat::Rgba8Unorm);
            self.copy_pipes.insert(0, p);
        }
        if self.copy_bg.is_none() {
            self.copy_bg = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.full_bgl, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.copy_ub.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.efb_color_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.full_samp) } ] }));
        }
        let bg = self.copy_bg.as_ref().unwrap();
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let view = &self.textures[&id].view;
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None });
            pass.set_pipeline(&self.copy_pipes[&0]); pass.set_bind_group(0, bg, &[]); pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(enc.finish()));
        self.copies.retain(|c| !(c.addr == addr));
        self.copies.push(CopyEntry { addr, w: dst.0, h: dst.1, fmt, sig, id });
        reuse.is_none()
    }

    /// Streckt einen EFB-Ausschnitt auf 640x480 (mal interne Auflösung) und liefert das fertige Bild des VORIGEN Frames.
    /// Dadurch muss nie auf den laufenden Frame gewartet werden: CPU und GPU arbeiten parallel.
    pub fn present(&mut self, rect: [u32; 4]) -> Frame {
        self.flush();
        let (w, h) = (640 * self.scale, 480 * self.scale);
        // Freies Zielbild (niemand zeigt es mehr an), sonst ein neues
        self.outs.retain(|o| o.w == w);
        let out = match self.outs.iter().find(|o| Arc::strong_count(o) == 1) { Some(o) => o.clone(), None => {
            static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let d = metal::TextureDescriptor::new();
            d.set_texture_type(metal::MTLTextureType::D2); d.set_pixel_format(metal::MTLPixelFormat::RGBA8Unorm); d.set_width(w as u64); d.set_height(h as u64);
            d.set_storage_mode(metal::MTLStorageMode::Private); d.set_usage(metal::MTLTextureUsage::RenderTarget | metal::MTLTextureUsage::ShaderRead);
            let raw = unsafe { self.device.as_hal::<wgpu::hal::api::Metal, _, _>(|h| h.expect("Metal").raw_device().lock().new_texture(&d)) }.unwrap();
            let tex = open_raw(&raw, &self.device, w, h);
            let rb = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (w * h * 4) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let o = Arc::new(OutTex { id: ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed), raw, tex, rb, w, h }); self.outs.push(o.clone()); o } };
        let ubuf = [rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32, 0.0, 0.0, 0.0, 0.0, 99.0, 0.0, 0.0, 0.0];
        self.queue.write_buffer(&self.full_ubuf, 0, bytes_of(&ubuf));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.full_bgl, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: self.full_ubuf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.efb_color_view) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.full_samp) } ] });
        let view = out.tex.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None });
            pass.set_pipeline(&self.full_pl); pass.set_bind_group(0, &bg, &[]); pass.draw(0..3, 0..1);
        }
        // Pixel im Hauptspeicher brauchen nur Tests und Bildschirmfotos; das Fenster liest die Textur direkt.
        let read = !crate::WINDOWED.load(std::sync::atomic::Ordering::Relaxed) || crate::gx_flag("GC_SHOTEVERY");
        if read {
            enc.copy_texture_to_buffer(out.tex.as_image_copy(), wgpu::ImageCopyBuffer { buffer: &out.rb, layout: wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None } }, out.tex.size());
        }
        let idx = self.queue.submit(Some(enc.finish()));
        if read { out.rb.slice(..).map_async(wgpu::MapMode::Read, |_| {}); }
        let mut fr = Frame { tex: None, px: if read { vec![0u32; (w * h) as usize] } else { vec![] }, w, h };
        if let Some((o, pidx, pread)) = self.pend.take() {
            let tp = std::time::Instant::now();
            self.device.poll(wgpu::Maintain::WaitForSubmissionIndex(pidx));
            self.t_present += tp.elapsed().as_secs_f64();
            if pread {
                { let data = o.rb.slice(..).get_mapped_range();
                  fr.px = data.chunks_exact(4).map(|px| ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32).collect(); }
                o.rb.unmap();
            }
            (fr.w, fr.h) = (o.w, o.h); fr.tex = Some(o);
        }
        self.pend = Some((out, idx, read));
        if crate::gx_flag("GC_GPUSTAT") && self.frame % 60 == 0 { eprintln!("[GPU] pro Frame: Draws {} Cmds {} Flush {} Verts {} | Pipelines gesamt {} Binds gesamt {} Texturen {} | ms/Frame: flush {:.1} (davon write_buffer {:.1}) present-Wait {:.1}", self.st_add / 60, self.st_cmds / 60, self.st_flush / 60, self.st_verts / 60, self.pipelines.len(), self.binds.len(), self.textures.len(), self.t_flush * 1000.0 / 60.0, self.t_wbuf * 1000.0 / 60.0, self.t_present * 1000.0 / 60.0); self.t_flush = 0.0; self.t_wbuf = 0.0; self.t_present = 0.0; self.st_add = 0; self.st_cmds = 0; self.st_flush = 0; self.st_verts = 0; }
        self.end_frame();
        let s = crate::RES.load(std::sync::atomic::Ordering::Relaxed).clamp(1, 4);
        if s != self.scale { self.set_scale(s); }
        fr
    }

    /// Interne Auflösung wechseln (zwischen zwei Frames). Kopien des alten Maßstabs bleiben gültig, bis das Spiel sie erneuert.
    fn set_scale(&mut self, s: u32) {
        (self.efb_color_view, self.depth_view) = Self::make_efb(&self.device, s);
        self.scale = s; self.copy_bg = None;
        self.clear = Some(([0.0, 0.0, 0.0, 1.0], 1.0));
    }

    fn make_efb(d: &wgpu::Device, s: u32) -> (wgpu::TextureView, wgpu::TextureView) {
        let mk = |format, usage| d.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: EFB_W * s, height: EFB_H * s, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] }).create_view(&Default::default());
        (mk(wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING), mk(wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::RENDER_ATTACHMENT))
    }

    /// Wartet, bis die GPU alles Abgeschickte fertig hat (Messungen).
    pub fn wait_idle(&self) { self.device.poll(wgpu::Maintain::Wait); }

    /// Aufräumen: lange unbenutzte Texturen freigeben.
    fn end_frame(&mut self) {
        self.frame += 1;
        if self.frame % 120 == 0 {
            let f = self.frame;
            let dead: Vec<u32> = self.textures.iter().filter(|(_, e)| e.last_use != u64::MAX && f.saturating_sub(e.last_use) > 240).map(|(k, _)| *k).collect();
            if !dead.is_empty() {
                for k in &dead { self.textures.remove(k); }
                self.by_ptr.retain(|_, (id, _)| !dead.contains(id));
                self.copies.retain(|c| !dead.contains(&c.id));
                self.binds.clear();
            }
            if self.by_ptr.len() > 4000 { self.by_ptr.clear(); self.binds.clear(); }
        }
    }

    pub fn sampler_index(ws: u32, wt: u32, linear: bool) -> u8 { (ws.min(2) * 6 + wt.min(2) * 2 + linear as u32) as u8 }
}
