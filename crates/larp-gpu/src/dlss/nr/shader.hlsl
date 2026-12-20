// DLSS 5 neural rendering's own passes (`crate::dlss::nr`), compiled on demand
// like the sharpener's (`cs_5_1`).
//
// The model is shown an 8-bit, display-encoded picture at its working size:
// the "proxy". The encode pass makes it from the title's picture: an SDR
// picture as it is (or smaller), an HDR10 picture (PQ, BT.2020) brought to
// linear BT.709 relative to the paper white and pressed into [0, 1) by one
// hue-keeping scalar (x / sqrt(x^2 + 1) on the peak channel: midtones stay
// nearly as they are, the paper white lands at 0.71, nothing clips).
//
// The resolve pass lays the model's answer on the title's picture at its
// own size, per channel, in linear light:
//
//     result = (original + K) * (given + K) / (shown + K) - K
//
// with `shown` what the model was shown and `given` what it gave (both
// enlarged where it worked smaller). Where the picture is what the model
// was shown, that is the model's own answer; where the picture is finer
// (the model worked smaller) or brighter (an HDR highlight the proxy
// pressed down), the model's change is carried over as a ratio, which an
// 8-bit step of the proxy cannot blow up. Near black it is the change
// itself.
//
// How much of that each thing takes is asked for by what it is (`g_people` to
// `g_change`, `strength_of` and below): 0 leaves it as the title drew it, 1 is
// the model's own, above 1 more of it (as a power of the change). The title
// marks each pixel's kind in the low three bits of its stencil (7 sky, 2
// vehicles; its own shaders take the two whose low two bits are 1 for people)
// and plants in the next. What a person's or a vehicle's pixel is made of is
// the material number of the title's G-buffer (`g_surface`, there while Ray
// Reconstruction has its guides): 29 skin, 21 and 22 eyes, 6 and 19 hair, 5 and
// 27 what glows. The model still sees the whole picture.
//
// People's strength fades into the one around them over two pixels (the
// depth is jittered, the picture is not). Those seen inside a vehicle take
// what the vehicle takes: held back, they stand behind its glass as a
// cut-out in the light the cabin had before.
//
// What moves far between two frames (`g_motion_x`, the road beside a car)
// takes the model's light but not its detail: the model builds on its
// earlier frames, which do not meet there. It scrambles the asphalt, and
// road that has just left a shadow keeps some of the shadow's colour. The
// light is the mean of the change on the like surface around.

cbuffer Params : register(b0) {
    uint g_mode;       // 0 encode, 1 resolve
    uint g_hdr;        // the picture is HDR10: PQ over BT.2020
    uint g_src_srgb;   // the picture's view decodes sRGB itself
    uint g_same_size;  // the model works at the picture's size
    uint g_src_w;
    uint g_src_h;
    uint g_work_w;
    uint g_work_h;
    float g_white;     // HDR10: the nits that are 1.0 (paper white)
    float g_max_ratio; // HDR10: the most a pixel's light is raised
    uint g_kinds_w;    // resolve: the part of `g_kinds` the frame uses; 0
    uint g_kinds_h;    //   where the model's change is laid on everything
    uint g_show;       // paint what each pixel counts as
    uint g_inverted;   // the depth is 1 at the near plane
    uint g_motion_w;   // resolve: the part of `g_motion` the frame uses; 0
    uint g_motion_h;   //   where motion changes nothing
    float g_motion_x;  // resolve: `g_motion` to pixels of the picture
    float g_motion_y;
    float g_far_x;     // one over the distance: `g_depth` by x, and y
    float g_far_y;
    uint g_surface_w;  // resolve: the size of `g_surface`; 0 without it
    uint g_surface_h;
    uint g_sorts;      // things other than people differ in strength
    uint g_unused;
    float4 g_people;   // skin, clothes, hair, eyes
    float4 g_cars;     // paint, the rest, people inside, how much fast movement is held
    float4 g_world;    // plants, ground, all else, what glows
    float4 g_made;     // sky, metal, smooth, rough
    float4 g_where;    // in shadow, in bright light, close, far
    float4 g_change;   // darkening, brightening, colour, all of it
};

