//! Roteiro sincronizado (*ScriptSync* — estilo Avid Media Composer, sala limpa).
//!
//! Importa ou recebe um roteiro em texto simples (`.txt`) ou formato Fountain
//! (`.fountain`), separa cabeçalhos de cena, personagens e falas e alinha cada
//! linha do roteiro às transcrições de todas as sequências do projeto,
//! permitindo saltar diretamente entre múltiplos takes da mesma fala e criar
//! regiões marcadas na timeline em um único passo de desfazer.

use crate::model::{Id, Project, Region};
use crate::session::EditorSession;
use crate::speech::Transcript;
use crate::time::Ticks;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::Path;

/// Limite máximo de tamanho de arquivo/texto de roteiro aceito (2 MiB, §0.4).
pub const MAX_SCRIPT_BYTES: usize = 2 * 1024 * 1024;
/// Limite máximo de linhas analisadas em um roteiro (§0.4).
pub const MAX_SCRIPT_LINES: usize = 10_000;
/// Limite máximo de tokens considerados por linha de fala (§0.4).
pub const MAX_TOKENS_PER_LINE: usize = 64;
/// Limite máximo de takes retornados por linha de roteiro (§0.4).
pub const MAX_TAKES_PER_LINE: usize = 32;
/// Pontuação mínima padrão de correspondência (0.0..=1.0).
pub const DEFAULT_MIN_SCORE: f32 = 0.55;

/// Tipo semântico de uma linha do roteiro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptLineKind {
    /// Cabeçalho de cena (ex.: `INT. ESTÚDIO - DIA`, `EXT. RUA - NOITE`).
    SceneHeading,
    /// Rubrica entre parênteses (ex.: `(sussurrando)`).
    Parenthetical,
    /// Fala ou narração a ser sincronizada com a transcrição.
    Dialogue,
}

/// Linha estruturada extraída de um roteiro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptLine {
    /// Número da linha (baseado em 1) no texto de entrada.
    pub line_number: usize,
    pub kind: ScriptLineKind,
    /// Personagem/locutor associado à fala, quando detectado.
    pub character: Option<String>,
    /// Texto original limpo da linha.
    pub text: String,
    /// Tokens normalizados (minúsculos, sem acentos nem pontuação).
    pub tokens: Vec<String>,
}

/// Um take sincronizado de uma linha de roteiro em alguma sequência do projeto.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptTakeMatch {
    /// Sequência onde o take foi encontrado; `None` = sequência ativa.
    pub sequence: Option<Id>,
    pub sequence_name: String,
    pub start: Ticks,
    pub end: Ticks,
    /// Qualidade do alinhamento em `0.0..=1.0`.
    pub score: f32,
    /// Trecho efetivamente falado na transcrição.
    pub matched_text: String,
}

/// Linha do roteiro acompanhada de todos os takes encontrados.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncedScriptLine {
    pub line: ScriptLine,
    pub takes: Vec<ScriptTakeMatch>,
}

/// Resultado completo da sincronização de roteiro contra o projeto.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptSyncReport {
    pub lines: Vec<SyncedScriptLine>,
    pub dialogue_lines: usize,
    pub synced_lines: usize,
    pub total_takes: usize,
}

/// Lê um arquivo de roteiro (`.txt` / `.fountain`) respeitando `MAX_SCRIPT_BYTES`.
pub fn load_script_file(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path)
        .map_err(|e| format!("Não foi possível abrir o roteiro '{}': {e}", path.display()))?;
    let mut buf = Vec::new();
    file.take(MAX_SCRIPT_BYTES.saturating_add(1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Falha ao ler o roteiro '{}': {e}", path.display()))?;
    if buf.len() > MAX_SCRIPT_BYTES {
        return Err(format!(
            "O roteiro excede o limite máximo permitido ({} MiB).",
            MAX_SCRIPT_BYTES / (1024 * 1024)
        ));
    }
    let text = String::from_utf8_lossy(&buf)
        .trim_start_matches('\u{feff}')
        .to_string();
    Ok(text)
}

/// Limita o texto de roteiro armazenado no projeto a `MAX_SCRIPT_BYTES` em limite UTF-8 válido.
pub fn clamp_script_text(text: &str) -> String {
    if text.len() <= MAX_SCRIPT_BYTES {
        return text.to_string();
    }
    let mut end = MAX_SCRIPT_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default().to_string()
}

/// Normaliza uma palavra para comparação tolerante a maiúsculas, pontuação e acentos comuns.
pub fn normalize_token(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for ch in word.chars().flat_map(char::to_lowercase) {
        let folded = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ý' | 'ÿ' => 'y',
            other => other,
        };
        if folded.is_alphanumeric() {
            out.push(folded);
        }
    }
    out
}

