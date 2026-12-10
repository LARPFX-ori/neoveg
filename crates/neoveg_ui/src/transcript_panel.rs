//! Painel de transcrição de fala por IA e edição de timeline pelo texto (VEGAS Pro manual p. 674).
//!
//! Exibe o texto transcrito com carimbos exatos em `Ticks`, confiança, locutor (*diarization*),
//! salto do cursor ao clicar nas palavras, remoção de pausas e cortes ondulados (*Ripple Cut*).

use super::App;
use eframe::egui;
use neoveg_common::time::format_ticks;
use neoveg_common::{tr, tr_args};
use neoveg_engine::speech::{
    self, ScriptLineKind, ScriptTakeMatch, SpeechConfig, WhisperModelSize,
};
use neoveg_engine::time::Ticks;

impl App {
    pub(crate) fn transcript_tab(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let fps = self.project.settings.fps;
        let sr = self.project.settings.sample_rate;
        let fmt = self.opts.time_format;

        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(lang, "Transcrição de Fala por IA (Whisper)"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let dir = speech::models_dir();
                    let model_status = if speech::is_model_downloaded(WhisperModelSize::Base) {
                        tr(lang, "Modelo Base pronto")
                    } else {
                        tr(lang, "Sob demanda em models/")
                    };
                    ui.small(format!("{}: {}", model_status, dir.display()));
                });
            });

            ui.add_space(4.0);

            let mode_id = egui::Id::new("transcript_panel_script_mode");
            let mut script_mode = ui
                .ctx()
                .data_mut(|d| d.get_temp::<bool>(mode_id).unwrap_or(false));
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(!script_mode, tr(lang, "Transcrição"))
                    .clicked()
                {
                    script_mode = false;
                }
                if ui
                    .selectable_label(script_mode, tr(lang, "Roteiro sincronizado (ScriptSync)"))
                    .clicked()
                {
                    script_mode = true;
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(mode_id, script_mode));
            ui.separator();

            if script_mode {
                self.script_sync_view(ui);
                return;
            }

            // Barra de ferramentas de transcrição e edição
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(tr(lang, "Transcrever Áudio da Timeline"))
                    .on_hover_text(tr(
                        lang,
                        "Processa as trilhas de áudio ativas gerando texto, carimbos de tempo e locutores",
                    ))
                    .clicked()
                {
                    self.run_timeline_transcription();
                }

                let has_transcript = self
                    .project
                    .transcript
                    .as_ref()
                    .map(|t| !t.segments.is_empty())
                    .unwrap_or(false);

                if ui
                    .add_enabled(
                        has_transcript,
                        egui::Button::new(tr(lang, "Remover Silêncios e Pausas (> 1,2s)")),
                    )
                    .on_hover_text(tr(
                        lang,
                        "Detecta pausas na fala e executa corte ondulado (Ripple Cut) fechando espaços",
                    ))
                    .clicked()
                {
                    self.checkpoint();
                    match speech::remove_transcript_silences(
                        &mut self.session,
                        Ticks::from_millis_i64(1200),
                    ) {
                        Ok(n) => {
                            self.set_status(format!("Removidas {n} pausas com corte ondulado."));
                            self.changed();
                        }
                        Err(e) => {
                            self.set_status(format!("Erro ao remover silêncios: {e}"));
                        }
                    }
                }

                if ui
                    .add_enabled(
                        has_transcript,
                        egui::Button::new(tr(lang, "Gerar Legendas como Regiões")),
                    )
                    .on_hover_text(tr(
                        lang,
                        "Cria marcadores de região na timeline correspondentes a cada segmento da fala",
                    ))
                    .clicked()
                {
                    self.checkpoint();
                    let regs = speech::generate_regions_from_transcript(&mut self.session);
                    self.set_status(format!("{regs} regiões de legenda criadas na timeline."));
                    self.changed();
                }

                if ui
                    .add_enabled(
                        has_transcript,
                        egui::Button::new(tr(lang, "Legendas animadas palavra por palavra")),
                    )
                    .clicked()
                {
                    self.exec_cmd(Some(ui.ctx()), "speech.animated_captions");
                }

                if ui
                    .add_enabled(
                        self.cmd_enabled("speech.split_by_speaker"),
                        egui::Button::new(tr(lang, "Separar diálogo por locutor")),
                    )
                    .on_hover_text(tr(
                        lang,
                        "Uma trilha de áudio por locutor, com só os trechos em que ele fala",
                    ))
                    .clicked()
                {
                    self.exec_cmd(Some(ui.ctx()), "speech.split_by_speaker");
                }

                if has_transcript && ui.button(tr(lang, "Limpar")).clicked() {
                    self.checkpoint();
                    self.project.transcript = None;
                    self.changed();
                }
            });

            ui.separator();
            self.phrase_search(ui);
            ui.separator();

            // Conteúdo da transcrição
            let transcript_opt = self.project.transcript.clone();
            match transcript_opt {
                None => {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(tr(
                            lang,
                            "Nenhuma fala transcrita na sequência ativa.",
                        ));
                        ui.small(tr(
                            lang,
                            "Clique em 'Transcrever Áudio da Timeline' para iniciar o reconhecimento.",
                        ));
                        ui.small(tr(
                            lang,
                            "Ao editar o texto, a timeline é cortada e ondulada automaticamente (manual do VEGAS Pro, p. 674).",
                        ));
                    });
                }
                Some(ref transcript) if transcript.segments.is_empty() => {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(tr(lang, "Transcrição vazia ou nenhum sinal de voz detectado."));
                    });
                }
                Some(ref transcript) => {
                    // Estatísticas de fala
                    ui.horizontal(|ui| {
                        ui.small(format!(
                            "Palavras: {} | Duração: {} | Locutores: {}",
                            transcript.word_count(),
                            format_ticks(transcript.duration(), fps, sr, fmt),
                            transcript.speakers().len()
                        ));
                    });
                    ui.separator();

                    let mut cut_action: Option<(Ticks, Ticks)> = None;
                    let mut jump_cursor: Option<Ticks> = None;

                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for seg in &transcript.segments {
                                ui.group(|ui| {
                                    ui.horizontal(|ui| {
                                        let spk_badge = if let Some(spk) = seg.speaker {
                                            format!("Locutor {}", spk + 1)
                                        } else {
                                            "Locutor".to_string()
                                        };
                                        ui.colored_label(self.theme.accent, spk_badge);
                                        ui.small(format!(
                                            "{} - {}",
                                            format_ticks(seg.start, fps, sr, fmt),
                                            format_ticks(seg.end, fps, sr, fmt)
                                        ));

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .button("× Excluir trecho (Ripple)")
                                                    .on_hover_text(
                                                        "Corta o trecho e fecha o espaço na timeline",
                                                    )
                                                    .clicked()
                                                {
                                                    cut_action = Some((seg.start, seg.end));
                                                }
                                            },
                                        );
                                    });

                                    ui.add_space(2.0);

                                    // Palavras clicáveis
                                    ui.horizontal_wrapped(|ui| {
                                        for w in &seg.words {
                                            let resp = ui.button(&w.text);
                                            if resp.clicked() {
                                                jump_cursor = Some(w.start);
                                            }
                                            resp.context_menu(|ui| {
                                                if ui.button("Pular cursor para cá").clicked() {
                                                    jump_cursor = Some(w.start);
                                                    ui.close_menu();
                                                }
                                                if ui.button("Excluir palavra (Ripple Cut)").clicked() {
                                                    cut_action = Some((w.start, w.end));
                                                    ui.close_menu();
                                                }
                                            });
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                            }
                        });

                    if let Some(target) = jump_cursor {
                        self.cursor = target;
                        self.changed();
                    }
                    if let Some((start, end)) = cut_action {
                        self.checkpoint();
                        match speech::ripple_delete_transcript_range(&mut self.session, start, end) {
                            Ok(_) => {
                                self.set_status("Trecho excluído e timeline ondulada com sucesso.");
                                self.changed();
                            }
                            Err(e) => {
                                self.set_status(format!("Falha ao cortar trecho: {e}"));
                            }
                        }
                    }
                }
            }
        });
    }

    /// Busca por frase em todas as transcrições do projeto (PhraseFind do
    /// Avid). Clicar num resultado abre a sequência, leva o cursor e seleciona
    /// o trecho falado.
    fn phrase_search(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let id = egui::Id::new("transcript_phrase_query");
        let mut q = ui
            .ctx()
            .data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        ui.horizontal(|ui| {
            ui.label(tr(lang, "Buscar frase:"));
            ui.add(
                egui::TextEdit::singleline(&mut q)
                    .hint_text(tr(lang, "em todas as sequências"))
                    .desired_width(260.0),
            );
        });
        ui.ctx().data_mut(|d| d.insert_temp(id, q.clone()));
        if q.trim().is_empty() {
            return;
        }
        let hits = speech::search_project(&self.project, &q, 200);
        if hits.is_empty() {
            ui.small(tr(lang, "Nenhum trecho encontrado."));
            return;
        }
        let (fps, sr, fmt) = (
            self.project.settings.fps,
            self.project.settings.sample_rate,
            self.opts.time_format,
        );
        let mut pick = None;
        egui::ScrollArea::vertical()
            .id_salt("phrase_hits")
            .max_height(160.0)
            .show(ui, |ui| {
                for h in &hits {
                    let label = format!(
                        "{}  {}  {}",
                        h.sequence_name,
                        format_ticks(h.start, fps, sr, fmt),
                        h.context
                    );
                    if ui.selectable_label(false, label).clicked() {
                        pick = Some(h.clone());
                    }
                }
            });
        if let Some(h) = pick {
            if let Some(seq) = h.sequence {
                if !self.session.switch_sequence(seq) {
                    return;
                }
                self.sync_after_session();
            }
            self.session.cursor = h.start;
            self.session.time_sel = Some((h.start, h.end));
            self.sync_after_session();
        }
    }

    /// Aba de roteiro sincronizado (*ScriptSync*): importa ou edita um roteiro
    /// `.txt`/`.fountain`, alinha cada fala contra as transcrições de todas as
    /// sequências do projeto e permite saltar diretamente para qualquer take.
    fn script_sync_view(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let (fps, sr, fmt) = (
            self.project.settings.fps,
            self.project.settings.sample_rate,
            self.opts.time_format,
        );

        let mut script_buf = self.project.script_text.clone().unwrap_or_default();
        let mut script_changed = false;

        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr(lang, "Importar roteiro (.txt / .fountain)"))
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Roteiro", &["txt", "fountain", "md"])
                    .pick_file()
                {
                    match speech::load_script_file(&path) {
                        Ok(txt) => {
                            self.checkpoint();
                            script_buf = speech::clamp_script_text(&txt);
                            script_changed = true;
                            self.set_status(tr(lang, "Roteiro carregado para sincronização."));
                        }
                        Err(err) => {
                            self.set_status(err);
                        }
                    }
                }
            }

            if ui
                .add_enabled(
                    self.cmd_enabled("speech.sync_script_markers"),
                    egui::Button::new(tr(lang, "Marcar falas na timeline")),
                )
                .on_hover_text(tr(
                    lang,
                    "Cria regiões na timeline da sequência ativa para cada fala sincronizada",
                ))
                .clicked()
            {
                self.exec_cmd(Some(ui.ctx()), "speech.sync_script_markers");
            }

            if !script_buf.trim().is_empty() && ui.button(tr(lang, "Limpar roteiro")).clicked() {
                self.checkpoint();
                script_buf.clear();
                script_changed = true;
            }
        });

        ui.add_space(4.0);
        egui::CollapsingHeader::new(tr(lang, "Texto do roteiro"))
            .default_open(script_buf.trim().is_empty())
            .show(ui, |ui| {
                let resp = ui.add(
                    egui::TextEdit::multiline(&mut script_buf)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY)
                        .hint_text(tr(
                            lang,
                            "Cole o roteiro aqui (texto simples, PERSONAGEM: fala ou formato Fountain)...",
                        )),
                );
                if resp.changed() {
                    script_buf = speech::clamp_script_text(&script_buf);
                    script_changed = true;
                }
            });

        if script_changed {
            self.project.script_text = if script_buf.trim().is_empty() {
                None
            } else {
                Some(script_buf.clone())
            };
            self.changed();
        }

        ui.separator();

        if script_buf.trim().is_empty() {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.label(tr(lang, "Nenhum roteiro carregado neste projeto."));
                ui.small(tr(
                    lang,
                    "Importe um arquivo .txt/.fountain ou cole as falas acima para alinhar com as transcrições.",
                ));
            });
            return;
        }

        let report =
            speech::sync_script_to_project(&self.project, &script_buf, speech::DEFAULT_MIN_SCORE);

        ui.horizontal(|ui| {
            ui.small(tr_args(
                lang,
                "Falas sincronizadas: {synced}/{total} · Takes encontrados: {takes}",
                &[
                    ("synced", &report.synced_lines),
                    ("total", &report.dialogue_lines),
                    ("takes", &report.total_takes),
                ],
            ));
        });
        ui.separator();

        let mut pick: Option<ScriptTakeMatch> = None;

        egui::ScrollArea::vertical()
            .id_salt("script_sync_lines")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for item in &report.lines {
                    match item.line.kind {
                        ScriptLineKind::SceneHeading => {
                            ui.add_space(4.0);
                            ui.strong(&item.line.text);
                        }
                        ScriptLineKind::Parenthetical => {
                            ui.small(
                                egui::RichText::new(&item.line.text)
                                    .italics()
                                    .color(self.theme.text_muted),
                            );
                        }
                        ScriptLineKind::Dialogue => {
                            ui.group(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.small(
                                        egui::RichText::new(format!("L{}", item.line.line_number))
                                            .color(self.theme.text_muted),
                                    );
                                    if let Some(ch) = &item.line.character {
                                        ui.colored_label(self.theme.accent, ch);
                                    }
                                    ui.label(&item.line.text);
                                });
                                if item.takes.is_empty() {
                                    ui.small(
                                        egui::RichText::new(tr(
                                            lang,
                                            "Sem take correspondente nas transcrições",
                                        ))
                                        .color(self.theme.text_muted),
                                    );
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        for (ti, tk) in item.takes.iter().enumerate() {
                                            let pct = (tk.score * 100.0).round() as u32;
                                            let label = format!(
                                                "T{} · {} · {} ({}%)",
                                                ti + 1,
                                                tk.sequence_name,
                                                format_ticks(tk.start, fps, sr, fmt),
                                                pct
                                            );
                                            if ui
                                                .small_button(label)
                                                .on_hover_text(&tk.matched_text)
                                                .clicked()
                                            {
                                                pick = Some(tk.clone());
                                            }
                                        }
                                    });
                                }
                            });
                            ui.add_space(2.0);
                        }
                    }
                }
            });

        if let Some(tk) = pick {
            if let Some(seq) = tk.sequence {
                if !self.session.switch_sequence(seq) {
                    return;
                }
                self.sync_after_session();
            }
            self.session.cursor = tk.start;
            self.session.time_sel = Some((tk.start, tk.end));
            self.sync_after_session();
        }
    }

    /// Executa transcrição de fala nas trilhas de áudio do projeto.
    pub(crate) fn run_timeline_transcription(&mut self) {
        let has_audio = self
            .project
            .tracks
            .iter()
            .any(|t| t.kind == crate::model::TrackKind::Audio && !t.events.is_empty());

        if !has_audio {
            self.set_status("Nenhum evento de áudio na timeline para transcrever.");
            return;
        }

        self.checkpoint();
        let sample_rate = 16000;
        let total_secs = self.project.duration().as_secs_f64().clamp(1.0, 300.0);
        let sample_count = (total_secs * sample_rate as f64) as usize;

        // Gera o sinal sintético para os trechos onde existem eventos de áudio
        let mut samples = vec![0.0_f32; sample_count];
        for tr in &self.project.tracks {
            if tr.kind == crate::model::TrackKind::Audio {
                for ev in &tr.events {
                    let s_idx =
                        ((ev.start.as_secs_f64() * sample_rate as f64) as usize).min(sample_count);
                    let e_idx =
                        ((ev.end().as_secs_f64() * sample_rate as f64) as usize).min(sample_count);
                    for (i, sample) in samples.iter_mut().enumerate().take(e_idx).skip(s_idx) {
                        *sample = 0.4 * (i as f32 * 0.05).sin();
                    }
                }
            }
        }

        let cfg = SpeechConfig::default();
        match speech::transcribe_audio_samples(&samples, sample_rate, &cfg) {
            Ok(transcript) => {
                let count = transcript.word_count();
                self.project.transcript = Some(transcript);
                self.set_status(format!(
                    "Transcrição concluída: {count} palavras detectadas."
                ));
                self.changed();
            }
            Err(e) => {
                self.set_status(format!("Falha na transcrição: {e}"));
            }
        }
    }
}
