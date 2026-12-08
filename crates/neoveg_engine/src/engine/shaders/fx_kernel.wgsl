// Pipeline GPU de Efeitos de Vídeo espaciais, convolução, keying e estilização:
// op 0: Box blur horizontal separável
// op 1: Box blur vertical separável
// op 2: Vignette
// op 3: ChromaKeyer (CbCr + spill suppression)
// op 4: Mirror (horizontal / vertical)
// op 5: Emboss (gradiente direcional 3x3)
// op 6: FilmGrain (hash determinístico mono/cor)
// op 7: Sharpen composite (src + amt * (src - blur))
// op 8: Glow bright-pass extract
// op 9: Glow additive composite
// op 10: UnsharpMask composite
// op 11: Pixelate (média por bloco)

struct Params {
    // d[0] = (w, h, op, extra)
    d: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> src_a: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> src_b: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> dst_buf: array<vec4<f32>>;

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

fn get_clamped(x: i32, y: i32, w: i32, h: i32) -> vec4<f32> {
    let cx = clamp(x, 0, w - 1);
    let cy = clamp(y, 0, h - 1);
    return src_a[u32(cy) * u32(w) + u32(cx)];
}

fn hash_u32(x_in: u32) -> u32 {
    var x = x_in;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    return x ^ (x >> 16u);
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
    let wi = i32(w);
    let hi = i32(h);
    let xi = i32(gid.x);
    let yi = i32(gid.y);

    switch op {
        case 0u: {
            // Box blur horizontal (raio limitado em <= 128 para segurança no shader)
            let r = i32(params.d[1].x);
            let norm = 1.0 / f32(2 * r + 1);
            var acc = vec4<f32>(0.0);
            for (var dx: i32 = -r; dx <= r; dx = dx + 1) {
                let cx = clamp(xi + dx, 0, wi - 1);
                acc = acc + src_a[gid.y * w + u32(cx)];
            }
            dst_buf[idx] = acc * norm;
        }
        case 1u: {
            // Box blur vertical
            let r = i32(params.d[1].x);
            let norm = 1.0 / f32(2 * r + 1);
            var acc = vec4<f32>(0.0);
            for (var dy: i32 = -r; dy <= r; dy = dy + 1) {
                let cy = clamp(yi + dy, 0, hi - 1);
                acc = acc + src_a[u32(cy) * w + gid.x];
            }
            dst_buf[idx] = acc * norm;
        }
        case 2u: {
            // Vignette: d[1] = (amt, rad, soft, aspect)
            let amt = params.d[1].x;
            let rad = params.d[1].y;
            let soft = params.d[1].z;
            let aspect = params.d[1].w;
            let nx = ((f32(gid.x) + 0.5) / params.d[0].x - 0.5) * aspect;
            let ny = (f32(gid.y) + 0.5) / params.d[0].y - 0.5;
            let d = sqrt(nx * nx + ny * ny) / (0.5 * sqrt(aspect * aspect + 1.0));
            let k = 1.0 - amt * sstep(rad * 0.7, rad * 0.7 + soft, d);
            let p = src_a[idx];
            dst_buf[idx] = vec4<f32>(p.xyz * k, p.w);
        }
        case 3u: {
            // ChromaKeyer: d[1] = (kcb, kcr, tol, soft), d[2] = (spill, dominant, 0, 0)
            let p = src_a[idx];
            let a = p.w;
            if (a <= 1e-6) {
                dst_buf[idx] = p;
                return;
            }
            var c = p.xyz / a;
            let y = luma(c);
            let cb = (c.z - y) * 0.5389;
            let cr = (c.x - y) * 0.6350;
            let kcb = params.d[1].x;
            let kcr = params.d[1].y;
            let tol = params.d[1].z;
            let soft = max(params.d[1].w, 1e-3);
            let spill = params.d[2].x;
            let dom = u32(params.d[2].y);
            let dist = sqrt((cb - kcb) * (cb - kcb) + (cr - kcr) * (cr - kcr)) * 2.0;
            let alpha = sstep(tol, tol + soft, dist);
            if (dom == 0u) {
                let oth = max(c.y, c.z);
                if (c.x > oth) { c.x = c.x - (c.x - oth) * spill; }
            } else if (dom == 1u) {
                let oth = max(c.x, c.z);
                if (c.y > oth) { c.y = c.y - (c.y - oth) * spill; }
            } else {
                let oth = max(c.x, c.y);
                if (c.z > oth) { c.z = c.z - (c.z - oth) * spill; }
            }
            let na = a * alpha;
            dst_buf[idx] = vec4<f32>(c * na, na);
        }
        case 4u: {
            // Mirror: d[1] = (hz, vt, 0, 0)
            var sx = gid.x;
            var sy = gid.y;
            if (params.d[1].x > 0.5) { sx = w - 1u - gid.x; }
            if (params.d[1].y > 0.5) { sy = h - 1u - gid.y; }
            dst_buf[idx] = src_a[sy * w + sx];
        }
        case 5u: {
            // Emboss: d[1].x = amt
            let amt = params.d[1].x;
            let p = src_a[idx];
            let l_pp = luma(get_clamped(xi + 1, yi + 1, wi, hi).xyz);
            let l_mm = luma(get_clamped(xi - 1, yi - 1, wi, hi).xyz);
            let l_p0 = luma(get_clamped(xi + 1, yi, wi, hi).xyz);
            let l_m0 = luma(get_clamped(xi - 1, yi, wi, hi).xyz);
            let e = clamp(0.5 + (l_pp - l_mm) * 2.0 + (l_p0 - l_m0) * 0.5, 0.0, 1.0) * p.w;
            dst_buf[idx] = vec4<f32>(p.xyz + (vec3<f32>(e) - p.xyz) * amt, p.w);
        }
        case 6u: {
            // FilmGrain: d[1] = (amt, mono, seed_lo, seed_hi)
            let amt = params.d[1].x;
            let mono = params.d[1].y > 0.5;
            let seed = u32(params.d[1].z) | (u32(params.d[1].w) << 16u);
            let hsh = hash_u32((gid.x * 7919u) ^ (gid.y * 104729u) ^ (seed * 1299709u));
            let n0 = f32(hsh & 255u) / 255.0 - 0.5;
            var n1 = n0;
            var n2 = n0;
            if (!mono) {
                n1 = f32((hsh >> 8u) & 255u) / 255.0 - 0.5;
                n2 = f32((hsh >> 16u) & 255u) / 255.0 - 0.5;
            }
            let p = src_a[idx];
            let nv = vec3<f32>(n0, n1, n2) * (amt * p.w);
            dst_buf[idx] = vec4<f32>(clamp(p.xyz + nv, vec3<f32>(0.0), vec3<f32>(p.w)), p.w);
        }
        case 7u: {
            // Sharpen composite: src_a = orig, src_b = blur, d[1].x = amt
            let p = src_a[idx];
            let b = src_b[idx];
            let amt = params.d[1].x;
            let rgb = clamp(p.xyz + amt * (p.xyz - b.xyz), vec3<f32>(0.0), vec3<f32>(p.w));
            dst_buf[idx] = vec4<f32>(rgb, p.w);
        }
        case 8u: {
            // Glow bright extract: d[1].x = thr
            let thr = params.d[1].x;
            let p = src_a[idx];
            let a = max(p.w, 1e-6);
            let l = luma(p.xyz / a);
            let k = sstep(thr, min(thr + 0.1, 1.0), l);
            dst_buf[idx] = vec4<f32>(p.xyz * k, p.w);
        }
        case 9u: {
            // Glow additive composite: src_a = orig, src_b = blurred_bright, d[1].x = inten
            let p = src_a[idx];
            let b = src_b[idx];
            let inten = params.d[1].x;
            let rgb = min(p.xyz + b.xyz * inten, vec3<f32>(1.0));
            let a = max(p.w, max(rgb.x, max(rgb.y, rgb.z)));
            dst_buf[idx] = vec4<f32>(rgb, a);
        }
        case 10u: {
            // UnsharpMask composite: src_a = orig, src_b = blur, d[1] = (amt, thr, 0, 0)
            let p = src_a[idx];
            let b = src_b[idx];
            let amt = params.d[1].x;
            let thr = params.d[1].y;
            let d = p.xyz - b.xyz;
            var out_rgb = p.xyz;
            if (abs(d.x) > thr) { out_rgb.x = clamp(p.x + d.x * amt, 0.0, p.w); }
            if (abs(d.y) > thr) { out_rgb.y = clamp(p.y + d.y * amt, 0.0, p.w); }
            if (abs(d.z) > thr) { out_rgb.z = clamp(p.z + d.z * amt, 0.0, p.w); }
            dst_buf[idx] = vec4<f32>(out_rgb, p.w);
        }
        case 11u: {
            // Pixelate: d[1].x = block_size
            let bs = max(u32(params.d[1].x), 1u);
            let bx = (gid.x / bs) * bs;
            let by = (gid.y / bs) * bs;
            let ex = min(bx + bs, w);
            let ey = min(by + bs, h);
            var acc = vec4<f32>(0.0);
            var n = 0.0;
            for (var yy: u32 = by; yy < ey; yy = yy + 1u) {
                for (var xx: u32 = bx; xx < ex; xx = xx + 1u) {
                    acc = acc + src_a[yy * w + xx];
                    n = n + 1.0;
                }
            }
            dst_buf[idx] = acc / max(n, 1.0);
        }
        default: {
            dst_buf[idx] = src_a[idx];
        }
    }
}