fn tokenize_line(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(normalize_token)
        .filter(|t| !t.is_empty())
        .take(MAX_TOKENS_PER_LINE)
        .collect()
}

fn is_scene_heading(trimmed: &str) -> bool {
    if trimmed.starts_with('.') && trimmed.len() > 1 && !trimmed.starts_with("..") {
        return true;
    }
    let upper = trimmed.to_uppercase();
    [
        "INT.",
        "EXT.",
        "INT ",
        "EXT ",
        "INT./EXT.",
        "I/E.",
        "CENA ",
        "SCENE ",
    ]
    .iter()
    .any(|prefix| upper.starts_with(prefix))
}

fn is_fountain_character_cue(trimmed: &str, next_non_empty: Option<&str>) -> bool {
    let Some(next) = next_non_empty else {
        return false;
    };
    if next.is_empty() || is_scene_heading(next) {
        return false;
    }
    if trimmed.len() > 48 || trimmed.contains(':') || trimmed.ends_with(['.', '!', '?']) {
        return false;
    }
    let base = trimmed.split('(').next().unwrap_or(trimmed).trim();
    if base.is_empty() {
        return false;
    }
    let mut has_letter = false;
    for ch in base.chars() {
        if ch.is_alphabetic() {
            has_letter = true;
            if !ch.is_uppercase() {
                return false;
            }
        }
    }
    has_letter
}

fn split_inline_speaker(trimmed: &str) -> Option<(String, String)> {
    let (left, right) = trimmed.split_once(':')?;
    let speaker = left.trim();
    let dialogue = right.trim();
    if speaker.is_empty() || dialogue.is_empty() || speaker.len() > 36 {
        return None;
    }
    if speaker.split_whitespace().count() > 4 {
        return None;
    }
    if speaker.chars().any(|c| matches!(c, '.' | '!' | '?')) {
        return None;
    }
    Some((speaker.to_string(), dialogue.to_string()))
}

/// Faz o parsing de um roteiro `.txt` ou `.fountain` em linhas estruturadas.
pub fn parse_script_lines(script: &str) -> Vec<ScriptLine> {
    let raw_lines: Vec<&str> = script.lines().take(MAX_SCRIPT_LINES).collect();
    let mut out = Vec::new();
    let mut current_character: Option<String> = None;

    for (idx, raw) in raw_lines.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            current_character = None;
            continue;
        }
        let line_number = idx + 1;

        if is_scene_heading(trimmed) {
            current_character = None;
            let clean = trimmed.trim_start_matches('.').trim().to_string();
            out.push(ScriptLine {
                line_number,
                kind: ScriptLineKind::SceneHeading,
                character: None,
                text: clean,
                tokens: Vec::new(),
            });
            continue;
        }

        if trimmed.starts_with('(') && trimmed.ends_with(')') && trimmed.len() > 2 {
            out.push(ScriptLine {
                line_number,
                kind: ScriptLineKind::Parenthetical,
                character: current_character.clone(),
                text: trimmed.to_string(),
                tokens: Vec::new(),
            });
            continue;
        }

        let next_line = raw_lines.get(idx + 1).map(|s| s.trim());
        if is_fountain_character_cue(trimmed, next_line) {
            let clean_char = trimmed
                .split('(')
                .next()
                .unwrap_or(trimmed)
                .trim()
                .to_string();
            current_character = Some(clean_char);
            continue;
        }

        let (character, dialogue_text) = if let Some((spk, dlg)) = split_inline_speaker(trimmed) {
            current_character = Some(spk.clone());
            (Some(spk), dlg)
        } else {
            (current_character.clone(), trimmed.to_string())
        };

        let tokens = tokenize_line(&dialogue_text);
        if tokens.is_empty() {
            continue;
        }

        out.push(ScriptLine {
            line_number,
            kind: ScriptLineKind::Dialogue,
            character,
            text: dialogue_text,
            tokens,
        });
    }

    out
}

