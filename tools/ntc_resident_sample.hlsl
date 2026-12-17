// Standalone reference sampler for one resident NTC texture set. The caller
// provides the original game's LOD and the first game level in the set.
// Requires NVIDIA's unmodified RTXNTC-Library include directory at compile time.
#include <libntc/shaders/Inference.hlsli>

ConstantBuffer<NtcTextureSetConstants> textureSet : register(b0);
cbuffer SampleParameters : register(b1) {
    float2 uv;
    float gameLod;
    uint firstGameMip;
    uint wrapU;
    uint wrapV;
    uint convertToLinear;
};
Texture2DArray<float4> latents : register(t0);
ByteAddressBuffer weights : register(t1);
SamplerState latentSampler : register(s0);
RWStructuredBuffer<float4> result : register(u0);

int address(int coord, int size, bool wrap) {
    if (!wrap) return clamp(coord, 0, size - 1);
    return ((coord % size) + size) % size;
}

float4 texel(int2 p, int mip) {
    int2 dims = NtcGetTextureDimensions(textureSet, mip);
    p = int2(address(p.x, dims.x, wrapU != 0), address(p.y, dims.y, wrapV != 0));
    float channels[NTC_MLP_OUTPUT_CHANNELS];
    bool ok = NtcSampleTextureSet(textureSet, latents, latentSampler, weights, 0, p, mip, false, channels);
    if (!ok) return float4(1, 0, 1, 1);
    float4 value = saturate(float4(channels[0], channels[1], channels[2], channels[3]));
    if (convertToLinear != 0) {
        value.r = NtcSrgbColorSpace::Decode(value.r);
        value.g = NtcSrgbColorSpace::Decode(value.g);
        value.b = NtcSrgbColorSpace::Decode(value.b);
    }
    return value;
}

float4 bilinear(int mip) {
    float2 pos = uv * float2(NtcGetTextureDimensions(textureSet, mip)) - 0.5;
    int2 p = int2(floor(pos));
    float2 f = frac(pos);
    return lerp(lerp(texel(p, mip), texel(p + int2(1, 0), mip), f.x),
                lerp(texel(p + int2(0, 1), mip), texel(p + int2(1, 1), mip), f.x), f.y);
}

[numthreads(1, 1, 1)]
void main() {
    int count = NtcGetTextureMipLevels(textureSet);
    float lod = clamp(gameLod - float(firstGameMip), 0.0, float(count - 1));
    int lo = int(floor(lod));
    int hi = min(lo + 1, count - 1);
    result[0] = lerp(bilinear(lo), bilinear(hi), frac(lod));
}