Texture2D<float4> g_src : register(t0);   // the title's picture
Texture2D<float4> g_proxy : register(t1); // resolve: what the model was shown
Texture2D<float4> g_model : register(t2); // resolve: what the model gave
Texture2D<uint2> g_kinds : register(t3);  // resolve: the title's stencil, in green
Texture2D<float> g_depth : register(t4);  // resolve: the title's depth
Texture2D<float2> g_motion : register(t5); // resolve: the title's motion vectors
Texture2D<uint> g_surface : register(t6); // resolve: what each pixel's surface is
RWTexture2D<float4> g_dst : register(u0); // encode: the proxy. resolve: the picture
SamplerState g_linear : register(s0);

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

// Where the resolve goes from a change (below) to a ratio (above), in
// linear light with white (SDR) or the paper white (HDR10) at 1.
static const float K = 0.05;

float3 finite_or_zero(float3 v) {
    return float3(isfinite(v.x) ? v.x : 0.0, isfinite(v.y) ? v.y : 0.0, isfinite(v.z) ? v.z : 0.0);
}

float3 srgb_to_linear(float3 v) {
    v = saturate(v);
    return lerp(v / 12.92, pow((v + 0.055) / 1.055, 2.4), step(0.04045, v));
}

float3 linear_to_srgb(float3 v) {
    v = saturate(v);
    return lerp(v * 12.92, 1.055 * pow(max(v, 1e-8), 1.0 / 2.4) - 0.055, step(0.0031308, v));
}

// SMPTE ST 2084.
static const float PQ_M1 = 0.1593017578125;
static const float PQ_M2 = 78.84375;
static const float PQ_C1 = 0.8359375;
static const float PQ_C2 = 18.8515625;
static const float PQ_C3 = 18.6875;

float3 pq_to_nits(float3 e) {
    float3 p = pow(saturate(e), 1.0 / PQ_M2);
    return 10000.0 * pow(max(p - PQ_C1, 0.0) / max(PQ_C2 - PQ_C3 * p, 1e-6), 1.0 / PQ_M1);
}

float3 nits_to_pq(float3 nits) {
    float3 y = pow(saturate(nits / 10000.0), PQ_M1);
    return pow((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y), PQ_M2);
}

float3 bt2020_to_bt709(float3 c) {
    return float3(
        dot(c, float3(1.6604910, -0.5876411, -0.0728499)),
        dot(c, float3(-0.1245505, 1.1328999, -0.0083494)),
        dot(c, float3(-0.0181508, -0.1005789, 1.1187297)));
}

float3 bt709_to_bt2020(float3 c) {
    return float3(
        dot(c, float3(0.6274040, 0.3292820, 0.0433136)),
        dot(c, float3(0.0690970, 0.9195400, 0.0113612)),
        dot(c, float3(0.0163916, 0.0880132, 0.8955950)));
}

// The picture's value as linear light: SDR in [0, 1], HDR10 in BT.709
// with the paper white at 1 (below zero outside BT.709).
float3 decode(float3 c) {
    if (g_hdr != 0) {
        return finite_or_zero(bt2020_to_bt709(pq_to_nits(c)) / max(g_white, 1.0));
    }
    return g_src_srgb != 0 ? saturate(c) : srgb_to_linear(c);
}

// The inverse of `decode`, in what the picture stores.
float3 encode(float3 lin) {
    if (g_hdr != 0) {
        return nits_to_pq(max(bt709_to_bt2020(lin), 0.0) * max(g_white, 1.0));
    }
    return linear_to_srgb(lin);
}

