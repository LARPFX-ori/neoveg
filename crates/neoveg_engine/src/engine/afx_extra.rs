//! Efeitos de áudio complementares em sala limpa (*Clean Room*, `AGENTS.md` §2.3)
//! para paridade com a suíte nativa do VEGAS Pro (sem IA):
//!
//! 1. `DeEsser` — redução dinâmica de sibilância (sidechain passa-faixa 4–10 kHz)
//! 2. `Expander` — expansor descendente de faixa dinâmica
//! 3. `MultiBandDynamics` — compressor 3 bandas (Graves / Médios / Agudos)
//! 4. `WaveHammer` — compressor + maximizador/limiter de masterização
//! 5. `GraphicEq` — equalizador gráfico de 10 bandas ISO (31 Hz a 16 kHz)
//! 6. `ResonantFilter` — filtro biquad ressonante (LP / BP / HP)
//! 7. `SmoothEnhance` — suavização de agudos ásperos ou realce de presença
//! 8. `Flanger` — modulação por atraso curto com feedback
//! 9. `Phaser` — 4 estágios all-pass modulados por LFO com feedback
//! 10. `WahWah` — filtro passa-faixa ressonante modulado por LFO/envelope
//! 11. `Tremolo` — modulação de amplitude (AM / Tremolo estéreo)
//! 12. `Vibrato` — modulação de afinação via atraso fracionário
//! 13. `MultiTapDelay` — delay multi-tap / ping-pong estéreo com 3 taps
//! 14. `StereoWidener` — matriz Mid/Side com mono-bass
//! 15. `Dither` — TPDF 16/24-bit com *noise shaping* de 1ª ordem
//! 16. `PitchShiftFx` — deslocamento de afinação em semitons na cadeia FX

#![allow(clippy::needless_range_loop)]

use crate::model::{db_to_lin, lin_to_db, FxKind};
use std::f32::consts::TAU;

#[inline]
fn san(v: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    let f = if v.is_finite() { v } else { fallback };
    crate::util::clampf(f, lo, hi)
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    fn lowpass(f0: f32, q: f32, sr: f32) -> Self {
        let f = f0.clamp(15.0, sr * 0.45);
        let q = q.clamp(0.1, 20.0);
        let (sn, cs) = (TAU * f / sr).sin_cos();
        let alpha = sn / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - cs) * 0.5 / a0,
            b1: (1.0 - cs) / a0,
            b2: (1.0 - cs) * 0.5 / a0,
            a1: (-2.0 * cs) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn highpass(f0: f32, q: f32, sr: f32) -> Self {
        let f = f0.clamp(15.0, sr * 0.45);
        let q = q.clamp(0.1, 20.0);
        let (sn, cs) = (TAU * f / sr).sin_cos();
        let alpha = sn / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cs) * 0.5 / a0,
            b1: -(1.0 + cs) / a0,
            b2: (1.0 + cs) * 0.5 / a0,
            a1: (-2.0 * cs) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn bandpass(f0: f32, q: f32, sr: f32) -> Self {
        let f = f0.clamp(20.0, sr * 0.45);
        let q = q.clamp(0.2, 24.0);
        let (sn, cs) = (TAU * f / sr).sin_cos();
        let alpha = sn / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b1: 0.0,
            b2: -alpha / a0,
            a1: (-2.0 * cs) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn peaking(f0: f32, q: f32, gain_db: f32, sr: f32) -> Self {
        let f = f0.clamp(20.0, sr * 0.45);
        let q = q.clamp(0.2, 16.0);
        let a = 10.0_f32.powf(gain_db.clamp(-24.0, 24.0) / 40.0);
        let (sn, cs) = (TAU * f / sr).sin_cos();
        let alpha = sn / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cs) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cs) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    fn highshelf(f0: f32, gain_db: f32, sr: f32) -> Self {
        let f = f0.clamp(100.0, sr * 0.45);
        let a = 10.0_f32.powf(gain_db.clamp(-24.0, 24.0) / 40.0);
        let (sn, cs) = (TAU * f / sr).sin_cos();
        let alpha = sn * 0.5 * 2.0_f32.sqrt();
        let tsa = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * cs + tsa;
        Self {
            b0: a * ((a + 1.0) + (a - 1.0) * cs + tsa) / a0,
            b1: -2.0 * a * ((a - 1.0) + (a + 1.0) * cs) / a0,
            b2: a * ((a + 1.0) + (a - 1.0) * cs - tsa) / a0,
            a1: 2.0 * ((a - 1.0) - (a + 1.0) * cs) / a0,
            a2: ((a + 1.0) - (a - 1.0) * cs - tsa) / a0,
        }
    }

    #[inline]
    fn tick(&self, x: f32, s: &mut [f32; 4]) -> f32 {
        let y = self.b0 * x + self.b1 * s[0] + self.b2 * s[1] - self.a1 * s[2] - self.a2 * s[3];
        let y = if y.is_finite() { y } else { 0.0 };
        *s = [x, s[0], y, s[2]];
        y
    }
}

