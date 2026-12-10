//! Motor de computação GPU em Rust puro seguro (`wgpu` + WGSL) para aceleração de:
//! - Compositor (14 modos de mistura, Over, máscaras de trilha, camadas de ajuste e Estéreo 3D);
//! - Pan/Crop (com descompactação RGBA8→f32 na GPU e superamostragem 2×2);
//! - Movimento 2D, Movimento 3D em perspectiva, Corner Pin (4 pontos) e Estabilização;
//! - Correção e gradação de cor (`ColorCorrector` + `ColorGradeCurves`, Rodas RL, Curvas RGB,
//!   bandas HSL, LUTs integradas, Levels, HSL, Brilho/Contraste, Balanço de Cor/Branco etc.);
//! - Efeitos de vídeo espaciais e convoluções (`GaussianBlur` multipassada em VRAM, `Sharpen`,
//!   `UnsharpMask`, `Glow`, `ChromaKeyer`, `Vignette`, `Mirror`, `Emboss`, `FilmGrain`, `Pixelate`);
//! - Transições (dissolves, fades, flashes, pushes, slides, zoom, máscaras e transições 3D).
//!
//! Sem `unsafe` (§0.3) e sem caminhos de pânico (§0): quando não houver adaptador GPU
//! de hardware disponível, o quadro exceder os limites da GPU ou a opção estiver desativada
//! nas Preferências, todas as operações recuam silenciosamente para a CPU (`rayon`).

#![forbid(unsafe_code)]

use super::Frame;
use crate::model::{BlendMode, ColorGradeCurves, PanCropKey, TrackMaskMode, TransitionKind};
use image::RgbaImage;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Limiar mínimo de pixels (256×256) para enviar trabalho à GPU; abaixo disso,
/// o custo de transferência PCIe supera o ganho sobre o CPU multi-thread (`rayon`).
const GPU_MIN_PIXELS: usize = 65_536;
/// Raio máximo suportado diretamente no loop do shader de box blur (evita TDR).
const MAX_GPU_BLUR_RADIUS: usize = 96;

static GPU_COMPOSITING: AtomicBool = AtomicBool::new(true);
static FORCE_SMALL_FOR_TESTS: AtomicBool = AtomicBool::new(false);

/// Informações do adaptador GPU detectado pelo motor `wgpu` de computação.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub backend: &'static str,
    pub device_type: &'static str,
    pub max_storage_bytes: u64,
}

impl GpuAdapterInfo {
    pub fn display_label(&self) -> String {
        format!("{} ({}, {})", self.name, self.backend, self.device_type)
    }
}

/// Liga ou desliga em tempo real a aceleração GPU no compositor, FX, transições, 3D e cor.
pub fn set_gpu_compositing_enabled(enabled: bool) {
    GPU_COMPOSITING.store(enabled, Ordering::Relaxed);
}

/// Retorna se a aceleração GPU do compositor/FX/3D/cor está habilitada nas Preferências.
pub fn gpu_compositing_enabled() -> bool {
    GPU_COMPOSITING.load(Ordering::Relaxed)
}

/// Retorna informações do adaptador GPU ativo (ou `None` se estiver em modo CPU fallback).
pub fn gpu_adapter_info() -> Option<GpuAdapterInfo> {
    engine().map(|e| e.info.clone())
}

/// Rótulo legível do estado atual da GPU de computação para Preferências e logs.
pub fn gpu_status_label() -> String {
    if !gpu_compositing_enabled() {
        return "CPU (desativado nas Preferências)".to_string();
    }
    match gpu_adapter_info() {
        Some(info) => info.display_label(),
        None => "CPU (fallback automático)".to_string(),
    }
}

#[cfg(test)]
pub(crate) fn set_force_small_for_tests(force: bool) {
    FORCE_SMALL_FOR_TESTS.store(force, Ordering::Relaxed);
}

fn should_use_gpu(w: usize, h: usize) -> bool {
    if !GPU_COMPOSITING.load(Ordering::Relaxed) || w == 0 || h == 0 {
        return false;
    }
    let Some(pixels) = w.checked_mul(h) else {
        return false;
    };
    if FORCE_SMALL_FOR_TESTS.load(Ordering::Relaxed) {
        return pixels > 0;
    }
    pixels >= GPU_MIN_PIXELS
}

fn workgroups(w: usize, h: usize) -> Option<(u32, u32)> {
    let wu = u32::try_from(w).ok()?;
    let hu = u32::try_from(h).ok()?;
    Some((wu.div_ceil(16), hu.div_ceil(16)))
}

struct GpuPool {
    uniform: wgpu::Buffer,
    curve_lut: wgpu::Buffer,
    buf_a: Option<wgpu::Buffer>,
    cap_a: u64,
    buf_b: Option<wgpu::Buffer>,
    cap_b: u64,
    buf_c: Option<wgpu::Buffer>,
    cap_c: u64,
    buf_u32: Option<wgpu::Buffer>,
    cap_u32: u64,
    readback: Option<wgpu::Buffer>,
    cap_readback: u64,
}

impl GpuPool {
    fn new(device: &wgpu::Device) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("neoveg_gpu_uniform"),
            size: 256,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let curve_lut = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("neoveg_gpu_curve_lut"),
            size: 256 * 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            uniform,
            curve_lut,
            buf_a: None,
            cap_a: 0,
            buf_b: None,
            cap_b: 0,
            buf_c: None,
            cap_c: 0,
            buf_u32: None,
            cap_u32: 0,
            readback: None,
            cap_readback: 0,
        }
    }

    fn ensure_buf<'a>(
        device: &wgpu::Device,
        slot: &'a mut Option<wgpu::Buffer>,
        cap: &mut u64,
        needed: u64,
        max_bytes: u64,
        usage: wgpu::BufferUsages,
        label: &'static str,
    ) -> Option<&'a wgpu::Buffer> {
        let needed = needed.max(16);
        if needed > max_bytes {
            return None;
        }
        if slot.is_none() || *cap < needed {
            let alloc = needed
                .max(65_536)
                .checked_next_power_of_two()
                .unwrap_or(needed)
                .min(max_bytes);
            *slot = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: alloc,
                usage,
                mapped_at_creation: false,
            }));
            *cap = alloc;
        }
        slot.as_ref()
    }
}

struct GpuEngine {
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: GpuAdapterInfo,
    composite: wgpu::ComputePipeline,
    homography: wgpu::ComputePipeline,
    pancrop: wgpu::ComputePipeline,
    color_grade: wgpu::ComputePipeline,
    fx_kernel: wgpu::ComputePipeline,
    transition: wgpu::ComputePipeline,
    pool: Mutex<GpuPool>,
}

