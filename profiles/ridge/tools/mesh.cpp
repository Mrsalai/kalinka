#define NOMINMAX
#include <windows.h>

#include <algorithm>
#include <cstdio>
#include <d3d12.h>
#include <dxgi1_6.h>
#include <fstream>
#include <string>
#include <vector>

#include <wrl.h>
using namespace std;
template <typename T> using P = Microsoft::WRL::ComPtr<T>;
#define CK(x)                                                                  \
  do {                                                                         \
    auto hr = (x);                                                             \
    if (FAILED(hr)) {                                                          \
      fprintf(stderr, "%d %08x %s\n", __LINE__, hr, #x);                       \
      exit(2);                                                                 \
    }                                                                          \
  } while (0)
template <D3D12_PIPELINE_STATE_SUBOBJECT_TYPE K, typename T>
struct alignas(void *) Obj {
  D3D12_PIPELINE_STATE_SUBOBJECT_TYPE k = K;
  T v = {};
};
#define PART(k, t, n) Obj<D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_##k, t> n
struct Stream {
  PART(ROOT_SIGNATURE, ID3D12RootSignature *, rs);
  PART(MS, D3D12_SHADER_BYTECODE, ms);
  PART(PS, D3D12_SHADER_BYTECODE, ps);
  PART(RENDER_TARGET_FORMATS, D3D12_RT_FORMAT_ARRAY, rt);
  PART(PRIMITIVE_TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE, top);
  PART(DEPTH_STENCIL, D3D12_DEPTH_STENCIL_DESC, z);
};
vector<char> file(string s) {
  ifstream f(s, ios::binary);
  if (!f)
    exit(4);
  return {istreambuf_iterator<char>(f), {}};
}
int main(int argc, char **argv) {
  if (argc != 2)
    return 1;
  P<IDXGIFactory6> fac;
  CK(CreateDXGIFactory1(IID_PPV_ARGS(&fac)));
  P<IDXGIAdapter1> ad;
  for (UINT n = 0;; n++) {
    CK(fac->EnumAdapters1(n, &ad));
    DXGI_ADAPTER_DESC1 desc;
    ad->GetDesc1(&desc);
    if (desc.VendorId == 0x10de) {
      fprintf(stderr, "%ls\n", desc.Description);
      break;
    }
    ad.Reset();
  }
  P<ID3D12Device2> dev;
  CK(D3D12CreateDevice(ad.Get(), D3D_FEATURE_LEVEL_12_1, IID_PPV_ARGS(&dev)));
  D3D12_COMMAND_QUEUE_DESC qd = {};
  P<ID3D12CommandQueue> q;
  CK(dev->CreateCommandQueue(&qd, IID_PPV_ARGS(&q)));
  P<ID3D12CommandAllocator> alloc;
  CK(dev->CreateCommandAllocator(qd.Type, IID_PPV_ARGS(&alloc)));
  P<ID3D12GraphicsCommandList6> cmd;
  CK(dev->CreateCommandList(0, qd.Type, alloc.Get(), nullptr,
                            IID_PPV_ARGS(&cmd)));
  P<ID3D12Fence> fence;
  CK(dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&fence)));
  UINT64 seq = 0, hz;
  CK(q->GetTimestampFrequency(&hz));
  auto submit = [&]() {
    CK(cmd->Close());
    ID3D12CommandList *l[] = {cmd.Get()};
    q->ExecuteCommandLists(1, l);
    CK(q->Signal(fence.Get(), ++seq));
    CK(fence->SetEventOnCompletion(seq, nullptr));
    CK(dev->GetDeviceRemovedReason());
    CK(alloc->Reset());
    CK(cmd->Reset(alloc.Get(), nullptr));
  };
  D3D12_ROOT_PARAMETER rp[6] = {};
  rp[0].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
  rp[0].Constants = {0, 0, 20};
  for (int i = 1; i <= 4; i++) {
    rp[i].ParameterType = D3D12_ROOT_PARAMETER_TYPE_SRV;
    rp[i].Descriptor = {i == 1 ? 3u : i == 2 ? 252u : i == 3 ? 253u : 255u, 1};
  }
  rp[5].ParameterType = D3D12_ROOT_PARAMETER_TYPE_CBV;
  rp[5].Descriptor = {1, 1};
  D3D12_DESCRIPTOR_RANGE dr = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 252, 1, 0};
  rp[2].ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE;
  rp[2].DescriptorTable = {1, &dr};
  D3D12_ROOT_SIGNATURE_DESC rd = {
      6, rp, 0, nullptr,
      D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED};
  P<ID3DBlob> sig, err;
  CK(D3D12SerializeRootSignature(&rd, D3D_ROOT_SIGNATURE_VERSION_1, &sig,
                                 &err));
  P<ID3D12RootSignature> rs;
  CK(dev->CreateRootSignature(0, sig->GetBufferPointer(), sig->GetBufferSize(),
                              IID_PPV_ARGS(&rs)));
  auto resource = [&](UINT bytes, D3D12_HEAP_TYPE ht,
                      D3D12_RESOURCE_STATES state, bool rt = false) {
    D3D12_HEAP_PROPERTIES h = {ht};
    h.CreationNodeMask = h.VisibleNodeMask = 1;
    D3D12_RESOURCE_DESC d = {};
    d.Dimension = rt ? D3D12_RESOURCE_DIMENSION_TEXTURE2D
                     : D3D12_RESOURCE_DIMENSION_BUFFER;
    d.Width = bytes;
    d.Height = d.DepthOrArraySize = d.MipLevels = d.SampleDesc.Count = 1;
    d.Layout =
        rt ? D3D12_TEXTURE_LAYOUT_UNKNOWN : D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    if (rt) {
      d.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
      d.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    }
    P<ID3D12Resource> b;
    CK(dev->CreateCommittedResource(&h, D3D12_HEAP_FLAG_NONE, &d, state,
                                    nullptr, IID_PPV_ARGS(&b)));
    return b;
  };
  auto upload = [&](vector<UINT> a) {
    UINT n = a.size() * 4;
    auto b = resource(n, D3D12_HEAP_TYPE_DEFAULT,
                      D3D12_RESOURCE_STATE_COPY_DEST),
         u = resource(n, D3D12_HEAP_TYPE_UPLOAD,
                      D3D12_RESOURCE_STATE_GENERIC_READ);
    void *p;
    CK(u->Map(0, nullptr, &p));
    memcpy(p, a.data(), n);
    u->Unmap(0, nullptr);
    cmd->CopyResource(b.Get(), u.Get());
    D3D12_RESOURCE_BARRIER bar = {};
    bar.Transition = {
        b.Get(), 0, D3D12_RESOURCE_STATE_COPY_DEST,
        (D3D12_RESOURCE_STATES)(D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT |
                                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE |
                                D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER)};
    cmd->ResourceBarrier(1, &bar);
    submit();
    return b;
  };
  auto heap = [&](D3D12_DESCRIPTOR_HEAP_TYPE t, UINT n) {
    P<ID3D12DescriptorHeap> x;
    D3D12_DESCRIPTOR_HEAP_DESC hd = {
        t, n,
        t == D3D12_DESCRIPTOR_HEAP_TYPE_RTV
            ? D3D12_DESCRIPTOR_HEAP_FLAG_NONE
            : D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    CK(dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&x)));
    return x;
  };
  auto rt = resource(1, D3D12_HEAP_TYPE_DEFAULT,
                     D3D12_RESOURCE_STATE_RENDER_TARGET, true);
  auto rtv = heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1);
  auto rh = rtv->GetCPUDescriptorHandleForHeapStart();
  dev->CreateRenderTargetView(rt.Get(), nullptr, rh);
  auto srv = heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 1000000);
  auto view = [&](UINT i, ID3D12Resource *b) {
    auto h = srv->GetCPUDescriptorHandleForHeapStart();
    h.ptr += i * dev->GetDescriptorHandleIncrementSize(
                     D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_SHADER_RESOURCE_VIEW_DESC d = {};
    d.Format = DXGI_FORMAT_R32_TYPELESS;
    d.ViewDimension = D3D12_SRV_DIMENSION_BUFFER;
    d.Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
    d.Buffer.NumElements = b->GetDesc().Width / 4;
    d.Buffer.Flags = D3D12_BUFFER_SRV_FLAG_RAW;
    dev->CreateShaderResourceView(b, &d, h);
  };
  vector<UINT> data(8 << 20);
  auto zero = upload(data);
  for (UINT i = 0; i < 1000000; i++)
    view(i, zero.Get());
  data[5] = 1;
  data[100] = 2;
  auto table = upload(data);
  data[5] = 0;
  data[100] = 0;
  data[45] = 0x40000000;
  auto scenario = upload(data);
  view(2, scenario.Get());
  data[45] = 0;
  for (int k = 0; k < 16; k++)
    data[k] = ((1u + k) << 27) | (16 << 3);
  for (int k = 16; k < 24; k++)
    data[k] = 0;
  for (int k = 65536; k < data.size(); k++)
    data[k] = (k * 2654435761u) & 0x007fffff;
  auto vertices = upload(data);
  constexpr int N = 4, rounds = 90;
  D3D12_QUERY_HEAP_DESC hd = {D3D12_QUERY_HEAP_TYPE_TIMESTAMP, 2 * N * rounds};
  P<ID3D12QueryHeap> times;
  CK(dev->CreateQueryHeap(&hd, IID_PPV_ARGS(&times)));
  auto out = resource(hd.Count * 8, D3D12_HEAP_TYPE_READBACK,
                      D3D12_RESOURCE_STATE_COPY_DEST);
  const char *names[] = {"base", "front", "back", "split"};
  printf("hash,vertices,primitives,round,variant,us\n");

  D3D12_INDIRECT_ARGUMENT_DESC arg{};
  arg.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH;
  D3D12_COMMAND_SIGNATURE_DESC sk{12, 1, &arg, 0};
  P<ID3D12CommandSignature> cmdsig;
  CK(dev->CreateCommandSignature(&sk, nullptr, IID_PPV_ARGS(&cmdsig)));
  const UINT limit = atoi(argv[1]);
  if (limit != 1 && limit != 8 && limit != 99)
    return 1;
  vector<UINT> args(16384 * 3, 1);
  for (UINT t = 0; t < 16384; t++)
    args[t * 3] = (limit == 99 ? ((t * 2654435761u) >> 27) : limit);
  auto argvGpu = upload(args);
  for (string id :
       {"0a2ea81ca59d6510", "0a2ea81ca59d6510.pair",
        "0a2ea81ca59d6510.pair.shared", "18bbb989c875c8fb", "29f7805ffefc2e63",
        "674e860f9713b8ce", "792314eae4f7da77", "b7a81f5b96f4ca93",
        "dbbc6ccc56963935", "fd08d25a8c755b78"}) {
    constexpr UINT records = 16384;
    vector<UINT> full(records * 212), packed(records * 64);
    ifstream layout(id + ".txt");
    int idx, mode;
    vector<pair<int, int>> words;
    int count = 0;
    while (layout >> idx >> mode) {
      if (idx < -1 || idx >= 212 || mode < 0 || mode > 3)
        return 6;
      count += mode == 3 ? 3 : mode == 0 ? 1 : 2;
      if (count > 64)
        return 6;
      words.push_back({idx, mode});
    }
    if (words.empty())
      return 6;
    for (UINT t = 0; t < records; t++) {
      full[t * 212 + 5] = 1;
      full[t * 212 + 192 + 5] = 1;
      full[t * 212 + 208] = 2;

      UINT alias = 5000 + (t % 256);
      full[t * 212 + 192 + 5] = alias;
      int pos = 0;
      for (auto [at, mode] : words) {
        UINT w = at < 0 ? 0 : full[t * 212 + at];
        if (mode == 3) {
          packed[t * 64 + pos++] = (w >> 31) ? 606783u : (std::min)(w, 999999u);
          packed[t * 64 + pos++] = w;
          packed[t * 64 + pos++] = (std::min)(w, 2097151u) << 2;
        } else if (mode == 1 || mode == 2) {
          packed[t * 64 + pos++] =
              (w >> 31) ? 606783u : (std::min)(w & 0xcfffffffu, 999999u);
          packed[t * 64 + pos++] = (w >> 31)   ? w << 4
                                   : mode == 1 ? (w >> 26) & 12
                                               : 0;
        } else
          packed[t * 64 + pos++] = w;
      }
    }
    auto tiny = upload(packed), chunk = upload(full);
    view(10, chunk.Get());
    auto th = srv->GetGPUDescriptorHandleForHeapStart();
    th.ptr += 10 * dev->GetDescriptorHandleIncrementSize(
                       D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    P<ID3D12PipelineState> pso[N];
    bool ok = true;
    auto ps = file(id + ".ps");
    for (int k = 0; k < N; k++) {
      auto ms = file(string(names[k]) + "/" + id + ".dxil");
      Stream st;
      st.rs.v = rs.Get();
      st.ms.v = {ms.data(), ms.size()};
      st.ps.v = {ps.data(), ps.size()};
      st.rt.v.NumRenderTargets = 1;
      st.rt.v.RTFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
      st.top.v = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
      D3D12_PIPELINE_STATE_STREAM_DESC desc = {sizeof(st), &st};
      if (FAILED(dev->CreatePipelineState(&desc, IID_PPV_ARGS(&pso[k])))) {
        fprintf(stderr, "skip %s %d\n", id.c_str(), k);
        ok = false;
        break;
      }
    }
    if (!ok)
      return 5;
    for (UINT nv : {32u, 64u, 112u})
      for (UINT np : {96u}) {
        const UINT groups = limit == 99 ? 32 : limit;
        vector<UINT> idx(1 << 20);
        idx[0] = groups | 0x60000000u;
        idx[1] = 0;
        for (UINT i = 0; i < groups; i++) {
          idx[3 + i * 4] = (nv - 1) | ((np - 1) << 7);
          idx[4 + i * 4] =
              ((32768 + i * 128) & 65535) << 16 | ((i * 64) & 65535);
        }
        for (UINT k = 4 + groups * 4; k < idx.size(); k++)
          idx[k] = (k * 0x9e3779b9u);
        // Separate index streams from headers and triangles. Use a rotating
        // three-index primitive template.
        idx[1] = groups * 4 + 64;
        for (UINT i = 0; i < groups; i++) {
          idx[4 + i * 4] = (40000u << 16) | ((i * 64) & 32767);
        }
        for (UINT j = 0; j < 128; j++) {
          UINT at = 3 + groups * 4 + 40000 + j;
          idx[at] = (j % nv) | (((j + 1) % nv) << 7) | (((j + 2) % nv) << 14);
        }
        auto mesh = upload(idx);
        view(1, mesh.Get());
        for (UINT j = 0; j < 256; j++)
          view(5000 + j, mesh.Get());
        ID3D12DescriptorHeap *heaps[] = {srv.Get()};
        cmd->SetDescriptorHeaps(1, heaps);
        cmd->SetGraphicsRootSignature(rs.Get());
        UINT constants[20] = {};
        constants[10] = 3200;
        cmd->SetGraphicsRoot32BitConstants(0, 20, constants, 0);
        cmd->SetGraphicsRootShaderResourceView(
            1, vertices->GetGPUVirtualAddress());
        cmd->SetGraphicsRootDescriptorTable(2, th);
        cmd->SetGraphicsRootShaderResourceView(4, zero->GetGPUVirtualAddress());
        cmd->SetGraphicsRootShaderResourceView(3, zero->GetGPUVirtualAddress());
        D3D12_VIEWPORT vp = {0, 0, 1, 1, 0, 1};
        D3D12_RECT rect = {0, 0, 1, 1};
        cmd->RSSetViewports(1, &vp);
        cmd->RSSetScissorRects(1, &rect);
        cmd->OMSetRenderTargets(1, &rh, false, nullptr);
        auto which = [=](int r, int k) {
          return (r / 2 + (r % 2 ? N - 1 - k : k)) % N;
        };
        for (int r = 0; r < rounds; r++)
          for (int k = 0; k < N; k++) {
            int i = which(r, k), t = 2 * (r * N + k);
            cmd->SetPipelineState(pso[i].Get());
            cmd->SetGraphicsRootConstantBufferView(
                5, tiny->GetGPUVirtualAddress());
            cmd->EndQuery(times.Get(), D3D12_QUERY_TYPE_TIMESTAMP, t);
            for (UINT d = 0; d < 256; d++) {
              const UINT rec = (r * 256 + d) % records;
              constants[8] = constants[9] = constants[10] = 0;
              cmd->SetGraphicsRoot32BitConstants(0, 20, constants, 0);
              cmd->SetGraphicsRootConstantBufferView(
                  5, tiny->GetGPUVirtualAddress() + rec * 256);
              cmd->ExecuteIndirect(cmdsig.Get(), 1, argvGpu.Get(), rec * 12,
                                   nullptr, 0);
            }
            cmd->EndQuery(times.Get(), D3D12_QUERY_TYPE_TIMESTAMP, t + 1);
          }
        cmd->ResolveQueryData(times.Get(), D3D12_QUERY_TYPE_TIMESTAMP, 0,
                              hd.Count, out.Get(), 0);
        submit();
        UINT64 *ticks;
        CK(out->Map(0, nullptr, (void **)&ticks));
        for (int r = 18; r < rounds; r++)
          for (int k = 0; k < N; k++) {
            int t = 2 * (r * N + k);
            printf("%s,%u,%u,%d,%s,%.5f\n", id.c_str(), nv, np, r,
                   names[which(r, k)], 1e6 * (ticks[t + 1] - ticks[t]) / hz);
          }
        out->Unmap(0, nullptr);
        fflush(stdout);
      }
  }
}
