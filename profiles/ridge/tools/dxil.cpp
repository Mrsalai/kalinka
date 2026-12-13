#define NOMINMAX
#include <windows.h>

// Assemble text or check a DXIL container using the same SDK as DXC.
#include <cstdio>
#include <dxcapi.h>
#include <filesystem>
#include <fstream>

#include <wrl.h>
using Microsoft::WRL::ComPtr;

static void check(HRESULT hr) {
  if (FAILED(hr)) {
    fprintf(stderr, "DXC error 0x%08lx\n", hr);
    exit(1);
  }
}

static ComPtr<IDxcBlob> result(IDxcOperationResult *op) {
  HRESULT status;
  check(op->GetStatus(&status));
  if (FAILED(status)) {
    ComPtr<IDxcBlobEncoding> error;
    op->GetErrorBuffer(&error);
    if (error)
      fwrite(error->GetBufferPointer(), 1, error->GetBufferSize(), stderr);
    check(status);
  }
  ComPtr<IDxcBlob> blob;
  check(op->GetResult(&blob));
  return blob;
}

int wmain(int argc, wchar_t **argv) {
  const auto dxc = _wgetenv(L"DXC");
  if (argc != 3 || !dxc)
    return 1;
  auto dll = std::filesystem::path(dxc).parent_path() / L"dxcompiler.dll";
  if (!dll.is_absolute())
    return 1;
  auto module = LoadLibraryExW(dll.c_str(), nullptr,
                               LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
                                   LOAD_LIBRARY_SEARCH_SYSTEM32);
  if (!module)
    return 1;
  auto create = reinterpret_cast<DxcCreateInstanceProc>(
      GetProcAddress(module, "DxcCreateInstance"));
  if (!create)
    return 1;

  ComPtr<IDxcUtils> utils;
  check(create(CLSID_DxcUtils, IID_PPV_ARGS(&utils)));
  ComPtr<IDxcBlobEncoding> src;
  check(utils->LoadFile(argv[1], nullptr, &src));
  ComPtr<IDxcBlob> container = src;
  if (std::filesystem::path(argv[1]).extension() == L".ll") {
    ComPtr<IDxcAssembler> assembler;
    check(create(CLSID_DxcAssembler, IID_PPV_ARGS(&assembler)));
    ComPtr<IDxcOperationResult> assembled;
    check(assembler->AssembleToContainer(src.Get(), &assembled));
    container = result(assembled.Get());
  }
  ComPtr<IDxcValidator> validator;
  check(create(CLSID_DxcValidator, IID_PPV_ARGS(&validator)));
  ComPtr<IDxcOperationResult> validated;
  check(validator->Validate(container.Get(), 0, &validated));
  auto out = result(validated.Get());
  std::ofstream file(argv[2], std::ios::binary);
  file.write(static_cast<const char *>(out->GetBufferPointer()),
             out->GetBufferSize());
  file.close();
  return file.good() ? 0 : 1;
}
