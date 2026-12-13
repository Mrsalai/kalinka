#define NOMINMAX
#include <windows.h>

#include <algorithm>
#include <bit>
#include <cstdio>
#include <d3d12.h>
#include <dxgi1_6.h>
#include <fstream>
#include <random>
#include <string>
#include <vector>

#include <wrl/client.h>
using namespace std;
using Microsoft::WRL::ComPtr;
#define OK(x)                                                                  \
  do {                                                                         \
    HRESULT hr = (x);                                                          \
    if (FAILED(hr)) {                                                          \
      printf("error %08x line %d\n", (unsigned)hr, __LINE__);                  \
      return 1;                                                                \
    }                                                                          \
  } while (0)
#define obj(T, n) ComPtr<ID3D12##T> n
int main() {
  obj(Device, d);
  ComPtr<IDXGIFactory6> factory;
  ComPtr<IDXGIAdapter1> gpu;
  OK(CreateDXGIFactory2(0, IID_PPV_ARGS(&factory)));
  OK(factory->EnumAdapterByGpuPreference(
      0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IID_PPV_ARGS(&gpu)));
  DXGI_ADAPTER_DESC1 desc{};
  gpu->GetDesc1(&desc);
  printf("Device %ls\n", desc.Description);
  if (desc.VendorId != 0x10de)
    return 1;
  OK(D3D12CreateDevice(gpu.Get(), D3D_FEATURE_LEVEL_12_0, IID_PPV_ARGS(&d)));
  obj(CommandQueue, q);
  D3D12_COMMAND_QUEUE_DESC qd{};
  OK(d->CreateCommandQueue(&qd, IID_PPV_ARGS(&q)));
  UINT64 freq;
  OK(q->GetTimestampFrequency(&freq));
  obj(CommandAllocator, ca);
  obj(GraphicsCommandList, l);
  obj(Fence, f);
  OK(d->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT,
                               IID_PPV_ARGS(&ca)));
  OK(d->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, ca.Get(), nullptr,
                          IID_PPV_ARGS(&l)));
  OK(d->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&f)));
  UINT64 seq = 0;
  HANDLE ev = CreateEvent(nullptr, FALSE, FALSE, nullptr);
  auto flush = [&]() -> int {
    OK(l->Close());
    ID3D12CommandList *cs[] = {l.Get()};
    q->ExecuteCommandLists(1, cs);
    OK(q->Signal(f.Get(), ++seq));
    OK(f->SetEventOnCompletion(seq, ev));
    if (WaitForSingleObject(ev, 15000) != WAIT_OBJECT_0)
      return 1;
    OK(d->GetDeviceRemovedReason());
    OK(ca->Reset());
    OK(l->Reset(ca.Get(), nullptr));
    return 0;
  };
  D3D12_ROOT_PARAMETER rp[4]{};
  rp[0].ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV;
  rp[1].ParameterType = D3D12_ROOT_PARAMETER_TYPE_UAV;
  rp[2].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
  rp[2].Constants.Num32BitValues = 8;
  rp[0].Descriptor = {252, 1};
  rp[3].ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV;
  rp[3].Descriptor = {1, 1};
  D3D12_ROOT_SIGNATURE_DESC rd{4, rp};
  ComPtr<ID3DBlob> blob;
  obj(RootSignature, root);
  OK(D3D12SerializeRootSignature(&rd, D3D_ROOT_SIGNATURE_VERSION_1, &blob,
                                 nullptr));
  OK(d->CreateRootSignature(0, blob->GetBufferPointer(), blob->GetBufferSize(),
                            IID_PPV_ARGS(&root)));
  const UINT ins = 4 * 4096, outs = 16 * 64 * 4096;
  const int warm = 12, pairs = 50, dispatches = warm + 2 * pairs;
  obj(QueryHeap, ts);
  D3D12_QUERY_HEAP_DESC td{D3D12_QUERY_HEAP_TYPE_TIMESTAMP, 2 * dispatches};
  OK(d->CreateQueryHeap(&td, IID_PPV_ARGS(&ts)));
  auto buffer = [&](auto &buf, UINT size, D3D12_HEAP_TYPE type,
                    D3D12_RESOURCE_STATES state) -> int {
    D3D12_HEAP_PROPERTIES hp{type};
    hp.CreationNodeMask = hp.VisibleNodeMask = 1;
    D3D12_RESOURCE_DESC r{};
    r.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    r.Width = size;
    r.Height = 1;
    r.DepthOrArraySize = r.MipLevels = 1;
    r.SampleDesc.Count = 1;
    r.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    if (state == D3D12_RESOURCE_STATE_UNORDERED_ACCESS)
      r.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    OK(d->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &r, state, nullptr,
                                  IID_PPV_ARGS(&buf)));
    return 0;
  };
  obj(Resource, up);
  obj(Resource, buf);
  obj(Resource, out[2]);
  obj(Resource, down);
  const auto dst = D3D12_RESOURCE_STATE_COPY_DEST,
             uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
             src = D3D12_RESOURCE_STATE_COPY_SOURCE,
             srv = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
  if (buffer(up, ins, D3D12_HEAP_TYPE_UPLOAD,
             D3D12_RESOURCE_STATE_GENERIC_READ) ||
      buffer(buf, ins, D3D12_HEAP_TYPE_DEFAULT, dst) ||
      buffer(down, 2 * outs + 16 * dispatches, D3D12_HEAP_TYPE_READBACK, dst))
    return 1;
  for (auto &o : out)
    if (buffer(o, outs, D3D12_HEAP_TYPE_DEFAULT, uav))
      return 1;
  auto trans = [&](auto &b, auto a, auto z) {
    D3D12_RESOURCE_BARRIER bar{};
    bar.Transition = {b.Get(), 0, a, z};
    l->ResourceBarrier(1, &bar);
  };

  ofstream csv("pairs.csv");
  csv << "id,groups,pair,first,baseline_us,compact_us\n";
  ifstream cases("probe/cases.txt");
  string id;
  UINT loads, len;
  if (!cases)
    return 4;
  while (cases >> id >> loads >> len) {
    if (len > 128)
      return 4;
    obj(PipelineState, ps[2]);
    for (int i = 0; i < 2; ++i) {
      ifstream inp("probe/" + id + "." + to_string(i) + ".dxil", ios::binary);
      vector<char> bytes((istreambuf_iterator<char>(inp)), {});
      D3D12_COMPUTE_PIPELINE_STATE_DESC pd{};
      pd.pRootSignature = root.Get();
      pd.CS = {bytes.data(), bytes.size()};
      OK(d->CreateComputePipelineState(&pd, IID_PPV_ARGS(&ps[i])));
    }

    vector<UINT> v(ins / 4);
    mt19937 rng(4242);
    for (auto &x : v)
      x = rng();
    for (UINT j = 0; j < len; ++j) {
      UINT idx;
      if (!(cases >> idx) || idx % 10000 >= 3072)
        return 4;
      UINT w = v.at(idx % 10000);
      v[3072 + j] = w;
      v[3200 + j] = idx >= 20000   ? min(w & 0xcfffffffu, 999999u)
                    : idx >= 10000 ? min(w, 999999u)
                                   : w;
    }
    for (UINT groups : {64, 512, 4096}) {
      void *ptr;
      D3D12_RANGE empty{};
      OK(up->Map(0, &empty, &ptr));
      memcpy(ptr, v.data(), ins);
      up->Unmap(0, nullptr);
      l->CopyBufferRegion(buf.Get(), 0, up.Get(), 0, ins);
      auto both = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE |
                  D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER;
      trans(buf, dst, both);
      UINT constants[] = {0, 0, 0, 0, 0, 1024 * 32, 2048 * 32, 0};
      l->SetComputeRootSignature(root.Get());
      l->SetComputeRootShaderResourceView(0, buf->GetGPUVirtualAddress());
      l->SetComputeRoot32BitConstants(2, 8, constants, 0);
      l->SetComputeRootConstantBufferView(3, buf->GetGPUVirtualAddress() +
                                                 3072 * 4);
      auto variant = [](int t) { return ((t / 2) ^ t) & 1; };
      for (int t = 0; t < dispatches; ++t) {
        int i = variant(t);
        l->SetPipelineState(ps[i].Get());
        l->SetComputeRootConstantBufferView(3, buf->GetGPUVirtualAddress() +
                                                   (3072 + i * 128) * 4);
        l->SetComputeRootUnorderedAccessView(1, out[i]->GetGPUVirtualAddress());
        l->EndQuery(ts.Get(), D3D12_QUERY_TYPE_TIMESTAMP, 2 * t);
        l->Dispatch(groups, 1, 1);
        l->EndQuery(ts.Get(), D3D12_QUERY_TYPE_TIMESTAMP, 2 * t + 1);
        D3D12_RESOURCE_BARRIER b{};
        b.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV;
        b.UAV.pResource = nullptr;
        l->ResourceBarrier(1, &b);
      }
      trans(buf, both, dst);
      for (int i = 0; i < 2; ++i) {
        trans(out[i], uav, src);
        l->CopyBufferRegion(down.Get(), i * outs, out[i].Get(), 0, outs);
        trans(out[i], src, uav);
      }
      l->ResolveQueryData(ts.Get(), D3D12_QUERY_TYPE_TIMESTAMP, 0,
                          2 * dispatches, down.Get(), 2 * outs);
      if (flush())
        return 1;
      OK(down->Map(0, nullptr, &ptr));
      auto words = (UINT *)ptr;
      UINT diff = 0;
      for (UINT i = 0; i < groups * 64 * 4; ++i)
        diff += words[i] != words[i + outs / 4];
      auto stamp = (UINT64 *)(words + 2 * outs / 4);
      vector<double> a, b, r;
      int wins = 0;
      for (int t = warm; t < dispatches; t += 2) {
        double us[2];
        for (int k = t; k < t + 2; k++)
          us[variant(k)] = (stamp[k * 2 + 1] - stamp[k * 2]) * 1e6 / freq;
        if (us[0] <= 0 || us[1] <= 0)
          return 2;
        a.push_back(us[0]);
        b.push_back(us[1]);
        r.push_back((us[1] / us[0] - 1) * 100);
        wins += us[1] < us[0];
        csv << id << ',' << groups << ',' << (t - warm) / 2 << ',' << variant(t)
            << ',' << us[0] << ',' << us[1] << '\n';
      }
      down->Unmap(0, &empty);
      for (auto p : {&a, &b, &r})
        sort(p->begin(), p->end());
      printf("hash %s groups %u mismatch %u median %.3f -> %.3f us paired "
             "delta %.2f%% (p10 %.2f p90 %.2f) wins %d/50\n",
             id.c_str(), groups, diff, a[25], b[25], r[25], r[5], r[45], wins);
      fflush(stdout);
      if (diff)
        return 3;
    }
  }
  CloseHandle(ev);
}