struct TimedToken {
    norm: String,
    raw: String,
    start: Ticks,
    end: Ticks,
}

struct IndexedTranscript {
    sequence: Option<Id>,
    sequence_name: String,
    tokens: Vec<TimedToken>,
    index: HashMap<String, Vec<usize>>,
}

impl IndexedTranscript {
    fn from_transcript(sequence: Option<Id>, sequence_name: String, t: &Transcript) -> Self {
        let mut tokens = Vec::new();
        for seg in &t.segments {
            if !seg.words.is_empty() {
                for w in &seg.words {
                    let norm = normalize_token(&w.text);
                    if !norm.is_empty() {
                        tokens.push(TimedToken {
                            norm,
                            raw: w.text.trim().to_string(),
                            start: w.start,
                            end: w.end.max(w.start),
                        });
                    }
                }
            } else {
                // Fallback quando o segmento tem texto mas ainda não foi tokenizado por palavra.
                let raw_words: Vec<&str> = seg.text.split_whitespace().collect();
                let count = raw_words.len().max(1) as i64;
                let seg_dur = seg.duration().0.max(1);
                for (i, rw) in raw_words.iter().enumerate() {
                    let norm = normalize_token(rw);
                    if norm.is_empty() {
                        continue;
                    }
                    let s_off = (seg_dur.saturating_mul(i as i64)) / count;
                    let e_off = (seg_dur.saturating_mul((i as i64) + 1)) / count;
                    let ws = Ticks::from_raw(seg.start.0.saturating_add(s_off));
                    let we = Ticks::from_raw(seg.start.0.saturating_add(e_off).max(ws.0));
                    tokens.push(TimedToken {
                        norm,
                        raw: (*rw).to_string(),
                        start: ws,
                        end: we,
                    });
                }
            }
        }

        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        for (pos, tok) in tokens.iter().enumerate() {
            index.entry(tok.norm.clone()).or_default().push(pos);
        }

        Self {
            sequence,
            sequence_name,
            tokens,
            index,
        }
    }

