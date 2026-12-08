//! Identificadores únicos e curvas/keyframes/fades usados por timeline,
//! envelopes, Pan/Crop e Track Motion.

use crate::ease::{self, EaseKey, KeyEase};
use crate::time::Ticks;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

pub type Id = u64;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Ids criados por esta thread (o contador global também anda pelas outras).
    static IDS_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn new_id() -> Id {
    IDS_HERE.with(|c| c.set(c.get().wrapping_add(1)));
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Quantos ids esta thread já criou. Para conferir que uma operação não
/// criou nenhum (§3.1) sem depender das outras threads, que também criam ids.
pub fn ids_created_on_this_thread() -> u64 {
    IDS_HERE.with(std::cell::Cell::get)
}

/// Garante que os próximos ids gerados sejam maiores que `max`.
pub fn bump_ids(max: Id) {
    NEXT_ID.fetch_max(max + 1, Ordering::Relaxed);
}

/// Tipos de curva de fade / segmento de envelope (Linear, Fast, Slow, Smooth,
/// Sharp e Hold, como no VEGAS Pro).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Curve {
    #[default]
    Linear,
    Fast,
    Slow,
    Smooth,
    Sharp,
    Hold,
}

impl Curve {
    pub const ALL: [Curve; 6] = [
        Curve::Linear,
        Curve::Fast,
        Curve::Slow,
        Curve::Smooth,
        Curve::Sharp,
        Curve::Hold,
    ];

    pub fn name_in(self, lang: crate::i18n::Language) -> &'static str {
        let pt = match self {
            Curve::Linear => "Linear",
            Curve::Fast => "Rápida",
            Curve::Slow => "Lenta",
            Curve::Smooth => "Suave",
            Curve::Sharp => "Abrupta",
            Curve::Hold => "Manter",
        };
        crate::i18n::tr(lang, pt)
    }

    pub fn name(self) -> &'static str {
        self.name_in(crate::i18n::Language::PtBr)
    }

    /// Mapeia `x` em `[0, 1]` para `y` em `[0, 1]` segundo a curva.
    pub fn shape(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Curve::Linear => x,
            Curve::Fast => 1.0 - (1.0 - x) * (1.0 - x) * (1.0 - x),
            Curve::Slow => x * x * x,
            Curve::Smooth => x * x * (3.0 - 2.0 * x),
            Curve::Sharp => {
                let s = x * x * (3.0 - 2.0 * x);
                2.0 * x - s
            }
            Curve::Hold => {
                if x >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

pub trait Lerp: Clone {
    fn lerp(&self, other: &Self, t: f32) -> Self;

    /// Valor numérico único da propriedade, quando ela tem um só número.
    /// Permite que o gráfico de velocidade e o Bézier automático usem a
    /// variação real; propriedades compostas (posição, recorte) devolvem
    /// `None` e são tratadas por fração do trecho.
    fn ease_scalar(&self) -> Option<f32> {
        None
    }
}

impl Lerp for f32 {
    fn lerp(&self, other: &Self, t: f32) -> Self {
        self + (other - self) * t
    }

    fn ease_scalar(&self) -> Option<f32> {
        Some(*self)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyframe<T> {
    /// Tempo local em ticks relativo ao início do evento (ou da timeline,
    /// para track motion).
    pub t: Ticks,
    pub value: T,
    #[serde(default)]
    pub curve: Curve,
    /// Interpolação temporal Bézier (velocidade e influência das alças).
    /// `None` usa só a `curve` do VEGAS; projetos antigos não têm o campo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<KeyEase>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyframes<T> {
    pub keys: Vec<Keyframe<T>>,
}

impl<T: Lerp + Default> Default for Keyframes<T> {
    fn default() -> Self {
        Keyframes {
            keys: vec![Keyframe {
                t: Ticks::ZERO,
                value: T::default(),
                curve: Curve::Smooth,
                ease: None,
            }],
        }
    }
}

impl<T: Lerp + Default> Keyframes<T> {
    pub fn eval(&self, t: Ticks) -> T {
        if self.keys.is_empty() {
            return T::default();
        }
        if t <= self.keys[0].t {
            return self.keys[0].value.clone();
        }
        let eased = self.has_ease();
        for (i, w) in self.keys.windows(2).enumerate() {
            let (a, b) = (&w[0], &w[1]);
            if t >= a.t && t < b.t {
                let x = Ticks::lerp_factor(t, a.t, b.t);
                let u = if eased {
                    // propriedades compostas não ultrapassam os quadros-chave
                    let u = ease::segment_progress(&self.ease_keys(), i, a.curve, x);
                    if a.value.ease_scalar().is_some() {
                        u.clamp(-1.0, 2.0)
                    } else {
                        u.clamp(0.0, 1.0)
                    }
                } else {
                    a.curve.shape(x)
                };
                return a.value.lerp(&b.value, u);
            }
        }
        self.keys
            .last()
            .map(|k| k.value.clone())
            .unwrap_or_default()
    }

    /// Insere ou substitui o keyframe no tempo `t` (tolerância de meio quadro).
    pub fn set(&mut self, t: Ticks, value: T, tol: Ticks) {
        if let Some(k) = self.keys.iter_mut().find(|k| k.t.abs_diff(t) <= tol) {
            k.value = value;
            return;
        }
        let curve = self.keys.first().map(|k| k.curve).unwrap_or(Curve::Smooth);
        self.keys.push(Keyframe {
            t,
            value,
            curve,
            ease: None,
        });
        self.keys.sort_by_key(|k| k.t);
    }

    /// Algum quadro-chave usa interpolação temporal Bézier.
    pub fn has_ease(&self) -> bool {
        self.keys.iter().any(|k| k.ease.is_some())
    }

    /// Visão dos quadros-chave para o resolvedor de alças Bézier.
    pub fn ease_keys(&self) -> Vec<EaseKey> {
        self.keys
            .iter()
            .map(|k| EaseKey {
                t: k.t,
                scalar: k.value.ease_scalar(),
                ease: k.ease,
            })
            .collect()
    }

    /// Grava a interpolação Bézier do quadro-chave `i` (`None` volta à curva
    /// do VEGAS). No Bézier contínuo, `edited_out` diz qual alça foi mexida
    /// e a outra é ajustada para manter a velocidade. Índice inválido: `false`.
    pub fn set_ease(&mut self, i: usize, ease: Option<KeyEase>, edited_out: bool) -> bool {
        let keys = self.ease_keys();
        let Some(k) = self.keys.get_mut(i) else {
            return false;
        };
        k.ease = ease.map(|e| ease::enforce_continuous(&keys, i, e, edited_out));
        if k.ease.is_some() && k.curve == Curve::Hold {
            k.curve = Curve::Smooth;
        }
        true
    }

    pub fn is_identity(&self) -> bool
    where
        T: PartialEq,
    {
        self.keys.iter().all(|k| k.value == T::default())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Fade {
    pub len: Ticks,
    #[serde(default)]
    pub curve: Curve,
}