// Linear light into the proxy's range: one scalar on the peak channel, so
// no hue moves and no channel clips.
float3 to_proxy(float3 lin) {
    lin = max(lin, 0.0);
    if (g_hdr == 0) {
        return saturate(lin);
    }
    float m = max(lin.r, max(lin.g, lin.b));
    return m > 1e-6 ? lin * rsqrt(m * m + 1.0) : lin;
}

float4 load_src(int2 at) {
    int2 q = clamp(at, int2(0, 0), int2((int)g_src_w - 1, (int)g_src_h - 1));
    return g_src.Load(int3(q, 0));
}

void encode_pass(uint2 tid) {
    if (tid.x >= g_work_w || tid.y >= g_work_h) {
        return;
    }
    // Four taps across the pixel's footprint in the picture, averaged in
    // the proxy's linear light; at the same size all four are the pixel.
    float2 span = float2((float)g_src_w / (float)g_work_w, (float)g_src_h / (float)g_work_h);
    float2 centre = (float2(tid) + 0.5) * span;
    float3 sum = float3(0.0, 0.0, 0.0);
    [unroll] for (int i = 0; i < 4; ++i) {
        float2 offset = float2((i & 1) != 0 ? 0.25 : -0.25, (i & 2) != 0 ? 0.25 : -0.25) * span;
        int2 at = int2(floor(centre + offset));
        sum += to_proxy(decode(load_src(at).rgb));
    }
    g_dst[tid] = float4(linear_to_srgb(sum * 0.25), 1.0);
}

// How much the person at `at` is seen inside a vehicle: parts of it above them, and parts
// nearer than them below (the dash and the bonnet, a door, the boot). Three ways up and
// three down, each step a third longer than the last, so that it holds at any distance. One
// who stands before a vehicle has only farther parts of it below.
float seated(int2 at, int2 size) {
    static const float LEAN[3] = { 0.0, -0.4, 0.4 };
    float self = g_depth.Load(int3(at, 0));
    float found[2] = { 0.0, 0.0 };
    for (int way = 0; way < 2; ++way) {
        for (int ray = 0; ray < 3; ++ray) {
            float reach = 3.0;
            for (int i = 0; i < 20; ++i) {
                int2 q = at + int2(float2(LEAN[ray], way == 0 ? -1.0 : 1.0) * reach);
                if (any(q < 0) || any(q >= size)) {
                    break;
                }
                if ((g_kinds.Load(int3(q, 0)).g & 7u) == 2u) {
                    float there = g_depth.Load(int3(q, 0));
                    if (way == 0 || (g_inverted != 0 ? there > self : there < self)) {
                        found[way] += 1.0 / 3.0;
                        break;
                    }
                }
                reach *= 1.35;
            }
        }
        if (found[way] == 0.0) {
            return 0.0;
        }
    }
    return smoothstep(0.2, 0.65, found[0]) * smoothstep(0.2, 0.65, found[1]);
}

int2 region_at(int2 at, uint w, uint h) {
    int2 size = int2(w, h);
    return clamp(int2((float2(at) + 0.5) * float2(size) / float2(g_src_w, g_src_h)), int2(0, 0), size - 1);
}

// A pixel's surface, as the guides' pass packed it (`rr/convert.rs`, `surface`).
struct Surface {
    bool known;
    uint number; // the title's material
    float roughness;
    float shine; // reflectance: a few hundredths but on metal
    float up;    // the normal's upward part
    float light; // of its albedo
};

Surface surface_at(int2 at) {
    Surface s;
    s.known = g_surface_w != 0 && g_surface_h != 0;
    uint v = s.known ? g_surface.Load(int3(region_at(at, g_surface_w, g_surface_h), 0)) : 0u;
    s.number = v & 31u;
    s.roughness = float((v >> 5) & 255u) / 255.0;
    s.shine = float((v >> 13) & 63u) / 63.0;
    s.up = float((v >> 19) & 63u) / 63.0;
    s.light = float(v >> 25) / 127.0;
    s.light *= s.light;
    return s;
}

