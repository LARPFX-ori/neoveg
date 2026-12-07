//! Modelos de renderização do usuário (*Personalizar modelo* → Salvar /
//! Excluir), como os modelos personalizados do VEGAS Pro (manual 21, *Custom
//! rendering templates*). Os modelos de fábrica não mudam nem são excluídos.
//!
//! Ficam em `<pasta do Neoveg>/modelos_de_render.json`, um arquivo só para
//! todos os formatos.

use crate::render::{RateControl, RenderFormat, WavBits};
use neoveg_common::util;
use neoveg_engine::model::FrameRate;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Prefixo do `id` de um modelo do usuário na lista do Renderizar como.
pub const CUSTOM_PREFIX: &str = "custom:";
/// Modelos guardados no máximo (arquivo hostil não ocupa memória à toa).
const MAX_TEMPLATES: usize = 500;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomRenderTemplate {
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub format: RenderFormat,
    pub width: u32,
    pub height: u32,
    /// `None`: a taxa de quadros do projeto.
    #[serde(default)]
    pub fps: Option<FrameRate>,
    pub quality: u8,
    pub include_audio: bool,
    pub wav_bits: WavBits,
    pub video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    #[serde(default)]
    pub rate_control: RateControl,
    #[serde(default)]
    pub video_max_bitrate_kbps: u32,
    #[serde(default)]
    pub video_quality: u8,
}

impl CustomRenderTemplate {
    pub fn id(&self) -> String {
        format!("{CUSTOM_PREFIX}{}:{}", self.format.ext(), self.name)
    }
}

fn path() -> PathBuf {
    util::base_dir().join("modelos_de_render.json")
}

/// Modelos do usuário; arquivo ausente ou corrompido vira lista vazia (com
/// aviso no log se estiver corrompido).
pub fn load() -> Vec<CustomRenderTemplate> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    parse(&text)
}

fn parse(text: &str) -> Vec<CustomRenderTemplate> {
    match serde_json::from_str::<Vec<CustomRenderTemplate>>(text) {
        Ok(mut v) => {
            v.retain(|t| !t.name.trim().is_empty());
            v.truncate(MAX_TEMPLATES);
            v
        }
        Err(e) => {
            util::log_warn(&format!("modelos de renderização ignorados: {e}"));
            Vec::new()
        }
    }
}

pub fn save(list: &[CustomRenderTemplate]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    let p = path();
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

/// Guarda `t`, substituindo o modelo de mesmo nome e formato.
pub fn upsert(list: &mut Vec<CustomRenderTemplate>, t: CustomRenderTemplate) {
    if let Some(old) = list
        .iter_mut()
        .find(|o| o.format == t.format && o.name == t.name)
    {
        *old = t;
    } else if list.len() < MAX_TEMPLATES {
        list.push(t);
    }
}

/// O modelo dá o mesmo tamanho e taxa de quadros do projeto (o "=" e o filtro
/// *Match project settings* do VEGAS). Sem resolução ou taxa no modelo, vale a
/// do projeto.
pub fn matches_project(
    resolution: Option<(u32, u32)>,
    half_project: bool,
    fps: Option<FrameRate>,
    project: (u32, u32, FrameRate),
) -> bool {
    let (pw, ph, pfps) = project;
    let size_ok = !half_project && resolution.is_none_or(|r| r == (pw, ph));
    let fps_ok = fps.is_none_or(|f| f.as_f64() == pfps.as_f64());
    size_ok && fps_ok
}

impl crate::app::App {
    /// Salva os ajustes atuais do Renderizar como como modelo do usuário.
    pub(crate) fn save_render_template(&mut self) {
        let lang = self.lang();
        let Some(r) = self.dlg.render.as_mut() else {
            return;
        };
        let name = r.template_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let t = CustomRenderTemplate {
            name: name.clone(),
            notes: r.template_notes.trim().to_string(),
            format: r.format,
            width: r.width,
            height: r.height,
            fps: r.fps,
            quality: r.quality,
            include_audio: r.include_audio,
            wav_bits: r.wav_bits,
            video_bitrate_kbps: r.video_bitrate_kbps,
            audio_bitrate_kbps: r.audio_bitrate_kbps,
            rate_control: r.rate_control,
            video_max_bitrate_kbps: r.video_max_bitrate_kbps,
            video_quality: r.video_quality,
        };
        r.template_id = t.id();
        upsert(&mut self.dlg.render_custom, t);
        match save(&self.dlg.render_custom) {
            Ok(()) => self.set_status(neoveg_common::tr_args(
                lang,
                "Modelo salvo: {name}",
                &[("name", &name)],
            )),
            Err(e) => self.set_status(neoveg_common::tr_args(
                lang,
                "Erro ao salvar modelos: {err}",
                &[("err", &e)],
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(name: &str) -> CustomRenderTemplate {
        CustomRenderTemplate {
            name: name.into(),
            notes: "reuniões".into(),
            format: RenderFormat::Mp4H264,
            width: 1280,
            height: 720,
            fps: Some(FrameRate::FPS_30),
            quality: 90,
            include_audio: true,
            wav_bits: WavBits::Pcm16,
            video_bitrate_kbps: 4000,
            audio_bitrate_kbps: 128,
            rate_control: RateControl::Quality,
            video_max_bitrate_kbps: 0,
            video_quality: 55,
        }
    }

    #[test]
    fn modelos_do_usuario_salvam_substituem_e_ignoram_lixo() {
        let mut list = vec![t("Reunião 720p")];
        let mut novo = t("Reunião 720p");
        novo.video_quality = 70;
        upsert(&mut list, novo.clone());
        assert_eq!(list, vec![novo.clone()], "mesmo nome e formato substitui");
        upsert(&mut list, t("Outro"));
        assert_eq!(list.len(), 2);
        let back = parse(&serde_json::to_string(&list).expect("json"));
        assert_eq!(back, list, "ida e volta pelo JSON");
        assert_eq!(back[0].id(), "custom:mp4:Reunião 720p");
        assert!(parse("{lixo").is_empty());
        assert!(parse(r#"[{"name":"  "}]"#).is_empty());
    }

    #[test]
    fn igual_ao_projeto() {
        let proj = (1920, 1080, FrameRate::FPS_60);
        assert!(matches_project(None, false, None, proj));
        assert!(matches_project(
            Some((1920, 1080)),
            false,
            Some(FrameRate::FPS_60),
            proj
        ));
        assert!(!matches_project(Some((1280, 720)), false, None, proj));
        assert!(
            !matches_project(None, true, None, proj),
            "metade do projeto"
        );
        assert!(!matches_project(None, false, Some(FrameRate::FPS_30), proj));
    }
}
