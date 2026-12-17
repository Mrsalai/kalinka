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
    uint g_format;
};

// Encode one BC4 channel. BC3 alpha and each BC5 channel use the same
// endpoint and 3-bit index representation.
uint2 encode_bc4(float values[16]) {
    float lo = 1.0, hi = 0.0;
    [unroll] for (uint i = 0; i < 16; ++i) { lo = min(lo, values[i]); hi = max(hi, values[i]); }
    uint a = uint(round(saturate(hi) * 255.0));
    uint b = uint(round(saturate(lo) * 255.0));
    if (a == b) { if (a < 255) ++a; else --b; }
    float palette[8];
    palette[0] = float(a) / 255.0; palette[1] = float(b) / 255.0;
    [unroll] for (uint j = 2; j < 8; ++j)
        palette[j] = ((8 - j) * palette[0] + (j - 1) * palette[1]) / 7.0;
    uint2 bits = uint2(a | (b << 8), 0);
    [unroll] for (uint i = 0; i < 16; ++i) {
        float error = 1e30; uint best = 0;
        [unroll] for (uint j = 0; j < 8; ++j) {
            float e = abs(values[i] - palette[j]);
            if (e < error) { error = e; best = j; }
        }
        uint bit = 16 + 3 * i;
        if (bit < 32) {
            bits.x |= best << bit;
            if (bit > 29) bits.y |= best >> (32 - bit);
        } else bits.y |= best << (bit - 32);
    }
    return bits;
}

void insert_bits(inout uint4 block, inout uint position, uint value, uint count) {
    uint word = position >> 5, shift = position & 31;
    block[word] |= value << shift;
    if (shift + count > 32) block[word + 1] |= value >> (32 - shift);
    position += count;
}

// BC7 mode 6 provides a single RGBA subset with 4-bit interpolation indices.
// Quantize both endpoints with their shared per-endpoint p-bit, then enforce
// the anchor's shortened index by swapping endpoints when necessary.
uint4 encode_bc7(float4 pixels[16]) {
    float4 lo = 1.0, hi = 0.0;
    [unroll] for (uint i = 0; i < 16; ++i) { lo = min(lo, pixels[i]); hi = max(hi, pixels[i]); }
    uint4 a = uint4(round(saturate(lo) * 255.0));
    uint4 b = uint4(round(saturate(hi) * 255.0));
    uint pa = (a.r + a.g + a.b + a.a) & 1;
    uint pb = (b.r + b.g + b.b + b.a) & 1;
    a = min((a + 1 - pa) >> 1, 127); b = min((b + 1 - pb) >> 1, 127);
    float4 ea = float4((a << 1) | pa) / 255.0;
    float4 eb = float4((b << 1) | pb) / 255.0;
    static const uint weights[16] = { 0,4,9,13,17,21,26,30,34,38,43,47,51,55,60,64 };
    uint indices[16];
    [unroll] for (uint i = 0; i < 16; ++i) {
        float best_error = 1e30; uint best = 0;
        [unroll] for (uint j = 0; j < 16; ++j) {
            float4 delta = pixels[i] - lerp(ea, eb, float(weights[j]) / 64.0);
            float error = dot(delta, delta);
            if (error < best_error) { best_error = error; best = j; }
        }
        indices[i] = best;
    }
    if (indices[0] >= 8) {
        uint4 tmp = a; a = b; b = tmp;
        uint p = pa; pa = pb; pb = p;
        [unroll] for (uint i = 0; i < 16; ++i) indices[i] = 15 - indices[i];
    }
    uint4 block = 0; uint pos = 0;
    insert_bits(block, pos, 64, 7);
    [unroll] for (uint c = 0; c < 4; ++c) {
        insert_bits(block, pos, a[c], 7); insert_bits(block, pos, b[c], 7);
    }
    insert_bits(block, pos, pa, 1); insert_bits(block, pos, pb, 1);
    insert_bits(block, pos, indices[0], 3);
    [unroll] for (uint i = 1; i < 16; ++i) insert_bits(block, pos, indices[i], 4);
    return block;
}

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
    uint block_bytes = (g_format == 1 || g_format == 4) ? 8 : 16;
    uint offset = tid.y * g_row_pitch + tid.x * block_bytes;
    if (g_format == 4 || g_format == 5) {
        float red[16], green[16];
        [unroll] for (uint i = 0; i < 16; ++i) { red[i] = pixels[i].r; green[i] = pixels[i].g; }
        g_blocks.Store2(offset, encode_bc4(red));
        if (g_format == 5) g_blocks.Store2(offset + 8, encode_bc4(green));
        return;
    }
    if (g_format == 7) { g_blocks.Store4(offset, encode_bc7(pixels)); return; }
    if (g_format == 2 || g_format == 3) {
        if (g_format == 2) {
            uint2 alpha = 0;
            [unroll] for (uint i = 0; i < 16; ++i) {
                uint value = uint(round(saturate(pixels[i].a) * 15.0));
                if (i < 8) alpha.x |= value << (4 * i); else alpha.y |= value << (4 * (i - 8));
            }
            g_blocks.Store2(offset, alpha);
        } else {
            float alpha[16];
            [unroll] for (uint i = 0; i < 16; ++i) alpha[i] = pixels[i].a;
            g_blocks.Store2(offset, encode_bc4(alpha));
        }
        // BC2 and BC3 color blocks always use opaque four-color BC1 mode.
        transparent = false; lo = 1.0; hi = 0.0;
        [unroll] for (uint i = 0; i < 16; ++i) { lo = min(lo, pixels[i].rgb); hi = max(hi, pixels[i].rgb); }
        offset += 8;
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
    g_blocks.Store2(offset, uint2(a | (b << 16), indices));
}
