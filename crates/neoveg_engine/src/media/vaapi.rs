//! Bridge FFI isolada para decodificação por hardware **VA-API** no Linux
//! (`AGENTS.md` §0.3 e §2.3: carregamento dinâmico via `libloading` de
//! `libva.so.2` e `libva-drm.so.2`, zero GStreamer/LGPL, zero dependência de
//! headers C em tempo de compilação).
//!
//! Especificação pública consultada: Intel *libva* (`va/va.h`, `va/va_drm.h`,
//! licença MIT). Toda função FFI é encapsulada em guardas RAII que liberam
//! contexto, superfícies, configuração, display VA e descritor DRM no `Drop`.

#![allow(unsafe_code)]

use crate::media::demux::{DemuxTrack, TrackKind};

/// Perfis VA-API (`VAProfile` em `va/va.h`) relevantes para decodificação VLD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaCodecProfile {
    H264High,
    H264Main,
    HevcMain,
    Vp9Profile0,
    Av1Profile0,
    JpegBaseline,
}

impl VaCodecProfile {
    /// Identificador numérico oficial de `VAProfile` em `va/va.h`.
    #[allow(dead_code)]
    pub const fn va_profile_id(self) -> i32 {
        match self {
            Self::H264Main => 6,
            Self::H264High => 7,
            Self::JpegBaseline => 14,
            Self::HevcMain => 17,
            Self::Vp9Profile0 => 19,
            Self::Av1Profile0 => 32,
        }
    }

    /// Mapeia o código de trilha do demuxer (`avc1`, `hvc1`, `vp09`, `av01`,
    /// `V_MPEG4/ISO/AVC`, `V_MPEGH/ISO/HEVC`, `V_VP9`, `V_AV1`, `jpeg`) para
    /// os perfis VA-API candidatos em ordem de preferência.
    pub fn candidates_for_codec(codec: &str) -> &'static [Self] {
        let cu = codec.trim();
        if cu.eq_ignore_ascii_case("avc1")
            || cu.eq_ignore_ascii_case("avc3")
            || cu.eq_ignore_ascii_case("V_MPEG4/ISO/AVC")
        {
            &[Self::H264High, Self::H264Main]
        } else if cu.eq_ignore_ascii_case("hvc1")
            || cu.eq_ignore_ascii_case("hev1")
            || cu.eq_ignore_ascii_case("V_MPEGH/ISO/HEVC")
        {
            &[Self::HevcMain]
        } else if cu.eq_ignore_ascii_case("vp09") || cu.eq_ignore_ascii_case("V_VP9") {
            &[Self::Vp9Profile0]
        } else if cu.eq_ignore_ascii_case("av01") || cu.eq_ignore_ascii_case("V_AV1") {
            &[Self::Av1Profile0]
        } else if cu.eq_ignore_ascii_case("jpeg")
            || cu.eq_ignore_ascii_case("mjpa")
            || cu.eq_ignore_ascii_case("V_MJPEG")
        {
            &[Self::JpegBaseline]
        } else {
            &[]
        }
    }
}