    fn find_matches(&self, line_tokens: &[String], min_score: f32) -> Vec<ScriptTakeMatch> {
        let n = line_tokens.len();
        if n == 0 || self.tokens.is_empty() {
            return Vec::new();
        }

        // Coleta posições candidatas aproximadas de início usando o índice invertido.
        let mut candidate_counts: BTreeMap<usize, usize> = BTreeMap::new();
        for (qi, qtok) in line_tokens.iter().enumerate() {
            if let Some(positions) = self.index.get(qtok) {
                for &pos in positions {
                    let approx_start = pos.saturating_sub(qi);
                    *candidate_counts.entry(approx_start).or_insert(0) += 1;
                }
            }
        }

        if candidate_counts.is_empty() {
            return Vec::new();
        }

        let min_hits = ((n as f32) * min_score).ceil().max(1.0) as usize;
        let max_extra = (n / 2).max(2);
        let window_cap = n.saturating_add(max_extra);

        let mut raw_hits: Vec<(usize, usize, f32)> = Vec::new();
        let mut last_tested_start: Option<usize> = None;

        for (approx_start, _) in candidate_counts {
            // Evita reavaliar janelas quase idênticas consecutivas.
            if let Some(prev) = last_tested_start {
                if approx_start <= prev.saturating_add(1) {
                    continue;
                }
            }
            last_tested_start = Some(approx_start);

            let win_end = approx_start
                .saturating_add(window_cap)
                .min(self.tokens.len());
            if approx_start >= win_end {
                continue;
            }

            // Alinhamento ordenado (subsequência) tolerando palavras omitidas ou inseridas.
            let mut matched_positions: Vec<usize> = Vec::with_capacity(n);
            let mut search_from = approx_start;
            for (qi, qtok) in line_tokens.iter().enumerate() {
                let remaining_q = n.saturating_sub(qi + 1);
                let look_limit = search_from
                    .saturating_add(max_extra.saturating_add(2))
                    .min(win_end);
                let mut found = None;
                for pos in search_from..look_limit {
                    if let Some(tok) = self.tokens.get(pos) {
                        if tok.norm == *qtok {
                            found = Some(pos);
                            break;
                        }
                    }
                }
                if let Some(pos) = found {
                    matched_positions.push(pos);
                    search_from = pos.saturating_add(1);
                    if search_from >= win_end && remaining_q > 0 {
                        break;
                    }
                }
            }

            let matched = matched_positions.len();
            if matched < min_hits {
                continue;
            }
            let (Some(&first_pos), Some(&last_pos)) =
                (matched_positions.first(), matched_positions.last())
            else {
                continue;
            };
            let span = last_pos.saturating_sub(first_pos).saturating_add(1);
            let recall = matched as f32 / n as f32;
            let precision = matched as f32 / span.max(1) as f32;
            // F1 ponderado favorece cobertura da fala (70%) + compacidade do trecho (30%).
            let score = (0.7 * recall + 0.3 * precision).clamp(0.0, 1.0);
            if score >= min_score {
                raw_hits.push((first_pos, last_pos, score));
            }
        }

        // Deduplica acertos sobrepostos mantendo o de maior pontuação.
        raw_hits.sort_by(|a, b| {
            b.2.total_cmp(&a.2)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.1.cmp(&b.1))
        });

        let mut kept: Vec<(usize, usize, f32)> = Vec::new();
        for hit in raw_hits {
            let overlaps = kept.iter().any(|k| hit.0 <= k.1 && k.0 <= hit.1);
            if !overlaps {
                kept.push(hit);
                if kept.len() >= MAX_TAKES_PER_LINE {
                    break;
                }
            }
        }

        kept.into_iter()
            .filter_map(|(first_pos, last_pos, score)| {
                let first_tok = self.tokens.get(first_pos)?;
                let last_tok = self.tokens.get(last_pos)?;
                let slice = self.tokens.get(first_pos..=last_pos)?;
                let matched_text = slice
                    .iter()
                    .map(|t| t.raw.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                Some(ScriptTakeMatch {
                    sequence: self.sequence,
                    sequence_name: self.sequence_name.clone(),
                    start: first_tok.start,
                    end: last_tok.end.max(first_tok.start),
                    score,
                    matched_text,
                })
            })
            .collect()
    }
}

/// Sincroniza um roteiro contra as transcrições de todas as sequências do projeto.
pub fn sync_script_to_project(
    project: &Project,
    script_text: &str,
    min_score: f32,
) -> ScriptSyncReport {
    let clamped_min = if min_score.is_finite() {
        min_score.clamp(0.1, 1.0)
    } else {
        DEFAULT_MIN_SCORE
    };
    let parsed = parse_script_lines(script_text);
    if parsed.is_empty() {
        return ScriptSyncReport::default();
    }

    let mut sources: Vec<IndexedTranscript> = Vec::new();
    let active_name = project
        .active_sequence_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Sequência ativa".to_string());
    if let Some(t) = &project.transcript {
        if !t.segments.is_empty() {
            sources.push(IndexedTranscript::from_transcript(None, active_name, t));
        }
    }
    for seq in &project.sequences {
        if Some(seq.id) == project.active_sequence_id {
            continue;
        }
        if let Some(t) = &seq.transcript {
            if !t.segments.is_empty() {
                sources.push(IndexedTranscript::from_transcript(
                    Some(seq.id),
                    seq.name.clone(),
                    t,
                ));
            }
        }
    }

    let mut report = ScriptSyncReport::default();

    for line in parsed {
        if line.kind != ScriptLineKind::Dialogue {
            report.lines.push(SyncedScriptLine {
                line,
                takes: Vec::new(),
            });
            continue;
        }

        report.dialogue_lines = report.dialogue_lines.saturating_add(1);
        let mut takes = Vec::new();
        for src in &sources {
            takes.extend(src.find_matches(&line.tokens, clamped_min));
        }
        // Ordena por qualidade decrescente, priorizando a sequência ativa em caso de empate.
        takes.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.sequence.is_some().cmp(&b.sequence.is_some()))
                .then_with(|| a.start.cmp(&b.start))
        });
        takes.truncate(MAX_TAKES_PER_LINE);

        if !takes.is_empty() {
            report.synced_lines = report.synced_lines.saturating_add(1);
            report.total_takes = report.total_takes.saturating_add(takes.len());
        }
        report.lines.push(SyncedScriptLine { line, takes });
    }

    report
}

