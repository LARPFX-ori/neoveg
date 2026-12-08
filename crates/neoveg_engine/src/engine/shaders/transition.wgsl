// Pipeline GPU de Transições (dissolves, fades, flashes, pushes, slides, zoom,
// 22 transições por máscara com suavidade, e transições 3D geométricas).

struct Params {
    // d[0] = (w, h, kind_code, progress_p)
    // d[1] = (softness, ka, kb, 0)
    d: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> buf_a: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> buf_b: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> dst_buf: array<vec4<f32>>;

const PI: f32 = 3.141592653589793;
const SQRT2: f32 = 1.4142135623730951;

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

fn over(top: vec4<f32>, bot: vec4<f32>) -> vec4<f32> {
    return top + bot * (1.0 - top.w);
}

fn hash_u32(x_in: u32) -> u32 {
    var x = x_in;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    return x ^ (x >> 16u);
}

fn get_a(x: i32, y: i32, w: i32, h: i32) -> vec4<f32> {
    if (x < 0 || y < 0 || x >= w || y >= h) { return vec4<f32>(0.0); }
    return buf_a[u32(y) * u32(w) + u32(x)];
}

fn get_b(x: i32, y: i32, w: i32, h: i32) -> vec4<f32> {
    if (x < 0 || y < 0 || x >= w || y >= h) { return vec4<f32>(0.0); }
    return buf_b[u32(y) * u32(w) + u32(x)];
}

fn sample_a(x: f32, y: f32, w: i32, h: i32) -> vec4<f32> {
    let fx = x - 0.5;
    let fy = y - 0.5;
    let x0f = floor(fx);
    let y0f = floor(fy);
    let ax = fx - x0f;
    let ay = fy - y0f;
    let x0 = i32(x0f);
    let y0 = i32(y0f);
    return mix(
        mix(get_a(x0, y0, w, h), get_a(x0 + 1, y0, w, h), ax),
        mix(get_a(x0, y0 + 1, w, h), get_a(x0 + 1, y0 + 1, w, h), ax),
        ay,
    );
}

fn sample_b(x: f32, y: f32, w: i32, h: i32) -> vec4<f32> {
    let fx = x - 0.5;
    let fy = y - 0.5;
    let x0f = floor(fx);
    let y0f = floor(fy);
    let ax = fx - x0f;
    let ay = fy - y0f;
    let x0 = i32(x0f);
    let y0 = i32(y0f);
    return mix(
        mix(get_b(x0, y0, w, h), get_b(x0 + 1, y0, w, h), ax),
        mix(get_b(x0, y0 + 1, w, h), get_b(x0 + 1, y0 + 1, w, h), ax),
        ay,
    );
}

fn sample_a_in(x: f32, y: f32, w: i32, h: i32) -> vec4<f32> {
    if (x >= 0.0 && y >= 0.0 && x < f32(w) && y < f32(h)) {
        return sample_a(x, y, w, h);
    }
    return vec4<f32>(0.0);
}

fn sample_b_in(x: f32, y: f32, w: i32, h: i32) -> vec4<f32> {
    if (x >= 0.0 && y >= 0.0 && x < f32(w) && y < f32(h)) {
        return sample_b(x, y, w, h);
    }
    return vec4<f32>(0.0);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u32(params.d[0].x);
    let h = u32(params.d[0].y);
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let idx = gid.y * w + gid.x;
    let code = u32(params.d[0].z);
    let p = params.d[0].w;
    let soft = params.d[1].x;
    let wf = params.d[0].x;
    let hf = params.d[0].y;
    let wi = i32(w);
    let hi = i32(h);
    let xi = i32(gid.x);
    let yi = i32(gid.y);
    let fx = f32(gid.x) + 0.5;
    let fy = f32(gid.y) + 0.5;
    let cx = wf * 0.5;
    let cy = hf * 0.5;
    let pa = buf_a[idx];
    let pb = buf_b[idx];

    // 0: dissolve_curves (ka, kb)
    if (code == 0u) {
        dst_buf[idx] = pa * params.d[1].y + pb * params.d[1].z;
        return;
    }
    // 1: Dissolve
    if (code == 1u) {
        dst_buf[idx] = mix(pa, pb, p);
        return;
    }
    // 2: FadeThroughBlack
    if (code == 2u) {
        if (p < 0.5) {
            let k = 1.0 - p * 2.0;
            dst_buf[idx] = vec4<f32>(pa.xyz * k, pa.w);
        } else {
            let k = p * 2.0 - 1.0;
            dst_buf[idx] = vec4<f32>(pb.xyz * k, max(pb.w, pa.w * (1.0 - k)));
        }
        return;
    }
    // 3: FadeThroughWhite
    if (code == 3u) {
        var base = pa;
        var white = p * 2.0;
        if (p >= 0.5) {
            base = pb;
            white = (1.0 - p) * 2.0;
        }
        let al = base.w;
        dst_buf[idx] = vec4<f32>(base.xyz + (vec3<f32>(al) - base.xyz) * white, al);
        return;
    }
    // 4: FlashBlack
    if (code == 4u) {
        let d_val = 1.0 - abs(p * 2.0 - 1.0);
        let k = 1.0 - d_val * d_val;
        var base = pa;
        if (p >= 0.5) { base = pb; }
        dst_buf[idx] = vec4<f32>(base.xyz * k, base.w);
        return;
    }
    // 5: FlashWhite
    if (code == 5u) {
        let white = pow(max(1.0 - abs(p - 0.5) * 2.0, 0.0), 0.7);
        var base = pa;
        if (p >= 0.5) { base = pb; }
        let al = max(base.w, white);
        dst_buf[idx] = vec4<f32>(base.xyz + (vec3<f32>(al) - base.xyz) * white, al);
        return;
    }
    // 6: AdditiveDissolve
    if (code == 6u) {
        let wa = clamp(1.0 - max(p * 2.0 - 1.0, 0.0), 0.0, 1.0);
        let wb = clamp(p * 2.0, 0.0, 1.0);
        let al = clamp(pa.w * (1.0 - p) + pb.w * p, 0.0, 1.0);
        dst_buf[idx] = vec4<f32>(clamp(pa.xyz * wa + pb.xyz * wb, vec3<f32>(0.0), vec3<f32>(al)), al);
        return;
    }
    // 7: NonAdditiveDissolve
    if (code == 7u) {
        let lb = luma(pb.xyz);
        var m = clamp(p * 1.4 - (1.0 - lb) * 0.4, 0.0, 1.0);
        if (p <= 0.0) { m = 0.0; }
        if (p >= 1.0) { m = 1.0; }
        dst_buf[idx] = mix(pa, pb, m);
        return;
    }
    // 8: PushLeft, 9: PushRight, 10: SlideOver, 11: PushUp, 12: PushDown
    if (code == 8u) {
        let shift = i32(p * wf);
        let ax = xi + shift;
        if (ax < wi) { dst_buf[idx] = get_a(ax, yi, wi, hi); }
        else { dst_buf[idx] = get_b(ax - wi, yi, wi, hi); }
        return;
    }
    if (code == 9u) {
        let shift = i32(p * wf);
        let ax = xi - shift;
        if (ax >= 0) { dst_buf[idx] = get_a(ax, yi, wi, hi); }
        else { dst_buf[idx] = get_b(ax + wi, yi, wi, hi); }
        return;
    }
    if (code == 10u) {
        let shift = i32(p * wf);
        let bx = xi - (wi - shift);
        if (bx >= 0) { dst_buf[idx] = over(get_b(bx, yi, wi, hi), pa); }
        else { dst_buf[idx] = pa; }
        return;
    }
    if (code == 11u) {
        let sy = fy + p * hf;
        if (sy < hf) { dst_buf[idx] = sample_a_in(fx, sy, wi, hi); }
        else { dst_buf[idx] = sample_b_in(fx, sy - hf, wi, hi); }
        return;
    }
    if (code == 12u) {
        let sy = fy - p * hf;
        if (sy >= 0.0) { dst_buf[idx] = sample_a_in(fx, sy, wi, hi); }
        else { dst_buf[idx] = sample_b_in(fx, sy + hf, wi, hi); }
        return;
    }
    // 13: Zoom
    if (code == 13u) {
        let s = max(p, 1e-3);
        let bx = (fx - cx) / s + cx;
        let by = (fy - cy) / s + cy;
        let sb = sample_b_in(bx, by, wi, hi);
        dst_buf[idx] = over(sb, pa);
        return;
    }
    // 14: Squeeze
    if (code == 14u) {
        let split = (1.0 - p) * wf;
        if (fx < split) { dst_buf[idx] = sample_a_in(fx / max(1.0 - p, 1e-4), fy, wi, hi); }
        else { dst_buf[idx] = sample_b_in((fx - split) / max(p, 1e-4), fy, wi, hi); }
        return;
    }
    // 15: Swap
    if (code == 15u) {
        let off = sin(p * PI) * wf * 0.55;
        let sa = sample_a_in(fx + off, fy, wi, hi);
        let sb = sample_b_in(fx - off, fy, wi, hi);
        if (p < 0.5) { dst_buf[idx] = over(sa, sb); }
        else { dst_buf[idx] = over(sb, sa); }
        return;
    }
    // 16: FlyIn
    if (code == 16u) {
        let ka = 1.0 + p * 0.8;
        let kb = max(0.2 + 0.8 * p, 1e-3);
        let sa = sample_a_in(cx + (fx - cx) / ka, cy + (fy - cy) / ka, wi, hi) * (1.0 - p);
        let sb = sample_b_in(cx + (fx - cx) / kb, cy + (fy - cy) / kb, wi, hi) * p;
        dst_buf[idx] = over(sa, sb);
        return;
    }
    // 17: PagePeel
    if (code == 17u) {
        let span = wf + hf;
        let s = ((wf - fx) + (hf - fy)) / span;
        let fold = p * 1.02;
        if (s >= fold) {
            dst_buf[idx] = pa;
        } else {
            let s2 = 2.0 * fold - s;
            let d_val = (s - s2) * span * 0.5;
            let rx = fx + d_val;
            let ry = fy + d_val;
            if (s2 <= 1.0 && rx >= 0.0 && ry >= 0.0 && rx < wf && ry < hf) {
                let q = sample_a(rx, ry, wi, hi);
                dst_buf[idx] = vec4<f32>(q.xyz * 0.35 + vec3<f32>(q.w * 0.6), q.w);
            } else {
                dst_buf[idx] = pb;
            }
        }
        return;
    }
    // 18: Blinds3D
    if (code == 18u) {
        let sw = max(wf / 8.0, 1.0);
        let id = floor(fx / sw);
        let lu = (fx - id * sw) / sw - 0.5;
        let cos_a = cos(p * PI);
        let abs_c = abs(cos_a);
        if (abs_c < 0.03) {
            dst_buf[idx] = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        } else {
            let mu = lu / abs_c;
            if (abs(mu) > 0.5) {
                dst_buf[idx] = vec4<f32>(0.0, 0.0, 0.0, 1.0);
            } else {
                let shade = 0.65 + 0.35 * abs_c;
                var q = vec4<f32>(0.0);
                if (cos_a >= 0.0) { q = sample_a_in((id + mu + 0.5) * sw, fy, wi, hi); }
                else { q = sample_b_in((id + (0.5 - mu)) * sw, fy, wi, hi); }
                dst_buf[idx] = vec4<f32>(q.xyz * shade, q.w);
            }
        }
        return;
    }
    // 19: Cascade3D
    if (code == 19u) {
        let tw = max(wf / 4.0, 1.0);
        let th = max(hf / 3.0, 1.0);
        let ci = floor(fx / tw);
        let ri = floor(fy / th);
        let delay = ((ci + ri) / 5.0) * 0.45;
        let lp = clamp((p - delay) / 0.55, 0.0, 1.0);
        let cos_a = cos(lp * PI);
        let abs_c = abs(cos_a);
        if (abs_c < 0.03) {
            dst_buf[idx] = pb;
        } else {
            let lu = (fx - ci * tw) / tw - 0.5;
            let mu = lu / abs_c;
            if (abs(mu) > 0.5) {
                if (lp < 0.5) { dst_buf[idx] = pa; } else { dst_buf[idx] = pb; }
            } else {
                let shade = 0.7 + 0.3 * abs_c;
                var q = vec4<f32>(0.0);
                if (cos_a >= 0.0) { q = sample_a_in((ci + mu + 0.5) * tw, fy, wi, hi); }
                else { q = sample_b_in((ci + (0.5 - mu)) * tw, fy, wi, hi); }
                dst_buf[idx] = vec4<f32>(q.xyz * shade, q.w);
            }
        }
        return;
    }
    // 20: Shuffle3D
    if (code == 20u) {
        let swing = sin(p * PI);
        let scale_a = max(1.0 - 0.25 * p, 0.2);
        let scale_b = max(0.75 + 0.25 * p, 0.2);
        let sa = sample_a_in(cx + (fx - cx + swing * wf * 0.48) / scale_a, cy + (fy - cy) / scale_a, wi, hi);
        let sb = sample_b_in(cx + (fx - cx - swing * wf * 0.48) / scale_b, cy + (fy - cy) / scale_b, wi, hi);
        if (p < 0.5) { dst_buf[idx] = over(sa, sb); } else { dst_buf[idx] = over(sb, sa); }
        return;
    }
    // 21: PageLoop
    if (code == 21u) {
        let edge = (1.0 - p) * wf;
        let r = max(wf * 0.14 * sin(p * PI), 0.0);
        if (fx < edge - r) { dst_buf[idx] = pa; }
        else if (r > 1.0 && fx < edge + r) {
            let u = (fx - (edge - r)) / (2.0 * r);
            let shade = 0.55 + 0.45 * sin(u * PI);
            let sx = clamp(edge - (1.0 - u) * r * 1.4, 0.5, wf - 0.5);
            let q = sample_a(sx, fy, wi, hi);
            dst_buf[idx] = vec4<f32>(q.xyz * shade, q.w);
        } else { dst_buf[idx] = pb; }
        return;
    }
    // 22: PageRoll
    if (code == 22u) {
        let edge = (1.0 - p) * hf;
        let r = max(hf * 0.14 * sin(p * PI), 0.0);
        if (fy < edge - r) { dst_buf[idx] = pa; }
        else if (r > 1.0 && fy < edge + r) {
            let u = (fy - (edge - r)) / (2.0 * r);
            let shade = 0.55 + 0.45 * sin(u * PI);
            let sy = clamp(edge - (1.0 - u) * r * 1.4, 0.5, hf - 0.5);
            let q = sample_a(fx, sy, wi, hi);
            dst_buf[idx] = vec4<f32>(q.xyz * shade, q.w);
        } else { dst_buf[idx] = pb; }
        return;
    }
    // 23: CrossEffect
    if (code == 23u) {
        let k = 1.0 + 0.12 * sin(p * PI);
        let sa = sample_a(cx + (fx - cx) / k, cy + (fy - cy) / k, wi, hi);
        let sb = sample_b(cx + (fx - cx) * k, cy + (fy - cy) * k, wi, hi);
        dst_buf[idx] = mix(sa, sb, p);
        return;
    }
    // 24: WhipPanLeft, 25: WhipPanRight
    if (code == 24u || code == 25u) {
        var dir = 1.0;
        if (code == 24u) { dir = -1.0; }
        let blur_span = sin(p * PI) * wf * 0.08;
        let shift = p * wf * dir;
        var acc = vec4<f32>(0.0);
        for (var ti: i32 = 0; ti < 5; ti = ti + 1) {
            let u = f32(ti) / 4.0 - 0.5;
            let sx = fx - shift + u * blur_span;
            if (sx >= 0.0 && sx < wf) { acc = acc + sample_a(sx, fy, wi, hi); }
            else { acc = acc + sample_b(clamp(sx - dir * wf, 0.5, wf - 0.5), fy, wi, hi); }
        }
        dst_buf[idx] = acc * 0.2;
        return;
    }
    // 26: ZoomBlur
    if (code == 26u) {
        let pulse = sin(p * PI);
        var acc_a = vec4<f32>(0.0);
        var acc_b = vec4<f32>(0.0);
        for (var ti: i32 = 0; ti < 5; ti = ti + 1) {
            let u = f32(ti) / 4.0;
            let sa_s = 1.0 + pulse * 0.35 * u;
            let sb_s = 1.0 + pulse * 0.35 * (1.0 - u);
            acc_a = acc_a + sample_a(cx + (fx - cx) / sa_s, cy + (fy - cy) / sa_s, wi, hi);
            acc_b = acc_b + sample_b(cx + (fx - cx) / sb_s, cy + (fy - cy) / sb_s, wi, hi);
        }
        dst_buf[idx] = mix(acc_a * 0.2, acc_b * 0.2, p);
        return;
    }
    // 27: PixelateDissolve
    if (code == 27u) {
        let pulse = sin(p * PI);
        let blk = max(1.0 + pulse * (min(wf, hf) * 0.14), 1.0);
        let qx = clamp(floor(fx / blk) * blk + blk * 0.5, 0.5, wf - 0.5);
        let qy = clamp(floor(fy / blk) * blk + blk * 0.5, 0.5, hf - 0.5);
        dst_buf[idx] = mix(sample_a(qx, qy, wi, hi), sample_b(qx, qy, wi, hi), p);
        return;
    }

    // 100..=121: Transições por máscara com suavidade `soft`
    let s = max(clamp(soft, 0.0, 0.5), 0.002);
    let aspect = wf / hf;
    let nx = fx / wf;
    let ny = fy / hf;
    var v = nx;
    switch code {
        case 100u: { v = 1.0 - nx; } // WipeLeft
        case 101u: { v = nx; } // WipeRight
        case 102u: { v = 1.0 - ny; } // WipeUp
        case 103u: { v = ny; } // WipeDown
        case 104u: {
            let dx = (nx - 0.5) * aspect;
            let dy = ny - 0.5;
            v = sqrt(dx * dx + dy * dy) / (0.5 * sqrt(aspect * aspect + 1.0));
        } // IrisOpen
        case 105u: {
            let dx = (nx - 0.5) * aspect;
            let dy = ny - 0.5;
            v = 1.0 - sqrt(dx * dx + dy * dy) / (0.5 * sqrt(aspect * aspect + 1.0));
        } // IrisClose
        case 106u: {
            let ang = atan2(nx - 0.5, -(ny - 0.5));
            v = (ang + PI) / (2.0 * PI);
        } // ClockWipe
        case 107u: { v = abs(nx - 0.5) * 2.0; } // BarnDoor
        case 108u: { v = fract(ny * 8.0); } // Blinds
        case 109u: {
            let cxi = i32(floor(nx * 8.0));
            let cyi = i32(floor(ny * 6.0));
            let par = f32((cxi + cyi) & 1);
            v = (par + fract(nx * 8.0)) * 0.5;
        } // Checker
        case 110u: { v = (nx * aspect + ny) / (aspect + 1.0); } // DiagonalWipe
        case 111u: { v = clamp(nx * 0.8 + ny * 0.2, 0.0, 1.0); } // LinearWipe
        case 112u: { v = abs(ny - 0.5) * 2.0; } // BarnDoorVertical
        case 113u: { v = 1.0 - abs(nx - 0.5) * 2.0; } // SplitVertical
        case 114u: { v = abs(ny - 0.5) * 2.0; } // SplitHorizontal
        case 115u: { v = fract(nx * 10.0); } // VenetianBlinds
        case 116u: {
            let dx = (nx - 0.5) * aspect;
            let dy = ny - 0.5;
            let ang = atan2(dy, dx) + PI * 0.5;
            let ac = abs(cos(2.5 * ang));
            let k = 0.55 + 0.45 * ac * ac * ac;
            let half_diag = 0.5 * sqrt(aspect * aspect + 1.0);
            v = min(sqrt(dx * dx + dy * dy) / k / (half_diag / 0.55), 1.0);
        } // StarWipe
        case 117u: {
            let dx = (nx - 0.5) * aspect;
            let dy = ny - 0.5;
            let half_diag = 0.5 * sqrt(aspect * aspect + 1.0);
            let d_val = sqrt(dx * dx + dy * dy) / half_diag;
            let ang = (atan2(dy, dx) + PI) / (2.0 * PI);
            v = (d_val * 3.0 + ang) / 4.0;
        } // Spiral
        case 118u: {
            let cxi = u32(floor(nx * 6.0));
            let cyi = u32(floor(ny * 4.0));
            let delay = f32(hash_u32((cxi * 73u) ^ (cyi * 9151u)) & 65535u) / 65536.0 * 0.5;
            let fx2 = fract(nx * 6.0) - 0.5;
            let fy2 = fract(ny * 4.0) - 0.5;
            let d_val = min(sqrt(fx2 * fx2 + fy2 * fy2) * SQRT2, 1.0);
            v = delay + d_val * 0.5;
        } // Portals
        case 119u: {
            let hsh = hash_u32(((gid.x / 2u) * 7919u) ^ ((gid.y / 2u) * 104729u));
            v = f32(hsh & 65535u) / 65536.0;
        } // RandomDissolve
        case 120u: {
            let cxf = floor(nx * 8.0);
            let cyf = floor(ny * 6.0);
            let local = (fract(nx * 8.0) + fract(ny * 6.0)) * 0.5;
            v = (cxf + cyf) / 12.0 * 0.7 + local * 0.3;
        } // Cascade
        case 121u: {
            let al = max(pa.w, 1e-6);
            v = clamp(luma(pa.xyz / al), 0.0, 1.0);
        } // GradientWipe
        default: { v = nx; }
    }
    let pp = p * (1.0 + 2.0 * s) - s;
    let m = 1.0 - sstep(pp - s, pp + s, v);
    dst_buf[idx] = mix(pa, pb, m);
}