// The strength of a person's pixel, and the colour it is painted in by `g_show`.
float person_strength(Surface s, out float3 paint) {
    if (s.known) {
        if (s.number == 6u || s.number == 19u) {
            paint = float3(0.45, 0.0, 1.0);
            return g_people.z;
        }
        if (s.number == 21u || s.number == 22u) {
            paint = float3(1.0, 1.0, 1.0);
            return g_people.w;
        }
        if (s.number != 29u) {
            paint = float3(0.0, 0.1, 1.0);
            return g_people.y;
        }
    }
    paint = float3(1.0, 0.0, 0.05);
    return g_people.x;
}

// The same for everything else.
float thing_strength(uint kinds, Surface s, out float3 paint) {
    if ((kinds & 7u) == 7u) {
        paint = float3(0.15, 0.3, 0.45);
        return g_made.x;
    }
    float strength;
    if (s.known && (s.number == 5u || s.number == 27u)) {
        paint = float3(0.0, 1.0, 1.0);
        strength = g_world.w;
    } else if ((kinds & 7u) == 2u) {
        // Coated: 1, and 13 to 17 (`MAT_FLAGS`, bit 0, in the title's light pass).
        bool coated = s.known && (s.number == 1u || (s.number >= 13u && s.number <= 17u));
        paint = coated ? float3(1.0, 0.25, 0.0) : float3(1.0, 0.9, 0.0);
        strength = coated ? g_cars.x : g_cars.y;
    } else if ((kinds & 8u) != 0u) {
        paint = float3(0.0, 0.8, 0.05);
        strength = g_world.x;
    } else {
        float ground = s.known ? smoothstep(0.7, 0.85, s.up) : 0.0;
        paint = lerp(float3(0.25, 0.25, 0.25), float3(0.3, 0.1, 0.0), ground);
        strength = lerp(g_world.z, g_world.y, ground);
    }
    if (s.known) {
        strength *= lerp(1.0, g_made.y, smoothstep(0.15, 0.4, s.shine))
            * lerp(1.0, g_made.z, 1.0 - smoothstep(0.2, 0.45, s.roughness))
            * lerp(1.0, g_made.w, smoothstep(0.55, 0.85, s.roughness));
    }
    return strength;
}

// How much of the model's change a pixel takes by what it is.
float strength_of(uint2 tid, out float3 paint) {
    paint = float3(0.25, 0.25, 0.25);
    if (g_kinds_w == 0 || g_kinds_h == 0) {
        return 1.0;
    }
    int2 size = int2(g_kinds_w, g_kinds_h);
    int2 at = region_at(int2(tid), g_kinds_w, g_kinds_h);
    // 1 on people, down to 0 three pixels away.
    float body = 0.0;
    int2 person = at;
    [unroll] for (int y = -2; y <= 2; ++y) {
        [unroll] for (int x = -2; x <= 2; ++x) {
            int2 q = clamp(at + int2(x, y), int2(0, 0), size - 1);
            uint kind = g_kinds.Load(int3(q, 0)).g;
            float near = (kind & 3u) == 1u ? saturate((3.0 - length(float2(x, y))) * 0.5) : 0.0;
            // The pixel itself before its neighbours.
            if (near > body || (near > 0.0 && x == 0 && y == 0)) {
                body = near;
                person = q;
            }
        }
    }
    float around = 1.0;
    [branch] if (body < 1.0 && (g_sorts != 0 || g_show != 0)) {
        // With its neighbours, so that no edge between two things is a hard step.
        static const int2 NEAR[5] = { int2(0, 0), int2(-1, -1), int2(1, -1), int2(-1, 1), int2(1, 1) };
        float2 sum = float2(0.0, 0.0);
        [unroll] for (int i = 4; i >= 0; --i) {
            int2 q = int2(tid) + NEAR[i];
            uint kinds = g_kinds.Load(int3(region_at(q, g_kinds_w, g_kinds_h), 0)).g;
            float part = (kinds & 3u) == 1u ? 0.0 : (i == 0 ? 2.0 : 1.0);
            sum += float2(thing_strength(kinds, surface_at(q), paint), 1.0) * part;
        }
        around = sum.y > 0.0 ? sum.x / sum.y : 1.0;
    }
    [branch] if (body > 0.0) {
        float3 own;
        int2 from = int2((float2(person) + 0.5) * float2(g_src_w, g_src_h) / float2(size));
        float strength = person_strength(surface_at(from), own);
        float inside = seated(person, size);
        strength = lerp(strength, g_cars.z * g_cars.y, inside);
        own = lerp(own, float3(0.0, 0.5, 0.25), inside);
        paint = lerp(paint, own, body);
        around = lerp(around, strength, body);
    }
    return around;
}