fn backend_name(b: wgpu::Backend) -> &'static str {
    match b {
        wgpu::Backend::Dx12 => "DX12",
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Gl => "OpenGL",
        wgpu::Backend::BrowserWebGpu => "WebGPU",
        wgpu::Backend::Empty => "Empty",
    }
}

fn device_type_name(t: wgpu::DeviceType) -> &'static str {
    match t {
        wgpu::DeviceType::DiscreteGpu => "GPU Dedicada",
        wgpu::DeviceType::IntegratedGpu => "GPU Integrada",
        wgpu::DeviceType::VirtualGpu => "GPU Virtual",
        wgpu::DeviceType::Cpu => "Software",
        wgpu::DeviceType::Other => "Outro",
    }
}

fn init_engine_inner(allow_software: bool) -> Option<GpuEngine> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12 | wgpu::Backends::VULKAN | wgpu::Backends::METAL,
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))?;
    let ainfo = adapter.get_info();
    if !allow_software && ainfo.device_type == wgpu::DeviceType::Cpu {
        crate::util::log_info(&format!(
            "Motor GPU wgpu: ignorando adaptador software '{}' (CPU rayon é mais rápido).",
            ainfo.name
        ));
        return None;
    }

    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("neoveg_compute_device"),
            required_features: wgpu::Features::empty(),
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::Performance,
        },
        None,
    ))
    .ok()?;

    let max_storage_bytes = u64::from(device.limits().max_storage_buffer_binding_size);
    let info = GpuAdapterInfo {
        name: ainfo.name,
        backend: backend_name(ainfo.backend),
        device_type: device_type_name(ainfo.device_type),
        max_storage_bytes,
    };

    let make_pipeline = |label: &'static str, src: &'static str, entry: &'static str| {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: None,
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        })
    };

    let composite = make_pipeline(
        "neoveg_composite_blend",
        include_str!("shaders/composite_blend.wgsl"),
        "main",
    );
    let transform_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("neoveg_transform_3d"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/transform_3d.wgsl").into()),
    });
    let homography = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("neoveg_homography"),
        layout: None,
        module: &transform_mod,
        entry_point: Some("main_homography"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    let pancrop = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("neoveg_pancrop"),
        layout: None,
        module: &transform_mod,
        entry_point: Some("main_pancrop"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    let color_grade = make_pipeline(
        "neoveg_color_grade",
        include_str!("shaders/color_grade.wgsl"),
        "main",
    );
    let fx_kernel = make_pipeline(
        "neoveg_fx_kernel",
        include_str!("shaders/fx_kernel.wgsl"),
        "main",
    );
    let transition = make_pipeline(
        "neoveg_transition",
        include_str!("shaders/transition.wgsl"),
        "main",
    );

    crate::util::log_info(&format!(
        "Motor GPU wgpu inicializado: {} (limite storage={} MiB).",
        info.display_label(),
        info.max_storage_bytes >> 20
    ));

    let pool = Mutex::new(GpuPool::new(&device));
    Some(GpuEngine {
        device,
        queue,
        info,
        composite,
        homography,
        pancrop,
        color_grade,
        fx_kernel,
        transition,
        pool,
    })
}

fn engine() -> Option<&'static GpuEngine> {
    static ENGINE: OnceLock<Option<GpuEngine>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let allow_sw = std::env::var("NEOVEG_GPU_ALLOW_SOFTWARE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            crate::util::catch_isolated(|| init_engine_inner(allow_sw))
                .ok()
                .flatten()
        })
        .as_ref()
}

fn readback_pixels(
    eng: &GpuEngine,
    readback: &wgpu::Buffer,
    bytes: u64,
    dst: &mut [[f32; 4]],
) -> bool {
    let slice = readback.slice(0..bytes);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    eng.device.poll(wgpu::Maintain::Wait);
    let Ok(Ok(())) = rx.recv() else {
        return false;
    };
    let mapped = slice.get_mapped_range();
    let dst_bytes: &mut [u8] = bytemuck::cast_slice_mut(dst);
    let ok = mapped.len() == dst_bytes.len();
    if ok {
        dst_bytes.copy_from_slice(&mapped);
    }
    drop(mapped);
    readback.unmap();
    ok
}

fn frame_bytes(px: &[[f32; 4]]) -> Option<u64> {
    u64::try_from(px.len().checked_mul(16)?).ok()
}

// ============================================================================
// 1. Compositor (BlendMode, Over, Máscara de Trilha, Ajuste, Estéreo 3D)
// ============================================================================

fn blend_mode_code(mode: BlendMode) -> u32 {
    match mode {
        BlendMode::SourceAlpha => 0,
        BlendMode::Add => 1,
        BlendMode::Subtract => 2,
        BlendMode::Multiply => 3,
        BlendMode::Screen => 4,
        BlendMode::Overlay => 5,
        BlendMode::HardLight => 6,
        BlendMode::Lighten => 7,
        BlendMode::Darken => 8,
        BlendMode::Difference => 9,
        BlendMode::Dodge => 10,
        BlendMode::Burn => 11,
        BlendMode::DifferenceSquared => 12,
        BlendMode::Cut => 13,
        // mapas leem pixels vizinhos: só na CPU (`try_blend` recusa antes)
        BlendMode::DisplacementMap | BlendMode::HeightMap | BlendMode::BumpMap => u32::MAX,
    }
}

fn run_composite_op(dst: &mut Frame, top: &Frame, op_code: u32, param: f32) -> bool {
    if dst.w != top.w || dst.h != top.h || !should_use_gpu(dst.w, dst.h) {
        return false;
    }
    let expected = match dst.w.checked_mul(dst.h) {
        Some(n) => n,
        None => return false,
    };
    if dst.px.len() != expected || top.px.len() != expected {
        return false;
    }
    let Some(eng) = engine() else {
        return false;
    };
    let Some(bytes) = frame_bytes(&dst.px) else {
        return false;
    };
    let Some((wg_x, wg_y)) = workgroups(dst.w, dst.h) else {
        return false;
    };

    let mut params = [[0.0f32; 4]; 16];
    params[0] = [dst.w as f32, dst.h as f32, op_code as f32, param];

    crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(top_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_a,
            &mut p_ref.cap_a,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_a",
        ) else {
            return false;
        };
        let Some(dst_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_b,
            &mut p_ref.cap_b,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_b",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        eng.queue
            .write_buffer(&p_ref.uniform, 0, bytemuck::cast_slice(&params));
        eng.queue
            .write_buffer(top_buf, 0, bytemuck::cast_slice(&top.px));
        eng.queue
            .write_buffer(dst_buf, 0, bytemuck::cast_slice(&dst.px));

        let bg = eng.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("neoveg_composite_bg"),
            layout: &eng.composite.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: p_ref.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: top_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(bytes),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: dst_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(bytes),
                    }),
                },
            ],
        });

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_composite_enc"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("neoveg_composite_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&eng.composite);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        enc.copy_buffer_to_buffer(dst_buf, 0, rb_buf, 0, bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, bytes, &mut dst.px)
    })
    .unwrap_or(false)
}