/// Estado DSP para os efeitos de áudio complementares do VEGAS Pro.
pub enum ExtraAfxState {
    DeEsser {
        sc: [[f32; 4]; 2],
        env: f32,
        band: [[f32; 4]; 2],
    },
    Expander {
        env: f32,
    },
    MultiBand {
        lp_lo: [[f32; 4]; 2],
        hp_lo: [[f32; 4]; 2],
        lp_hi: [[f32; 4]; 2],
        hp_hi: [[f32; 4]; 2],
        env: [f32; 3],
    },
    WaveHammer {
        comp_env: f32,
        lim_env: f32,
    },
    /// 10 bandas × 2 canais = 20 estados biquad.
    GraphicEq(Vec<[f32; 4]>),
    BiquadStereo([[f32; 4]; 2]),
    Flanger {
        buf: Vec<f32>,
        pos: usize,
        phase: f32,
    },
    Phaser {
        ap: [[f32; 4]; 2],
        fb: [f32; 2],
        phase: f32,
    },
    WahWah {
        bp: [[f32; 4]; 2],
        phase: f32,
        env: f32,
    },
    LfoPhase(f32),
    Vibrato {
        buf: Vec<f32>,
        pos: usize,
        phase: f32,
    },
    MultiTapDelay {
        buf: Vec<f32>,
        pos: usize,
    },
    StereoWidener {
        lp: [[f32; 4]; 2],
    },
    Dither {
        rng: u64,
        err: [f32; 2],
    },
    PitchShift {
        buf: Vec<f32>,
        write_pos: usize,
        phase: f32,
    },
}

impl ExtraAfxState {
    pub fn new(kind: FxKind, sr: u32) -> Option<Self> {
        let sr = sr.max(8000) as usize;
        Some(match kind {
            FxKind::DeEsser => Self::DeEsser {
                sc: [[0.0; 4]; 2],
                env: 0.0,
                band: [[0.0; 4]; 2],
            },
            FxKind::Expander => Self::Expander { env: 0.0 },
            FxKind::MultiBandDynamics => Self::MultiBand {
                lp_lo: [[0.0; 4]; 2],
                hp_lo: [[0.0; 4]; 2],
                lp_hi: [[0.0; 4]; 2],
                hp_hi: [[0.0; 4]; 2],
                env: [0.0; 3],
            },
            FxKind::WaveHammer => Self::WaveHammer {
                comp_env: 0.0,
                lim_env: 0.0,
            },
            FxKind::GraphicEq => Self::GraphicEq(vec![[0.0; 4]; 20]),
            FxKind::ResonantFilter | FxKind::SmoothEnhance => Self::BiquadStereo([[0.0; 4]; 2]),
            FxKind::Flanger => Self::Flanger {
                buf: vec![0.0; (sr / 20 + 16) * 2],
                pos: 0,
                phase: 0.0,
            },
            FxKind::Phaser => Self::Phaser {
                ap: [[0.0; 4]; 2],
                fb: [0.0; 2],
                phase: 0.0,
            },
            FxKind::WahWah => Self::WahWah {
                bp: [[0.0; 4]; 2],
                phase: 0.0,
                env: 0.0,
            },
            FxKind::Tremolo => Self::LfoPhase(0.0),
            FxKind::Vibrato => Self::Vibrato {
                buf: vec![0.0; (sr / 20 + 16) * 2],
                pos: 0,
                phase: 0.0,
            },
            FxKind::MultiTapDelay => Self::MultiTapDelay {
                buf: vec![0.0; (sr * 3 + 16) * 2],
                pos: 0,
            },
            FxKind::StereoWidener => Self::StereoWidener { lp: [[0.0; 4]; 2] },
            FxKind::Dither => Self::Dither {
                rng: 0x9E37_79B9_7F4A_7C15,
                err: [0.0; 2],
            },
            FxKind::PitchShiftFx => Self::PitchShift {
                buf: vec![0.0; (sr / 4 + 32) * 2],
                write_pos: 0,
                phase: 0.0,
            },
            _ => return None,
        })
    }
}