// How much of it a pixel takes by where it is: in shadow or in bright light (its light
// for how light its surface is), close or far.
float where_strength(int2 at, float3 before) {
    if (all(g_where == 1.0)) {
        return 1.0;
    }
    Surface s = surface_at(at);
    float lit = dot(before, LUMA) / (s.known ? max(s.light + s.shine, 0.08) : 0.3);
    float strength = lerp(1.0, g_where.x, 1.0 - smoothstep(0.1, 0.3, lit))
        * lerp(1.0, g_where.y, smoothstep(0.5, 0.9, lit));
    if (g_kinds_w != 0 && g_kinds_h != 0) {
        int2 q = region_at(at, g_kinds_w, g_kinds_h);
        if ((g_kinds.Load(int3(q, 0)).g & 7u) != 7u) {
            float away = 1.0 / max(g_depth.Load(int3(q, 0)) * g_far_x + g_far_y, 1e-6);
            strength *= lerp(1.0, g_where.z, 1.0 - smoothstep(8.0, 20.0, away))
                * lerp(1.0, g_where.w, smoothstep(60.0, 150.0, away));
        }
    }
    return strength;
}

// The model's change (as powers of two, per channel) as it is asked for: its darkening,
// its brightening and its shift of colour each by its own strength, all by `strength`.
float3 asked(float3 change, float strength) {
    float light = dot(change, LUMA);
    return (light * (light < 0.0 ? g_change.x : g_change.y) + (change - light) * g_change.z) * strength;
}

// The model's change at a pixel: what its light is multiplied by, and how light it was.
float4 change_at(int2 at) {
    at = clamp(at, int2(0, 0), int2((int)g_src_w - 1, (int)g_src_h - 1));
    float3 shown;
    float3 given;
    if (g_same_size != 0) {
        shown = g_proxy.Load(int3(at, 0)).rgb;
        given = g_model.Load(int3(at, 0)).rgb;
    } else {
        float2 uv = (float2(at) + 0.5) / float2(g_src_w, g_src_h);
        shown = g_proxy.SampleLevel(g_linear, uv, 0).rgb;
        given = g_model.SampleLevel(g_linear, uv, 0).rgb;
    }
    shown = srgb_to_linear(shown);
    return float4(log2((srgb_to_linear(given) + K) / (shown + K)), log2(dot(shown, LUMA) + 0.02));
}

uint kind_at(int2 at) {
    if (g_kinds_w == 0 || g_kinds_h == 0) {
        return 0;
    }
    int2 size = int2(g_kinds_w, g_kinds_h);
    int2 q = int2((float2(at) + 0.5) * float2(size) / float2(g_src_w, g_src_h));
    return g_kinds.Load(int3(clamp(q, int2(0, 0), size - 1), 0)).g & 7u;
}