pub fn try_blend(dst: &mut Frame, top: &Frame, mode: BlendMode, opacity: f32) -> bool {
    if mode.is_map() {
        return false;
    }
    run_composite_op(dst, top, blend_mode_code(mode), opacity)
}

pub fn try_over(dst: &mut Frame, top: &Frame) -> bool {
    run_composite_op(dst, top, 0, 1.0)
}

pub fn try_track_mask(dst: &mut Frame, mask: &Frame, mode: TrackMaskMode) -> bool {
    let code = match mode {
        TrackMaskMode::None => return true,
        TrackMaskMode::MultiplyMask => 1.0,
        TrackMaskMode::InvertedMultiplyMask => 2.0,
        TrackMaskMode::AlphaMask => 3.0,
        TrackMaskMode::InvertedAlphaMask => 4.0,
    };
    run_composite_op(dst, mask, 14, code)
}

pub fn try_mix_linear(dst: &mut Frame, top: &Frame, op: f32) -> bool {
    run_composite_op(dst, top, 15, op)
}

pub fn try_anaglyph(left: &Frame, right: &Frame) -> Option<Frame> {
    if left.w != right.w || left.h != right.h || !should_use_gpu(left.w, left.h) {
        return None;
    }
    let mut out = left.clone();
    if run_composite_op(&mut out, right, 16, 1.0) {
        Some(out)
    } else {
        None
    }
}

// ============================================================================
// 2. Transformações Geométricas (Pan/Crop, 2D Motion, 3D Motion, Corner Pin)
// ============================================================================

/// Aplica homografia 3×3 inversa na GPU (usada por Track Motion 2D, Track Motion 3D,
/// Corner Pin 4 pontos e Estabilização).
pub fn try_homography(
    src: &Frame,
    dst_w: usize,
    dst_h: usize,
    h_inv: [[f32; 3]; 3],
    scale_uv: [f32; 2],
    off_xy: [f32; 2],
    flags: u32,
) -> Option<Frame> {
    if !should_use_gpu(dst_w, dst_h) || src.w == 0 || src.h == 0 {
        return None;
    }
    let src_expected = src.w.checked_mul(src.h)?;
    let dst_expected = dst_w.checked_mul(dst_h)?;
    if src.px.len() != src_expected {
        return None;
    }
    let eng = engine()?;
    let src_bytes = frame_bytes(&src.px)?;
    let dst_bytes = u64::try_from(dst_expected.checked_mul(16)?).ok()?;
    let (wg_x, wg_y) = workgroups(dst_w, dst_h)?;

    let mut params = [[0.0f32; 4]; 16];
    params[0] = [dst_w as f32, dst_h as f32, src.w as f32, src.h as f32];
    params[1] = [h_inv[0][0], h_inv[0][1], h_inv[0][2], off_xy[0]];
    params[2] = [h_inv[1][0], h_inv[1][1], h_inv[1][2], off_xy[1]];
    params[3] = [h_inv[2][0], h_inv[2][1], h_inv[2][2], flags as f32];
    params[4] = [scale_uv[0], scale_uv[1], 0.0, 0.0];

    let mut out = Frame::new(dst_w, dst_h);
    let ok = crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(src_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_a,
            &mut p_ref.cap_a,
            src_bytes,
            max_b,
            storage_rw,
            "neoveg_buf_a",
        ) else {
            return false;
        };
        let Some(dst_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_b,
            &mut p_ref.cap_b,
            dst_bytes,
            max_b,
            storage_rw,
            "neoveg_buf_b",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            dst_bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        eng.queue
            .write_buffer(&p_ref.uniform, 0, bytemuck::cast_slice(&params));
        eng.queue
            .write_buffer(src_buf, 0, bytemuck::cast_slice(&src.px));

        let bg = eng.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("neoveg_homography_bg"),
            layout: &eng.homography.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: p_ref.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: src_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(src_bytes),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: dst_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(dst_bytes),
                    }),
                },
            ],
        });

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_homography_enc"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("neoveg_homography_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&eng.homography);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        enc.copy_buffer_to_buffer(dst_buf, 0, rb_buf, 0, dst_bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, dst_bytes, &mut out.px)
    })
    .unwrap_or(false);

    ok.then_some(out)
}

