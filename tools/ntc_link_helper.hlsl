// DXIL library proof: the caller supplies indices into the currently bound
// shader-visible heaps for the experimental resident game-shader variant.
#include <libntc/shaders/Inference.hlsli>

int ntc_address(int p, int size, bool wrap) {
    if (!wrap) return clamp(p, 0, size - 1);
    return ((p % size) + size) % size;
}

float ntc_texel(NtcTextureSetConstants set, Texture2DArray<float4> latent, SamplerState sampler,
                ByteAddressBuffer weights, int2 pos, int mip, uint channel, uint flags) {
    int2 dims = NtcGetTextureDimensions(set, mip);
    pos = int2(ntc_address(pos.x, dims.x, (flags & 1) != 0), ntc_address(pos.y, dims.y, (flags & 2) != 0));
    float values[NTC_MLP_OUTPUT_CHANNELS];
    bool ok = NtcSampleTextureSet(set, latent, sampler, weights, 0, pos, mip, false, values);
    if (!ok || channel >= NTC_MLP_OUTPUT_CHANNELS) return 0;
    float value = saturate(values[channel]);
    return ((flags & 4) != 0 && channel < 3) ? NtcSrgbColorSpace::Decode(value) : value;
}

float ntc_bilinear(NtcTextureSetConstants set, Texture2DArray<float4> latent, SamplerState sampler,
                   ByteAddressBuffer weights, float2 uv, int mip, uint channel, uint flags) {
    float2 coord = uv * float2(NtcGetTextureDimensions(set, mip)) - 0.5;
    int2 p = int2(floor(coord));
    float2 f = frac(coord);
    float a = ntc_texel(set, latent, sampler, weights, p, mip, channel, flags);
    float b = ntc_texel(set, latent, sampler, weights, p + int2(1, 0), mip, channel, flags);
    float c = ntc_texel(set, latent, sampler, weights, p + int2(0, 1), mip, channel, flags);
    float d = ntc_texel(set, latent, sampler, weights, p + int2(1, 1), mip, channel, flags);
    return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
}

export float vodka_ntc_sample(uint latentIndex, uint weightIndex, uint constantIndex, uint samplerIndex,
                               float u, float v, float gameLod, uint firstGameMip, uint channel, uint flags) {
    Texture2DArray<float4> latent = ResourceDescriptorHeap[NonUniformResourceIndex(latentIndex)];
    ByteAddressBuffer weights = ResourceDescriptorHeap[NonUniformResourceIndex(weightIndex)];
    ConstantBuffer<NtcTextureSetConstants> set = ResourceDescriptorHeap[NonUniformResourceIndex(constantIndex)];
    SamplerState sampler = SamplerDescriptorHeap[NonUniformResourceIndex(samplerIndex)];
    int count = NtcGetTextureMipLevels(set);
    float lod = clamp(gameLod - float(firstGameMip), 0.0, float(count - 1));
    if ((flags & 32) != 0) {
        int mip = min(int(floor(lod + 0.5)), count - 1);
        int2 pos = int2(floor(float2(u, v) * float2(NtcGetTextureDimensions(set, mip))));
        return ntc_texel(set, latent, sampler, weights, pos, mip, channel, flags);
    }
    int lo = int(floor(lod)), hi = min(lo + 1, count - 1);
    float a = ntc_bilinear(set, latent, sampler, weights, float2(u, v), lo, channel, flags);
    float b = ntc_bilinear(set, latent, sampler, weights, float2(u, v), hi, channel, flags);
    return lerp(a, b, frac(lod));
}

// Native results are provided by the translated instruction. An absent
// mapping leaves them untouched. LOD is relative to the game's SRV, while
// each NTC chain starts at its own absolute game mip.
export float vodka_ntc_mapped_sample(float nativeValue, uint mapIndex, uint textureIndex,
                                      float u, float v, float viewLod, uint channel, uint flags) {
    ByteAddressBuffer map = ResourceDescriptorHeap[NonUniformResourceIndex(mapIndex)];
    bool probe = (flags & 8) != 0;
    uint sourceSampler = flags >> 8;
    uint samplerCount = map.Load(8);
    if (sourceSampler >= samplerCount) return probe ? 0.0 : nativeValue;
    uint mode = map.Load(map.Load(4) + sourceSampler * 4);
    if ((mode & 16) == 0) return probe ? 0.0 : nativeValue;
    flags = mode & 99;
    uint count = min(map.Load(0), 128u);
    for (uint i = 0; i < count; ++i) {
        uint offset = 16 + i * 32;
        if (map.Load(offset) != textureIndex) continue;
        uint latent = map.Load(offset + 4);
        uint weights = map.Load(offset + 8);
        uint constants = map.Load(offset + 12);
        uint samplerIndex = map.Load(offset + 16);
        uint chainFirst = map.Load(offset + 20);
        uint viewFirst = map.Load(offset + 24);
        uint packed = map.Load(offset + 28);
        uint viewCount = packed & 255;
        flags |= packed >> 8;
        if (viewCount == 0) return probe ? 0.0 : nativeValue;
        if (probe) return 1.0;
        float gameLod = float(viewFirst) + ((flags & 64) != 0 ? 0.0 : clamp(viewLod, 0.0, float(viewCount - 1)));
        return vodka_ntc_sample(latent, weights, constants, samplerIndex,
                                u, v, gameLod, chainFirst, channel, flags);
    }
    return probe ? 0.0 : nativeValue;
}
