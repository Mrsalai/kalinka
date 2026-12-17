// Decode one resident NTC mip into BC1 blocks on the GPU. The host supplies
// a D3D12 copyable row pitch and copies the completed buffer into the native
// texture before publishing that mip. No CPU BC1 upload is required.
#include <libntc/shaders/Inference.hlsli>

Texture2DArray<float4> g_latent : register(t0);
ByteAddressBuffer g_weights : register(t1);
ConstantBuffer<NtcTextureSetConstants> g_set : register(b0);
SamplerState g_sampler : register(s0);
RWByteAddressBuffer g_blocks : register(u0);
cbuffer Params : register(b1) {
    uint g_mip;
    uint g_width;
    uint g_height;
    uint g_row_pitch;
};

uint pack565(float3 c) {
    uint3 q = uint3(round(saturate(c) * float3(31.0, 63.0, 31.0)));
    return (q.r << 11) | (q.g << 5) | q.b;
}

float3 unpack565(uint c) {
    return float3((c >> 11) & 31, (c >> 5) & 63, c & 31) / float3(31.0, 63.0, 31.0);
}

[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint2 block_count = (uint2(g_width, g_height) + 3) / 4;
    if (tid.x >= block_count.x || tid.y >= block_count.y) return;
    float4 pixels[16];
    float3 lo = 1.0, hi = 0.0;
    bool transparent = false;
    [loop] for (uint y = 0; y < 4; ++y) {
        [loop] for (uint x = 0; x < 4; ++x) {
            uint i = y * 4 + x;
            int2 pos = int2(min(tid.xy * 4 + uint2(x, y), uint2(g_width - 1, g_height - 1)));
            float values[NTC_MLP_OUTPUT_CHANNELS];
            bool valid = NtcSampleTextureSet(g_set, g_latent, g_sampler, g_weights, 0, pos, int(g_mip), false, values);
            float4 color = valid ? saturate(float4(values[0], values[1], values[2], values[3])) : 0.0;
            pixels[i] = color;
            if (color.a < 0.5) transparent = true;
            else { lo = min(lo, color.rgb); hi = max(hi, color.rgb); }
        }
    }
    uint a = pack565(hi), b = pack565(lo);
    if (transparent) {
        if (a > b) { uint t = a; a = b; b = t; }
    } else {
        if (a < b) { uint t = a; a = b; b = t; }
        if (a == b) { if (a == 65535) b -= 1; else a += 1; }
    }
    float3 colors[4];
    colors[0] = unpack565(a);
    colors[1] = unpack565(b);
    colors[2] = transparent ? (colors[0] + colors[1]) * 0.5 : (2.0 * colors[0] + colors[1]) / 3.0;
    colors[3] = transparent ? 0.0 : (colors[0] + 2.0 * colors[1]) / 3.0;
    uint indices = 0;
    [unroll] for (uint i = 0; i < 16; ++i) {
        uint best = 0;
        float best_error = 1e30;
        if (transparent && pixels[i].a < 0.5) best = 3;
        else {
            [unroll] for (uint j = 0; j < 4; ++j) {
                if (transparent && j == 3) continue;
                float3 delta = pixels[i].rgb - colors[j];
                float error = dot(delta, delta);
                if (error < best_error) { best_error = error; best = j; }
            }
        }
        indices |= best << (2 * i);
    }
    g_blocks.Store2(tid.y * g_row_pitch + tid.x * 8, uint2(a | (b << 16), indices));
}