/// Pan/Crop acelerado por GPU (envia RGBA8 compacto e descompacta/amostra na GPU).
pub fn try_draw_source_ex(
    src: &RgbaImage,
    w: usize,
    h: usize,
    key: &PanCropKey,
    maintain_aspect: bool,
    stretch_to_fill: bool,
) -> Option<Frame> {
    if !should_use_gpu(w, h) || src.width() == 0 || src.height() == 0 {
        return None;
    }
    let eng = engine()?;
    let raw = src.as_raw();
    let sw = src.width() as usize;
    let sh = src.height() as usize;
    let src_bytes = u64::try_from(sw.checked_mul(sh)?.checked_mul(4)?).ok()?;
    if raw.len() as u64 != src_bytes {
        return None;
    }
    let dst_bytes = u64::try_from(w.checked_mul(h)?.checked_mul(16)?).ok()?;
    let (wg_x, wg_y) = workgroups(w, h)?;

    let (swf, shf) = (sw as f32, sh as f32);
    let (wf, hf) = (w as f32, h as f32);
    let ratio = key.ratio_safe();
    let identity = key.size == 1.0
        && key.rot == 0.0
        && key.cx == 0.5
        && key.cy == 0.5
        && ratio == 1.0
        && !key.flip_h
        && !key.flip_v;
    let identity_fast = identity && sw == w && sh == h;

    let (fw, fh) = if !stretch_to_fill {
        (swf.max(1.0), shf.max(1.0))
    } else if maintain_aspect {
        let s = (wf / swf).min(hf / shf);
        (swf * s, shf * s)
    } else {
        (wf, hf)
    };
    let fx0 = (wf - fw) / 2.0;
    let fy0 = (hf - fh) / 2.0;
    let (sx_scale, sy_scale) = (swf / fw, shf / fh);
    let (sn, cs) = key.rot.to_radians().sin_cos();
    let size = key.size.max(0.001);
    let size_x = if key.flip_h { -size } else { size };
    let size_y = size * ratio * if key.flip_v { -1.0 } else { 1.0 };
    let (ccx, ccy) = (key.cx * wf, key.cy * hf);
    let downscale = (sx_scale * size).max(sy_scale * size * ratio);
    let taps: f32 = if downscale > 2.5 { 2.0 } else { 1.0 };

    let mut params = [[0.0f32; 4]; 16];
    params[0] = [wf, hf, swf, shf];
    params[1] = [fx0, fy0, sx_scale, sy_scale];
    params[2] = [size_x, size_y, ccx, ccy];
    params[3] = [cs, sn, taps, if identity_fast { 1.0 } else { 0.0 }];

    let mut out = Frame::new(w, h);
    let ok = crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(src_u32) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_u32,
            &mut p_ref.cap_u32,
            src_bytes,
            max_b,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            "neoveg_buf_u32",
        ) else {
            return false;
        };
        let Some(dst_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_b,
            &mut p_ref.cap_b,
            dst_bytes,
            max_b,
            storage_rw,
            "neoveg_buf_b",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            dst_bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        eng.queue
            .write_buffer(&p_ref.uniform, 0, bytemuck::cast_slice(&params));
        eng.queue.write_buffer(src_u32, 0, raw);

        let bg = eng.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("neoveg_pancrop_bg"),
            layout: &eng.pancrop.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: p_ref.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: src_u32,
                        offset: 0,
                        size: std::num::NonZeroU64::new(src_bytes),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: dst_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(dst_bytes),
                    }),
                },
            ],
        });

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_pancrop_enc"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("neoveg_pancrop_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&eng.pancrop);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        enc.copy_buffer_to_buffer(dst_buf, 0, rb_buf, 0, dst_bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, dst_bytes, &mut out.px)
    })
    .unwrap_or(false);

    ok.then_some(out)
}

// ============================================================================
// 3. Cor e Gradação de Cor
// ============================================================================

pub fn try_color_op(
    f: &mut Frame,
    op: u32,
    mut params: [[f32; 4]; 16],
    lut: Option<&[[f32; 4]; 256]>,
) -> bool {
    if !should_use_gpu(f.w, f.h) {
        return false;
    }
    let Some(expected) = f.w.checked_mul(f.h) else {
        return false;
    };
    if f.px.len() != expected {
        return false;
    }
    let Some(eng) = engine() else {
        return false;
    };
    let Some(bytes) = frame_bytes(&f.px) else {
        return false;
    };
    let Some((wg_x, wg_y)) = workgroups(f.w, f.h) else {
        return false;
    };

    params[0] = [f.w as f32, f.h as f32, op as f32, 0.0];

    crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(frame_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_a,
            &mut p_ref.cap_a,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_a",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        eng.queue
            .write_buffer(&p_ref.uniform, 0, bytemuck::cast_slice(&params));
        if let Some(lut_data) = lut {
            eng.queue
                .write_buffer(&p_ref.curve_lut, 0, bytemuck::cast_slice(lut_data));
        }
        eng.queue
            .write_buffer(frame_buf, 0, bytemuck::cast_slice(&f.px));

        let bg = eng.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("neoveg_color_grade_bg"),
            layout: &eng.color_grade.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: p_ref.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: p_ref.curve_lut.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: frame_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(bytes),
                    }),
                },
            ],
        });

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_color_grade_enc"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("neoveg_color_grade_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&eng.color_grade);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        enc.copy_buffer_to_buffer(frame_buf, 0, rb_buf, 0, bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, bytes, &mut f.px)
    })
    .unwrap_or(false)
}

pub fn try_fade_to_color(f: &mut Frame, target: f32, k: f32) -> bool {
    let mut p = [[0.0f32; 4]; 16];
    p[1] = [target, k, 0.0, 0.0];
    try_color_op(f, 15, p, None)
}

