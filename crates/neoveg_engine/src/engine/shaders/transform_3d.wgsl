// Transformações geométricas GPU:
// - mode 0: Homografia 3x3 inversa (Track Motion 2D, Track Motion 3D perspectiva,
//           Corner Pin 4 pontos, Estabilização afim) sobre Frame f32x4.
// - mode 1: Pan/Crop completo com descompactação RGBA8 -> pré-multiplicado f32
//           na GPU e superamostragem 2x2 em reduções fortes.

struct Params {
    // mode 0 (Frame f32x4 -> Frame f32x4):
    //   d[0] = (dst_w, dst_h, src_w, src_h)
    //   d[1] = (h00, h01, h02, off_x)
    //   d[2] = (h10, h11, h12, off_y)
    //   d[3] = (h20, h21, h22, flags)  // flags bit 0: clamp_coords, bit 1: strict_01_bounds
    //   d[4] = (scale_u, scale_v, 0, 0)
    //
    // mode 1 (RgbaImage packed u32 -> Frame f32x4):
    //   d[0] = (dst_w, dst_h, src_w, src_h)
    //   d[1] = (fx0, fy0, sx_scale, sy_scale)
    //   d[2] = (size_x, size_y, ccx, ccy)
    //   d[3] = (cs, sn, taps, identity_fast)
    d: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> src_f32: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> src_u32: array<u32>;
@group(0) @binding(3) var<storage, read_write> dst_buf: array<vec4<f32>>;

fn get_f32(x: i32, y: i32, sw: i32, sh: i32) -> vec4<f32> {
    if (x < 0 || y < 0 || x >= sw || y >= sh) {
        return vec4<f32>(0.0);
    }
    return src_f32[u32(y) * u32(sw) + u32(x)];
}

fn sample_f32(x: f32, y: f32, sw: i32, sh: i32) -> vec4<f32> {
    let fx = x - 0.5;
    let fy = y - 0.5;
    let x0f = floor(fx);
    let y0f = floor(fy);
    let ax = fx - x0f;
    let ay = fy - y0f;
    let x0 = i32(x0f);
    let y0 = i32(y0f);
    let p00 = get_f32(x0, y0, sw, sh);
    let p10 = get_f32(x0 + 1, y0, sw, sh);
    let p01 = get_f32(x0, y0 + 1, sw, sh);
    let p11 = get_f32(x0 + 1, y0 + 1, sw, sh);
    let a = mix(p00, p10, ax);
    let b = mix(p01, p11, ax);
    return mix(a, b, ay);
}

fn unpack_rgba8_premul(packed: u32) -> vec4<f32> {
    let r = f32(packed & 255u) / 255.0;
    let g = f32((packed >> 8u) & 255u) / 255.0;
    let b = f32((packed >> 16u) & 255u) / 255.0;
    let a = f32((packed >> 24u) & 255u) / 255.0;
    return vec4<f32>(r * a, g * a, b * a, a);
}

fn get_u8(x: i32, y: i32, sw: i32, sh: i32) -> vec4<f32> {
    if (x < 0 || y < 0 || x >= sw || y >= sh) {
        return vec4<f32>(0.0);
    }
    return unpack_rgba8_premul(src_u32[u32(y) * u32(sw) + u32(x)]);
}

fn sample_u8(x: f32, y: f32, sw: i32, sh: i32) -> vec4<f32> {
    let fx = x - 0.5;
    let fy = y - 0.5;
    let x0f = floor(fx);
    let y0f = floor(fy);
    let ax = fx - x0f;
    let ay = fy - y0f;
    let x0 = i32(x0f);
    let y0 = i32(y0f);
    let p00 = get_u8(x0, y0, sw, sh);
    let p10 = get_u8(x0 + 1, y0, sw, sh);
    let p01 = get_u8(x0, y0 + 1, sw, sh);
    let p11 = get_u8(x0 + 1, y0 + 1, sw, sh);
    let a = mix(p00, p10, ax);
    let b = mix(p01, p11, ax);
    return mix(a, b, ay);
}

@compute @workgroup_size(16, 16, 1)
fn main_homography(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u32(params.d[0].x);
    let dh = u32(params.d[0].y);
    if (gid.x >= dw || gid.y >= dh) {
        return;
    }
    let sw = i32(params.d[0].z);
    let sh = i32(params.d[0].w);
    let swf = params.d[0].z;
    let shf = params.d[0].w;
    let px = f32(gid.x) + 0.5;
    let py = f32(gid.y) + 0.5;

    let h0 = params.d[1];
    let h1 = params.d[2];
    let h2 = params.d[3];
    let sc = params.d[4];
    let flags = u32(h2.w);

    let a = h0.x * px + h0.y * py + h0.z;
    let b = h1.x * px + h1.y * py + h1.z;
    let c = h2.x * px + h2.y * py + h2.z;
    let idx = gid.y * dw + gid.x;

    if (c <= 1e-9) {
        dst_buf[idx] = vec4<f32>(0.0);
        return;
    }
    var u = a / c;
    var v = b / c;
    if ((flags & 2u) != 0u) {
        // Corner Pin: coordenadas normalizadas [0..1]
        if (u < 0.0 || u > 1.0 || v < 0.0 || v > 1.0) {
            dst_buf[idx] = vec4<f32>(0.0);
            return;
        }
    }
    var lx = u * sc.x + h0.w;
    var ly = v * sc.y + h1.w;
    if ((flags & 1u) != 0u) {
        // Estabilização: limita ao interior do quadro
        lx = clamp(lx, 0.5, max(swf - 0.5, 0.5));
        ly = clamp(ly, 0.5, max(shf - 0.5, 0.5));
    } else if (lx < -0.5 || ly < -0.5 || lx > swf + 0.5 || ly > shf + 0.5) {
        dst_buf[idx] = vec4<f32>(0.0);
        return;
    }
    dst_buf[idx] = sample_f32(lx, ly, sw, sh);
}

@compute @workgroup_size(16, 16, 1)
fn main_pancrop(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dw = u32(params.d[0].x);
    let dh = u32(params.d[0].y);
    if (gid.x >= dw || gid.y >= dh) {
        return;
    }
    let idx = gid.y * dw + gid.x;
    let identity_fast = u32(params.d[3].w);
    if (identity_fast != 0u) {
        dst_buf[idx] = unpack_rgba8_premul(src_u32[idx]);
        return;
    }

    let wf = params.d[0].x;
    let hf = params.d[0].y;
    let swf = params.d[0].z;
    let shf = params.d[0].w;
    let sw = i32(swf);
    let sh = i32(shf);

    let fx0 = params.d[1].x;
    let fy0 = params.d[1].y;
    let sx_scale = params.d[1].z;
    let sy_scale = params.d[1].w;

    let size_x = params.d[2].x;
    let size_y = params.d[2].y;
    let ccx = params.d[2].z;
    let ccy = params.d[2].w;

    let cs = params.d[3].x;
    let sn = params.d[3].y;
    let taps = i32(params.d[3].z);
    let taps_f = f32(taps);

    var acc = vec4<f32>(0.0);
    for (var ty: i32 = 0; ty < taps; ty = ty + 1) {
        for (var tx: i32 = 0; tx < taps; tx = tx + 1) {
            let ox = (f32(tx) + 0.5) / taps_f;
            let oy = (f32(ty) + 0.5) / taps_f;
            let dx = (f32(gid.x) + ox - wf * 0.5) * size_x;
            let dy = (f32(gid.y) + oy - hf * 0.5) * size_y;
            let qx = dx * cs - dy * sn + ccx;
            let qy = dx * sn + dy * cs + ccy;
            let sx = (qx - fx0) * sx_scale;
            let sy = (qy - fy0) * sy_scale;
            if (sx >= -0.5 && sy >= -0.5 && sx <= swf + 0.5 && sy <= shf + 0.5) {
                acc = acc + sample_u8(sx, sy, sw, sh);
            }
        }
    }
    dst_buf[idx] = acc / (taps_f * taps_f);
}
