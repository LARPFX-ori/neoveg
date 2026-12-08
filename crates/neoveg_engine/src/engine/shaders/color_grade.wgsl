// Pipeline GPU de Correção de Cor e Gradação (ColorCorrector + ColorGradeCurves
// completo com Utilitários, Rodas RL, Curvas RGB via LUT 256, 6 bandas HSL e
// LUTs integradas, além de BrightnessContrast, HslAdjust, Levels, BlackWhite,
// Sepia, Invert, Posterize, Colorize, WhiteBalance, ColorBalance,
// SaturationAdjust, ChannelBlend, GradientMap, Threshold e FadeToColor).

struct Params {
    // d[0] = (w, h, op, extra_flags)
    // d[1..15] = parâmetros específicos da operação
    d: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> params: Params;
// LUT 256x4: x=master, y=red, z=green, w=blue (para ColorGradeCurves)
@group(0) @binding(1) var<storage, read> curve_lut: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> frame_buf: array<vec4<f32>>;

fn luma(c: vec3<f32>) -> f32 {
    return 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
}

fn sstep(a: f32, b: f32, x: f32) -> f32 {
    if (abs(b - a) < 1e-9) {
        if (x < a) { return 0.0; }
        return 1.0;
    }
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn saturate_c(c: vec3<f32>, s: f32) -> vec3<f32> {
    let l = luma(c);
    return vec3<f32>(l) + (c - vec3<f32>(l)) * s;
}

fn rem1(x: f32) -> f32 {
    return x - floor(x);
}

fn rgb_to_hsl(c_in: vec3<f32>) -> vec3<f32> {
    let c = clamp(c_in, vec3<f32>(0.0), vec3<f32>(1.0));
    let mx = max(c.x, max(c.y, c.z));
    let mn = min(c.x, min(c.y, c.z));
    let l = (mx + mn) * 0.5;
    let d = mx - mn;
    if (d <= 1e-5) {
        return vec3<f32>(0.0, 0.0, l);
    }
    var s = 0.0;
    if (l > 0.5) {
        s = d / max(2.0 - mx - mn, 1e-5);
    } else {
        s = d / max(mx + mn, 1e-5);
    }
    var h = 0.0;
    if (abs(mx - c.x) < 1e-6) {
        var off = 0.0;
        if (c.y < c.z) { off = 6.0; }
        h = (c.y - c.z) / d + off;
    } else if (abs(mx - c.y) < 1e-6) {
        h = (c.z - c.x) / d + 2.0;
    } else {
        h = (c.x - c.y) / d + 4.0;
    }
    h = rem1(h / 6.0);
    return vec3<f32>(h, clamp(s, 0.0, 1.0), clamp(l, 0.0, 1.0));
}

fn hue2rgb(p: f32, q: f32, t_in: f32) -> f32 {
    let t = rem1(t_in);
    if (t < 1.0 / 6.0) { return p + (q - p) * 6.0 * t; }
    if (t < 0.5) { return q; }
    if (t < 2.0 / 3.0) { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
    return p;
}

fn hsl_to_rgb(hsl: vec3<f32>) -> vec3<f32> {
    let h = hsl.x;
    let s = hsl.y;
    let l = hsl.z;
    if (s <= 1e-5) {
        return vec3<f32>(l);
    }
    var q = 0.0;
    if (l < 0.5) {
        q = l * (1.0 + s);
    } else {
        q = l + s - l * s;
    }
    let p = 2.0 * l - q;
    return vec3<f32>(
        hue2rgb(p, q, h + 1.0 / 3.0),
        hue2rgb(p, q, h),
        hue2rgb(p, q, h - 1.0 / 3.0),
    );
}

fn s_curve(v: f32, strg: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0);
    let s = x * x * (3.0 - 2.0 * x);
    return x + (s - x) * strg;
}

fn eval_builtin_lut(kind: u32, rgb: vec3<f32>) -> vec3<f32> {
    if (kind == 1u) {
        // builtin:rec709
        let v = clamp(rgb * 1.12 - vec3<f32>(0.06), vec3<f32>(0.0), vec3<f32>(1.0));
        return saturate_c(vec3<f32>(s_curve(v.x, 0.75), s_curve(v.y, 0.75), s_curve(v.z, 0.75)), 1.15);
    }
    if (kind == 2u) {
        // builtin:teal_orange
        let l = luma(rgb);
        let hi = sstep(0.35, 0.85, l);
        let sh = 1.0 - hi;
        return vec3<f32>(
            s_curve(clamp(rgb.x + hi * 0.08 - sh * 0.07, 0.0, 1.0), 0.45),
            s_curve(clamp(rgb.y + hi * 0.02 + sh * 0.02, 0.0, 1.0), 0.45),
            s_curve(clamp(rgb.z - hi * 0.09 + sh * 0.08, 0.0, 1.0), 0.45),
        );
    }
    if (kind == 3u) {
        // builtin:film_cool
        return vec3<f32>(
            clamp(s_curve(rgb.x, 0.35) * 0.94 + 0.02, 0.0, 1.0),
            clamp(s_curve(rgb.y, 0.35) * 0.98 + 0.03, 0.0, 1.0),
            clamp(s_curve(rgb.z, 0.35) * 1.04 + 0.05, 0.0, 1.0),
        );
    }
    if (kind == 4u) {
        // builtin:mono_film
        let y = s_curve(clamp(0.299 * rgb.x + 0.587 * rgb.y + 0.114 * rgb.z, 0.0, 1.0), 0.65);
        return vec3<f32>(y);
    }
    return rgb;
}

fn sample_curve(ch: u32, x: f32) -> f32 {
    let f = clamp(x, 0.0, 1.0) * 255.0;
    let i0 = u32(floor(f));
    let i1 = min(i0 + 1u, 255u);
    let t = f - f32(i0);
    let v0 = curve_lut[i0];
    let v1 = curve_lut[i1];
    switch ch {
        case 0u: { return mix(v0.x, v1.x, t); }
        case 1u: { return mix(v0.y, v1.y, t); }
        case 2u: { return mix(v0.z, v1.z, t); }
        default: { return mix(v0.w, v1.w, t); }
    }
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u32(params.d[0].x);
    let h = u32(params.d[0].y);
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let idx = gid.y * w + gid.x;
    let op = u32(params.d[0].z);
    let p = frame_buf[idx];

    // op 15: FadeToColor (opera direto no pré-multiplicado)
    if (op == 15u) {
        let fade_val = params.d[1].x;
        let k = params.d[1].y;
        let rgb = p.xyz + (vec3<f32>(fade_val * p.w) - p.xyz) * k;
        frame_buf[idx] = vec4<f32>(rgb, p.w);
        return;
    }

    let a = p.w;
    if (a <= 1e-6) {
        return;
    }
    let inv_a = 1.0 / a;
    var x = p.xyz * inv_a;
    var c = x;

    switch op {
        case 0u: {
            // BrightnessContrast: d[1] = (b, k, 0, 0)
            let b = params.d[1].x;
            let k = params.d[1].y;
            c = (x - vec3<f32>(0.5)) * k + vec3<f32>(0.5 + b);
        }
        case 1u: {
            // HslAdjust: d[1..3] = hue_mat rows, d[4] = (apply_hue, sat, light, 0)
            if (params.d[4].x > 0.5) {
                c = vec3<f32>(
                    dot(params.d[1].xyz, x),
                    dot(params.d[2].xyz, x),
                    dot(params.d[3].xyz, x),
                );
            }
            c = saturate_c(c, params.d[4].y);
            let l = params.d[4].z;
            if (l >= 0.0) {
                c = mix(c, vec3<f32>(1.0), l);
            } else {
                c = mix(c, vec3<f32>(0.0), -l);
            }
        }
        case 2u: {
            // ColorCorrector + ColorGradeCurves
            // d[1] = (lift, ig, gain, sat)
            // d[2] = (temp, tint, cg_flags, builtin_lut_kind)
            //   cg_flags bits: 1=utility, 2=rl, 4=curves, 8=hsl_bands
            // d[3] = (exp_mul, con_mul, cg_temp, cg_tint)
            // d[4] = (cg_sat, rl_lo, rl_hi, lut_strength)
            // d[5] = rl_shadows, d[6] = rl_midtones, d[7] = rl_highlights, d[8] = rl_offset
            // d[9..14] = hsl_bands[0..6] (dh, ds, dl, 0)
            let lift = params.d[1].x;
            let ig = params.d[1].y;
            let gain = params.d[1].z;
            let sat = params.d[1].w;
            let temp = params.d[2].x;
            let tint = params.d[2].y;
            let cg_flags = u32(params.d[2].z);
            let lut_kind = u32(params.d[2].w);

            let y = gain * (x + vec3<f32>(lift) * (vec3<f32>(1.0) - x));
            c = vec3<f32>(
                pow(max(y.x, 0.0), ig),
                pow(max(y.y, 0.0), ig),
                pow(max(y.z, 0.0), ig),
            );
            c.x = c.x + temp * 0.1;
            c.z = c.z - temp * 0.1;
            c.y = c.y + tint * 0.1;
            c = saturate_c(c, sat);

            if ((cg_flags & 1u) != 0u) {
                let exp_mul = params.d[3].x;
                let con_mul = params.d[3].y;
                let cgt = params.d[3].z;
                let cgti = params.d[3].w;
                let cgs = params.d[4].x;
                c = clamp((c * exp_mul - vec3<f32>(0.5)) * con_mul + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
                c.x = clamp(c.x * (1.0 + cgt * 0.25 + cgti * 0.1), 0.0, 1.0);
                c.y = clamp(c.y * (1.0 - cgti * 0.2), 0.0, 1.0);
                c.z = clamp(c.z * (1.0 - cgt * 0.25 + cgti * 0.1), 0.0, 1.0);
                if (abs(cgs - 1.0) > 1e-4) {
                    c = saturate_c(c, cgs);
                }
            }
            if ((cg_flags & 2u) != 0u) {
                let lum = clamp(luma(c), 0.0, 1.0);
                let lo = params.d[4].y;
                let hi = params.d[4].z;
                let w_sh = 1.0 - sstep(lo * 0.4, lo, lum);
                let w_hi = sstep(hi, min(hi + (1.0 - hi) * 0.6, 1.0), lum);
                let w_mid = max(1.0 - w_sh - w_hi, 0.0);
                let d_sh = (params.d[5].xyz + vec3<f32>(params.d[5].w)) * (0.35 * w_sh);
                let d_mid = (params.d[6].xyz + vec3<f32>(params.d[6].w)) * (0.35 * w_mid);
                let d_hi = (params.d[7].xyz + vec3<f32>(params.d[7].w)) * (0.35 * w_hi);
                let d_off = (params.d[8].xyz + vec3<f32>(params.d[8].w)) * 0.35;
                c = clamp(c + d_sh + d_mid + d_hi + d_off, vec3<f32>(0.0), vec3<f32>(1.0));
            }
            if ((cg_flags & 4u) != 0u) {
                // Curva mestre + R/G/B pré-amostradas em curve_lut
                let m0 = sample_curve(0u, c.x);
                let m1 = sample_curve(0u, c.y);
                let m2 = sample_curve(0u, c.z);
                c = vec3<f32>(
                    sample_curve(1u, m0),
                    sample_curve(2u, m1),
                    sample_curve(3u, m2),
                );
            }
            if ((cg_flags & 8u) != 0u) {
                var hsl = rgb_to_hsl(c);
                if (hsl.y > 1e-3) {
                    var dh = 0.0;
                    var ds = 0.0;
                    var dl = 0.0;
                    for (var bi: u32 = 0u; bi < 6u; bi = bi + 1u) {
                        let center = f32(bi) / 6.0;
                        var dist = abs(hsl.x - center);
                        if (dist > 0.5) { dist = 1.0 - dist; }
                        let bw = max(1.0 - dist * 6.0, 0.0);
                        if (bw > 0.0) {
                            let band = params.d[9u + bi];
                            dh = dh + band.x * bw;
                            ds = ds + band.y * bw;
                            dl = dl + band.z * bw;
                        }
                    }
                    if (abs(dh) > 1e-4 || abs(ds) > 1e-4 || abs(dl) > 1e-4) {
                        hsl.x = rem1(hsl.x + dh);
                        hsl.y = clamp(hsl.y * (1.0 + ds), 0.0, 1.0);
                        hsl.z = clamp(hsl.z + dl * 0.5, 0.0, 1.0);
                        c = hsl_to_rgb(hsl);
                    }
                }
            }
            let strg = params.d[4].w;
            if (lut_kind > 0u && strg > 1e-4) {
                let mapped = eval_builtin_lut(lut_kind, c);
                c = mix(c, mapped, strg);
            }
        }
        case 3u: {
            // Levels: d[1] = (il, span, ig, ol), d[2] = (oh, 0, 0, 0)
            let il = params.d[1].x;
            let span = params.d[1].y;
            let ig = params.d[1].z;
            let ol = params.d[1].w;
            let oh = params.d[2].x;
            let u = clamp((x - vec3<f32>(il)) / span, vec3<f32>(0.0), vec3<f32>(1.0));
            c = vec3<f32>(pow(u.x, ig), pow(u.y, ig), pow(u.z, ig)) * (oh - ol) + vec3<f32>(ol);
        }
        case 4u: {
            // BlackWhite
            let l = luma(x);
            c = mix(x, vec3<f32>(l), params.d[1].x);
        }
        case 5u: {
            // Sepia
            let s = vec3<f32>(
                0.393 * x.x + 0.769 * x.y + 0.189 * x.z,
                0.349 * x.x + 0.686 * x.y + 0.168 * x.z,
                0.272 * x.x + 0.534 * x.y + 0.131 * x.z,
            );
            c = mix(x, s, params.d[1].x);
        }
        case 6u: {
            // Invert
            c = mix(x, vec3<f32>(1.0) - x, params.d[1].x);
        }
        case 7u: {
            // Posterize
            let nm1 = params.d[1].x;
            c = round(x * nm1) / nm1;
        }
        case 8u: {
            // Colorize: d[1] = (col.r, col.g, col.b, amt)
            let l = luma(x);
            let tinted = params.d[1].xyz * (l * 1.5);
            c = mix(x, tinted, params.d[1].w);
        }
        case 9u: {
            // WhiteBalance: d[1] = (gain.r, gain.g, gain.b, amt)
            c = mix(x, x * params.d[1].xyz, params.d[1].w);
        }
        case 10u: {
            // ColorBalance: d[1] = (cr*0.25, mg*0.25, yb*0.25, keep_luma)
            c = x + params.d[1].xyz;
            if (params.d[1].w > 0.5) {
                let d_l = luma(x) - luma(c);
                c = c + vec3<f32>(d_l);
            }
        }
        case 11u: {
            // SaturationAdjust: d[1] = (all, lo, hi, 0)
            let l = clamp(luma(x), 0.0, 1.0);
            let s = params.d[1].x * (params.d[1].y + (params.d[1].z - params.d[1].y) * sstep(0.0, 1.0, l));
            c = saturate_c(x, s);
        }
        case 12u: {
            // ChannelBlend: d[1..3] = 3x3 matrix rows
            c = vec3<f32>(
                dot(params.d[1].xyz, x),
                dot(params.d[2].xyz, x),
                dot(params.d[3].xyz, x),
            );
        }
        case 13u: {
            // GradientMap: d[1] = dark, d[2] = light, d[3].x = amt
            let l = clamp(luma(x), 0.0, 1.0);
            c = mix(x, mix(params.d[1].xyz, params.d[2].xyz, l), params.d[3].x);
        }
        case 14u: {
            // Threshold: d[1] = (thr, soft, 0, 0)
            let k = sstep(params.d[1].x - params.d[1].y, params.d[1].x + params.d[1].y, luma(x));
            c = vec3<f32>(k);
        }
        default: {}
    }

    let cl = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * a;
    frame_buf[idx] = vec4<f32>(cl, a);
}