/// Executa `ColorCorrector` completo (incluindo `ColorGradeCurves`: Utilitários,
/// Rodas RL, Curvas RGB via LUT 256, 6 bandas HSL e LUTs integradas) na GPU.
/// Se houver LUT `.cube` externa em disco, recua para a CPU.
pub fn try_color_corrector(
    f: &mut Frame,
    v: &[f32],
    cg: Option<&ColorGradeCurves>,
    has_external_cube: bool,
) -> bool {
    // a curva Luminância × Saturação só existe na CPU
    let cpu_only = cg.is_some_and(|g| !g.luma_sat.is_empty());
    if cpu_only || has_external_cube || v.len() < 6 || !should_use_gpu(f.w, f.h) {
        return false;
    }
    let (lift, gamma, gain, temp, tint, sat) = (v[0], v[1], v[2], v[3], v[4], v[5]);
    let ig = 1.0 / gamma.max(0.01);

    let mut params = [[0.0f32; 4]; 16];
    params[1] = [lift, ig, gain, sat];
    let mut cg_flags: u32 = 0;
    let mut lut_kind: u32 = 0;
    let mut lut_buf: Option<[[f32; 4]; 256]> = None;

    if let Some(g) = cg {
        if g.has_utility_edits() {
            cg_flags |= 1;
            let exp = if g.exposure.is_finite() {
                2.0_f32.powf(g.exposure.clamp(-3.0, 3.0))
            } else {
                1.0
            };
            let con = if g.contrast.is_finite() {
                1.0 + g.contrast.clamp(-1.0, 1.0)
            } else {
                1.0
            };
            let cgt = if g.temperature.is_finite() {
                g.temperature.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let cgti = if g.tint.is_finite() {
                g.tint.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let cgs = if g.saturation.is_finite() {
                (1.0 + g.saturation.clamp(-1.0, 1.0)).clamp(0.0, 2.0)
            } else {
                1.0
            };
            params[3] = [exp, con, cgt, cgti];
            params[4][0] = cgs;
        }
        if g.has_rl_edits() {
            cg_flags |= 2;
            let lo = if g.rl_shadow_thresh.is_finite() {
                g.rl_shadow_thresh.clamp(0.05, 0.60)
            } else {
                0.33
            };
            let hi = if g.rl_highlight_thresh.is_finite() {
                g.rl_highlight_thresh.clamp((lo + 0.05).min(0.95), 0.95)
            } else {
                0.67
            };
            params[4][1] = lo;
            params[4][2] = hi;
            params[5] = g.rl_shadows;
            params[6] = g.rl_midtones;
            params[7] = g.rl_highlights;
            params[8] = g.rl_offset;
        }
        if !g.master.is_empty() || !g.red.is_empty() || !g.green.is_empty() || !g.blue.is_empty() {
            cg_flags |= 4;
            let mut tbl = [[0.0f32; 4]; 256];
            for (i, entry) in tbl.iter_mut().enumerate() {
                let x = i as f32 / 255.0;
                entry[0] = if g.master.is_empty() {
                    x
                } else {
                    ColorGradeCurves::eval_curve(&g.master, x)
                };
                entry[1] = if g.red.is_empty() {
                    x
                } else {
                    ColorGradeCurves::eval_curve(&g.red, x)
                };
                entry[2] = if g.green.is_empty() {
                    x
                } else {
                    ColorGradeCurves::eval_curve(&g.green, x)
                };
                entry[3] = if g.blue.is_empty() {
                    x
                } else {
                    ColorGradeCurves::eval_curve(&g.blue, x)
                };
            }
            lut_buf = Some(tbl);
        }
        if !g.hsl_bands.is_empty() {
            cg_flags |= 8;
            for (bi, b) in g.hsl_bands.iter().take(6).enumerate() {
                params[9 + bi] = [b[0], b[1], b[2], 0.0];
            }
        }
        let strg = if g.lut_strength.is_finite() {
            g.lut_strength.clamp(0.0, 1.0)
        } else {
            1.0
        };
        params[4][3] = strg;
        if strg > 1e-4 {
            lut_kind = match g.lut_path.as_deref() {
                Some("builtin:rec709") => 1,
                Some("builtin:teal_orange") => 2,
                Some("builtin:film_cool") => 3,
                Some("builtin:mono_film") => 4,
                _ => 0,
            };
        }
    }
    params[2] = [temp, tint, cg_flags as f32, lut_kind as f32];
    try_color_op(f, 2, params, lut_buf.as_ref())
}

// ============================================================================
// 4. Efeitos Espaciais e Convoluções (Blur, Sharpen, Unsharp, Glow, Key, FX)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn encode_fx_dispatch(
    eng: &GpuEngine,
    enc: &mut wgpu::CommandEncoder,
    uniform_buf: &wgpu::Buffer,
    src_a: &wgpu::Buffer,
    src_b: &wgpu::Buffer,
    dst: &wgpu::Buffer,
    bytes: u64,
    wg_x: u32,
    wg_y: u32,
) {
    let bg = eng.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("neoveg_fx_bg"),
        layout: &eng.fx_kernel.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: src_a,
                    offset: 0,
                    size: std::num::NonZeroU64::new(bytes),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: src_b,
                    offset: 0,
                    size: std::num::NonZeroU64::new(bytes),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: dst,
                    offset: 0,
                    size: std::num::NonZeroU64::new(bytes),
                }),
            },
        ],
    });
    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("neoveg_fx_pass"),
        timestamp_writes: None,
    });
    pass.set_pipeline(&eng.fx_kernel);
    pass.set_bind_group(0, &bg, &[]);
    pass.dispatch_workgroups(wg_x, wg_y, 1);
}

/// Desfoque gaussiano separável (3 passadas de box blur H+V) inteiramente em VRAM.
pub fn try_gaussian_blur(f: &mut Frame, rx: usize, ry: usize, passes: usize) -> bool {
    if (rx == 0 && ry == 0) || passes == 0 {
        return true;
    }
    if rx > MAX_GPU_BLUR_RADIUS || ry > MAX_GPU_BLUR_RADIUS || !should_use_gpu(f.w, f.h) {
        return false;
    }
    let Some(expected) = f.w.checked_mul(f.h) else {
        return false;
    };
    if f.px.len() != expected {
        return false;
    }
    let Some(eng) = engine() else {
        return false;
    };
    let Some(bytes) = frame_bytes(&f.px) else {
        return false;
    };
    let Some((wg_x, wg_y)) = workgroups(f.w, f.h) else {
        return false;
    };

    let mut p_h = [[0.0f32; 4]; 16];
    p_h[0] = [f.w as f32, f.h as f32, 0.0, 0.0];
    p_h[1] = [rx as f32, 0.0, 0.0, 0.0];

    let mut p_v = [[0.0f32; 4]; 16];
    p_v[0] = [f.w as f32, f.h as f32, 1.0, 0.0];
    p_v[1] = [ry as f32, 0.0, 0.0, 0.0];

    crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(buf_a) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_a,
            &mut p_ref.cap_a,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_a",
        ) else {
            return false;
        };
        let Some(buf_b) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_b,
            &mut p_ref.cap_b,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_b",
        ) else {
            return false;
        };
        let Some(buf_c) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_c,
            &mut p_ref.cap_c,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_c",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        let u_h = eng.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("neoveg_blur_h_u"),
            size: 256,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let u_v = eng.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("neoveg_blur_v_u"),
            size: 256,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        eng.queue.write_buffer(&u_h, 0, bytemuck::cast_slice(&p_h));
        eng.queue.write_buffer(&u_v, 0, bytemuck::cast_slice(&p_v));
        eng.queue
            .write_buffer(buf_a, 0, bytemuck::cast_slice(&f.px));

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_blur_enc"),
            });
        // Ping-pong entre buf_a e buf_b; buf_c atua como binding auxiliar de leitura.
        let mut cur_in_a = true;
        for _ in 0..passes {
            if rx > 0 {
                if cur_in_a {
                    encode_fx_dispatch(eng, &mut enc, &u_h, buf_a, buf_c, buf_b, bytes, wg_x, wg_y);
                } else {
                    encode_fx_dispatch(eng, &mut enc, &u_h, buf_b, buf_c, buf_a, bytes, wg_x, wg_y);
                }
                cur_in_a = !cur_in_a;
            }
            if ry > 0 {
                if cur_in_a {
                    encode_fx_dispatch(eng, &mut enc, &u_v, buf_a, buf_c, buf_b, bytes, wg_x, wg_y);
                } else {
                    encode_fx_dispatch(eng, &mut enc, &u_v, buf_b, buf_c, buf_a, bytes, wg_x, wg_y);
                }
                cur_in_a = !cur_in_a;
            }
        }
        let final_buf = if cur_in_a { buf_a } else { buf_b };
        enc.copy_buffer_to_buffer(final_buf, 0, rb_buf, 0, bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, bytes, &mut f.px)
    })
    .unwrap_or(false)
}

