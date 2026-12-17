// Standalone LibNTC/D3D12 compatibility probe. Build against NVIDIA's SDK
// headers; load the matching libntc.dll at runtime. No game process needed.
#include <windows.h>
#include <d3d12.h>
#include <libntc/ntc.h>
#include <cstdio>
#include <cstdint>
#include <limits>

int main(int argc, char** argv) {
    if (argc != 3) {
        std::fprintf(stderr, "usage: ntc_d3d12_probe <libntc.dll> <texture.ntc>\n");
        return 2;
    }
    HMODULE library = LoadLibraryA(argv[1]);
    if (!library) { std::fprintf(stderr, "LoadLibrary failed: %lu\n", GetLastError()); return 1; }
    auto create = reinterpret_cast<decltype(&ntc::CreateContext)>(GetProcAddress(library, "CreateContext"));
    auto destroy = reinterpret_cast<decltype(&ntc::DestroyContext)>(GetProcAddress(library, "DestroyContext"));
    auto error = reinterpret_cast<decltype(&ntc::GetLastErrorMessage)>(GetProcAddress(library, "GetLastErrorMessage"));
    if (!create || !destroy || !error) { std::fprintf(stderr, "missing LibNTC entry point\n"); return 1; }
    ID3D12Device* device = nullptr;
    HRESULT hr = D3D12CreateDevice(nullptr, D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&device));
    if (FAILED(hr)) { std::fprintf(stderr, "D3D12CreateDevice: 0x%08lx\n", hr); return 1; }
    ntc::ContextParameters context_params;
    context_params.cudaDevice = ntc::DisableCudaDevice;
    context_params.graphicsApi = ntc::GraphicsAPI::D3D12;
    context_params.d3d12Device = device;
    context_params.enableCooperativeVector = false;
    ntc::IContext* context = nullptr;
    auto status = create(&context, context_params);
    // CUDA is intentionally disabled: LibNTC still returns a usable graphics context.
    if (!context || (status != ntc::Status::Ok && status != ntc::Status::CudaUnavailable)) {
        std::fprintf(stderr, "CreateContext status %d: %s\n", int(status), error()); return 1;
    }
    ntc::IStream* stream = nullptr;
    status = context->OpenFile(argv[2], false, &stream);
    if (status != ntc::Status::Ok) { std::fprintf(stderr, "OpenFile: %s\n", error()); return 1; }
    ntc::ITextureSetMetadata* metadata = nullptr;
    status = context->CreateTextureSetMetadataFromStream(stream, &metadata);
    if (status != ntc::Status::Ok) { std::fprintf(stderr, "CreateTextureSetMetadataFromStream: %s\n", error()); return 1; }
    auto latent = metadata->GetLatentTextureDesc();
    const auto color_desc = metadata->GetDesc();
    for (int mip = 0; mip < color_desc.mips; ++mip) {
        int first = -1, last = -1;
        status = metadata->GetFusedMipLevels(mip, &first, &last);
        if (status != ntc::Status::Ok) { std::fprintf(stderr, "GetFusedMipLevels(%d): %s\n", mip, error()); return 1; }
        std::printf("color mip %d shares latents with mips %d..%d\n", mip, first, last);
    }
    uint64_t disk = 0, unpacked = 0;
    for (int mip = 0; mip < latent.mipLevels; ++mip) {
        for (int slice = 0; slice < latent.arraySize; ++slice) {
            ntc::LatentTextureFootprint f{};
            status = metadata->GetLatentTextureFootprint(mip, slice, f);
            if (status != ntc::Status::Ok || f.buffer.rangeInStream.size > UINT64_MAX - disk || f.buffer.uncompressedSize > UINT64_MAX - unpacked) {
                std::fprintf(stderr, "GetLatentTextureFootprint: %s\n", error()); return 1;
            }
            disk += f.buffer.rangeInStream.size;
            unpacked += f.buffer.uncompressedSize;
        }
    }
    auto weights_type = metadata->GetBestSupportedWeightType();
    const void* weights = nullptr;
    size_t weights_bytes = 0, converted_bytes = 0;
    status = metadata->GetInferenceWeights(weights_type, &weights, &weights_bytes, &converted_bytes);
    if (status != ntc::Status::Ok) { std::fprintf(stderr, "GetInferenceWeights: %s\n", error()); return 1; }
    ntc::MakeDecompressionComputePassParameters params;
    params.textureSetMetadata = metadata;
    params.weightType = weights_type;
    ntc::ComputePassDesc pass{};
    status = context->MakeDecompressionComputePass(params, &pass);
    if (status != ntc::Status::Ok) { std::fprintf(stderr, "MakeDecompressionComputePass: %s\n", error()); return 1; }
    std::printf("NTC latent mips=%d layers=%d disk_bytes=%llu unpacked_bytes=%llu weights_bytes=%zu converted_bytes=%zu\n",
        latent.mipLevels, latent.arraySize, static_cast<unsigned long long>(disk),
        static_cast<unsigned long long>(unpacked), weights_bytes, converted_bytes);
    std::printf("D3D12 decode shader_bytes=%zu dispatch=%dx%d\n", pass.computeShaderSize, pass.dispatchWidth, pass.dispatchHeight);
    D3D12_DESCRIPTOR_RANGE ranges[2]{};
    ranges[0].RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_SRV;
    ranges[0].NumDescriptors = 2;
    ranges[0].BaseShaderRegister = 1;
    ranges[1].RangeType = D3D12_DESCRIPTOR_RANGE_TYPE_UAV;
    ranges[1].NumDescriptors = 1;
    ranges[1].RegisterSpace = 1;
    D3D12_ROOT_PARAMETER root_params[3]{};
    root_params[0].ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV;
    root_params[0].Descriptor.ShaderRegister = 0;
    root_params[1].ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
    root_params[1].DescriptorTable.NumDescriptorRanges = 1;
    root_params[1].DescriptorTable.pDescriptorRanges = &ranges[0];
    root_params[2].ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
    root_params[2].DescriptorTable.NumDescriptorRanges = 1;
    root_params[2].DescriptorTable.pDescriptorRanges = &ranges[1];
    D3D12_STATIC_SAMPLER_DESC sampler{};
    sampler.Filter = D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT;
    sampler.AddressU = sampler.AddressV = sampler.AddressW = D3D12_TEXTURE_ADDRESS_MODE_WRAP;
    sampler.ShaderRegister = 3;
    sampler.MaxLOD = D3D12_FLOAT32_MAX;
    sampler.ComparisonFunc = D3D12_COMPARISON_FUNC_ALWAYS;
    D3D12_ROOT_SIGNATURE_DESC root_desc{};
    root_desc.NumParameters = 3;
    root_desc.pParameters = root_params;
    root_desc.NumStaticSamplers = 1;
    root_desc.pStaticSamplers = &sampler;
    ID3DBlob* signature = nullptr;
    ID3DBlob* errors = nullptr;
    hr = D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &signature, &errors);
    if (FAILED(hr)) { std::fprintf(stderr, "root signature: 0x%08lx %s\n", hr, errors ? (const char*)errors->GetBufferPointer() : ""); return 1; }
    ID3D12RootSignature* root = nullptr;
    hr = device->CreateRootSignature(0, signature->GetBufferPointer(), signature->GetBufferSize(), IID_PPV_ARGS(&root));
    signature->Release();
    if (errors) errors->Release();
    if (FAILED(hr)) { std::fprintf(stderr, "CreateRootSignature: 0x%08lx\n", hr); return 1; }
    D3D12_COMPUTE_PIPELINE_STATE_DESC pipeline_desc{};
    pipeline_desc.pRootSignature = root;
    pipeline_desc.CS = { pass.computeShader, pass.computeShaderSize };
    ID3D12PipelineState* pipeline = nullptr;
    hr = device->CreateComputePipelineState(&pipeline_desc, IID_PPV_ARGS(&pipeline));
    if (FAILED(hr)) { std::fprintf(stderr, "CreateComputePipelineState: 0x%08lx\n", hr); return 1; }
    std::printf("D3D12 NTC compute pipeline created successfully\n");
    pipeline->Release();
    root->Release();
    ntc::InferenceData inference{};
    status = context->MakeInferenceData(metadata, ntc::InferenceWeightType::GenericInt8, 0, &inference);
    if (status != ntc::Status::Ok) { std::fprintf(stderr, "MakeInferenceData: %s\n", error()); return 1; }
    // Report allocation sizes and copy footprints, not just compressed file
    // size: latent data can be GDeflate-compressed and D3D rows are padded.
    D3D12_RESOURCE_DESC latent_desc{};
    latent_desc.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    latent_desc.Width = latent.width;
    latent_desc.Height = latent.height;
    latent_desc.DepthOrArraySize = static_cast<UINT16>(latent.arraySize);
    latent_desc.MipLevels = static_cast<UINT16>(latent.mipLevels);
    latent_desc.Format = DXGI_FORMAT_B4G4R4A4_UNORM;
    latent_desc.SampleDesc.Count = 1;
    auto alloc = device->GetResourceAllocationInfo(0, 1, &latent_desc);
    UINT64 staging = 0;
    device->GetCopyableFootprints(&latent_desc, 0, latent.arraySize * latent.mipLevels, 0, nullptr, nullptr, nullptr, &staging);
    auto desc = metadata->GetDesc();
    D3D12_RESOURCE_DESC bc_desc{};
    bc_desc.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    bc_desc.Width = desc.width;
    bc_desc.Height = desc.height;
    bc_desc.DepthOrArraySize = 1;
    bc_desc.MipLevels = static_cast<UINT16>(desc.mips);
    bc_desc.Format = DXGI_FORMAT_BC1_UNORM;
    bc_desc.SampleDesc.Count = 1;
    auto bc_alloc = device->GetResourceAllocationInfo(0, 1, &bc_desc);
    UINT64 bc_staging = 0;
    device->GetCopyableFootprints(&bc_desc, 0, desc.mips, 0, nullptr, nullptr, nullptr, &bc_staging);
    std::printf("color=%dx%d color_mips=%d latent_alloc=%llu latent_upload_footprint=%llu bc1_alloc=%llu bc1_upload_footprint=%llu\n",
        desc.width, desc.height, desc.mips, static_cast<unsigned long long>(alloc.SizeInBytes),
        static_cast<unsigned long long>(staging), static_cast<unsigned long long>(bc_alloc.SizeInBytes),
        static_cast<unsigned long long>(bc_staging));
    context->DestroyTextureSetMetadata(metadata);
    context->CloseFile(stream);
    destroy(context);
    device->Release();
    FreeLibrary(library);
    return 0;
}
