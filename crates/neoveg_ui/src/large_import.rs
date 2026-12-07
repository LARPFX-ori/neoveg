//! Oferta ao importar um vídeo grande: criar uma cópia comprimida ao lado do
//! original (MP4 por qualidade constante) e/ou um proxy para editar.
//!
//! Nada muda no projeto: a cópia entra na Mídia do Projeto como mais um item
//! e o original continua onde está. O limite de tamanho e o "não perguntar de
//! novo" ficam nas Preferências.

use crate::app::{App, LoadMsg};
use eframe::egui;
use neoveg_common::{tr, tr_args, util};
use neoveg_engine::model::{Id, MediaSource};
use std::path::PathBuf;

/// Qualidade da cópia comprimida (1–100), a mesma do modelo "gravação de tela".
const COMPRESS_QUALITY: u8 = 60;

/// Um vídeo grande recém-importado, aguardando a escolha do usuário.
pub struct LargeImportOffer {
    pub media_id: Id,
    pub path: PathBuf,
    pub bytes: u64,
    pub compress: bool,
    pub proxy: bool,
    pub dont_ask: bool,
}

/// Arquivo grande o bastante para a oferta (`limit_mb` em MB; 0 desliga).
pub(crate) fn is_large(bytes: u64, limit_mb: u32) -> bool {
    limit_mb > 0 && bytes >= u64::from(limit_mb).saturating_mul(1024 * 1024)
}

impl App {
    /// Depois de importar: se for um vídeo grande, pergunta o que fazer.
    pub(crate) fn maybe_offer_large_import(&mut self, media_id: Id) {
        if !self.prefs.large_import_offer {
            return;
        }
        let Some(m) = self.project.media(media_id) else {
            return;
        };
        let MediaSource::File { path } = &m.source else {
            return;
        };
        if !m.has_video {
            return;
        }
        let path = PathBuf::from(path);
        let Ok(bytes) = std::fs::metadata(&path).map(|md| md.len()) else {
            return;
        };
        if !is_large(bytes, self.prefs.large_import_mb) {
            return;
        }
        if self
            .dlg
            .large_import_offers
            .iter()
            .any(|o| o.media_id == media_id)
        {
            return;
        }
        self.dlg.large_import_offers.push(LargeImportOffer {
            media_id,
            path,
            bytes,
            // MP4 comprimido sai pelo Media Foundation (Windows)
            compress: cfg!(windows),
            proxy: true,
            dont_ask: false,
        });
    }

    pub(crate) fn large_import_window(&mut self, ctx: &egui::Context) {
        let lang = self.lang();
        let Some(offer) = self.dlg.large_import_offers.first_mut() else {
            return;
        };
        let name = offer
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| offer.path.display().to_string());
        let size = neoveg_engine::media::format_bytes_human(offer.bytes);
        let mut open = true;
        let (mut go, mut skip) = (false, false);
        crate::dialog_window::DialogWindow::new(tr(lang, "Arquivo de mídia grande"))
            .id(egui::Id::new("large_import_offer_win"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.label(tr_args(
                    lang,
                    "{name} tem {size}. Arquivos grandes deixam a edição pesada. O que deseja fazer?",
                    &[("name", &name), ("size", &size)],
                ));
                ui.separator();
                ui.add_enabled_ui(cfg!(windows), |ui| {
                    ui.checkbox(
                        &mut offer.compress,
                        tr(lang, "Criar uma cópia comprimida ao lado do original (MP4)"),
                    )
                    .on_hover_text(tr(
                        lang,
                        "Qualidade constante: o tamanho acompanha o conteúdo. O original não é alterado e a cópia entra na Mídia do Projeto.",
                    ))
                    .on_disabled_hover_text(tr(
                        lang,
                        "A cópia em MP4 usa o Media Foundation do Windows.",
                    ));
                });
                ui.checkbox(&mut offer.proxy, tr(lang, "Criar um proxy para editar"))
                    .on_hover_text(tr(
                        lang,
                        "Arquivo leve usado na prévia em Rascunho e Prévia; a renderização usa o original.",
                    ));
                ui.separator();
                ui.checkbox(&mut offer.dont_ask, tr(lang, "Não perguntar de novo"));
                ui.horizontal(|ui| {
                    let any = offer.compress || offer.proxy;
                    if ui.add_enabled(any, egui::Button::new(tr(lang, "Criar"))).clicked() {
                        go = true;
                    }
                    if ui.button(tr(lang, "Agora não")).clicked() {
                        skip = true;
                    }
                });
            });
        if !(go || skip || !open) {
            return;
        }
        let offer = self.dlg.large_import_offers.remove(0);
        if offer.dont_ask {
            self.prefs.large_import_offer = false;
            if let Err(e) = self.prefs.save() {
                let err = e.to_string();
                self.set_status(tr_args(
                    lang,
                    "Aviso ao salvar preferência: {err}",
                    &[("err", &err)],
                ));
            }
        }
        if !go {
            return;
        }
        if offer.proxy {
            self.build_proxy_for_media(offer.media_id);
        }
        if offer.compress {
            self.spawn_compress(offer.path);
        }
    }

    /// Comprime em segundo plano; o resultado volta como `LoadMsg::Compressed`.
    fn spawn_compress(&mut self, src: PathBuf) {
        let lang = self.lang();
        let tx = self.loader_tx.clone();
        let name = src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        self.loading += 1;
        self.set_status(tr_args(lang, "Comprimindo {name}...", &[("name", &name)]));
        let spawned = util::spawn("comprimir-midia", move || {
            let result = neoveg_engine::encoder::compress_beside(&src, COMPRESS_QUALITY)
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(LoadMsg::Compressed { src, result });
        });
        if let Err(e) = spawned {
            self.loading = self.loading.saturating_sub(1);
            self.set_status(e);
        }
    }

    pub(crate) fn on_compressed(&mut self, src: &std::path::Path, result: Result<PathBuf, String>) {
        let lang = self.lang();
        let src_s = src.display().to_string();
        match result {
            Ok(dst) => {
                let dst_s = dst.display().to_string();
                self.set_status(tr_args(
                    lang,
                    "Cópia comprimida criada: {dst}",
                    &[("dst", &dst_s)],
                ));
                // entra na Mídia do Projeto ao lado do original, sem ir para a timeline
                self.spawn_import(dst, None);
            }
            Err(e) => self.set_status(tr_args(
                lang,
                "Não foi possível comprimir {src}: {err}",
                &[("src", &src_s), ("err", &e)],
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_large;

    #[test]
    fn limite_do_arquivo_grande() {
        let mb = 1024 * 1024;
        assert!(is_large(1500 * mb, 1500));
        assert!(!is_large(1499 * mb, 1500));
        assert!(!is_large(u64::MAX, 0), "0 desliga a oferta");
        assert!(is_large(u64::MAX, u32::MAX));
    }
}
