#define NOMINMAX
#include <windows.h>
#include <dxgi1_6.h>
#include <d3d12.h>
#include <wrl/client.h>
#include <vector>
#include <cstdio>
#include <algorithm>
#include <fstream>
#include <random>
#include <bit>
using namespace std;
using Microsoft::WRL::ComPtr;
#define OK(x) do{HRESULT hr=(x);if(FAILED(hr)){printf("error %08x line %d\n",(unsigned)hr,__LINE__);return 1;}}while(0)
#define obj(T,n) ComPtr<ID3D12##T> n
int main(){
 obj(Device,d);ComPtr<IDXGIFactory6> factory;ComPtr<IDXGIAdapter1> gpu;
 OK(CreateDXGIFactory2(0,IID_PPV_ARGS(&factory)));
 OK(factory->EnumAdapterByGpuPreference(0,DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,IID_PPV_ARGS(&gpu)));
 DXGI_ADAPTER_DESC1 desc{};gpu->GetDesc1(&desc);printf("Device %ls\n",desc.Description);
 if(desc.VendorId!=0x10de)return 1;
 OK(D3D12CreateDevice(gpu.Get(),D3D_FEATURE_LEVEL_12_0,IID_PPV_ARGS(&d)));
 obj(CommandQueue,q);D3D12_COMMAND_QUEUE_DESC qd{};
 OK(d->CreateCommandQueue(&qd,IID_PPV_ARGS(&q)));
 UINT64 freq; OK(q->GetTimestampFrequency(&freq));
 obj(CommandAllocator,ca);obj(GraphicsCommandList,l);obj(Fence,f);
 OK(d->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT,IID_PPV_ARGS(&ca)));
 OK(d->CreateCommandList(0,D3D12_COMMAND_LIST_TYPE_DIRECT,ca.Get(),nullptr,IID_PPV_ARGS(&l)));
 OK(d->CreateFence(0,D3D12_FENCE_FLAG_NONE,IID_PPV_ARGS(&f)));
 UINT64 seq=0;HANDLE ev=CreateEvent(nullptr,FALSE,FALSE,nullptr);
 auto flush=[&]()->int{
  OK(l->Close());ID3D12CommandList* cs[]={l.Get()};q->ExecuteCommandLists(1,cs);
  OK(q->Signal(f.Get(),++seq));OK(f->SetEventOnCompletion(seq,ev));if(WaitForSingleObject(ev,15000)!=WAIT_OBJECT_0)return 1;
  OK(d->GetDeviceRemovedReason());OK(ca->Reset());OK(l->Reset(ca.Get(),nullptr));return 0;
 };

 D3D12_ROOT_PARAMETER rp{};rp.ParameterType=D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;rp.Constants.Num32BitValues=4;
 D3D12_ROOT_SIGNATURE_DESC rd{1,&rp};ComPtr<ID3DBlob> blob;obj(RootSignature,root);
 OK(D3D12SerializeRootSignature(&rd,D3D_ROOT_SIGNATURE_VERSION_1,&blob,nullptr));
 OK(d->CreateRootSignature(0,blob->GetBufferPointer(),blob->GetBufferSize(),IID_PPV_ARGS(&root)));
 auto readfile=[](const char* n){ifstream s(n,ios::binary);return vector<char>((istreambuf_iterator<char>(s)),{});};
 auto vs=readfile("vs.bin");obj(PipelineState,ps[2]);constexpr auto fmt=DXGI_FORMAT_R32_UINT;
 for(int i=0;i<2;++i){
  auto b=readfile(i?"guard.bin":"base.bin");
  D3D12_GRAPHICS_PIPELINE_STATE_DESC p{};p.pRootSignature=root.Get();p.VS={vs.data(),vs.size()};p.PS={b.data(),b.size()};
  p.PrimitiveTopologyType=D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
  p.NumRenderTargets=1;p.RTVFormats[0]=fmt;p.SampleDesc.Count=1;p.SampleMask=~0u;
  p.RasterizerState.FillMode=D3D12_FILL_MODE_SOLID;p.RasterizerState.CullMode=D3D12_CULL_MODE_NONE;p.RasterizerState.DepthClipEnable=TRUE;
  p.BlendState.RenderTarget[0].RenderTargetWriteMask=D3D12_COLOR_WRITE_ENABLE_ALL;
  OK(d->CreateGraphicsPipelineState(&p,IID_PPV_ARGS(&ps[i])));
 }
 const UINT W=512,H=256,size=W*H*4,warm=8,pairs=32, draws=warm+2*pairs;
 obj(QueryHeap,ts);D3D12_QUERY_HEAP_DESC td{D3D12_QUERY_HEAP_TYPE_TIMESTAMP,2*draws};OK(d->CreateQueryHeap(&td,IID_PPV_ARGS(&ts)));
 obj(DescriptorHeap,heap);D3D12_DESCRIPTOR_HEAP_DESC hd{D3D12_DESCRIPTOR_HEAP_TYPE_RTV,2};OK(d->CreateDescriptorHeap(&hd,IID_PPV_ARGS(&heap)));
 obj(Resource,rt[2]);obj(Resource,down);D3D12_CPU_DESCRIPTOR_HANDLE cpu[2];
 for(int i=0;i<3;i++){
  D3D12_HEAP_PROPERTIES hp{i==2?D3D12_HEAP_TYPE_READBACK:D3D12_HEAP_TYPE_DEFAULT};hp.CreationNodeMask=hp.VisibleNodeMask=1;
  D3D12_RESOURCE_DESC r{};r.SampleDesc.Count=1;r.DepthOrArraySize=r.MipLevels=1;
  if(i==2){r.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;r.Width=2*size+16*draws;r.Height=1;r.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    OK(d->CreateCommittedResource(&hp,D3D12_HEAP_FLAG_NONE,&r,D3D12_RESOURCE_STATE_COPY_DEST,nullptr,IID_PPV_ARGS(&down)));continue;}
  r.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;r.Width=W;r.Height=H;r.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;r.Format=fmt;
  OK(d->CreateCommittedResource(&hp,D3D12_HEAP_FLAG_NONE,&r,D3D12_RESOURCE_STATE_RENDER_TARGET,nullptr,IID_PPV_ARGS(&rt[i])));
  cpu[i]=heap->GetCPUDescriptorHandleForHeapStart();cpu[i].ptr+=i*d->GetDescriptorHandleIncrementSize(hd.Type);
  d->CreateRenderTargetView(rt[i].Get(),nullptr,cpu[i]);
 }
 D3D12_VIEWPORT vp{0,0,float(W),float(H),0,1};D3D12_RECT rc{0,0,W,H};float black[4]{};
 auto variant=[](int t){return ((t/2)^t)&1;};ofstream csv("pairs.csv");csv<<"tile,iterations,pair,base_us,helper_us\n";
 for(UINT tile:{0,32,8,2,1})for(UINT it:{24,96}){
  l->SetGraphicsRootSignature(root.Get());l->RSSetViewports(1,&vp);l->RSSetScissorRects(1,&rc);l->IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
  UINT constants[]={max(tile,1u),it,tile,91238};l->SetGraphicsRoot32BitConstants(0,4,constants,0);
  for(auto h:cpu)l->ClearRenderTargetView(h,black,0,nullptr);
  for(UINT t=0;t<draws;t++){
   int i=variant(t);l->SetPipelineState(ps[i].Get());l->OMSetRenderTargets(1,&cpu[i],FALSE,nullptr);
   l->EndQuery(ts.Get(),D3D12_QUERY_TYPE_TIMESTAMP,2*t);
   l->DrawInstanced(tile?3*(W/tile)*(H/tile):3,1,0,0);
   l->EndQuery(ts.Get(),D3D12_QUERY_TYPE_TIMESTAMP,2*t+1);
  }
  for(int i=0;i<2;i++){
   D3D12_RESOURCE_BARRIER b{};b.Transition={rt[i].Get(),0,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_COPY_SOURCE};l->ResourceBarrier(1,&b);
   D3D12_TEXTURE_COPY_LOCATION dst{down.Get(),D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT},src{rt[i].Get(),D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
   dst.PlacedFootprint={i*UINT64(size),{fmt,W,H,1,W*4}};l->CopyTextureRegion(&dst,0,0,0,&src,nullptr);swap(b.Transition.StateBefore,b.Transition.StateAfter);l->ResourceBarrier(1,&b);
  }
  l->ResolveQueryData(ts.Get(),D3D12_QUERY_TYPE_TIMESTAMP,0,2*draws,down.Get(),2*size);
  if(flush())return 1;
  void* ptr;OK(down->Map(0,nullptr,&ptr));auto words=(UINT*)ptr;UINT diff=0,painted=0;
  for(UINT i=0;i<size/4;i++){diff+=words[i]!=words[i+size/4];painted+=words[i]!=0;}
  auto stamp=(UINT64*)(words+2*size/4);vector<double> a,b,r;
  for(int t=warm;t<draws;t+=2){double us[2];for(int j=t;j<t+2;j++)us[variant(j)]=(stamp[2*j+1]-stamp[2*j])*1e6/freq;
    if(us[0]<=0||us[1]<=0)return 2;a.push_back(us[0]);b.push_back(us[1]);r.push_back((us[1]/us[0]-1)*100);csv<<tile<<','<<it<<','<<(t-warm)/2<<','<<us[0]<<','<<us[1]<<'\n';}
  D3D12_RANGE empty{};down->Unmap(0,&empty);for(auto p:{&a,&b,&r})sort(p->begin(),p->end());
  printf("tile %u tail %u nonzero %u mismatched %u median %.3f -> %.3f us paired delta %.2f%% (p10 %.2f p90 %.2f)\n",tile,it,painted,diff,a[16],b[16],r[16],r[3],r[28]);fflush(stdout);
  if(diff||!painted)return 3;
 }
 CloseHandle(ev);
}
