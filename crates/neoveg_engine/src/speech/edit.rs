//! Edição de timeline orientada pelo texto transcrito (VEGAS Pro manual p. 674 / Filmcraft).
//!
//! Na semântica do VEGAS Pro, editar o texto ou selecionar palavras e exclui-las
//! aciona cortes e ondulação (*Smart Split* e *Auto Ripple*) na timeline.

use crate::model::Region;
use crate::session::EditorSession;
use crate::time::Ticks;

/// Exclui o intervalo de tempo `[start, end)` de fala na timeline e fecha o espaço (*Ripple Delete*).
///
/// Divide eventos de áudio e vídeo no início e término do trecho, remove os pedaços
/// contidos no intervalo, ondula os eventos subsequentes para trás e atualiza a transcrição.
pub fn ripple_delete_transcript_range(
    session: &mut EditorSession,
    start: Ticks,
    end: Ticks,
) -> Result<bool, String> {
    if start >= end {
        return Ok(false);
    }

    session.checkpoint();
    let old_time_sel = session.time_sel;
    let old_sel_events = session.sel_events.clone();

    // Aplica a remoção ondulada por Smart Split em toda a timeline
    session.sel_events.clear();
    session.time_sel = Some((start, end));
    let cuts = session.smart_split();

    // Restaura a seleção anterior se não foi afetada
    session.time_sel = old_time_sel;
    session.sel_events = old_sel_events;

    // Atualiza a transcrição ativa
    if let Some(t) = session.project.transcript.as_mut() {
        t.remove_range(start, end);
    }
    session.changed();

    Ok(cuts > 0)
}

/// Remove automaticamente todos os silêncios e pausas maiores ou iguais a `min_pause`.
///
/// Executa as remoções de trás para frente (da direita para a esquerda na timeline),
/// garantindo que os carimbos de tempo anteriores permaneçam estáveis a cada corte.
pub fn remove_transcript_silences(
    session: &mut EditorSession,
    min_pause: Ticks,
) -> Result<usize, String> {
    let silences = session
        .project
        .transcript
        .as_ref()
        .map(|t| t.find_silences(min_pause))
        .unwrap_or_default();

    if silences.is_empty() {
        return Ok(0);
    }

    session.checkpoint();
    let mut count = 0;

    // Ordena do final para o início da timeline
    let mut sorted_silences = silences;
    sorted_silences.sort_by_key(|a| std::cmp::Reverse(a.0));

    for (start, end) in sorted_silences {
        if ripple_delete_transcript_range(session, start, end)? {
            count += 1;
        }
    }

    Ok(count)
}

/// Gera marcadores de região de legendas/subtítulos na timeline a partir dos segmentos da transcrição.
pub fn generate_regions_from_transcript(session: &mut EditorSession) -> usize {
    let segments = session
        .project
        .transcript
        .as_ref()
        .map(|t| t.segments.clone())
        .unwrap_or_default();

    if segments.is_empty() {
        return 0;
    }

    session.checkpoint();
    let mut created = 0;

    for seg in segments {
        if seg.duration() > Ticks::ZERO && !seg.text.trim().is_empty() {
            let label = if let Some(spk) = seg.speaker {
                format!("[Locutor {}] {}", spk + 1, seg.text.trim())
            } else {
                seg.text.trim().to_string()
            };
            let reg = Region {
                id: crate::model::new_id(),
                start: seg.start,
                end: seg.end,
                label,
            };
            session.project.regions.push(reg);
            created += 1;
        }
    }

    session.project.regions.sort_by_key(|r| r.start);
    session.changed();
    created
}

/// Separa o diálogo por locutor (DaVinci Resolve 20 e Media Composer): para
/// cada locutor da transcrição cria uma trilha de áudio com os pedaços das
/// trilhas de áudio em que ele fala, e silencia as trilhas de origem para não
/// tocar em dobro. Nada é apagado; um passo de desfazer. Devolve quantos
/// pedaços criou.
pub fn split_dialogue_by_speaker(session: &mut EditorSession) -> usize {
    use crate::model::{new_id, Fade, Track, TrackKind};
    let Some(tr) = session.project.transcript.as_ref() else {
        return 0;
    };
    let spans: Vec<(u32, Ticks, Ticks)> = tr
        .segments
        .iter()
        .filter_map(|s| Some((s.speaker?, s.start, s.end)))
        .filter(|(_, a, b)| b > a)
        .collect();
    let sources: Vec<usize> = session
        .project
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == TrackKind::Audio && !t.mute && !t.events.is_empty())
        .map(|(i, _)| i)
        .collect();
    let mut by_speaker: std::collections::BTreeMap<u32, Track> = Default::default();
    let mut used = vec![];
    for &(spk, a, b) in &spans {
        for &ti in &sources {
            let Some(src) = session.project.tracks.get(ti) else {
                continue;
            };
            for e in src.events.iter().filter(|e| e.start < b && e.end() > a) {
                let start = e.start.max(a);
                let end = e.end().min(b);
                let mut piece = e.clone();
                piece.id = new_id();
                piece.shift_offsets(e.rate.scale_ticks(start - e.start));
                piece.start = start;
                piece.length = end - start;
                piece.fade_in = Fade::default();
                piece.fade_out = Fade::default();
                by_speaker
                    .entry(spk)
                    .or_insert_with(|| {
                        Track::new(TrackKind::Audio, &format!("Locutor {}", spk + 1))
                    })
                    .events
                    .push(piece);
                used.push(ti);
            }
        }
    }
    let n: usize = by_speaker.values().map(|t| t.events.len()).sum();
    if n == 0 {
        return 0;
    }
    session.checkpoint();
    for ti in used {
        if let Some(t) = session.project.tracks.get_mut(ti) {
            t.mute = true;
        }
    }
    for (_, mut t) in by_speaker {
        t.events.sort_by_key(|e| (e.start, e.id));
        session.project.tracks.push(t);
    }
    session.changed();
    n
}
