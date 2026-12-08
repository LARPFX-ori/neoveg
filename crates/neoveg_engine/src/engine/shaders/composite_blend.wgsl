// Compositor GPU: 14 modos de mistura (BlendMode), Over, máscaras de trilha,
// camadas de ajuste e composição Estéreo 3D anáglifo (RGBA pré-multiplicado).

struct Params {
    // d[0] = (w, h, op, opacity_or_submode)
    d: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> top_buf: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst_buf: array<vec4<f32>>;

fn blend_channel(mode: u32, cb: f32, cs: f32) -> f32 {
    switch mode {
        case 0u: { return cs; }
        case 1u: { return min(cb + cs, 1.0); }
        case 2u: { return max(cb - cs, 0.0); }
        case 3u: { return cb * cs; }
        case 4u: { return cb + cs - cb * cs; }
        case 5u: {
            // Overlay = HardLight(cs, cb)
            if (cb <= 0.5) {
                return cs * 2.0 * cb;
            } else {
                let s = 2.0 * cb - 1.0;
                return cs + s - cs * s;
            }
        }
        case 6u: {
            // HardLight
            if (cs <= 0.5) {
                return cb * 2.0 * cs;
            } else {
                let s = 2.0 * cs - 1.0;
                return cb + s - cb * s;
            }
        }
        case 7u: { return max(cb, cs); }
        case 8u: { return min(cb, cs); }
        case 9u: { return abs(cb - cs); }
        case 10u: {
            if (cs >= 1.0) { return 1.0; }
            return min(cb / (1.0 - cs), 1.0);
        }
        case 11u: {
            if (cs <= 0.0) { return 0.0; }
            return 1.0 - min((1.0 - cb) / cs, 1.0);
        }
        case 12u: {
            let diff = cb - cs;
            return diff * diff;
        }
        default: { return cb; }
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
    let op_kind = u32(params.d[0].z);
    let param = params.d[0].w;
    let d = dst_buf[idx];
    let s_raw = top_buf[idx];

    // 0..=13: BlendMode::SourceAlpha .. BlendMode::Cut
    if (op_kind <= 13u) {
        let s = s_raw * param;
        let sa = s.w;
        if (sa <= 1e-6) {
            return;
        }
        if (op_kind == 0u) {
            let ia = 1.0 - sa;
            dst_buf[idx] = s + d * ia;
            return;
        }
        if (op_kind == 13u) {
            // Cut: remove alfa do fundo conforme a forma de top
            dst_buf[idx] = d * (1.0 - sa);
            return;
        }
        let da = d.w;
        let cs = s.xyz / sa;
        var cb = vec3<f32>(0.0);
        if (da > 1e-6) {
            cb = d.xyz / da;
        }
        let br = blend_channel(op_kind, cb.x, cs.x);
        let bg = blend_channel(op_kind, cb.y, cs.y);
        let bb = blend_channel(op_kind, cb.z, cs.z);
        let blended = vec3<f32>(br, bg, bb);
        let rgb = s.xyz * (1.0 - da) + d.xyz * (1.0 - sa) + sa * da * blended;
        let a = sa + da * (1.0 - sa);
        dst_buf[idx] = vec4<f32>(rgb, a);
        return;
    }

    // 14: apply_track_mask (param = TrackMaskMode 1..4)
    if (op_kind == 14u) {
        let mask_mode = u32(param);
        let luma = clamp(0.2126 * s_raw.x + 0.7152 * s_raw.y + 0.0722 * s_raw.z, 0.0, 1.0);
        let alpha = clamp(s_raw.w, 0.0, 1.0);
        var k = 1.0;
        if (mask_mode == 1u) {
            k = luma;
        } else if (mask_mode == 2u) {
            k = clamp(1.0 - luma, 0.0, 1.0);
        } else if (mask_mode == 3u) {
            k = alpha;
        } else if (mask_mode == 4u) {
            k = clamp(1.0 - alpha, 0.0, 1.0);
        }
        dst_buf[idx] = d * k;
        return;
    }

    // 15: mistura linear para camada/evento de ajuste: dst += (top - dst) * op
    if (op_kind == 15u) {
        dst_buf[idx] = d + (s_raw - d) * param;
        return;
    }

    // 16: Estéreo 3D Anáglifo Vermelho/Ciano (dst = left, top = right)
    if (op_kind == 16u) {
        dst_buf[idx] = vec4<f32>(d.x, s_raw.y, s_raw.z, max(d.w, s_raw.w));
        return;
    }
}
