// The orb's shader for Windows: the Metal one in gpu_orb.rs, step for step. Change all three.

cbuffer U : register(b0) {
    float2 res;
    float time;
    float voice;
    float wave;
    float twist;
    float writing;
    float scale;
};

float4 vs(uint id : SV_VertexID) : SV_Position {
    // Clockwise, or Direct3D takes it for the back of a surface and draws nothing.
    float2 p = float2(id & 2, (id << 1) & 2);
    return float4(p * 2.0 - 1.0, 0.0, 1.0);
}

float3 turn_y(float3 p, float a) {
    float c = cos(a), s = sin(a);
    return float3(c * p.x + s * p.z, p.y, c * p.z - s * p.x);
}

float3 turn_z(float3 p, float a) {
    float c = cos(a), s = sin(a);
    return float3(c * p.x - s * p.y, s * p.x + c * p.y, p.z);
}

float4 ps(float4 pos : SV_Position) : SV_Target {
    float2 frame_uv = (pos.xy * 2.0 - res) / min(res.x, res.y);
    frame_uv.y = -frame_uv.y;
    float2 uv = frame_uv / max(scale, 0.05);

    const float CAM = 2.6;
    const float FOCAL = 1.6;
    float3 ro = float3(0.0, 0.0, CAM);
    float3 rd = normalize(float3(uv, -FOCAL));

    const float3 gold = float3(0.85, 0.64, 0.40);
    const float3 cream = float3(0.96, 0.91, 0.80);
    const float3 lavender = float3(0.62, 0.59, 0.76);

    float3 col = 0.0;
    float b = dot(ro, rd);
    float h = b * b - (dot(ro, ro) - 1.0);
    if (h > 0.0) {
        float sh = sqrt(h);
        float t0 = -b - sh;
        const int STEPS = 72;
        float dt = 2.0 * sh / STEPS;
        float t = t0 + dt * 0.5;
        [loop] for (int i = 0; i < STEPS; i++) {
            float3 p = turn_z(ro + rd * t, 0.3);
            float r = length(p);
            float3 q = turn_y(p, twist * r * 3.1 - wave);
            float3 w = q * 2.4;
            [unroll] for (int k = 1; k < 6; k++) {
                w += sin(w.zxy * k * 1.1 + time * 0.35 * k) * (0.45 / k);
            }
            float g = sin(w.x) * cos(w.y) + sin(w.y) * cos(w.z) + sin(w.z) * cos(w.x);
            float sheet = 0.035 / (g * g + 0.035);
            float axis = length(q.xz);
            float spine = exp(-axis * axis * 16.0) * (0.35 + 0.9 * voice + 0.6 * writing);
            float body = 1.0 - smoothstep(0.55, 1.0, r);
            float depth = (float)i / STEPS;
            float3 tint = lerp(gold, cream, depth);
            tint = lerp(tint, lavender, smoothstep(0.6, 1.0, r) * (1.0 - writing));
            tint = lerp(tint, gold, writing * 0.5);
            col += tint * (sheet * 3.2 + spine * 1.2) * body * dt;
            t += dt;
        }
    }

    float exposure = 1.4 + 2.4 * voice + 1.2 * writing;
    float3 inner = 1.0 - exp(-col * exposure);
    float awake = smoothstep(0.14, 0.34, scale);
    inner *= awake;

    float rs = FOCAL / sqrt(CAM * CAM - 1.0);
    float d = length(uv);
    float aa = 1.5 / (min(res.x, res.y) * 0.5 * max(scale, 0.05));
    float disc = 1.0 - smoothstep(rs - aa, rs + aa, d);
    inner += lerp(gold, cream, 0.5) * smoothstep(rs * 0.8, rs, d) * disc * (0.12 + 0.2 * voice) * max(awake, 0.5);

    float halo = exp(-max(d - rs, 0.0) * 7.0) * (1.0 - disc) * (0.22 + 0.45 * voice + 0.3 * writing) * awake;
    float3 halo_col = lerp(gold, cream, 0.3) * halo;

    float rest = 1.0 - awake;
    inner += gold * (1.0 - smoothstep(rs * 0.13, rs * 0.2, d)) * rest;
    inner += gold * (1.0 - smoothstep(0.0, aa * 0.9, abs(d - (rs - aa * 1.1)))) * rest * 0.6;
    halo_col += gold * exp(-max(d - rs, 0.0) / (aa * 3.0)) * (1.0 - disc) * rest * 0.16;

    float3 rgb = inner * disc + halo_col;
    float a = disc + (1.0 - disc) * saturate(max(halo_col.r, max(halo_col.g, halo_col.b)) * 1.2);
    float fade = 1.0 - smoothstep(0.86, 1.0, length(frame_uv));
    return float4(rgb * fade, a * fade);
}