/// Aplica um efeito espacial de passada única (`Vignette`, `ChromaKeyer`, `Mirror`,
/// `Emboss`, `FilmGrain`, `Pixelate`) na GPU.
pub fn try_fx_single(f: &mut Frame, op: u32, d1: [f32; 4], d2: [f32; 4]) -> bool {
    if !should_use_gpu(f.w, f.h) {
        return false;
    }
    let Some(expected) = f.w.checked_mul(f.h) else {
        return false;
    };
    if f.px.len() != expected {
        return false;
    }
    let Some(eng) = engine() else {
        return false;
    };
    let Some(bytes) = frame_bytes(&f.px) else {
        return false;
    };
    let Some((wg_x, wg_y)) = workgroups(f.w, f.h) else {
        return false;
    };

    let mut params = [[0.0f32; 4]; 16];
    params[0] = [f.w as f32, f.h as f32, op as f32, 0.0];
    params[1] = d1;
    params[2] = d2;

    crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(buf_a) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_a,
            &mut p_ref.cap_a,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_a",
        ) else {
            return false;
        };
        let Some(buf_b) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_b,
            &mut p_ref.cap_b,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_b",
        ) else {
            return false;
        };
        let Some(buf_c) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_c,
            &mut p_ref.cap_c,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_c",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        eng.queue
            .write_buffer(&p_ref.uniform, 0, bytemuck::cast_slice(&params));
        eng.queue
            .write_buffer(buf_a, 0, bytemuck::cast_slice(&f.px));

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_fx_single_enc"),
            });
        encode_fx_dispatch(
            eng,
            &mut enc,
            &p_ref.uniform,
            buf_a,
            buf_c,
            buf_b,
            bytes,
            wg_x,
            wg_y,
        );
        enc.copy_buffer_to_buffer(buf_b, 0, rb_buf, 0, bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, bytes, &mut f.px)
    })
    .unwrap_or(false)
}

/// Combina o quadro original `f` com sua versão borrada `aux` na GPU (`Sharpen`, `Glow`, `UnsharpMask`).
pub fn try_fx_combine(f: &mut Frame, aux: &Frame, op: u32, d1: [f32; 4]) -> bool {
    if f.w != aux.w || f.h != aux.h || !should_use_gpu(f.w, f.h) {
        return false;
    }
    let Some(expected) = f.w.checked_mul(f.h) else {
        return false;
    };
    if f.px.len() != expected || aux.px.len() != expected {
        return false;
    }
    let Some(eng) = engine() else {
        return false;
    };
    let Some(bytes) = frame_bytes(&f.px) else {
        return false;
    };
    let Some((wg_x, wg_y)) = workgroups(f.w, f.h) else {
        return false;
    };

    let mut params = [[0.0f32; 4]; 16];
    params[0] = [f.w as f32, f.h as f32, op as f32, 0.0];
    params[1] = d1;

    crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(buf_a) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_a,
            &mut p_ref.cap_a,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_a",
        ) else {
            return false;
        };
        let Some(buf_b) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_b,
            &mut p_ref.cap_b,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_b",
        ) else {
            return false;
        };
        let Some(buf_c) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_c,
            &mut p_ref.cap_c,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_c",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        eng.queue
            .write_buffer(&p_ref.uniform, 0, bytemuck::cast_slice(&params));
        eng.queue
            .write_buffer(buf_a, 0, bytemuck::cast_slice(&f.px));
        eng.queue
            .write_buffer(buf_b, 0, bytemuck::cast_slice(&aux.px));

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_fx_combine_enc"),
            });
        encode_fx_dispatch(
            eng,
            &mut enc,
            &p_ref.uniform,
            buf_a,
            buf_b,
            buf_c,
            bytes,
            wg_x,
            wg_y,
        );
        enc.copy_buffer_to_buffer(buf_c, 0, rb_buf, 0, bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, bytes, &mut f.px)
    })
    .unwrap_or(false)
}

// ============================================================================
// 5. Transições (Dissolves, Fades, Flashes, Pushes, Máscaras e 3D)
// ============================================================================

fn transition_code(kind: TransitionKind) -> Option<u32> {
    Some(match kind {
        TransitionKind::Dissolve => 1,
        TransitionKind::FadeThroughBlack => 2,
        TransitionKind::FadeThroughWhite => 3,
        TransitionKind::FlashBlack => 4,
        TransitionKind::FlashWhite => 5,
        TransitionKind::AdditiveDissolve => 6,
        TransitionKind::NonAdditiveDissolve => 7,
        TransitionKind::PushLeft => 8,
        TransitionKind::PushRight => 9,
        TransitionKind::SlideOver => 10,
        TransitionKind::PushUp => 11,
        TransitionKind::PushDown => 12,
        TransitionKind::Zoom => 13,
        TransitionKind::Squeeze => 14,
        TransitionKind::Swap => 15,
        TransitionKind::FlyIn => 16,
        TransitionKind::PagePeel => 17,
        TransitionKind::Blinds3D => 18,
        TransitionKind::Cascade3D => 19,
        TransitionKind::Shuffle3D => 20,
        TransitionKind::PageLoop => 21,
        TransitionKind::PageRoll => 22,
        TransitionKind::CrossEffect => 23,
        TransitionKind::WhipPanLeft => 24,
        TransitionKind::WhipPanRight => 25,
        TransitionKind::ZoomBlur => 26,
        TransitionKind::PixelateDissolve => 27,
        TransitionKind::WipeLeft => 100,
        TransitionKind::WipeRight => 101,
        TransitionKind::WipeUp => 102,
        TransitionKind::WipeDown => 103,
        TransitionKind::IrisOpen => 104,
        TransitionKind::IrisClose => 105,
        TransitionKind::ClockWipe => 106,
        TransitionKind::BarnDoor => 107,
        TransitionKind::Blinds => 108,
        TransitionKind::Checker => 109,
        TransitionKind::DiagonalWipe => 110,
        TransitionKind::LinearWipe => 111,
        TransitionKind::BarnDoorVertical => 112,
        TransitionKind::SplitVertical => 113,
        TransitionKind::SplitHorizontal => 114,
        TransitionKind::VenetianBlinds => 115,
        TransitionKind::StarWipe => 116,
        TransitionKind::Spiral => 117,
        TransitionKind::Portals => 118,
        TransitionKind::RandomDissolve => 119,
        TransitionKind::Cascade => 120,
        TransitionKind::GradientWipe => 121,
        TransitionKind::WarpFlow => return None,
    })
}

