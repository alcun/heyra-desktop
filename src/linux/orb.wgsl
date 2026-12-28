// The orb's shader for Linux: the Metal one in gpu_orb.rs, step for step. Change all three.

struct Globals {
    res: vec2<f32>,
    time: f32,
    voice: f32,
    wave: f32,
    twist: f32,
    writing: f32,
    scale: f32,
}

var<uniform> u: Globals;

@vertex
fn vs(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((id << 1u) & 2u), f32(id & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn turn_y(p: vec3<f32>, a: f32) -> vec3<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec3<f32>(c * p.x + s * p.z, p.y, c * p.z - s * p.x);
}

fn turn_z(p: vec3<f32>, a: f32) -> vec3<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec3<f32>(c * p.x - s * p.y, s * p.x + c * p.y, p.z);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    var frame_uv = (pos.xy * 2.0 - u.res) / min(u.res.x, u.res.y);
    frame_uv.y = -frame_uv.y;
    let uv = frame_uv / max(u.scale, 0.05);

    let CAM = 2.6;
    let FOCAL = 1.6;
    let ro = vec3<f32>(0.0, 0.0, CAM);
    let rd = normalize(vec3<f32>(uv, -FOCAL));

    let gold = vec3<f32>(0.85, 0.64, 0.40);
    let cream = vec3<f32>(0.96, 0.91, 0.80);
    let lavender = vec3<f32>(0.62, 0.59, 0.76);

    var col = vec3<f32>(0.0);
    let b = dot(ro, rd);
    let h = b * b - (dot(ro, ro) - 1.0);
    if (h > 0.0) {
        let sh = sqrt(h);
        let t0 = -b - sh;
        let STEPS = 72;
        let dt = 2.0 * sh / f32(STEPS);
        var t = t0 + dt * 0.5;
        for (var i = 0; i < STEPS; i++) {
            let p = turn_z(ro + rd * t, 0.3);
            let r = length(p);
            let q = turn_y(p, u.twist * r * 3.1 - u.wave);
            var w = q * 2.4;
            for (var k = 1; k < 6; k++) {
                let fk = f32(k);
                w += sin(w.zxy * fk * 1.1 + u.time * 0.35 * fk) * (0.45 / fk);
            }
            let g = sin(w.x) * cos(w.y) + sin(w.y) * cos(w.z) + sin(w.z) * cos(w.x);
            let sheet = 0.035 / (g * g + 0.035);
            let axis = length(q.xz);
            let spine = exp(-axis * axis * 16.0) * (0.35 + 0.9 * u.voice + 0.6 * u.writing);
            let body = 1.0 - smoothstep(0.55, 1.0, r);
            let depth = f32(i) / f32(STEPS);
            var tint = mix(gold, cream, depth);
            tint = mix(tint, lavender, smoothstep(0.6, 1.0, r) * (1.0 - u.writing));
            tint = mix(tint, gold, u.writing * 0.5);
            col += tint * (sheet * 3.2 + spine * 1.2) * body * dt;
            t += dt;
        }
    }

    let exposure = 1.4 + 2.4 * u.voice + 1.2 * u.writing;
    var inner = 1.0 - exp(-col * exposure);
    let awake = smoothstep(0.14, 0.34, u.scale);
    inner *= awake;

    let rs = FOCAL / sqrt(CAM * CAM - 1.0);
    let d = length(uv);
    let aa = 1.5 / (min(u.res.x, u.res.y) * 0.5 * max(u.scale, 0.05));
    let disc = 1.0 - smoothstep(rs - aa, rs + aa, d);
    inner += mix(gold, cream, 0.5) * smoothstep(rs * 0.8, rs, d) * disc * (0.12 + 0.2 * u.voice) * max(awake, 0.5);

    let halo = exp(-max(d - rs, 0.0) * 7.0) * (1.0 - disc) * (0.22 + 0.45 * u.voice + 0.3 * u.writing) * awake;
    var halo_col = mix(gold, cream, 0.3) * halo;

    let rest = 1.0 - awake;
    inner += gold * (1.0 - smoothstep(rs * 0.13, rs * 0.2, d)) * rest;
    inner += gold * (1.0 - smoothstep(0.0, aa * 0.9, abs(d - (rs - aa * 1.1)))) * rest * 0.6;
    halo_col += gold * exp(-max(d - rs, 0.0) / (aa * 3.0)) * (1.0 - disc) * rest * 0.16;

    let rgb = inner * disc + halo_col;
    let a = disc + (1.0 - disc) * clamp(max(halo_col.r, max(halo_col.g, halo_col.b)) * 1.2, 0.0, 1.0);
    let fade = 1.0 - smoothstep(0.86, 1.0, length(frame_uv));
    return vec4<f32>(rgb * fade, a * fade);
}