/// Cria regiões na timeline da sequência ativa para o melhor take de cada fala sincronizada.
///
/// Todas as regiões entram em um único ponto de desfazer (`checkpoint`).
/// Retorna quantas regiões novas foram inseridas.
pub fn apply_script_markers(session: &mut EditorSession, script_text: &str) -> usize {
    let report = sync_script_to_project(&session.project, script_text, DEFAULT_MIN_SCORE);
    let mut to_add: Vec<(Ticks, Ticks, String)> = Vec::new();

    for item in &report.lines {
        if item.line.kind != ScriptLineKind::Dialogue {
            continue;
        }
        let Some(best_active) = item.takes.iter().find(|tk| tk.sequence.is_none()) else {
            continue;
        };
        let snippet: String = item.line.text.chars().take(44).collect();
        let name = if let Some(ch) = &item.line.character {
            format!("L{} {}: {}", item.line.line_number, ch, snippet)
        } else {
            format!("L{}: {}", item.line.line_number, snippet)
        };
        let exists =
            session.project.regions.iter().any(|r| {
                r.start == best_active.start && r.end == best_active.end && r.label == name
            }) || to_add
                .iter()
                .any(|(s, e, n)| *s == best_active.start && *e == best_active.end && *n == name);
        if !exists {
            to_add.push((best_active.start, best_active.end, name));
        }
    }

    if to_add.is_empty() {
        return 0;
    }

    session.checkpoint();
    let mut next_id = session
        .project
        .regions
        .iter()
        .map(|r| r.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let added = to_add.len();
    for (start, end, label) in to_add {
        session.project.regions.push(Region {
            id: next_id,
            start,
            end: end.max(start),
            label,
        });
        next_id = next_id.saturating_add(1);
    }
    session.project.regions.sort_by_key(|r| r.start);
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::{Segment, Word};

    fn make_transcript(lines: &[(&str, i64)]) -> Transcript {
        let ms = Ticks::from_millis_i64;
        let mut t = Transcript::new("pt");
        for (seg_id, (txt, t0)) in lines.iter().enumerate() {
            let words: Vec<Word> = txt
                .split_whitespace()
                .enumerate()
                .map(|(i, w)| Word {
                    text: w.to_string(),
                    start: ms(t0 + i as i64 * 400),
                    end: ms(t0 + i as i64 * 400 + 350),
                    speaker: Some(0),
                    confidence: 1.0,
                })
                .collect();
            let end_ms = t0 + words.len().max(1) as i64 * 400;
            t.segments.push(Segment {
                id: seg_id as u32,
                start: ms(*t0),
                end: ms(end_ms),
                speaker: Some(0),
                text: (*txt).to_string(),
                words,
            });
        }
        t
    }

    #[test]
    fn parse_roteiro_fountain_e_texto_simples() {
        let script = "\
INT. ESTÚDIO - DIA

MARIA
(sorrindo)
Olá, sejam bem-vindos ao programa de hoje!

JOÃO: Muito obrigado pelo convite, Maria.
";
        let lines = parse_script_lines(script);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].kind, ScriptLineKind::SceneHeading);
        assert_eq!(lines[1].kind, ScriptLineKind::Parenthetical);
        assert_eq!(lines[1].character.as_deref(), Some("MARIA"));
        assert_eq!(lines[2].kind, ScriptLineKind::Dialogue);
        assert_eq!(lines[2].character.as_deref(), Some("MARIA"));
        assert_eq!(lines[2].tokens[0], "ola");
        assert_eq!(lines[3].kind, ScriptLineKind::Dialogue);
        assert_eq!(lines[3].character.as_deref(), Some("JOÃO"));
        assert_eq!(lines[3].tokens[0], "muito");
    }

    #[test]
    fn sincroniza_multiplos_takes_entre_sequencias_com_tolerancia() {
        let mut p = Project::new_default();
        p.active_sequence_name = Some("Take 1".into());
        p.transcript = Some(make_transcript(&[
            ("Ação começou agora na cena principal", 1_000),
            ("Obrigado por assistir o vídeo completo", 10_000),
        ]));

        let seq2 = p.create_sequence(Some("Take 2"));
        p.transcript = Some(make_transcript(&[
            // Pequena variação ("começa" em vez de "começou") + pontuação diferente
            ("Acao comecou agora mesmo na cena principal!", 5_000),
        ]));
        let first = p
            .sequences
            .iter()
            .find(|s| s.id != seq2)
            .map(|s| s.id)
            .unwrap();
        assert!(p.switch_sequence(first));

        let script = "\
MARIA: Ação começou agora na cena principal.
JOÃO: Esta frase nunca foi dita em nenhum take.
MARIA: Obrigado por assistir o vídeo completo!
";
        let rep = sync_script_to_project(&p, script, DEFAULT_MIN_SCORE);
        assert_eq!(rep.dialogue_lines, 3);
        assert_eq!(rep.synced_lines, 2);
        assert_eq!(rep.lines[0].takes.len(), 2, "{:?}", rep.lines[0].takes);
        assert!(rep.lines[0].takes.iter().any(|t| t.sequence.is_none()));
        assert!(rep.lines[0].takes.iter().any(|t| t.sequence == Some(seq2)));
        assert!(rep.lines[1].takes.is_empty(), "sem falso positivo");
        assert_eq!(rep.lines[2].takes.len(), 1);
        assert_eq!(rep.lines[2].takes[0].start, Ticks::from_millis_i64(10_000));
    }

    #[test]
    fn criar_regioes_do_roteiro_e_desfazer_em_um_passo() {
        let mut p = Project::new_default();
        p.transcript = Some(make_transcript(&[
            ("Bom dia pessoal do estúdio", 2_000),
            ("Vamos começar a gravação agora", 8_000),
        ]));
        let mut s = EditorSession::new(p);
        let script = "Bom dia pessoal do estúdio\nVamos começar a gravação agora\n";
        let added = apply_script_markers(&mut s, script);
        assert_eq!(added, 2);
        assert_eq!(s.project.regions.len(), 2);
        assert_eq!(s.project.regions[0].start, Ticks::from_millis_i64(2_000));
        // Repetir não duplica regiões já criadas
        assert_eq!(apply_script_markers(&mut s, script), 0);
        // Um único desfazer remove ambas
        assert!(s.undo());
        assert!(s.project.regions.is_empty());
    }

    #[test]
    fn entradas_hostis_nao_entram_em_panico() {
        let p = Project::new_default();
        let huge = "palavra ".repeat(1000) + "\n";
        let big_script = huge.repeat(20);
        let rep = sync_script_to_project(&p, &big_script, f32::NAN);
        assert_eq!(rep.synced_lines, 0);
        assert_eq!(parse_script_lines("   ,,, ::: ...\n()\n").len(), 0);
        let clamped = clamp_script_text(&"é".repeat(MAX_SCRIPT_BYTES));
        assert!(clamped.len() <= MAX_SCRIPT_BYTES);
    }
}