fn run_transition_gpu(
    code: u32,
    softness: f32,
    ka: f32,
    kb: f32,
    a: &Frame,
    b: &Frame,
    p: f32,
) -> Option<Frame> {
    if a.w != b.w || a.h != b.h || !should_use_gpu(a.w, a.h) {
        return None;
    }
    let expected = a.w.checked_mul(a.h)?;
    if a.px.len() != expected || b.px.len() != expected {
        return None;
    }
    let eng = engine()?;
    let bytes = frame_bytes(&a.px)?;
    let (wg_x, wg_y) = workgroups(a.w, a.h)?;

    let mut params = [[0.0f32; 4]; 16];
    params[0] = [a.w as f32, a.h as f32, code as f32, p];
    params[1] = [softness, ka, kb, 0.0];

    let mut out = Frame::new(a.w, a.h);
    let ok = crate::util::catch_isolated(|| {
        let mut pool = eng.pool.lock().unwrap_or_else(PoisonError::into_inner);
        let max_b = eng.info.max_storage_bytes;
        let storage_rw = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let rb_usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        let p_ref = &mut *pool;
        let Some(buf_a) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_a,
            &mut p_ref.cap_a,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_a",
        ) else {
            return false;
        };
        let Some(buf_b) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_b,
            &mut p_ref.cap_b,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_b",
        ) else {
            return false;
        };
        let Some(buf_c) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.buf_c,
            &mut p_ref.cap_c,
            bytes,
            max_b,
            storage_rw,
            "neoveg_buf_c",
        ) else {
            return false;
        };
        let Some(rb_buf) = GpuPool::ensure_buf(
            &eng.device,
            &mut p_ref.readback,
            &mut p_ref.cap_readback,
            bytes,
            max_b,
            rb_usage,
            "neoveg_readback",
        ) else {
            return false;
        };

        eng.queue
            .write_buffer(&p_ref.uniform, 0, bytemuck::cast_slice(&params));
        eng.queue
            .write_buffer(buf_a, 0, bytemuck::cast_slice(&a.px));
        eng.queue
            .write_buffer(buf_b, 0, bytemuck::cast_slice(&b.px));

        let bg = eng.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("neoveg_transition_bg"),
            layout: &eng.transition.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: p_ref.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: buf_a,
                        offset: 0,
                        size: std::num::NonZeroU64::new(bytes),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: buf_b,
                        offset: 0,
                        size: std::num::NonZeroU64::new(bytes),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: buf_c,
                        offset: 0,
                        size: std::num::NonZeroU64::new(bytes),
                    }),
                },
            ],
        });

        let mut enc = eng
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("neoveg_transition_enc"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("neoveg_transition_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&eng.transition);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        enc.copy_buffer_to_buffer(buf_c, 0, rb_buf, 0, bytes);
        eng.queue.submit(Some(enc.finish()));
        readback_pixels(eng, rb_buf, bytes, &mut out.px)
    })
    .unwrap_or(false);

    ok.then_some(out)
}

pub fn try_dissolve_curves(a: &Frame, b: &Frame, ka: f32, kb: f32) -> Option<Frame> {
    run_transition_gpu(0, 0.0, ka, kb, a, b, 0.5)
}

