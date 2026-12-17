// Optional adapter to the separately supplied NVIDIA RTXNTC SDK. No SDK
// binaries or headers are distributed with Vodka. All returned data are
// owned by the payload, not by LibNTC's transient context or stream.
#include <windows.h>
#include <libntc/ntc.h>
#include <cstdint>
#include <cstring>
#include <memory>
#include <new>
#include <string>
#include <vector>

namespace {
thread_local std::string last_error;
constexpr uint64_t MaxBytes = 1ull << 30;

struct Subresource {
    uint32_t width, height, row_pitch, mip, layer;
    std::vector<uint8_t> data;
};
struct Payload {
    uint32_t width, height, color_mips, latent_width, latent_height, latent_mips, layers;
    ntc::InferenceData inference{};
    std::vector<uint8_t> weights;
    std::vector<Subresource> latent;
    std::vector<int32_t> fused_first, fused_last;
};
struct Scope {
    HMODULE dll = nullptr;
    ntc::IContext* context = nullptr;
    ntc::IStream* stream = nullptr;
    ntc::ITextureSetMetadata* metadata = nullptr;
    decltype(&ntc::DestroyContext) destroy = nullptr;
    ~Scope() {
        if (metadata) context->DestroyTextureSetMetadata(metadata);
        if (stream) context->CloseMemory(stream);
        if (context && destroy) destroy(context);
        if (dll) FreeLibrary(dll);
    }
};
}