/// Seleciona a primeira trilha de vídeo compatível com VA-API no índice demuxado.
#[allow(dead_code)]
pub(crate) fn select_vaapi_video_track(
    tracks: &[DemuxTrack],
) -> Option<(usize, &'static [VaCodecProfile])> {
    for (idx, tr) in tracks.iter().enumerate() {
        if tr.kind != TrackKind::Video {
            continue;
        }
        let cands = VaCodecProfile::candidates_for_codec(&tr.codec);
        // shortcut: HEVC/VP9/AV1 exigem buffers de parâmetros ainda não montados (#224);
        // ficam com o fallback até a #11 implementá-los.
        if matches!(
            cands,
            [VaCodecProfile::JpegBaseline] | [VaCodecProfile::H264High, VaCodecProfile::H264Main]
        ) {
            return Some((idx, cands));
        }
    }
    None
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::{select_vaapi_video_track, VaCodecProfile};
    use crate::media::demux::{self, DemuxSample};
    use crate::media::fallback::{
        bgra_to_rgba, nv12_to_rgba, MAX_FALLBACK_DIM, MAX_FALLBACK_PACKET,
    };
    use crate::media::h264;
    use crate::media::system::{SystemLoaded, SystemVideoReader};
    use crate::model::{FrameRate, Ticks};
    use anyhow::{anyhow, bail, Context, Result};
    use image::RgbaImage;
    use libloading::Library;
    use std::ffi::{c_int, c_uint, c_void};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Seek, SeekFrom};
    use std::os::fd::AsRawFd;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::{Arc, Mutex, PoisonError};

    type VaDisplay = *mut c_void;
    type VaStatus = c_int;
    type VaConfigId = u32;
    type VaContextId = u32;
    type VaSurfaceId = u32;
    type VaBufferId = u32;
    type VaImageId = u32;

    const VA_STATUS_SUCCESS: VaStatus = 0;
    const VA_ENTRYPOINT_VLD: c_int = 1;
    const VA_RT_FORMAT_YUV420: c_uint = 0x0000_0001;
    const VA_PROGRESSIVE: c_int = 0x0000_0001;
    const VA_PICTURE_PARAMETER_BUFFER_TYPE: c_int = 0;
    const VA_IQ_MATRIX_BUFFER_TYPE: c_int = 1;
    const VA_SLICE_PARAMETER_BUFFER_TYPE: c_int = 4;
    const VA_SLICE_DATA_BUFFER_TYPE: c_int = 5;
    const VA_INVALID_SURFACE: VaSurfaceId = 0xffff_ffff;
    const VA_PICTURE_H264_INVALID: u32 = 0x01;
    const VA_PICTURE_H264_SHORT_TERM_REFERENCE: u32 = 0x08;
    const VA_PICTURE_H264_LONG_TERM_REFERENCE: u32 = 0x10;
    const VA_FOURCC_NV12: u32 = u32::from_le_bytes(*b"NV12");
    const VA_FOURCC_BGRA: u32 = u32::from_le_bytes(*b"BGRA");
    const VA_FOURCC_RGBA: u32 = u32::from_le_bytes(*b"RGBA");

    /// `VAPictureH264` (`va/va.h`).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct VaPictureH264 {
        picture_id: VaSurfaceId,
        frame_idx: u32,
        flags: u32,
        top_field_order_cnt: i32,
        bottom_field_order_cnt: i32,
        va_reserved: [u32; 4],
    }

    impl VaPictureH264 {
        const INVALID: Self = Self {
            picture_id: VA_INVALID_SURFACE,
            frame_idx: 0,
            flags: VA_PICTURE_H264_INVALID,
            top_field_order_cnt: 0,
            bottom_field_order_cnt: 0,
            va_reserved: [0; 4],
        };

        fn reference(surface: VaSurfaceId, r: &h264::RefPic) -> Self {
            Self {
                picture_id: surface,
                frame_idx: r.long_term.unwrap_or(r.frame_num),
                flags: if r.long_term.is_some() {
                    VA_PICTURE_H264_LONG_TERM_REFERENCE
                } else {
                    VA_PICTURE_H264_SHORT_TERM_REFERENCE
                },
                top_field_order_cnt: r.top_poc,
                bottom_field_order_cnt: r.bottom_poc,
                va_reserved: [0; 4],
            }
        }
    }

    /// `VAPictureParameterBufferH264` (`va/va.h`); os campos de bits vão em `seq_fields`/`pic_fields`.
    #[repr(C)]
    struct VaPicParamH264 {
        curr_pic: VaPictureH264,
        reference_frames: [VaPictureH264; 16],
        picture_width_in_mbs_minus1: u16,
        picture_height_in_mbs_minus1: u16,
        bit_depth_luma_minus8: u8,
        bit_depth_chroma_minus8: u8,
        num_ref_frames: u8,
        seq_fields: u32,
        num_slice_groups_minus1: u8,
        slice_group_map_type: u8,
        slice_group_change_rate_minus1: u16,
        pic_init_qp_minus26: i8,
        pic_init_qs_minus26: i8,
        chroma_qp_index_offset: i8,
        second_chroma_qp_index_offset: i8,
        pic_fields: u32,
        frame_num: u16,
        va_reserved: [u32; 8],
    }

    /// `VAIQMatrixBufferH264` (`va/va.h`).
    #[repr(C)]
    struct VaIqMatrixH264 {
        scaling_list_4x4: [[u8; 16]; 6],
        scaling_list_8x8: [[u8; 64]; 2],
        va_reserved: [u32; 4],
    }

    /// `VASliceParameterBufferH264` (`va/va.h`).
    #[repr(C)]
    struct VaSliceParamH264 {
        slice_data_size: u32,
        slice_data_offset: u32,
        slice_data_flag: u32,
        slice_data_bit_offset: u16,
        first_mb_in_slice: u16,
        slice_type: u8,
        direct_spatial_mv_pred_flag: u8,
        num_ref_idx_l0_active_minus1: u8,
        num_ref_idx_l1_active_minus1: u8,
        cabac_init_idc: u8,
        slice_qp_delta: i8,
        disable_deblocking_filter_idc: u8,
        slice_alpha_c0_offset_div2: i8,
        slice_beta_offset_div2: i8,
        ref_pic_list0: [VaPictureH264; 32],
        ref_pic_list1: [VaPictureH264; 32],
        luma_log2_weight_denom: u8,
        chroma_log2_weight_denom: u8,
        luma_weight_l0_flag: u8,
        luma_weight_l0: [i16; 32],
        luma_offset_l0: [i16; 32],
        chroma_weight_l0_flag: u8,
        chroma_weight_l0: [[i16; 2]; 32],
        chroma_offset_l0: [[i16; 2]; 32],
        luma_weight_l1_flag: u8,
        luma_weight_l1: [i16; 32],
        luma_offset_l1: [i16; 32],
        chroma_weight_l1_flag: u8,
        chroma_weight_l1: [[i16; 2]; 32],
        chroma_offset_l1: [[i16; 2]; 32],
        va_reserved: [u32; 4],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct VaConfigAttrib {
        attrib_type: c_int,
        value: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct VaImageFormat {
        fourcc: u32,
        byte_order: u32,
        bits_per_pixel: u32,
        depth: u32,
        red_mask: u32,
        green_mask: u32,
        blue_mask: u32,
        alpha_mask: u32,
        va_reserved: [u32; 4],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct VaImage {
        image_id: VaImageId,
        format: VaImageFormat,
        buf: VaBufferId,
        width: u16,
        height: u16,
        data_size: u32,
        num_planes: u32,
        pitches: [u32; 3],
        offsets: [u32; 3],
        num_palette_entries: c_int,
        entry_bytes: c_int,
        component_order: [i8; 4],
        va_reserved: [u32; 4],
    }

    type FnGetDisplayDrm = unsafe extern "C" fn(fd: c_int) -> VaDisplay;
    type FnInitialize =
        unsafe extern "C" fn(dpy: VaDisplay, major: *mut c_int, minor: *mut c_int) -> VaStatus;
    type FnTerminate = unsafe extern "C" fn(dpy: VaDisplay) -> VaStatus;
    type FnMaxNumProfiles = unsafe extern "C" fn(dpy: VaDisplay) -> c_int;
    type FnQueryConfigProfiles = unsafe extern "C" fn(
        dpy: VaDisplay,
        profile_list: *mut c_int,
        num_profiles: *mut c_int,
    ) -> VaStatus;
    type FnCreateConfig = unsafe extern "C" fn(
        dpy: VaDisplay,
        profile: c_int,
        entrypoint: c_int,
        attrib_list: *mut VaConfigAttrib,
        num_attribs: c_int,
        config_id: *mut VaConfigId,
    ) -> VaStatus;
    type FnDestroyConfig = unsafe extern "C" fn(dpy: VaDisplay, config_id: VaConfigId) -> VaStatus;
    type FnCreateSurfaces = unsafe extern "C" fn(
        dpy: VaDisplay,
        format: c_uint,
        width: c_uint,
        height: c_uint,
        surfaces: *mut VaSurfaceId,
        num_surfaces: c_uint,
        attrib_list: *mut c_void,
        num_attribs: c_uint,
    ) -> VaStatus;
    type FnDestroySurfaces = unsafe extern "C" fn(
        dpy: VaDisplay,
        surfaces: *mut VaSurfaceId,
        num_surfaces: c_int,
    ) -> VaStatus;
    type FnCreateContext = unsafe extern "C" fn(
        dpy: VaDisplay,
        config_id: VaConfigId,
        picture_width: c_int,
        picture_height: c_int,
        flag: c_int,
        render_targets: *mut VaSurfaceId,
        num_render_targets: c_int,
        context: *mut VaContextId,
    ) -> VaStatus;
    type FnDestroyContext = unsafe extern "C" fn(dpy: VaDisplay, context: VaContextId) -> VaStatus;
    type FnCreateBuffer = unsafe extern "C" fn(
        dpy: VaDisplay,
        context: VaContextId,
        buf_type: c_int,
        size: c_uint,
        num_elements: c_uint,
        data: *mut c_void,
        buf_id: *mut VaBufferId,
    ) -> VaStatus;
    type FnDestroyBuffer = unsafe extern "C" fn(dpy: VaDisplay, buf_id: VaBufferId) -> VaStatus;
    type FnBeginPicture = unsafe extern "C" fn(
        dpy: VaDisplay,
        context: VaContextId,
        render_target: VaSurfaceId,
    ) -> VaStatus;
    type FnRenderPicture = unsafe extern "C" fn(
        dpy: VaDisplay,
        context: VaContextId,
        buffers: *mut VaBufferId,
        num_buffers: c_int,
    ) -> VaStatus;
    type FnEndPicture = unsafe extern "C" fn(dpy: VaDisplay, context: VaContextId) -> VaStatus;
    type FnSyncSurface =
        unsafe extern "C" fn(dpy: VaDisplay, render_target: VaSurfaceId) -> VaStatus;
    type FnDeriveImage =
        unsafe extern "C" fn(dpy: VaDisplay, surface: VaSurfaceId, image: *mut VaImage) -> VaStatus;
    type FnDestroyImage = unsafe extern "C" fn(dpy: VaDisplay, image: VaImageId) -> VaStatus;
    type FnMapBuffer = unsafe extern "C" fn(
        dpy: VaDisplay,
        buf_id: VaBufferId,
        pbuf: *mut *mut c_void,
    ) -> VaStatus;
    type FnUnmapBuffer = unsafe extern "C" fn(dpy: VaDisplay, buf_id: VaBufferId) -> VaStatus;

    struct VaApi {
        _libva: Library,
        _libva_drm: Library,
        get_display_drm: FnGetDisplayDrm,
        initialize: FnInitialize,
        terminate: FnTerminate,
        max_num_profiles: FnMaxNumProfiles,
        query_config_profiles: FnQueryConfigProfiles,
        create_config: FnCreateConfig,
        destroy_config: FnDestroyConfig,
        create_surfaces: FnCreateSurfaces,
        destroy_surfaces: FnDestroySurfaces,
        create_context: FnCreateContext,
        destroy_context: FnDestroyContext,
        create_buffer: FnCreateBuffer,
        destroy_buffer: FnDestroyBuffer,
        begin_picture: FnBeginPicture,
        render_picture: FnRenderPicture,
        end_picture: FnEndPicture,
        sync_surface: FnSyncSurface,
        derive_image: FnDeriveImage,
        destroy_image: FnDestroyImage,
        map_buffer: FnMapBuffer,
        unmap_buffer: FnUnmapBuffer,
    }

    impl VaApi {
        fn load() -> Result<Self> {
            // SAFETY: carregamento dinâmico sob demanda das bibliotecas do SO
            // `libva.so.2` e `libva-drm.so.2` (licença MIT, sem linkagem estática).
            let libva = unsafe { Library::new("libva.so.2") }
                .map_err(|e| anyhow!("libva.so.2 indisponível: {e}"))?;
            // SAFETY: idem para `libva-drm.so.2`.
            let libva_drm = unsafe { Library::new("libva-drm.so.2") }
                .map_err(|e| anyhow!("libva-drm.so.2 indisponível: {e}"))?;

            macro_rules! sym {
                ($lib:expr, $name:literal, $ty:ty) => {{
                    // SAFETY: assinatura oficial em `va/va.h` / `va/va_drm.h`;
                    // a `Library` permanece viva dentro de `VaApi` durante toda a vida do ponteiro.
                    let s: libloading::Symbol<'_, $ty> = unsafe { $lib.get($name) }
                        .map_err(|e| anyhow!("símbolo VA-API ausente: {e}"))?;
                    *s
                }};
            }

            let get_display_drm = sym!(libva_drm, b"vaGetDisplayDRM\0", FnGetDisplayDrm);
            let initialize = sym!(libva, b"vaInitialize\0", FnInitialize);
            let terminate = sym!(libva, b"vaTerminate\0", FnTerminate);
            let max_num_profiles = sym!(libva, b"vaMaxNumProfiles\0", FnMaxNumProfiles);
            let query_config_profiles =
                sym!(libva, b"vaQueryConfigProfiles\0", FnQueryConfigProfiles);
            let create_config = sym!(libva, b"vaCreateConfig\0", FnCreateConfig);
            let destroy_config = sym!(libva, b"vaDestroyConfig\0", FnDestroyConfig);
            let create_surfaces = sym!(libva, b"vaCreateSurfaces\0", FnCreateSurfaces);
            let destroy_surfaces = sym!(libva, b"vaDestroySurfaces\0", FnDestroySurfaces);
            let create_context = sym!(libva, b"vaCreateContext\0", FnCreateContext);
            let destroy_context = sym!(libva, b"vaDestroyContext\0", FnDestroyContext);
            let create_buffer = sym!(libva, b"vaCreateBuffer\0", FnCreateBuffer);
            let destroy_buffer = sym!(libva, b"vaDestroyBuffer\0", FnDestroyBuffer);
            let begin_picture = sym!(libva, b"vaBeginPicture\0", FnBeginPicture);
            let render_picture = sym!(libva, b"vaRenderPicture\0", FnRenderPicture);
            let end_picture = sym!(libva, b"vaEndPicture\0", FnEndPicture);
            let sync_surface = sym!(libva, b"vaSyncSurface\0", FnSyncSurface);
            let derive_image = sym!(libva, b"vaDeriveImage\0", FnDeriveImage);
            let destroy_image = sym!(libva, b"vaDestroyImage\0", FnDestroyImage);
            let map_buffer = sym!(libva, b"vaMapBuffer\0", FnMapBuffer);
            let unmap_buffer = sym!(libva, b"vaUnmapBuffer\0", FnUnmapBuffer);

            Ok(Self {
                _libva: libva,
                _libva_drm: libva_drm,
                get_display_drm,
                initialize,
                terminate,
                max_num_profiles,
                query_config_profiles,
                create_config,
                destroy_config,
                create_surfaces,
                destroy_surfaces,
                create_context,
                destroy_context,
                create_buffer,
                destroy_buffer,
                begin_picture,
                render_picture,
                end_picture,
                sync_surface,
                derive_image,
                destroy_image,
                map_buffer,
                unmap_buffer,
            })
        }
    }

    struct VaSession {
        api: VaApi,
        _drm_file: File,
        dpy: VaDisplay,
        config_id: VaConfigId,
        surfaces: Vec<VaSurfaceId>,
        context_id: VaContextId,
        profile: VaCodecProfile,
        width: u32,
        height: u32,
    }

    // SAFETY: `VaSession` só é acessada sob `Mutex` exclusivo dentro de `VaapiVideoReader`,
    // garantindo acesso serializado aos handles VA-API/DRM.
    unsafe impl Send for VaSession {}

    impl Drop for VaSession {
        fn drop(&mut self) {
            // SAFETY: handles criados por `vaInitialize`/`vaCreate*` nesta sessão,
            // destruídos na ordem inversa antes de fechar o descritor DRM.
            unsafe {
                if self.context_id != 0 {
                    let _ = (self.api.destroy_context)(self.dpy, self.context_id);
                }
                if !self.surfaces.is_empty() {
                    let n = self.surfaces.len() as c_int;
                    let _ = (self.api.destroy_surfaces)(self.dpy, self.surfaces.as_mut_ptr(), n);
                }
                if self.config_id != 0 {
                    let _ = (self.api.destroy_config)(self.dpy, self.config_id);
                }
                if !self.dpy.is_null() {
                    let _ = (self.api.terminate)(self.dpy);
                }
            }
        }
    }

    impl VaSession {
        /// Abre o driver com `num_surfaces` superfícies de `width`x`height` (tamanho codificado).
        fn open(
            width: u32,
            height: u32,
            candidates: &[VaCodecProfile],
            num_surfaces: usize,
        ) -> Result<Self> {
            if width == 0 || height == 0 || width > MAX_FALLBACK_DIM || height > MAX_FALLBACK_DIM {
                bail!("dimensões VA-API inválidas: {width}x{height}");
            }
            if !(1..=h264::MAX_REF_FRAMES + 2).contains(&num_surfaces) {
                bail!("número de superfícies VA-API inválido: {num_surfaces}");
            }
            let Some(&first_profile) = candidates.first() else {
                bail!("nenhum perfil VA-API candidato");
            };
            let api = VaApi::load()?;
            let mut drm_file: Option<File> = None;
            let mut dpy: VaDisplay = ptr::null_mut();
            for idx in 128..136 {
                let node = format!("/dev/dri/renderD{idx}");
                if let Ok(f) = OpenOptions::new().read(true).write(true).open(&node) {
                    // SAFETY: `f.as_raw_fd()` é um descritor DRM aberto e vivo.
                    let cand_dpy = unsafe { (api.get_display_drm)(f.as_raw_fd()) };
                    if !cand_dpy.is_null() {
                        let mut maj: c_int = 0;
                        let mut min: c_int = 0;
                        // SAFETY: `cand_dpy` não é nulo; ponteiros `maj`/`min` são válidos.
                        let st = unsafe { (api.initialize)(cand_dpy, &mut maj, &mut min) };
                        if st == VA_STATUS_SUCCESS {
                            drm_file = Some(f);
                            dpy = cand_dpy;
                            break;
                        }
                        // SAFETY: limpa display parcial que falhou em `vaInitialize`.
                        unsafe {
                            let _ = (api.terminate)(cand_dpy);
                        }
                    }
                }
            }
            let Some(drm_file) = drm_file else {
                bail!("nenhum nó DRM renderD* com driver VA-API ativo foi encontrado");
            };

            let mut session = Self {
                api,
                _drm_file: drm_file,
                dpy,
                config_id: 0,
                surfaces: Vec::new(),
                context_id: 0,
                profile: first_profile,
                width,
                height,
            };

            // SAFETY: `session.dpy` foi inicializado com sucesso por `vaInitialize`.
            let max_prof = unsafe { (session.api.max_num_profiles)(session.dpy) };
            let cap = usize::try_from(max_prof).unwrap_or(0).clamp(1, 256);
            let mut supported = vec![0 as c_int; cap];
            let mut count: c_int = 0;
            // SAFETY: `supported` tem capacidade `cap` compatível com `vaMaxNumProfiles`.
            let st = unsafe {
                (session.api.query_config_profiles)(session.dpy, supported.as_mut_ptr(), &mut count)
            };
            if st != VA_STATUS_SUCCESS {
                bail!("vaQueryConfigProfiles falhou ({st})");
            }
            let n = usize::try_from(count).unwrap_or(0).min(supported.len());
            let chosen = candidates
                .iter()
                .copied()
                .find(|p| supported[..n].contains(&p.va_profile_id()))
                .ok_or_else(|| anyhow!("perfil VA-API não suportado pela GPU"))?;
            session.profile = chosen;

            let mut cfg_id: VaConfigId = 0;
            // SAFETY: `session.dpy` válido; `cfg_id` aponta para saída válida.
            let st = unsafe {
                (session.api.create_config)(
                    session.dpy,
                    chosen.va_profile_id(),
                    VA_ENTRYPOINT_VLD,
                    ptr::null_mut(),
                    0,
                    &mut cfg_id,
                )
            };
            if st != VA_STATUS_SUCCESS {
                bail!("vaCreateConfig falhou ({st})");
            }
            session.config_id = cfg_id;

            let mut surfs = vec![VA_INVALID_SURFACE; num_surfaces];
            // SAFETY: `surfs` tem `num_surfaces` posições para o driver preencher.
            let st = unsafe {
                (session.api.create_surfaces)(
                    session.dpy,
                    VA_RT_FORMAT_YUV420,
                    width,
                    height,
                    surfs.as_mut_ptr(),
                    num_surfaces as c_uint,
                    ptr::null_mut(),
                    0,
                )
            };
            if st != VA_STATUS_SUCCESS {
                bail!("vaCreateSurfaces falhou ({st})");
            }
            session.surfaces = surfs;

            let mut ctx_id: VaContextId = 0;
            let n = session.surfaces.len() as c_int;
            // SAFETY: cria contexto de decodificação ligado às superfícies alocadas.
            let st = unsafe {
                (session.api.create_context)(
                    session.dpy,
                    session.config_id,
                    width as c_int,
                    height as c_int,
                    VA_PROGRESSIVE,
                    session.surfaces.as_mut_ptr(),
                    n,
                    &mut ctx_id,
                )
            };
            if st != VA_STATUS_SUCCESS {
                bail!("vaCreateContext falhou ({st})");
            }
            session.context_id = ctx_id;
            Ok(session)
        }

        fn decode_slice_buffer(&mut self, slice_bytes: &[u8]) -> Result<RgbaImage> {
            if slice_bytes.is_empty() || slice_bytes.len() > MAX_FALLBACK_PACKET {
                bail!("pacote VA-API com tamanho inválido");
            }
            let surface = *self
                .surfaces
                .first()
                .ok_or_else(|| anyhow!("sessão VA-API sem superfícies"))?;
            let mut buf_id: VaBufferId = 0;
            // SAFETY: `slice_bytes` permanece válido durante `vaCreateBuffer`, que copia os dados.
            let st = unsafe {
                (self.api.create_buffer)(
                    self.dpy,
                    self.context_id,
                    VA_SLICE_DATA_BUFFER_TYPE,
                    slice_bytes.len() as c_uint,
                    1,
                    slice_bytes.as_ptr() as *mut c_void,
                    &mut buf_id,
                )
            };
            if st != VA_STATUS_SUCCESS {
                bail!("vaCreateBuffer falhou ({st})");
            }

            // SAFETY: inicia quadro, envia buffer e encerra picture na superfície da sessão.
            let render_res = unsafe {
                let s1 = (self.api.begin_picture)(self.dpy, self.context_id, surface);
                let s2 = if s1 == VA_STATUS_SUCCESS {
                    (self.api.render_picture)(self.dpy, self.context_id, &mut buf_id, 1)
                } else {
                    s1
                };
                let s3 = if s2 == VA_STATUS_SUCCESS {
                    (self.api.end_picture)(self.dpy, self.context_id)
                } else {
                    s2
                };
                let _ = (self.api.destroy_buffer)(self.dpy, buf_id);
                s3
            };
            if render_res != VA_STATUS_SUCCESS {
                bail!("decodificação VA-API falhou (status {render_res})");
            }

            self.readback_surface(surface, self.width, self.height)
        }

        /// Cria um buffer VA com `size` bytes copiados de `data`.
        fn create_raw_buffer(
            &self,
            ty: c_int,
            data: *const c_void,
            size: usize,
        ) -> Result<VaBufferId> {
            let size =
                c_uint::try_from(size).map_err(|_| anyhow!("buffer VA-API grande demais"))?;
            let mut id: VaBufferId = 0;
            // SAFETY: `data` aponta para `size` bytes válidos durante a chamada; o driver os copia.
            let st = unsafe {
                (self.api.create_buffer)(
                    self.dpy,
                    self.context_id,
                    ty,
                    size,
                    1,
                    data as *mut c_void,
                    &mut id,
                )
            };
            if st != VA_STATUS_SUCCESS {
                bail!("vaCreateBuffer falhou ({st})");
            }
            Ok(id)
        }

        /// Envia um quadro H.264 planejado por `h264::Decoder` para a superfície `plan.slot`.
        fn decode_h264(&mut self, plan: &h264::PicturePlan<'_>) -> Result<()> {
            let surface_of = |slot: usize| {
                self.surfaces
                    .get(slot)
                    .copied()
                    .ok_or_else(|| anyhow!("superfície H.264 {slot} inexistente"))
            };
            let target = surface_of(plan.slot)?;
            let sps = &plan.sps;
            let pps = &plan.pps;
            let mut reference_frames = [VaPictureH264::INVALID; 16];
            for (dst, r) in reference_frames.iter_mut().zip(&plan.refs) {
                *dst = VaPictureH264::reference(surface_of(r.slot)?, r);
            }
            let bit = |b: bool, shift: u32| u32::from(b) << shift;
            let min_luma_bi_pred_8x8 = sps.profile_idc != 66 && sps.level_idc >= 31;
            let pp = VaPicParamH264 {
                curr_pic: VaPictureH264 {
                    picture_id: target,
                    frame_idx: plan.frame_num,
                    flags: 0,
                    top_field_order_cnt: plan.top_poc,
                    bottom_field_order_cnt: plan.bottom_poc,
                    va_reserved: [0; 4],
                },
                reference_frames,
                picture_width_in_mbs_minus1: u16::try_from(sps.pic_width_in_mbs.saturating_sub(1))?,
                picture_height_in_mbs_minus1: u16::try_from(
                    sps.frame_height_in_mbs.saturating_sub(1),
                )?,
                bit_depth_luma_minus8: 0,
                bit_depth_chroma_minus8: 0,
                num_ref_frames: u8::try_from(sps.max_num_ref_frames)?,
                seq_fields: (sps.chroma_format_idc & 3)
                    | bit(sps.gaps_in_frame_num_allowed, 3)
                    | bit(sps.frame_mbs_only, 4)
                    | bit(sps.mb_adaptive_frame_field, 5)
                    | bit(sps.direct_8x8_inference, 6)
                    | bit(min_luma_bi_pred_8x8, 7)
                    | ((sps.log2_max_frame_num_minus4 & 0xf) << 8)
                    | ((sps.pic_order_cnt_type & 3) << 12)
                    | ((sps.log2_max_poc_lsb_minus4 & 0xf) << 14),
                num_slice_groups_minus1: 0,
                slice_group_map_type: 0,
                slice_group_change_rate_minus1: 0,
                pic_init_qp_minus26: i8::try_from(pps.pic_init_qp_minus26)?,
                pic_init_qs_minus26: i8::try_from(pps.pic_init_qs_minus26)?,
                chroma_qp_index_offset: i8::try_from(pps.chroma_qp_index_offset)?,
                second_chroma_qp_index_offset: i8::try_from(pps.second_chroma_qp_index_offset)?,
                pic_fields: bit(pps.entropy_coding_mode, 0)
                    | bit(pps.weighted_pred, 1)
                    | ((pps.weighted_bipred_idc & 3) << 2)
                    | bit(pps.transform_8x8_mode, 4)
                    | bit(pps.constrained_intra_pred, 6)
                    | bit(pps.bottom_field_pic_order_in_frame_present, 7)
                    | bit(pps.deblocking_filter_control_present, 8)
                    | bit(pps.redundant_pic_cnt_present, 9)
                    | bit(plan.is_reference, 10),
                frame_num: u16::try_from(plan.frame_num)?,
                va_reserved: [0; 8],
            };
            // Só há matriz plana: SPS/PPS com matriz explícita são recusados em `h264`.
            let iq = VaIqMatrixH264 {
                scaling_list_4x4: [[16; 16]; 6],
                scaling_list_8x8: [[16; 64]; 2],
                va_reserved: [0; 4],
            };

            let mut bufs: Vec<VaBufferId> = Vec::with_capacity(2 + 2 * plan.slices.len());
            let built = (|| -> Result<()> {
                bufs.push(self.create_raw_buffer(
                    VA_PICTURE_PARAMETER_BUFFER_TYPE,
                    (&pp as *const VaPicParamH264).cast(),
                    std::mem::size_of_val(&pp),
                )?);
                bufs.push(self.create_raw_buffer(
                    VA_IQ_MATRIX_BUFFER_TYPE,
                    (&iq as *const VaIqMatrixH264).cast(),
                    std::mem::size_of_val(&iq),
                )?);
                for sl in &plan.slices {
                    let sp = self.slice_param(sl, &surface_of)?;
                    bufs.push(self.create_raw_buffer(
                        VA_SLICE_PARAMETER_BUFFER_TYPE,
                        (&*sp as *const VaSliceParamH264).cast(),
                        std::mem::size_of::<VaSliceParamH264>(),
                    )?);
                    bufs.push(self.create_raw_buffer(
                        VA_SLICE_DATA_BUFFER_TYPE,
                        sl.nal.as_ptr().cast(),
                        sl.nal.len(),
                    )?);
                }
                Ok(())
            })();
            let status = if built.is_ok() {
                let n = bufs.len() as c_int;
                // SAFETY: quadro na superfície `target` da sessão, com buffers criados neste contexto.
                unsafe {
                    let s1 = (self.api.begin_picture)(self.dpy, self.context_id, target);
                    let s2 = if s1 == VA_STATUS_SUCCESS {
                        (self.api.render_picture)(self.dpy, self.context_id, bufs.as_mut_ptr(), n)
                    } else {
                        s1
                    };
                    if s2 == VA_STATUS_SUCCESS {
                        (self.api.end_picture)(self.dpy, self.context_id)
                    } else {
                        s2
                    }
                }
            } else {
                VA_STATUS_SUCCESS
            };
            for b in &bufs {
                // SAFETY: buffers criados acima neste `dpy`, liberados uma única vez.
                unsafe {
                    let _ = (self.api.destroy_buffer)(self.dpy, *b);
                }
            }
            built?;
            if status != VA_STATUS_SUCCESS {
                bail!("decodificação H.264 VA-API falhou (status {status})");
            }
            Ok(())
        }

        fn slice_param(
            &self,
            sl: &h264::SlicePlan<'_>,
            surface_of: &dyn Fn(usize) -> Result<VaSurfaceId>,
        ) -> Result<Box<VaSliceParamH264>> {
            let h = &sl.header;
            let list = |l: &[Option<h264::RefPic>]| -> Result<[VaPictureH264; 32]> {
                let mut out = [VaPictureH264::INVALID; 32];
                for (dst, r) in out.iter_mut().zip(l) {
                    if let Some(r) = r {
                        *dst = VaPictureH264::reference(surface_of(r.slot)?, r);
                    }
                }
                Ok(out)
            };
            let mut sp = Box::new(VaSliceParamH264 {
                slice_data_size: u32::try_from(sl.nal.len())?,
                slice_data_offset: 0,
                slice_data_flag: 0,
                slice_data_bit_offset: u16::try_from(h.header_bits)?,
                first_mb_in_slice: u16::try_from(h.first_mb_in_slice)?,
                slice_type: h.slice_type,
                direct_spatial_mv_pred_flag: u8::from(h.direct_spatial_mv_pred),
                num_ref_idx_l0_active_minus1: u8::try_from(h.num_ref_idx_l0_active_minus1)?,
                num_ref_idx_l1_active_minus1: u8::try_from(h.num_ref_idx_l1_active_minus1)?,
                cabac_init_idc: u8::try_from(h.cabac_init_idc)?,
                slice_qp_delta: i8::try_from(h.slice_qp_delta)?,
                disable_deblocking_filter_idc: u8::try_from(h.disable_deblocking_filter_idc)?,
                slice_alpha_c0_offset_div2: i8::try_from(h.slice_alpha_c0_offset_div2)?,
                slice_beta_offset_div2: i8::try_from(h.slice_beta_offset_div2)?,
                ref_pic_list0: list(&sl.ref_list0)?,
                ref_pic_list1: list(&sl.ref_list1)?,
                luma_log2_weight_denom: u8::try_from(h.luma_log2_weight_denom)?,
                chroma_log2_weight_denom: u8::try_from(h.chroma_log2_weight_denom)?,
                luma_weight_l0_flag: 0,
                luma_weight_l0: [0; 32],
                luma_offset_l0: [0; 32],
                chroma_weight_l0_flag: 0,
                chroma_weight_l0: [[0; 2]; 32],
                chroma_offset_l0: [[0; 2]; 32],
                luma_weight_l1_flag: 0,
                luma_weight_l1: [0; 32],
                luma_offset_l1: [0; 32],
                chroma_weight_l1_flag: 0,
                chroma_weight_l1: [[0; 2]; 32],
                chroma_offset_l1: [[0; 2]; 32],
                va_reserved: [0; 4],
            });
            if let Some([w0, w1]) = &h.weights {
                // A tabela já traz os valores inferidos, então os quatro sinalizadores valem 1.
                sp.luma_weight_l0_flag = 1;
                sp.chroma_weight_l0_flag = 1;
                copy(&mut sp.luma_weight_l0, &w0.luma_weight);
                copy(&mut sp.luma_offset_l0, &w0.luma_offset);
                copy(&mut sp.chroma_weight_l0, &w0.chroma_weight);
                copy(&mut sp.chroma_offset_l0, &w0.chroma_offset);
                if h.slice_type == 1 {
                    sp.luma_weight_l1_flag = 1;
                    sp.chroma_weight_l1_flag = 1;
                    copy(&mut sp.luma_weight_l1, &w1.luma_weight);
                    copy(&mut sp.luma_offset_l1, &w1.luma_offset);
                    copy(&mut sp.chroma_weight_l1, &w1.chroma_weight);
                    copy(&mut sp.chroma_offset_l1, &w1.chroma_offset);
                }
            }
            Ok(sp)
        }

        fn readback_surface(
            &self,
            surface: VaSurfaceId,
            width: u32,
            height: u32,
        ) -> Result<RgbaImage> {
            // SAFETY: `surface` pertence a `self.dpy`; espera o driver terminar o quadro.
            let st = unsafe { (self.api.sync_surface)(self.dpy, surface) };
            if st != VA_STATUS_SUCCESS {
                bail!("vaSyncSurface falhou ({st})");
            }
            let mut img = VaImage::default();
            // SAFETY: `surface` pertence a `self.dpy`; `img` é preenchido pelo driver.
            let st = unsafe { (self.api.derive_image)(self.dpy, surface, &mut img) };
            if st != VA_STATUS_SUCCESS {
                bail!("vaDeriveImage falhou ({st})");
            }
            let mut raw_ptr: *mut c_void = ptr::null_mut();
            // SAFETY: mapeia o buffer de imagem recém-derivado.
            let map_st = unsafe { (self.api.map_buffer)(self.dpy, img.buf, &mut raw_ptr) };
            if map_st != VA_STATUS_SUCCESS || raw_ptr.is_null() {
                // SAFETY: libera `img` antes de retornar erro.
                unsafe {
                    let _ = (self.api.destroy_image)(self.dpy, img.image_id);
                }
                bail!("vaMapBuffer falhou ({map_st})");
            }

            let data_size = usize::try_from(img.data_size)
                .unwrap_or(0)
                .min(256 * 1024 * 1024);
            // SAFETY: `raw_ptr` está mapeado pelo driver VA-API por `data_size` bytes até `vaUnmapBuffer`.
            let bytes = unsafe { std::slice::from_raw_parts(raw_ptr as *const u8, data_size) };
            let res = match img.format.fourcc {
                VA_FOURCC_NV12 => {
                    let y_off = img.offsets[0] as usize;
                    let uv_off = img.offsets[1] as usize;
                    let y_pitch = img.pitches[0] as usize;
                    let uv_pitch = img.pitches[1] as usize;
                    if y_off <= bytes.len() && uv_off <= bytes.len() {
                        nv12_to_rgba(
                            width,
                            height,
                            &bytes[y_off..],
                            y_pitch,
                            &bytes[uv_off..],
                            uv_pitch,
                        )
                    } else {
                        Err(anyhow!("offsets NV12 VA-API fora do buffer"))
                    }
                }
                VA_FOURCC_BGRA => {
                    let off = img.offsets[0] as usize;
                    let pitch = img.pitches[0] as usize;
                    bytes
                        .get(off..)
                        .ok_or_else(|| anyhow!("offset BGRA VA-API inválido"))
                        .and_then(|s| bgra_to_rgba(width, height, s, pitch))
                }
                VA_FOURCC_RGBA => {
                    let off = img.offsets[0] as usize;
                    let pitch = img.pitches[0] as usize;
                    let row_b = (width as usize).saturating_mul(4);
                    let mut out = vec![0u8; row_b.saturating_mul(height as usize)];
                    if let Some(src_all) = bytes.get(off..) {
                        for y in 0..height as usize {
                            if let Some(src) = src_all.get(y * pitch..y * pitch + row_b) {
                                out[y * row_b..(y + 1) * row_b].copy_from_slice(src);
                            }
                        }
                    }
                    RgbaImage::from_raw(width, height, out)
                        .ok_or_else(|| anyhow!("falha ao converter RGBA VA-API"))
                }
                other => Err(anyhow!("formato VAImage não suportado (fourcc {other:#x})")),
            };

            // SAFETY: desmapeia e destrói a imagem VA antes de retornar.
            unsafe {
                let _ = (self.api.unmap_buffer)(self.dpy, img.buf);
                let _ = (self.api.destroy_image)(self.dpy, img.image_id);
            }
            res
        }
    }

    /// Copia o que couber de `src` no início de `dst` (listas VA têm 32 posições).
    fn copy<T: Copy>(dst: &mut [T], src: &[T]) {
        for (d, v) in dst.iter_mut().zip(src) {
            *d = *v;
        }
    }

    /// Estado da decodificação H.264: o quadro de cada superfície e até onde se decodificou.
    struct H264State {
        dec: h264::Decoder,
        nal_length_size: usize,
        /// Índice (em ordem de decodificação) da amostra guardada em cada superfície.
        slot_sample: Vec<Option<usize>>,
        last: Option<usize>,
    }

    struct VaState {
        session: VaSession,
        h264: Option<H264State>,
    }

    pub struct VaapiVideoReader {
        path: PathBuf,
        file: Mutex<File>,
        state: Mutex<VaState>,
        width: u32,
        height: u32,
        fps: FrameRate,
        /// Amostras em ordem de decodificação (a do arquivo).
        samples: Vec<DemuxSample>,
        /// Índices de `samples` em ordem de apresentação (PTS).
        by_pts: Vec<usize>,
    }

    impl VaapiVideoReader {
        fn read_sample(&self, sample: &DemuxSample) -> Result<Vec<u8>> {
            let sz = sample.size as usize;
            if sz == 0 || sz > MAX_FALLBACK_PACKET {
                bail!("pacote VA-API fora do limite ({sz} bytes)");
            }
            let mut pkt = vec![0u8; sz];
            let mut f = self.file.lock().unwrap_or_else(PoisonError::into_inner);
            f.seek(SeekFrom::Start(sample.offset))
                .with_context(|| format!("seek em {}", self.path.display()))?;
            f.read_exact(&mut pkt)?;
            Ok(pkt)
        }

        /// A amostra `i` começa com uma fatia IDR (NAL tipo 5)?
        fn is_idr(&self, i: usize, nal_length_size: usize) -> Result<bool> {
            let sample = self
                .samples
                .get(i)
                .ok_or_else(|| anyhow!("amostra H.264 {i} inexistente"))?;
            let pkt = self.read_sample(sample)?;
            Ok(h264::split_nals(&pkt, nal_length_size)?
                .iter()
                .any(|n| n.first().is_some_and(|b| b & 0x1f == 5)))
        }

        /// Decodifica do quadro-chave anterior (ou continua do último quadro) até `target`.
        fn decode_h264_to(
            &self,
            session: &mut VaSession,
            st: &mut H264State,
            target: usize,
        ) -> Result<RgbaImage> {
            let cached = |st: &H264State| st.slot_sample.iter().position(|s| *s == Some(target));
            if cached(st).is_none() {
                // Num GOP aberto, as imagens exibidas antes do quadro-chave usam o GOP
                // anterior: recomeça no último quadro-chave exibido até o alvo.
                let target_pts = self.samples.get(target).map_or(Ticks::ZERO, |s| s.pts);
                let key_before = |end: usize, max_pts: Ticks| {
                    self.samples
                        .get(..end)
                        .and_then(|s| s.iter().rposition(|s| s.is_keyframe && s.pts <= max_pts))
                };
                let mut key = key_before(target + 1, target_pts).unwrap_or(0);
                // Quadro-chave sem IDR (GOP aberto): as imagens líderes dele referenciam o
                // GOP anterior, então a decodificação começa um GOP antes.
                if key > 0 && !self.is_idr(key, st.nal_length_size)? {
                    key = key_before(key, Ticks::MAX).unwrap_or(0);
                }
                let start = match st.last {
                    Some(l) if l < target && l >= key => l + 1,
                    _ => {
                        st.dec.reset();
                        st.slot_sample.fill(None);
                        key
                    }
                };
                for i in start..=target {
                    let res = (|| -> Result<()> {
                        let sample = self
                            .samples
                            .get(i)
                            .ok_or_else(|| anyhow!("amostra H.264 {i} inexistente"))?;
                        let pkt = self.read_sample(sample)?;
                        let nals = h264::split_nals(&pkt, st.nal_length_size)?;
                        if let Some(plan) = st.dec.decode_access_unit(&nals)? {
                            session.decode_h264(&plan)?;
                            if let Some(s) = st.slot_sample.get_mut(plan.slot) {
                                *s = Some(i);
                            }
                        }
                        Ok(())
                    })();
                    if let Err(e) = res {
                        // Estado incerto: o próximo pedido recomeça do quadro-chave.
                        st.last = None;
                        st.slot_sample.fill(None);
                        return Err(e);
                    }
                    st.last = Some(i);
                }
            }
            let slot = cached(st).ok_or_else(|| anyhow!("amostra H.264 sem fatias"))?;
            let surface = *session
                .surfaces
                .get(slot)
                .ok_or_else(|| anyhow!("superfície H.264 inexistente"))?;
            session.readback_surface(surface, self.width, self.height)
        }
    }

    impl SystemVideoReader for VaapiVideoReader {
        fn width(&self) -> u32 {
            self.width
        }

        fn height(&self) -> u32 {
            self.height
        }

        fn fps(&self) -> FrameRate {
            self.fps
        }

        fn decode_at(&self, t: Ticks) -> Result<RgbaImage> {
            let pos = self
                .by_pts
                .partition_point(|&i| self.samples.get(i).is_some_and(|s| s.pts <= t))
                .saturating_sub(1);
            let Some(&target) = self.by_pts.get(pos) else {
                bail!("faixa VA-API sem amostras");
            };
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let VaState { session, h264 } = &mut *guard;
            if let Some(st) = h264 {
                return self.decode_h264_to(session, st, target);
            }
            let sample = self
                .samples
                .get(target)
                .ok_or_else(|| anyhow!("amostra VA-API inexistente"))?;
            let pkt = self.read_sample(sample)?;
            // JPEG baseline pode ser decodificado diretamente pela GPU VA-API
            // com fallback imediato para software se o driver recusar o pacote.
            match session.decode_slice_buffer(&pkt) {
                Ok(img) => Ok(img),
                Err(_) if session.profile == VaCodecProfile::JpegBaseline => {
                    let img = image::load_from_memory_with_format(&pkt, image::ImageFormat::Jpeg)
                        .map_err(|e| anyhow!("fallback JPEG após VA-API falhou: {e}"))?;
                    Ok(img.to_rgba8())
                }
                Err(e) => Err(e),
            }
        }
    }

    /// Abre a sessão H.264: perfil e tamanho das superfícies vêm do SPS do `avcC`.
    fn open_h264(extra: &[u8]) -> Result<(VaSession, H264State, u32, u32)> {
        let cfg = h264::parse_avcc(extra)?;
        let first = cfg.sps.first().ok_or_else(|| anyhow!("avcC sem SPS"))?;
        let sps = h264::parse_sps(&h264::unescape(first))?;
        let candidates: &[VaCodecProfile] = match sps.profile_idc {
            66 | 77 => &[VaCodecProfile::H264Main, VaCodecProfile::H264High],
            100 => &[VaCodecProfile::H264High],
            p => bail!("perfil H.264 {p} não suportado pelo VA-API"),
        };
        // Referências + o quadro atual + um quadro não referência ainda legível.
        let slots = sps.max_num_ref_frames as usize + 2;
        let (w, h) = (sps.pic_width_in_mbs * 16, sps.frame_height_in_mbs * 16);
        let session = VaSession::open(w, h, candidates, slots)?;
        let st = H264State {
            dec: h264::Decoder::new(&cfg, slots)?,
            nal_length_size: cfg.nal_length_size,
            slot_sample: vec![None; slots],
            last: None,
        };
        Ok((session, st, w, h))
    }

    pub fn open_media(path: &Path) -> Result<SystemLoaded> {
        let idx = demux::demux_file(path)?;
        let Some((ti, candidates)) = select_vaapi_video_track(&idx.tracks) else {
            bail!("contêiner sem trilha compatível com VA-API");
        };
        let tr = &idx.tracks[ti];
        // O demuxer entrega as amostras na ordem do arquivo, que é a de decodificação;
        // o Matroska não tem DTS (vem igual ao PTS), então não dá para ordenar por ele.
        let samples: Vec<DemuxSample> = idx.samples_for_track(ti).copied().collect();
        if samples.is_empty() {
            bail!("trilha de vídeo VA-API sem amostras");
        }
        let mut by_pts: Vec<usize> = (0..samples.len()).collect();
        by_pts.sort_by_key(|&i| samples[i].pts);
        let (session, h264, width, height) = if candidates == [VaCodecProfile::JpegBaseline] {
            (
                VaSession::open(tr.width, tr.height, candidates, 1)?,
                None,
                tr.width,
                tr.height,
            )
        } else {
            let (session, st, cw, ch) = open_h264(&tr.extra)?;
            // O contêiner dá o tamanho de exibição; o recorte fica no canto superior esquerdo.
            let w = if tr.width == 0 { cw } else { tr.width.min(cw) };
            let h = if tr.height == 0 {
                ch
            } else {
                tr.height.min(ch)
            };
            (session, Some(st), w, h)
        };
        let file = File::open(path).with_context(|| format!("abrindo {}", path.display()))?;
        let reader = VaapiVideoReader {
            path: path.to_path_buf(),
            file: Mutex::new(file),
            state: Mutex::new(VaState { session, h264 }),
            width,
            height,
            fps: tr.fps.unwrap_or(FrameRate::FPS_30),
            samples,
            by_pts,
        };
        // Valida a decodificação real do primeiro quadro antes de aceitar VA-API;
        // se o driver rejeitar o bitstream, recua imediatamente para o fallback Rust.
        reader
            .decode_at(Ticks::ZERO)
            .context("quadro inicial rejeitado pelo driver VA-API")?;
        // Áudio é aproveitado do decodificador fallback em Rust puro quando presente.
        // O aviso dele só vale se ele também leu o vídeo (aí o aviso é sobre o áudio).
        let (audio, audio_truncated, audio_warn) = crate::media::fallback::open_media(path)
            .map(|fb| {
                let warn = fb.warning.filter(|_| fb.video.is_some());
                (fb.audio, fb.audio_truncated, warn)
            })
            .unwrap_or((None, false, None));
        Ok(SystemLoaded {
            backend: "Linux VA-API",
            duration: idx.duration,
            video: Some(Arc::new(reader)),
            audio,
            audio_truncated,
            warning: audio_warn,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Layout igual ao de `va/va.h` 2.20 (tamanhos e offsets medidos com `gcc`).
        #[test]
        fn structs_h264_tem_o_layout_do_va_h() {
            use std::mem::{offset_of, size_of};
            assert_eq!(size_of::<VaPictureH264>(), 36);
            assert_eq!(size_of::<VaPicParamH264>(), 672);
            assert_eq!(size_of::<VaIqMatrixH264>(), 240);
            assert_eq!(size_of::<VaSliceParamH264>(), 3128);
            assert_eq!(offset_of!(VaPicParamH264, picture_width_in_mbs_minus1), 612);
            assert_eq!(offset_of!(VaPicParamH264, seq_fields), 620);
            assert_eq!(offset_of!(VaPicParamH264, pic_init_qp_minus26), 628);
            assert_eq!(offset_of!(VaPicParamH264, pic_fields), 632);
            assert_eq!(offset_of!(VaPicParamH264, frame_num), 636);
            assert_eq!(offset_of!(VaSliceParamH264, slice_data_bit_offset), 12);
            assert_eq!(offset_of!(VaSliceParamH264, slice_type), 16);
            assert_eq!(offset_of!(VaSliceParamH264, ref_pic_list0), 28);
            assert_eq!(offset_of!(VaSliceParamH264, luma_log2_weight_denom), 2332);
            assert_eq!(offset_of!(VaSliceParamH264, luma_weight_l0), 2336);
            assert_eq!(offset_of!(VaSliceParamH264, chroma_weight_l0_flag), 2464);
            assert_eq!(offset_of!(VaSliceParamH264, chroma_weight_l0), 2466);
            assert_eq!(offset_of!(VaSliceParamH264, luma_weight_l1_flag), 2722);
            assert_eq!(offset_of!(VaSliceParamH264, chroma_offset_l1), 2982);
            assert_eq!(offset_of!(VaSliceParamH264, va_reserved), 3112);
        }

        /// Decodifica H.264 pela GPU e compara com o `ffmpeg` (oráculo de teste) em
        /// quadros fora de ordem, para cobrir B-frames, continuação e recomeço.
        /// Sem `/dev/dri/renderD*`, `libva` ou `ffmpeg`, não há o que verificar.
        #[test]
        fn h264_pela_gpu_bate_com_o_ffmpeg() {
            use std::process::Command;
            let has_gpu = (128..136).any(|i| Path::new(&format!("/dev/dri/renderD{i}")).exists());
            let has_ffmpeg = Command::new("ffmpeg").arg("-version").output().is_ok();
            if !has_gpu || VaApi::load().is_err() || !has_ffmpeg {
                eprintln!("sem VA-API ou ffmpeg; teste pulado");
                return;
            }
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/fixtures");
            let names = [
                "demux_bframes.mov",
                "demux_sample.mkv",
                "mf_smoke.mp4",
                "h264_opengop.mkv",
            ];
            for name in names {
                let path = dir.join(name);
                if !path.exists() {
                    eprintln!("{name} ausente; rode tools/gen_media_fixtures.py");
                    continue;
                }
                let loaded = open_media(&path).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                let video = loaded.video.expect("vídeo");
                let (w, h) = (video.width(), video.height());
                // O PTS de cada quadro em ordem de exibição, como o contêiner o guarda.
                let idx = demux::demux_file(&path).expect("demux");
                let (ti, _) = select_vaapi_video_track(&idx.tracks).expect("trilha");
                let mut pts: Vec<Ticks> = idx.samples_for_track(ti).map(|s| s.pts).collect();
                pts.sort();
                let out = Command::new("ffmpeg")
                    .args(["-v", "error", "-i"])
                    .arg(&path)
                    .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
                    .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
                    .output()
                    .expect("ffmpeg");
                let frame_len = (w * h * 4) as usize;
                let frames: Vec<&[u8]> = out.stdout.chunks_exact(frame_len).collect();
                assert_eq!(frames.len(), pts.len(), "{name}: quadros do oráculo");
                for n in [
                    0usize, 1, 2, 3, 7, 5, 12, 11, 4, 20, 0, 9, 29, 49, 38, 18, 47,
                ] {
                    let (Some(want), Some(&t)) = (frames.get(n), pts.get(n)) else {
                        continue;
                    };
                    let got = video
                        .decode_at(t)
                        .unwrap_or_else(|e| panic!("{name} quadro {n}: {e:#}"));
                    let diff: u64 = got
                        .as_raw()
                        .iter()
                        .zip(want.iter())
                        .map(|(a, b)| u64::from(a.abs_diff(*b)))
                        .sum();
                    let mean = diff as f64 / frame_len as f64;
                    // ~0,5 é só o arredondamento da conversão YUV→RGB; um quadro errado passa de 3.
                    assert!(
                        mean < 2.0,
                        "{name} quadro {n}: diferença média {mean:.1} do ffmpeg"
                    );
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux_impl::open_media;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapeamento_perfis_vaapi_cobre_codecs_principais() {
        assert_eq!(
            VaCodecProfile::candidates_for_codec("avc1"),
            &[VaCodecProfile::H264High, VaCodecProfile::H264Main]
        );
        assert_eq!(
            VaCodecProfile::candidates_for_codec("V_MPEGH/ISO/HEVC"),
            &[VaCodecProfile::HevcMain]
        );
        assert_eq!(
            VaCodecProfile::candidates_for_codec("vp09"),
            &[VaCodecProfile::Vp9Profile0]
        );
        assert_eq!(
            VaCodecProfile::candidates_for_codec("V_AV1"),
            &[VaCodecProfile::Av1Profile0]
        );
        assert!(VaCodecProfile::candidates_for_codec("unknown").is_empty());
        assert_eq!(VaCodecProfile::H264High.va_profile_id(), 7);
        assert_eq!(VaCodecProfile::HevcMain.va_profile_id(), 17);
    }

    /// Issue #224: codecs cujos buffers de parâmetros não são montados (HEVC, VP9,
    /// AV1) não podem ser escolhidos; H.264 e JPEG sim.
    #[test]
    fn vaapi_so_seleciona_codecs_com_buffers_montados() {
        let track = |codec: &str| DemuxTrack {
            id: 1,
            kind: TrackKind::Video,
            codec: codec.into(),
            extra: Vec::new(),
            timescale: 25,
            duration: None,
            width: 160,
            height: 90,
            fps: None,
            sample_rate: 0,
            channels: 0,
            codec_delay: crate::model::Ticks::ZERO,
        };
        for codec in ["avc1", "V_MPEG4/ISO/AVC"] {
            assert_eq!(
                select_vaapi_video_track(&[track(codec)]),
                Some((0, &[VaCodecProfile::H264High, VaCodecProfile::H264Main][..])),
                "{codec}"
            );
        }
        for codec in ["hvc1", "vp09", "av01"] {
            assert!(
                select_vaapi_video_track(&[track(codec)]).is_none(),
                "{codec}"
            );
        }
        assert_eq!(
            select_vaapi_video_track(&[track("jpeg")]),
            Some((0, &[VaCodecProfile::JpegBaseline][..]))
        );
    }
}
