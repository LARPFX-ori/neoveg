//! Busca por digitação nas listas (Explorer, Mídia do Projeto, Efeitos de
//! Vídeo, Transições, Geradores de Mídia): com o painel em foco, digitar as
//! primeiras letras de um nome seleciona o item, como nas listas do Windows e
//! do VEGAS Pro. Uma pausa de 1 s recomeça a palavra.

use crate::dock::DockPane;
use crate::DockTab;
use std::time::{Duration, Instant};

const RESET_AFTER: Duration = Duration::from_secs(1);
const MAX_LEN: usize = 64;

#[derive(Default)]
pub(crate) struct TypeAhead {
    text: String,
    last: Option<Instant>,
    /// Há letras novas que o painel em foco ainda não usou.
    fresh: bool,
}

impl TypeAhead {
    /// Soma letras digitadas; depois de uma pausa, começa de novo.
    pub(crate) fn push(&mut self, s: &str) {
        let now = Instant::now();
        if self
            .last
            .is_none_or(|t| now.duration_since(t) > RESET_AFTER)
        {
            self.text.clear();
        }
        for c in s.chars().flat_map(char::to_lowercase) {
            if self.text.chars().count() < MAX_LEN {
                self.text.push(c);
            }
        }
        self.last = Some(now);
        self.fresh = true;
    }

    /// O prefixo digitado, uma vez só por digitação.
    pub(crate) fn take(&mut self) -> Option<String> {
        std::mem::take(&mut self.fresh).then(|| self.text.clone())
    }
}

/// Painéis de lista que usam a busca por digitação.
pub(crate) fn is_list_pane(p: Option<DockPane>) -> bool {
    matches!(
        p,
        Some(DockPane::Tab(
            DockTab::Explorer
                | DockTab::ProjectMedia
                | DockTab::VideoFx
                | DockTab::Transitions
                | DockTab::Generators
        ))
    )
}

/// O primeiro item cujo nome começa com `prefix` (sem diferenciar
/// maiúsculas); sem nenhum, o primeiro que contém o texto.
pub(crate) fn first_match<T, S: AsRef<str>>(
    items: impl IntoIterator<Item = (T, S)>,
    prefix: &str,
) -> Option<T> {
    if prefix.is_empty() {
        return None;
    }
    let mut contains = None;
    for (item, name) in items {
        let name = name.as_ref().to_lowercase();
        if name.starts_with(prefix) {
            return Some(item);
        }
        if contains.is_none() && name.contains(prefix) {
            contains = Some(item);
        }
    }
    contains
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acha_pelo_comeco_do_nome_e_depois_pelo_meio() {
        let items = [
            (1, "Desfoque gaussiano"),
            (2, "Brilho"),
            (3, "Brilho suave"),
        ];
        assert_eq!(first_match(items, "bri"), Some(2));
        assert_eq!(first_match(items, "brilho s"), Some(3));
        assert_eq!(
            first_match(items, "gauss"),
            Some(1),
            "pelo meio, se ninguém começa assim"
        );
        assert_eq!(first_match(items, "x"), None);
        assert_eq!(first_match(items, ""), None);
    }

    #[test]
    fn letras_somam_e_cada_digitacao_e_usada_uma_vez() {
        let mut t = TypeAhead::default();
        assert_eq!(t.take(), None);
        t.push("B");
        t.push("r");
        assert_eq!(t.take().as_deref(), Some("br"));
        assert_eq!(t.take(), None, "já foi usada");
        t.last = Instant::now().checked_sub(Duration::from_secs(2));
        t.push("d");
        assert_eq!(t.take().as_deref(), Some("d"), "a pausa recomeça");
    }
}