/// Bandas ISO de 10 faixas do EQ Gráfico (Hz).
const GRAPHIC_EQ_FREQS: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// Processa um bloco estéreo intercalado para os efeitos complementares de áudio.
pub fn process_extra(kind: FxKind, st: &mut ExtraAfxState, sr: u32, buf: &mut [f32], v: &[f32]) {
    let srf = sr.max(8000) as f32;
    let frames = buf.len() / 2;

    match (kind, st) {
        (FxKind::DeEsser, ExtraAfxState::DeEsser { sc, env, band }) => {
            let freq = san(
                v.first().copied().unwrap_or(6500.0),
                6500.0,
                3000.0,
                12000.0,
            );
            let thr = san(v.get(1).copied().unwrap_or(-22.0), -22.0, -60.0, 0.0);
            let max_red = san(v.get(2).copied().unwrap_or(10.0), 10.0, 0.0, 24.0);
            let bp = Biquad::bandpass(freq, 2.2, srf);
            let ca = (-1.0 / (0.002 * srf)).exp();
            let cr = (-1.0 / (0.060 * srf)).exp();

            for i in 0..frames {
                let xl = san(buf[i * 2], 0.0, -64.0, 64.0);
                let xr = san(buf[i * 2 + 1], 0.0, -64.0, 64.0);
                let sl = bp.tick(xl, &mut sc[0]);
                let sr_v = bp.tick(xr, &mut sc[1]);
                let det = sl.abs().max(sr_v.abs());
                let c = if det > *env { ca } else { cr };
                *env = det + (*env - det) * c;
                let lvl = lin_to_db(*env);
                let red_db = if lvl > thr {
                    ((lvl - thr) * 0.75).min(max_red)
                } else {
                    0.0
                };
                let atten = 1.0 - db_to_lin(-red_db);
                // Remove apenas a fração sibilante acima do limiar, preservando o restante do espectro.
                let bl = bp.tick(xl, &mut band[0]);
                let br = bp.tick(xr, &mut band[1]);
                buf[i * 2] = xl - bl * atten;
                buf[i * 2 + 1] = xr - br * atten;
            }
        }
        (FxKind::Expander, ExtraAfxState::Expander { env }) => {
            let thr = san(v.first().copied().unwrap_or(-36.0), -36.0, -80.0, 0.0);
            let ratio = san(v.get(1).copied().unwrap_or(2.0), 2.0, 1.0, 10.0);
            let att = san(v.get(2).copied().unwrap_or(5.0), 5.0, 0.5, 100.0);
            let rel = san(v.get(3).copied().unwrap_or(120.0), 120.0, 10.0, 2000.0);
            let ca = (-1.0 / (att * 0.001 * srf).max(1.0)).exp();
            let cr = (-1.0 / (rel * 0.001 * srf).max(1.0)).exp();

            for i in 0..frames {
                let xl = san(buf[i * 2], 0.0, -64.0, 64.0);
                let xr = san(buf[i * 2 + 1], 0.0, -64.0, 64.0);
                let x = xl.abs().max(xr.abs());
                let c = if x > *env { ca } else { cr };
                *env = x + (*env - x) * c;
                let lvl = lin_to_db(*env);
                let gr = if lvl < thr {
                    ((lvl - thr) * (ratio - 1.0)).max(-60.0)
                } else {
                    0.0
                };
                let g = db_to_lin(gr);
                buf[i * 2] = xl * g;
                buf[i * 2 + 1] = xr * g;
            }
        }
        (
            FxKind::MultiBandDynamics,
            ExtraAfxState::MultiBand {
                lp_lo,
                hp_lo,
                lp_hi,
                hp_hi,
                env,
            },
        ) => {
            let x_lo = san(v.first().copied().unwrap_or(250.0), 250.0, 60.0, 1000.0);
            let x_hi = san(v.get(1).copied().unwrap_or(3500.0), 3500.0, 1200.0, 12000.0);
            let thrs = [
                san(v.get(2).copied().unwrap_or(-18.0), -18.0, -60.0, 0.0),
                san(v.get(3).copied().unwrap_or(-18.0), -18.0, -60.0, 0.0),
                san(v.get(4).copied().unwrap_or(-18.0), -18.0, -60.0, 0.0),
            ];
            let ratio = san(v.get(5).copied().unwrap_or(3.0), 3.0, 1.0, 16.0);
            let makeup = db_to_lin(san(v.get(6).copied().unwrap_or(0.0), 0.0, -12.0, 24.0));

            let b_lp_lo = Biquad::lowpass(x_lo, 0.707, srf);
            let b_hp_lo = Biquad::highpass(x_lo, 0.707, srf);
            let b_lp_hi = Biquad::lowpass(x_hi, 0.707, srf);
            let b_hp_hi = Biquad::highpass(x_hi, 0.707, srf);
            let ca = (-1.0 / (0.010 * srf)).exp();
            let cr = (-1.0 / (0.120 * srf)).exp();

            for i in 0..frames {
                let mut bands_l = [0.0_f32; 3];
                let mut bands_r = [0.0_f32; 3];
                let xl = san(buf[i * 2], 0.0, -64.0, 64.0);
                let xr = san(buf[i * 2 + 1], 0.0, -64.0, 64.0);

                bands_l[0] = b_lp_lo.tick(xl, &mut lp_lo[0]);
                bands_r[0] = b_lp_lo.tick(xr, &mut lp_lo[1]);
                let rest_l = b_hp_lo.tick(xl, &mut hp_lo[0]);
                let rest_r = b_hp_lo.tick(xr, &mut hp_lo[1]);
                bands_l[1] = b_lp_hi.tick(rest_l, &mut lp_hi[0]);
                bands_r[1] = b_lp_hi.tick(rest_r, &mut lp_hi[1]);
                bands_l[2] = b_hp_hi.tick(rest_l, &mut hp_hi[0]);
                bands_r[2] = b_hp_hi.tick(rest_r, &mut hp_hi[1]);

                let mut out_l = 0.0_f32;
                let mut out_r = 0.0_f32;
                for b in 0..3 {
                    let peak = bands_l[b].abs().max(bands_r[b].abs());
                    let c = if peak > env[b] { ca } else { cr };
                    env[b] = peak + (env[b] - peak) * c;
                    let lvl = lin_to_db(env[b]);
                    let gr = if lvl > thrs[b] {
                        (thrs[b] - lvl) * (1.0 - 1.0 / ratio)
                    } else {
                        0.0
                    };
                    let g = db_to_lin(gr);
                    out_l += bands_l[b] * g;
                    out_r += bands_r[b] * g;
                }
                buf[i * 2] = out_l * makeup;
                buf[i * 2 + 1] = out_r * makeup;
            }
        }
        (FxKind::WaveHammer, ExtraAfxState::WaveHammer { comp_env, lim_env }) => {
            let comp_thr = san(v.first().copied().unwrap_or(-14.0), -14.0, -60.0, 0.0);
            let comp_ratio = san(v.get(1).copied().unwrap_or(3.0), 3.0, 1.0, 20.0);
            let boost = db_to_lin(san(v.get(2).copied().unwrap_or(4.0), 4.0, 0.0, 24.0));
            let ceiling = db_to_lin(san(v.get(3).copied().unwrap_or(-0.3), -0.3, -24.0, 0.0));
            let ca = (-1.0 / (0.008 * srf)).exp();
            let cr = (-1.0 / (0.100 * srf)).exp();
            let l_rel = (-1.0 / (0.050 * srf)).exp();

            for i in 0..frames {
                let xl = san(buf[i * 2], 0.0, -64.0, 64.0);
                let xr = san(buf[i * 2 + 1], 0.0, -64.0, 64.0);
                let peak = xl.abs().max(xr.abs());
                let c = if peak > *comp_env { ca } else { cr };
                *comp_env = peak + (*comp_env - peak) * c;
                let lvl = lin_to_db(*comp_env);
                let gr = if lvl > comp_thr {
                    (comp_thr - lvl) * (1.0 - 1.0 / comp_ratio)
                } else {
                    0.0
                };
                let cg = db_to_lin(gr) * boost;
                let ml = xl * cg;
                let mr = xr * cg;
                let mp = ml.abs().max(mr.abs());
                *lim_env = mp.max(*lim_env * l_rel);
                let lg = if *lim_env > ceiling && *lim_env > 1e-9 {
                    ceiling / *lim_env
                } else {
                    1.0
                };
                buf[i * 2] = (ml * lg).clamp(-ceiling, ceiling);
                buf[i * 2 + 1] = (mr * lg).clamp(-ceiling, ceiling);
            }
        }
        (FxKind::GraphicEq, ExtraAfxState::GraphicEq(states)) => {
            for (bi, &freq) in GRAPHIC_EQ_FREQS.iter().enumerate() {
                let gdb = san(v.get(bi).copied().unwrap_or(0.0), 0.0, -18.0, 18.0);
                if gdb.abs() < 0.02 || freq >= srf * 0.45 {
                    continue;
                }
                let bq = Biquad::peaking(freq, 1.4, gdb, srf);
                for ch in 0..2 {
                    let Some(s) = states.get_mut(bi * 2 + ch) else {
                        continue;
                    };
                    for i in 0..frames {
                        let x = san(buf[i * 2 + ch], 0.0, -64.0, 64.0);
                        buf[i * 2 + ch] = bq.tick(x, s);
                    }
                }
            }
        }
        (FxKind::ResonantFilter, ExtraAfxState::BiquadStereo(states)) => {
            let mode = san(v.first().copied().unwrap_or(0.0), 0.0, 0.0, 2.0).round() as u32;
            let cutoff = san(
                v.get(1).copied().unwrap_or(1200.0),
                1200.0,
                30.0,
                srf * 0.45,
            );
            let res = san(v.get(2).copied().unwrap_or(3.0), 3.0, 0.3, 18.0);
            let mix = san(v.get(3).copied().unwrap_or(1.0), 1.0, 0.0, 1.0);
            let bq = match mode {
                1 => Biquad::bandpass(cutoff, res, srf),
                2 => Biquad::highpass(cutoff, res, srf),
                _ => Biquad::lowpass(cutoff, res, srf),
            };
            for ch in 0..2 {
                for i in 0..frames {
                    let x = san(buf[i * 2 + ch], 0.0, -64.0, 64.0);
                    let y = bq.tick(x, &mut states[ch]);
                    buf[i * 2 + ch] = x * (1.0 - mix) + y * mix;
                }
            }
        }
        (FxKind::SmoothEnhance, ExtraAfxState::BiquadStereo(states)) => {
            let amt = san(v.first().copied().unwrap_or(0.0), 0.0, -100.0, 100.0);
            let freq = san(v.get(1).copied().unwrap_or(4000.0), 4000.0, 1000.0, 12000.0);
            let gdb = (amt / 100.0) * 12.0;
            let bq = Biquad::highshelf(freq, gdb, srf);
            for ch in 0..2 {
                for i in 0..frames {
                    let x = san(buf[i * 2 + ch], 0.0, -64.0, 64.0);
                    buf[i * 2 + ch] = bq.tick(x, &mut states[ch]);
                }
            }
        }
        (FxKind::Flanger, ExtraAfxState::Flanger { buf: d, pos, phase }) => {
            let len = (d.len() / 2).max(4);
            let rate = san(v.first().copied().unwrap_or(0.4), 0.4, 0.05, 8.0);
            let depth_ms = san(v.get(1).copied().unwrap_or(3.0), 3.0, 0.2, 10.0);
            let fb = san(v.get(2).copied().unwrap_or(0.45), 0.45, -0.9, 0.9);
            let mix = san(v.get(3).copied().unwrap_or(0.5), 0.5, 0.0, 1.0);
            let base = 0.0015 * srf;
            for i in 0..frames {
                for ch in 0..2 {
                    let x = san(buf[i * 2 + ch], 0.0, -64.0, 64.0);
                    let ph = *phase + ch as f32 * 0.25;
                    let lfo = 0.5 + 0.5 * (ph * TAU).sin();
                    let delay = (base + lfo * depth_ms * 0.001 * srf).clamp(1.0, (len - 2) as f32);
                    let mut rp = *pos as f32 - delay;
                    if rp < 0.0 {
                        rp += len as f32;
                    }
                    let i0 = rp as usize % len;
                    let i1 = (i0 + 1) % len;
                    let fr = rp.fract();
                    let y = d[i0 * 2 + ch] * (1.0 - fr) + d[i1 * 2 + ch] * fr;
                    d[*pos * 2 + ch] = (x + y * fb).clamp(-8.0, 8.0);
                    buf[i * 2 + ch] = x * (1.0 - mix * 0.5) + y * mix;
                }
                *pos = (*pos + 1) % len;
                *phase = (*phase + rate / srf).fract();
            }
        }
        (FxKind::Phaser, ExtraAfxState::Phaser { ap, fb, phase }) => {
            let rate = san(v.first().copied().unwrap_or(0.5), 0.5, 0.05, 8.0);
            let depth = san(v.get(1).copied().unwrap_or(0.75), 0.75, 0.0, 1.0);
            let fbk = san(v.get(2).copied().unwrap_or(0.4), 0.4, -0.85, 0.85);
            let mix = san(v.get(3).copied().unwrap_or(0.5), 0.5, 0.0, 1.0);
            for i in 0..frames {
                let lfo = 0.5 + 0.5 * (*phase * TAU).sin();
                let f0 = (250.0 + lfo * depth * 2800.0).clamp(100.0, srf * 0.4);
                let tan_w = (std::f32::consts::PI * f0 / srf).tan();
                let coeff = ((tan_w - 1.0) / (tan_w + 1.0)).clamp(-0.98, 0.98);
                for ch in 0..2 {
                    let x = san(buf[i * 2 + ch], 0.0, -64.0, 64.0);
                    let mut sig = x + fb[ch] * fbk;
                    for stage in 0..4 {
                        let y = -sig * coeff + ap[ch][stage];
                        ap[ch][stage] = y * coeff + sig;
                        sig = if y.is_finite() { y } else { 0.0 };
                    }
                    fb[ch] = sig.clamp(-4.0, 4.0);
                    buf[i * 2 + ch] = x * (1.0 - mix * 0.5) + sig * mix;
                }
                *phase = (*phase + rate / srf).fract();
            }
        }
        (FxKind::WahWah, ExtraAfxState::WahWah { bp, phase, env }) => {
            let rate = san(v.first().copied().unwrap_or(1.5), 1.5, 0.0, 10.0);
            let depth = san(v.get(1).copied().unwrap_or(0.8), 0.8, 0.0, 1.0);
            let res = san(v.get(2).copied().unwrap_or(4.0), 4.0, 0.8, 14.0);
            let mix = san(v.get(3).copied().unwrap_or(0.85), 0.85, 0.0, 1.0);
            let env_rel = (-1.0 / (0.080 * srf)).exp();
            for i in 0..frames {
                let xl = san(buf[i * 2], 0.0, -64.0, 64.0);
                let xr = san(buf[i * 2 + 1], 0.0, -64.0, 64.0);
                let mod_v = if rate > 0.01 {
                    0.5 + 0.5 * (*phase * TAU).sin()
                } else {
                    let pk = xl.abs().max(xr.abs());
                    *env = pk.max(*env * env_rel);
                    (*env * 4.0).clamp(0.0, 1.0)
                };
                let cutoff = (320.0 + mod_v * depth * 2600.0).clamp(120.0, srf * 0.42);
                let flt = Biquad::bandpass(cutoff, res, srf);
                let yl = flt.tick(xl, &mut bp[0]);
                let yr = flt.tick(xr, &mut bp[1]);
                buf[i * 2] = xl * (1.0 - mix) + yl * mix * 2.0;
                buf[i * 2 + 1] = xr * (1.0 - mix) + yr * mix * 2.0;
                *phase = (*phase + rate / srf).fract();
            }
        }
        (FxKind::Tremolo, ExtraAfxState::LfoPhase(phase)) => {
            let rate = san(v.first().copied().unwrap_or(4.0), 4.0, 0.1, 20.0);
            let depth = san(v.get(1).copied().unwrap_or(0.6), 0.6, 0.0, 1.0);
            let stereo = san(v.get(2).copied().unwrap_or(0.0), 0.0, 0.0, 1.0);
            for i in 0..frames {
                let gl = 1.0 - depth * (0.5 + 0.5 * (*phase * TAU).sin());
                let gr = 1.0 - depth * (0.5 + 0.5 * ((*phase + stereo * 0.5) * TAU).sin());
                buf[i * 2] = san(buf[i * 2], 0.0, -64.0, 64.0) * gl;
                buf[i * 2 + 1] = san(buf[i * 2 + 1], 0.0, -64.0, 64.0) * gr;
                *phase = (*phase + rate / srf).fract();
            }
        }
        (FxKind::Vibrato, ExtraAfxState::Vibrato { buf: d, pos, phase }) => {
            let len = (d.len() / 2).max(4);
            let rate = san(v.first().copied().unwrap_or(5.0), 5.0, 0.1, 16.0);
            let depth_ms = san(v.get(1).copied().unwrap_or(2.5), 2.5, 0.0, 12.0);
            let base = 0.008 * srf;
            for i in 0..frames {
                let lfo = (*phase * TAU).sin();
                let delay = (base + lfo * depth_ms * 0.001 * srf).clamp(1.0, (len - 2) as f32);
                let mut rp = *pos as f32 - delay;
                if rp < 0.0 {
                    rp += len as f32;
                }
                let i0 = rp as usize % len;
                let i1 = (i0 + 1) % len;
                let fr = rp.fract();
                for ch in 0..2 {
                    d[*pos * 2 + ch] = san(buf[i * 2 + ch], 0.0, -64.0, 64.0);
                    buf[i * 2 + ch] = d[i0 * 2 + ch] * (1.0 - fr) + d[i1 * 2 + ch] * fr;
                }
                *pos = (*pos + 1) % len;
                *phase = (*phase + rate / srf).fract();
            }
        }
        (FxKind::MultiTapDelay, ExtraAfxState::MultiTapDelay { buf: d, pos }) => {
            let len = (d.len() / 2).max(4);
            let t1 = ((san(v.first().copied().unwrap_or(180.0), 180.0, 10.0, 1500.0) * 0.001 * srf)
                as usize)
                .clamp(1, len - 1);
            let t2 = ((san(v.get(1).copied().unwrap_or(360.0), 360.0, 10.0, 2000.0) * 0.001 * srf)
                as usize)
                .clamp(1, len - 1);
            let t3 = ((san(v.get(2).copied().unwrap_or(540.0), 540.0, 10.0, 2500.0) * 0.001 * srf)
                as usize)
                .clamp(1, len - 1);
            let fb = san(v.get(3).copied().unwrap_or(0.35), 0.35, 0.0, 0.88);
            let mix = san(v.get(4).copied().unwrap_or(0.35), 0.35, 0.0, 1.0);
            for i in 0..frames {
                let xl = san(buf[i * 2], 0.0, -64.0, 64.0);
                let xr = san(buf[i * 2 + 1], 0.0, -64.0, 64.0);
                let r1 = (*pos + len - t1) % len;
                let r2 = (*pos + len - t2) % len;
                let r3 = (*pos + len - t3) % len;
                // Ping-pong distribuído entre L e R nos 3 taps.
                let wl = d[r1 * 2] * 0.7 + d[r2 * 2 + 1] * 0.55 + d[r3 * 2] * 0.4;
                let wr = d[r1 * 2 + 1] * 0.55 + d[r2 * 2] * 0.7 + d[r3 * 2 + 1] * 0.4;
                d[*pos * 2] = (xl + d[r2 * 2 + 1] * fb).clamp(-8.0, 8.0);
                d[*pos * 2 + 1] = (xr + d[r2 * 2] * fb).clamp(-8.0, 8.0);
                buf[i * 2] = xl * (1.0 - mix) + wl * mix;
                buf[i * 2 + 1] = xr * (1.0 - mix) + wr * mix;
                *pos = (*pos + 1) % len;
            }
        }
        (FxKind::StereoWidener, ExtraAfxState::StereoWidener { lp }) => {
            let width = san(v.first().copied().unwrap_or(1.3), 1.3, 0.0, 2.5);
            let mono_hz = san(v.get(1).copied().unwrap_or(120.0), 120.0, 0.0, 400.0);
            let bq = if mono_hz > 20.0 {
                Some(Biquad::lowpass(mono_hz, 0.707, srf))
            } else {
                None
            };
            for i in 0..frames {
                let xl = san(buf[i * 2], 0.0, -64.0, 64.0);
                let xr = san(buf[i * 2 + 1], 0.0, -64.0, 64.0);
                let (low_m, hi_l, hi_r) = if let Some(ref f) = bq {
                    let ll = f.tick(xl, &mut lp[0]);
                    let lr = f.tick(xr, &mut lp[1]);
                    (0.5 * (ll + lr), xl - ll, xr - lr)
                } else {
                    (0.0, xl, xr)
                };
                let mid = 0.5 * (hi_l + hi_r);
                let side = 0.5 * (hi_l - hi_r) * width;
                buf[i * 2] = low_m + mid + side;
                buf[i * 2 + 1] = low_m + mid - side;
            }
        }
        (FxKind::Dither, ExtraAfxState::Dither { rng, err }) => {
            let bits = san(v.first().copied().unwrap_or(16.0), 16.0, 8.0, 24.0).round() as u32;
            let shape = san(v.get(1).copied().unwrap_or(0.5), 0.5, 0.0, 1.0);
            let levels = 2.0_f32.powi((bits.saturating_sub(1)) as i32);
            let inv = 1.0 / levels;
            let mut next_u = || {
                *rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                ((*rng >> 40) as f32) / ((1u32 << 24) as f32)
            };
            for i in 0..frames {
                for ch in 0..2 {
                    let x = san(buf[i * 2 + ch], 0.0, -1.0, 1.0) - err[ch] * shape;
                    let tpdf = (next_u() - next_u()) * inv;
                    let q = ((x + tpdf) * levels).round() * inv;
                    err[ch] = (q - x).clamp(-inv * 4.0, inv * 4.0);
                    buf[i * 2 + ch] = q.clamp(-1.0, 1.0);
                }
            }
        }
        (
            FxKind::PitchShiftFx,
            ExtraAfxState::PitchShift {
                buf: d,
                write_pos,
                phase,
            },
        ) => {
            let len = (d.len() / 2).max(64);
            let semis = san(v.first().copied().unwrap_or(0.0), 0.0, -12.0, 12.0);
            let mix = san(v.get(1).copied().unwrap_or(1.0), 1.0, 0.0, 1.0);
            if semis.abs() < 0.01 {
                return;
            }
            let ratio = 2.0_f32.powf(semis / 12.0);
            let win = (srf * 0.045).clamp(256.0, (len - 4) as f32);
            let rate = (1.0 - ratio) / win;

            for i in 0..frames {
                for ch in 0..2 {
                    d[*write_pos * 2 + ch] = san(buf[i * 2 + ch], 0.0, -64.0, 64.0);
                }
                let p0 = *phase;
                let p1 = (*phase + 0.5).fract();
                let w0 = (p0 * std::f32::consts::PI).sin().powi(2);
                let w1 = 1.0 - w0;
                for ch in 0..2 {
                    let sample_at = |p: f32| {
                        let delay = (p * win).clamp(1.0, (len - 2) as f32);
                        let mut rp = *write_pos as f32 - delay;
                        if rp < 0.0 {
                            rp += len as f32;
                        }
                        let i0 = rp as usize % len;
                        let i1 = (i0 + 1) % len;
                        let fr = rp.fract();
                        d[i0 * 2 + ch] * (1.0 - fr) + d[i1 * 2 + ch] * fr
                    };
                    let wet = sample_at(p0) * w0 + sample_at(p1) * w1;
                    let dry = d[*write_pos * 2 + ch];
                    buf[i * 2 + ch] = dry * (1.0 - mix) + wet * mix;
                }
                *write_pos = (*write_pos + 1) % len;
                *phase = (*phase + rate).rem_euclid(1.0);
            }
        }
        _ => {}
    }
}