extern "C" {
struct VodkaNtcInfo {
    uint32_t width, height, color_mips, latent_width, latent_height, latent_mips, layers;
    size_t weight_bytes, inference_bytes, subresources;
};
struct VodkaNtcSubresource {
    uint32_t width, height, row_pitch, mip, layer;
    const uint8_t* data;
    size_t size;
};

const char* vodka_ntc_error() { return last_error.c_str(); }
void vodka_ntc_free(void* raw) { delete static_cast<Payload*>(raw); }

void* vodka_ntc_load(const wchar_t* dll_path, void* device, const uint8_t* bytes, size_t size) {
    last_error.clear();
    try {
        if (!dll_path || !device || !bytes || !size || size > MaxBytes) {
            last_error = "invalid NTC input"; return nullptr;
        }
        Scope s;
        s.dll = LoadLibraryW(dll_path);
        if (!s.dll) { last_error = "cannot load libntc.dll"; return nullptr; }
        auto create = reinterpret_cast<decltype(&ntc::CreateContext)>(GetProcAddress(s.dll, "CreateContext"));
        s.destroy = reinterpret_cast<decltype(&ntc::DestroyContext)>(GetProcAddress(s.dll, "DestroyContext"));
        auto error = reinterpret_cast<decltype(&ntc::GetLastErrorMessage)>(GetProcAddress(s.dll, "GetLastErrorMessage"));
        if (!create || !s.destroy || !error) { last_error = "LibNTC entry points missing"; return nullptr; }
        auto check = [&](ntc::Status status, const char* step) {
            if (status == ntc::Status::Ok) return true;
            last_error = std::string(step) + ": " + error();
            return false;
        };
        ntc::ContextParameters params;
        params.cudaDevice = ntc::DisableCudaDevice;
        params.graphicsApi = ntc::GraphicsAPI::D3D12;
        params.d3d12Device = device;
        params.enableCooperativeVector = false;
        auto status = create(&s.context, params);
        if (!s.context || (status != ntc::Status::Ok && status != ntc::Status::CudaUnavailable)) {
            last_error = std::string("CreateContext: ") + error(); return nullptr;
        }
        if (!check(s.context->OpenReadOnlyMemory(bytes, size, &s.stream), "OpenReadOnlyMemory") ||
            !check(s.context->CreateTextureSetMetadataFromStream(s.stream, &s.metadata), "metadata")) return nullptr;
        auto color = s.metadata->GetDesc();
        auto latent = s.metadata->GetLatentTextureDesc();
        if (color.width <= 0 || color.width > 16384 || color.height <= 0 || color.height > 16384 || color.mips <= 0 || color.mips > 16 ||
            latent.width <= 0 || latent.width > 16384 || latent.height <= 0 || latent.height > 16384 || latent.mipLevels <= 0 || latent.mipLevels > 16 ||
            latent.arraySize <= 0 || latent.arraySize > 64) {
            last_error = "unsupported NTC dimensions"; return nullptr;
        }
        auto result = std::make_unique<Payload>();
        result->width = color.width; result->height = color.height; result->color_mips = color.mips;
        result->latent_width = latent.width; result->latent_height = latent.height;
        result->latent_mips = latent.mipLevels; result->layers = latent.arraySize;
        if (!check(s.context->MakeInferenceData(s.metadata, ntc::InferenceWeightType::GenericInt8, 0, &result->inference), "inference constants")) return nullptr;
        const void* weights = nullptr;
        size_t weight_bytes = 0, converted = 0;
        if (!check(s.metadata->GetInferenceWeights(ntc::InferenceWeightType::GenericInt8, &weights, &weight_bytes, &converted), "weights")) return nullptr;
        if (!weights || !weight_bytes || weight_bytes > MaxBytes || converted) {
            last_error = "unsupported NTC weights"; return nullptr;
        }
        auto wp = static_cast<const uint8_t*>(weights);
        result->weights.assign(wp, wp + weight_bytes);
        for (int mip = 0; mip < color.mips; ++mip) {
            int first = -1, last = -1;
            if (!check(s.metadata->GetFusedMipLevels(mip, &first, &last), "fused mip levels")) return nullptr;
            result->fused_first.push_back(first); result->fused_last.push_back(last);
        }
        uint64_t sum = 0;
        // Match D3D12CalcSubresource: mip varies fastest within a layer.
        for (int layer = 0; layer < latent.arraySize; ++layer) for (int mip = 0; mip < latent.mipLevels; ++mip) {
            ntc::LatentTextureFootprint f{};
            if (!check(s.metadata->GetLatentTextureFootprint(mip, layer, f), "latent footprint")) return nullptr;
            if (f.width <= 0 || f.height <= 0 || f.rowPitch < uint64_t(f.width) * 2 || f.rowPitch > UINT32_MAX ||
                f.buffer.rangeInStream.offset > size || f.buffer.rangeInStream.size > size - f.buffer.rangeInStream.offset ||
                f.buffer.uncompressedSize < f.rowPitch * uint64_t(f.height) ||
                f.buffer.uncompressedSize > MaxBytes - sum) {
                last_error = "invalid NTC latent footprint"; return nullptr;
            }
            sum += f.buffer.uncompressedSize;
            Subresource sub{ uint32_t(f.width), uint32_t(f.height), uint32_t(f.rowPitch), uint32_t(mip), uint32_t(layer), {} };
            sub.data.resize(size_t(f.buffer.uncompressedSize));
            auto src = bytes + f.buffer.rangeInStream.offset;
            if (f.buffer.compressionType == ntc::CompressionType::None) {
                if (f.buffer.rangeInStream.size != sub.data.size()) { last_error = "invalid uncompressed latent"; return nullptr; }
                std::memcpy(sub.data.data(), src, sub.data.size());
            } else if (!check(s.context->DecompressBuffer(f.buffer.compressionType, src, size_t(f.buffer.rangeInStream.size),
                        sub.data.data(), sub.data.size(), f.buffer.uncompressedCrc32), "latent decompression")) return nullptr;
            result->latent.push_back(std::move(sub));
        }
        return result.release();
    } catch (const std::exception& e) { last_error = e.what(); return nullptr; }
      catch (...) { last_error = "unknown exception preparing NTC"; return nullptr; }
}

bool vodka_ntc_info(const void* raw, VodkaNtcInfo* out) {
    if (!raw || !out) return false;
    auto& p = *static_cast<const Payload*>(raw);
    *out = {p.width, p.height, p.color_mips, p.latent_width, p.latent_height, p.latent_mips,
        p.layers, p.weights.size(), sizeof(p.inference.constants), p.latent.size()};
    return true;
}
const void* vodka_ntc_weights(const void* raw) { return raw ? static_cast<const Payload*>(raw)->weights.data() : nullptr; }
const void* vodka_ntc_constants(const void* raw) { return raw ? &static_cast<const Payload*>(raw)->inference.constants : nullptr; }
bool vodka_ntc_subresource(const void* raw, size_t index, VodkaNtcSubresource* out) {
    if (!raw || !out) return false;
    auto& p = *static_cast<const Payload*>(raw);
    if (index >= p.latent.size()) return false;
    auto& s = p.latent[index];
    *out = {s.width, s.height, s.row_pitch, s.mip, s.layer, s.data.data(), s.data.size()};
    return true;
}
bool vodka_ntc_fused(const void* raw, uint32_t mip, int32_t* first, int32_t* last) {
    if (!raw || !first || !last) return false;
    auto& p = *static_cast<const Payload*>(raw);
    if (mip >= p.fused_first.size()) return false;
    *first = p.fused_first[mip]; *last = p.fused_last[mip]; return true;
}
}