// How far a pixel is past holding the model's detail: 0 up to 24 pixels a frame (at 1440
// lines), 1 from 80 on.
float moving(uint2 tid) {
    if (g_motion_w == 0 || g_motion_h == 0) {
        return 0.0;
    }
    float2 size = float2(g_motion_w, g_motion_h);
    int2 at = min(int2((float2(tid) + 0.5) * size / float2(g_src_w, g_src_h)), int2(size) - 1);
    float2 by = g_motion.Load(int3(at, 0)) * float2(g_motion_x, g_motion_y);
    float far = length(by) * 1440.0 / float(g_src_h);
    return isfinite(far) ? smoothstep(24.0, 80.0, far) : 0.0;
}

// The model's light at a pixel without its detail: the mean change within 200 pixels (at
// 1440 lines) on what is of the same kind and about as light.
float3 light_only(int2 at, float4 own) {
    float reach = 200.0 * float(g_src_h) / 1440.0;
    uint kind = kind_at(at);
    float4 sum = float4(own.rgb, 1.0);
    for (int i = 0; i < 28; ++i) {
        float turn = 2.39996323 * float(i);
        int2 q = at + int2(float2(cos(turn), sin(turn)) * sqrt((float(i) + 0.5) / 28.0) * reach);
        if (any(q < 0) || q.x >= (int)g_src_w || q.y >= (int)g_src_h) {
            continue;
        }
        float4 there = change_at(q);
        float apart = (there.a - own.a) / 0.7;
        float part = exp(-apart * apart) * (kind_at(q) == kind ? 1.0 : 0.0);
        sum += float4(there.rgb, 1.0) * part;
    }
    return sum.rgb / sum.a;
}

void resolve_pass(uint2 tid) {
    if (tid.x >= g_src_w || tid.y >= g_src_h) {
        return;
    }
    float4 source = g_src.Load(int3(tid, 0));
    float3 original = decode(source.rgb);
    float3 before = max(original, 0.0);
    float3 paint;
    float strength = strength_of(tid, paint);
    if (g_show != 0) {
        float seen = 0.15 + dot(before, LUMA) / (dot(before, LUMA) + 0.25);
        g_dst[tid] = float4(encode(lerp(original, paint * seen, 0.85)), source.a);
        return;
    }
    strength *= g_change.w * where_strength(int2(tid), before);
    if (strength <= 0.0) {
        g_dst[tid] = float4(g_src_srgb != 0 ? encode(original) : source.rgb, source.a);
        return;
    }
    float3 shown;
    float3 given;
    if (g_same_size != 0) {
        shown = g_proxy.Load(int3(tid, 0)).rgb;
        given = g_model.Load(int3(tid, 0)).rgb;
    } else {
        float2 uv = (float2(tid) + 0.5) / float2(g_src_w, g_src_h);
        shown = g_proxy.SampleLevel(g_linear, uv, 0).rgb;
        given = g_model.SampleLevel(g_linear, uv, 0).rgb;
    }
    float3 change = log2((srgb_to_linear(given) + K) / (srgb_to_linear(shown) + K));
    float3 result = (before + K) * exp2(asked(change, strength)) - K;
    if (g_hdr != 0) {
        // Brightening is held to `g_max_ratio` of the pixel's light (plus
        // a floor): a highlight in a part the model brightened as a whole.
        float was = dot(before, LUMA);
        float now = dot(max(result, 0.0), LUMA);
        float most = was * g_max_ratio + 0.02;
        if (now > most) {
            result *= most / now;
        }
    }
    // Colour outside BT.709, which the proxy cannot hold, is kept as it was.
    result += min(original, 0.0);
    float fast = moving(tid) * g_cars.w;
    [branch] if (fast > 0.0) {
        float3 light = exp2(asked(light_only(int2(tid), change_at(int2(tid))), strength));
        result = lerp(result, (before + K) * light - K + min(original, 0.0), fast);
    }
    g_dst[tid] = float4(encode(finite_or_zero(result)), source.a);
}

[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    if (g_mode == 0) {
        encode_pass(tid.xy);
    } else {
        resolve_pass(tid.xy);
    }
}