pub fn try_transition(
    kind: TransitionKind,
    softness: f32,
    a: &Frame,
    b: &Frame,
    p: f32,
) -> Option<Frame> {
    let code = transition_code(kind)?;
    run_transition_gpu(code, softness, 0.0, 0.0, a, b, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MotionKey, PanCropKey};

    fn synth_frame(w: usize, h: usize, seed: f32) -> Frame {
        let mut f = Frame::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let u = x as f32 / w.max(1) as f32;
                let v = y as f32 / h.max(1) as f32;
                let a = (0.35 + 0.65 * ((u + v) * 0.5)).clamp(0.0, 1.0);
                let r = ((u * 0.8 + seed * 0.2) % 1.0) * a;
                let g = ((v * 0.7 + seed * 0.3) % 1.0) * a;
                let b = (((1.0 - u) * 0.6 + v * 0.4) % 1.0) * a;
                f.px[y * w + x] = [r, g, b, a];
            }
        }
        f
    }

    fn max_diff(a: &Frame, b: &Frame) -> f32 {
        assert_eq!((a.w, a.h), (b.w, b.h));
        a.px.iter()
            .zip(b.px.iter())
            .flat_map(|(p, q)| (0..4).map(move |k| (p[k] - q[k]).abs()))
            .fold(0.0f32, f32::max)
    }

    #[test]
    fn toggle_gpu_compositing_e_fallback_seguro() {
        let prev = gpu_compositing_enabled();
        set_gpu_compositing_enabled(false);
        assert!(!gpu_compositing_enabled());
        assert!(gpu_status_label().contains("CPU"));
        let mut a = synth_frame(32, 32, 0.1);
        let b = synth_frame(32, 32, 0.5);
        assert!(!try_blend(&mut a, &b, BlendMode::Multiply, 0.8));
        set_gpu_compositing_enabled(prev);
    }

    #[test]
    fn paridade_gpu_vs_cpu_quando_adaptador_disponivel() {
        // Quando rodando sob Vulkan/DX12/Metal (ou NEOVEG_GPU_ALLOW_SOFTWARE=1 com Lavapipe),
        // valida paridade numérica real de todos os 5 shaders compute contra a referência CPU.
        let require_gpu = std::env::var("NEOVEG_GPU_ALLOW_SOFTWARE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if engine().is_none() {
            assert!(
                !require_gpu,
                "NEOVEG_GPU_ALLOW_SOFTWARE=1 exige inicialização válida de todos os shaders WGSL"
            );
            return;
        }
        if let Some(info) = gpu_adapter_info() {
            eprintln!("GPU Compute test adapter: {}", info.display_label());
        }
        let prev_en = gpu_compositing_enabled();
        let prev_sm = FORCE_SMALL_FOR_TESTS.load(Ordering::Relaxed);

        let (w, h) = (64, 48);
        let a = synth_frame(w, h, 0.1);
        let b = synth_frame(w, h, 0.6);

        // 1. Compositor: todos os 14 modos de mistura
        for mode in BlendMode::ALL.into_iter().filter(|m| !m.is_map()) {
            set_gpu_compositing_enabled(false);
            let mut cpu = a.clone();
            crate::engine::video::blend(&mut cpu, &b, mode, 0.75);

            set_gpu_compositing_enabled(true);
            set_force_small_for_tests(true);
            let mut gpu_f = a.clone();
            assert!(try_blend(&mut gpu_f, &b, mode, 0.75), "blend {mode:?}");
            let diff = max_diff(&cpu, &gpu_f);
            assert!(diff < 2e-3, "paridade blend {mode:?}: diff={diff}");
        }

        // 2. Pan/Crop
        let img = a.to_image().expect("rgba8");
        let pc = PanCropKey {
            cx: 0.45,
            cy: 0.55,
            size: 0.8,
            rot: 15.0,
            ..PanCropKey::default()
        };
        set_gpu_compositing_enabled(false);
        let cpu_pc = crate::engine::video::draw_source_ex(&img, w, h, &pc, true, true);
        set_gpu_compositing_enabled(true);
        set_force_small_for_tests(true);
        let gpu_pc = try_draw_source_ex(&img, w, h, &pc, true, true).expect("gpu pancrop");
        assert!(
            max_diff(&cpu_pc, &gpu_pc) < 3e-3,
            "paridade Pan/Crop: diff={}",
            max_diff(&cpu_pc, &gpu_pc)
        );

        // 3. Movimento 3D
        let mk = MotionKey {
            x: 0.08,
            y: -0.05,
            z: 0.1,
            rot_x: 18.0,
            rot_y: -22.0,
            rot: 10.0,
            ..MotionKey::default()
        };
        set_gpu_compositing_enabled(false);
        let cpu_3d = crate::engine::motion3d::apply_motion_3d(&a, &mk);
        set_gpu_compositing_enabled(true);
        set_force_small_for_tests(true);
        let gpu_3d = crate::engine::motion3d::apply_motion_3d(&a, &mk);
        assert!(
            max_diff(&cpu_3d, &gpu_3d) < 3e-3,
            "paridade 3D: diff={}",
            max_diff(&cpu_3d, &gpu_3d)
        );

        // 4. Corner Pin 4 pontos
        let quad = crate::engine::planar_track::PlanarQuad {
            corners: [[0.1, 0.12], [0.88, 0.18], [0.92, 0.85], [0.15, 0.9]],
        };
        set_gpu_compositing_enabled(false);
        let cpu_cp = crate::engine::planar_track::warp_frame_to_quad(&a, quad, w, h);
        set_gpu_compositing_enabled(true);
        set_force_small_for_tests(true);
        let gpu_cp = crate::engine::planar_track::warp_frame_to_quad(&a, quad, w, h);
        assert!(
            max_diff(&cpu_cp, &gpu_cp) < 3e-3,
            "paridade Corner Pin: diff={}",
            max_diff(&cpu_cp, &gpu_cp)
        );

        // 5. Cor + ColorGradeCurves (Utilitários + Rodas RL + Curvas + LUT integrada)
        let cg = ColorGradeCurves {
            exposure: 0.35,
            contrast: 0.15,
            rl_shadows: [0.1, -0.05, 0.08, 0.02],
            master: vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]],
            lut_path: Some("builtin:teal_orange".into()),
            ..ColorGradeCurves::default()
        };
        let mut fx_cc = crate::model::FxInstance::new(crate::model::FxKind::ColorCorrector);
        fx_cc.color_grade = Some(Box::new(cg));
        set_gpu_compositing_enabled(false);
        let mut cpu_cc = a.clone();
        crate::engine::vfx::apply(
            &fx_cc,
            &mut cpu_cc,
            crate::model::Ticks::ZERO,
            crate::model::FrameRate::FPS_30,
        );
        set_gpu_compositing_enabled(true);
        set_force_small_for_tests(true);
        let mut gpu_cc = a.clone();
        crate::engine::vfx::apply(
            &fx_cc,
            &mut gpu_cc,
            crate::model::Ticks::ZERO,
            crate::model::FrameRate::FPS_30,
        );
        assert!(
            max_diff(&cpu_cc, &gpu_cc) < 6e-3,
            "paridade ColorCorrector+Curves: diff={}",
            max_diff(&cpu_cc, &gpu_cc)
        );

        // 6. FX espacial: GaussianBlur + Vignette + ChromaKeyer
        for kind in [
            crate::model::FxKind::GaussianBlur,
            crate::model::FxKind::Vignette,
            crate::model::FxKind::ChromaKeyer,
            crate::model::FxKind::Sharpen,
            crate::model::FxKind::Glow,
        ] {
            let fx = crate::model::FxInstance::new(kind);
            set_gpu_compositing_enabled(false);
            let mut cpu_fx = a.clone();
            crate::engine::vfx::apply(
                &fx,
                &mut cpu_fx,
                crate::model::Ticks::ZERO,
                crate::model::FrameRate::FPS_30,
            );
            set_gpu_compositing_enabled(true);
            set_force_small_for_tests(true);
            let mut gpu_fx = a.clone();
            crate::engine::vfx::apply(
                &fx,
                &mut gpu_fx,
                crate::model::Ticks::ZERO,
                crate::model::FrameRate::FPS_30,
            );
            let d = max_diff(&cpu_fx, &gpu_fx);
            assert!(d < 5e-3, "paridade FX {kind:?}: diff={d}");
        }

        // 7. Transições (amostra representativa: Dissolve, ClockWipe, Blinds3D, PagePeel, ZoomBlur)
        for kind in [
            TransitionKind::Dissolve,
            TransitionKind::ClockWipe,
            TransitionKind::Blinds3D,
            TransitionKind::PagePeel,
            TransitionKind::ZoomBlur,
            TransitionKind::StarWipe,
        ] {
            set_gpu_compositing_enabled(false);
            let cpu_tr = crate::engine::transition::apply(kind, 0.08, &a, &b, 0.42);
            set_gpu_compositing_enabled(true);
            set_force_small_for_tests(true);
            let gpu_tr = crate::engine::transition::apply(kind, 0.08, &a, &b, 0.42);
            let d = max_diff(&cpu_tr, &gpu_tr);
            assert!(d < 5e-3, "paridade Transition {kind:?}: diff={d}");
        }

        set_force_small_for_tests(prev_sm);
        set_gpu_compositing_enabled(prev_en);
    }
}
