// Private application UI compositor for the output of the game's own DXGI factory.
// Native HDR10, full-frame presentation and a single direct queue only.
#include <windows.h>
#include <dxgi1_6.h>
#include <d3d12.h>
#include <atomic>
#include <wrl/client.h>
#include <new>
using Microsoft::WRL::ComPtr;
extern "C" void local_hdr_output(IDXGISwapChain4*,ID3D12CommandQueue*);
extern "C" void local_hdr_complete(IDXGISwapChain4*,unsigned);
extern "C" void local_hdr_target(IDXGISwapChain4*);
extern "C" void local_hdr_color(IDXGISwapChain4*,unsigned);
extern "C" unsigned local_hdr_stop(IDXGISwapChain4*,unsigned);
struct HdrSurface final:public IDXGISwapChain4 {
    std::atomic<ULONG> refs{1}; ComPtr<IDXGISwapChain4> inner;
    explicit HdrSurface(IDXGISwapChain4* ptr):inner(ptr){}
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override { auto n=--refs; if(!n) delete this; return n; }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id,void**v) override {
        if(!v)return E_POINTER;
        if(id==__uuidof(IDXGISwapChain4) || id==__uuidof(IDXGISwapChain3) || id==__uuidof(IDXGISwapChain2) || id==__uuidof(IDXGISwapChain1) || id==__uuidof(IDXGISwapChain) || id==__uuidof(IDXGIDeviceSubObject) || id==__uuidof(IDXGIObject) || id==__uuidof(IUnknown)){
             *v=static_cast<IDXGISwapChain4*>(this); AddRef(); return S_OK;
        }
        return inner->QueryInterface(id,v);
    }
    HRESULT STDMETHODCALLTYPE SetPrivateData(REFGUID Name, UINT DataSize, const void *pData) override {
        return inner->SetPrivateData(Name, DataSize, pData);
    }
    HRESULT STDMETHODCALLTYPE SetPrivateDataInterface(REFGUID Name, const IUnknown *pUnknown) override {
        return inner->SetPrivateDataInterface(Name, pUnknown);
    }
    HRESULT STDMETHODCALLTYPE GetPrivateData(REFGUID Name, UINT *pDataSize, void *pData) override {
        return inner->GetPrivateData(Name, pDataSize, pData);
    }
    HRESULT STDMETHODCALLTYPE GetParent(REFIID riid, void **ppParent) override {
        return inner->GetParent(riid, ppParent);
    }
    HRESULT STDMETHODCALLTYPE GetDevice(REFIID riid, void **ppDevice) override {
        return inner->GetDevice(riid, ppDevice);
    }
    HRESULT STDMETHODCALLTYPE Present(UINT SyncInterval, UINT Flags) override {
        if(Flags&DXGI_PRESENT_TEST) return inner->Present(SyncInterval, Flags);
        if((Flags&~DXGI_PRESENT_ALLOW_TEARING)!=0 || !queue) {
            local_hdr_stop(inner.Get(),4);
            return inner->Present(SyncInterval, Flags);
        }
        local_hdr_output(inner.Get(),queue.Get());
        const auto hr=inner->Present(SyncInterval, Flags);
        local_hdr_complete(inner.Get(),hr==S_OK);
        return hr;
    }
    HRESULT STDMETHODCALLTYPE GetBuffer(UINT Buffer, REFIID riid, void **ppSurface) override {
        return inner->GetBuffer(Buffer, riid, ppSurface);
    }
    HRESULT STDMETHODCALLTYPE SetFullscreenState(BOOL Fullscreen, IDXGIOutput *pTarget) override {
        if(Fullscreen)local_hdr_stop(inner.Get(),3);
        return inner->SetFullscreenState(Fullscreen, pTarget);
    }
    HRESULT STDMETHODCALLTYPE GetFullscreenState(BOOL *pFullscreen, IDXGIOutput **ppTarget) override {
        return inner->GetFullscreenState(pFullscreen, ppTarget);
    }
    HRESULT STDMETHODCALLTYPE GetDesc(DXGI_SWAP_CHAIN_DESC *pDesc) override {
        return inner->GetDesc(pDesc);
    }
    HRESULT STDMETHODCALLTYPE ResizeBuffers(UINT BufferCount, UINT Width, UINT Height, DXGI_FORMAT NewFormat, UINT SwapChainFlags) override {
        if(!local_hdr_stop(inner.Get(),1))return DXGI_ERROR_WAS_STILL_DRAWING;
        return inner->ResizeBuffers(BufferCount, Width, Height, NewFormat, SwapChainFlags);
    }
    HRESULT STDMETHODCALLTYPE ResizeTarget(const DXGI_MODE_DESC *pNewTargetParameters) override {
        return inner->ResizeTarget(pNewTargetParameters);
    }
    HRESULT STDMETHODCALLTYPE GetContainingOutput(IDXGIOutput **ppOutput) override {
        return inner->GetContainingOutput(ppOutput);
    }
    HRESULT STDMETHODCALLTYPE GetFrameStatistics(DXGI_FRAME_STATISTICS *pStats) override {
        return inner->GetFrameStatistics(pStats);
    }
    HRESULT STDMETHODCALLTYPE GetLastPresentCount(UINT *pLastPresentCount) override {
        return inner->GetLastPresentCount(pLastPresentCount);
    }
    HRESULT STDMETHODCALLTYPE GetDesc1(DXGI_SWAP_CHAIN_DESC1 *pDesc) override {
        return inner->GetDesc1(pDesc);
    }
    HRESULT STDMETHODCALLTYPE GetFullscreenDesc(DXGI_SWAP_CHAIN_FULLSCREEN_DESC *pDesc) override {
        return inner->GetFullscreenDesc(pDesc);
    }
    HRESULT STDMETHODCALLTYPE GetHwnd(HWND *pHwnd) override {
        return inner->GetHwnd(pHwnd);
    }
    HRESULT STDMETHODCALLTYPE GetCoreWindow(REFIID refiid, void **ppUnk) override {
        return inner->GetCoreWindow(refiid, ppUnk);
    }
    HRESULT STDMETHODCALLTYPE Present1(UINT SyncInterval, UINT PresentFlags, const DXGI_PRESENT_PARAMETERS *pPresentParameters) override {
        if(PresentFlags&DXGI_PRESENT_TEST) return inner->Present1(SyncInterval, PresentFlags, pPresentParameters);
        if(pPresentParameters && (pPresentParameters->DirtyRectsCount||pPresentParameters->pScrollRect||
              pPresentParameters->pScrollOffset)){local_hdr_stop(inner.Get(),5);return inner->Present1(SyncInterval, PresentFlags, pPresentParameters);}
        if(PresentFlags&DXGI_PRESENT_TEST) return inner->Present1(SyncInterval, PresentFlags, pPresentParameters);
        if((PresentFlags&~DXGI_PRESENT_ALLOW_TEARING)!=0 || !queue) {
            local_hdr_stop(inner.Get(),4);
            return inner->Present1(SyncInterval, PresentFlags, pPresentParameters);
        }
        local_hdr_output(inner.Get(),queue.Get());
        const auto hr=inner->Present1(SyncInterval, PresentFlags, pPresentParameters);
        local_hdr_complete(inner.Get(),hr==S_OK);
        return hr;
    }
    BOOL STDMETHODCALLTYPE IsTemporaryMonoSupported() override {
        return inner->IsTemporaryMonoSupported();
    }
    HRESULT STDMETHODCALLTYPE GetRestrictToOutput(IDXGIOutput **ppRestrictToOutput) override {
        return inner->GetRestrictToOutput(ppRestrictToOutput);
    }
    HRESULT STDMETHODCALLTYPE SetBackgroundColor(const DXGI_RGBA *pColor) override {
        return inner->SetBackgroundColor(pColor);
    }
    HRESULT STDMETHODCALLTYPE GetBackgroundColor(DXGI_RGBA *pColor) override {
        return inner->GetBackgroundColor(pColor);
    }
    HRESULT STDMETHODCALLTYPE SetRotation(DXGI_MODE_ROTATION Rotation) override {
        return inner->SetRotation(Rotation);
    }
    HRESULT STDMETHODCALLTYPE GetRotation(DXGI_MODE_ROTATION *pRotation) override {
        return inner->GetRotation(pRotation);
    }
    HRESULT STDMETHODCALLTYPE SetSourceSize(UINT Width, UINT Height) override {
        return inner->SetSourceSize(Width, Height);
    }
    HRESULT STDMETHODCALLTYPE GetSourceSize(UINT *pWidth, UINT *pHeight) override {
        return inner->GetSourceSize(pWidth, pHeight);
    }
    HRESULT STDMETHODCALLTYPE SetMaximumFrameLatency(UINT MaxLatency) override {
        return inner->SetMaximumFrameLatency(MaxLatency);
    }
    HRESULT STDMETHODCALLTYPE GetMaximumFrameLatency(UINT *pMaxLatency) override {
        return inner->GetMaximumFrameLatency(pMaxLatency);
    }
    HANDLE STDMETHODCALLTYPE GetFrameLatencyWaitableObject() override {
        return inner->GetFrameLatencyWaitableObject();
    }
    HRESULT STDMETHODCALLTYPE SetMatrixTransform(const DXGI_MATRIX_3X2_F *pMatrix) override {
        return inner->SetMatrixTransform(pMatrix);
    }
    HRESULT STDMETHODCALLTYPE GetMatrixTransform(DXGI_MATRIX_3X2_F *pMatrix) override {
        return inner->GetMatrixTransform(pMatrix);
    }
    UINT STDMETHODCALLTYPE GetCurrentBackBufferIndex() override {
        return inner->GetCurrentBackBufferIndex();
    }
    HRESULT STDMETHODCALLTYPE CheckColorSpaceSupport(DXGI_COLOR_SPACE_TYPE ColorSpace, UINT *pColorSpaceSupport) override {
        return inner->CheckColorSpaceSupport(ColorSpace, pColorSpaceSupport);
    }
    HRESULT STDMETHODCALLTYPE SetColorSpace1(DXGI_COLOR_SPACE_TYPE ColorSpace) override {
        const HRESULT hr=inner->SetColorSpace1(ColorSpace);
        local_hdr_color(inner.Get(),SUCCEEDED(hr)&&ColorSpace==DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
        return hr;
    }
    HRESULT STDMETHODCALLTYPE ResizeBuffers1(UINT BufferCount, UINT Width, UINT Height, DXGI_FORMAT Format, UINT SwapChainFlags, const UINT *pCreationNodeMask, IUnknown *const *ppPresentQueue) override {
        if(!local_hdr_stop(inner.Get(),2))return DXGI_ERROR_WAS_STILL_DRAWING;
        return inner->ResizeBuffers1(BufferCount, Width, Height, Format, SwapChainFlags, pCreationNodeMask, ppPresentQueue);
    }
    HRESULT STDMETHODCALLTYPE SetHDRMetaData(DXGI_HDR_METADATA_TYPE Type, UINT Size, void *pMetaData) override {
        return inner->SetHDRMetaData(Type, Size, pMetaData);
    }
    ComPtr<ID3D12CommandQueue> queue;
    ~HdrSurface(){local_hdr_stop(inner.Get(),6);}
};
struct HdrFactory final:public IDXGIFactory7 {
    std::atomic<ULONG> refs{1}; ComPtr<IDXGIFactory7> inner;
    explicit HdrFactory(IDXGIFactory7* ptr):inner(ptr){}
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override { auto n=--refs; if(!n) delete this; return n; }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id,void**v) override {
        if(!v)return E_POINTER;
        if(id==__uuidof(IDXGIFactory7) || id==__uuidof(IDXGIFactory6) || id==__uuidof(IDXGIFactory5) || id==__uuidof(IDXGIFactory4) || id==__uuidof(IDXGIFactory3) || id==__uuidof(IDXGIFactory2) || id==__uuidof(IDXGIFactory1) || id==__uuidof(IDXGIFactory) || id==__uuidof(IDXGIObject) || id==__uuidof(IUnknown)){
             *v=static_cast<IDXGIFactory7*>(this); AddRef(); return S_OK;
        }
        return inner->QueryInterface(id,v);
    }
    HRESULT STDMETHODCALLTYPE SetPrivateData(REFGUID Name, UINT DataSize, const void *pData) override {
        return inner->SetPrivateData(Name, DataSize, pData);
    }
    HRESULT STDMETHODCALLTYPE SetPrivateDataInterface(REFGUID Name, const IUnknown *pUnknown) override {
        return inner->SetPrivateDataInterface(Name, pUnknown);
    }
    HRESULT STDMETHODCALLTYPE GetPrivateData(REFGUID Name, UINT *pDataSize, void *pData) override {
        return inner->GetPrivateData(Name, pDataSize, pData);
    }
    HRESULT STDMETHODCALLTYPE GetParent(REFIID riid, void **ppParent) override {
        return inner->GetParent(riid, ppParent);
    }
    HRESULT STDMETHODCALLTYPE EnumAdapters(UINT Adapter, IDXGIAdapter **ppAdapter) override {
        return inner->EnumAdapters(Adapter, ppAdapter);
    }
    HRESULT STDMETHODCALLTYPE MakeWindowAssociation(HWND WindowHandle, UINT Flags) override {
        return inner->MakeWindowAssociation(WindowHandle, Flags);
    }
    HRESULT STDMETHODCALLTYPE GetWindowAssociation(HWND *pWindowHandle) override {
        return inner->GetWindowAssociation(pWindowHandle);
    }
    HRESULT STDMETHODCALLTYPE CreateSwapChain(IUnknown *pDevice, DXGI_SWAP_CHAIN_DESC *pDesc, IDXGISwapChain **ppSwapChain) override {
        return inner->CreateSwapChain(pDevice, pDesc, ppSwapChain);
    }
    HRESULT STDMETHODCALLTYPE CreateSoftwareAdapter(HMODULE Module, IDXGIAdapter **ppAdapter) override {
        return inner->CreateSoftwareAdapter(Module, ppAdapter);
    }
    HRESULT STDMETHODCALLTYPE EnumAdapters1(UINT Adapter, IDXGIAdapter1 **ppAdapter) override {
        return inner->EnumAdapters1(Adapter, ppAdapter);
    }
    BOOL STDMETHODCALLTYPE IsCurrent() override {
        return inner->IsCurrent();
    }
    BOOL STDMETHODCALLTYPE IsWindowedStereoEnabled() override {
        return inner->IsWindowedStereoEnabled();
    }
    HRESULT STDMETHODCALLTYPE CreateSwapChainForHwnd(IUnknown *pDevice, HWND hWnd, const DXGI_SWAP_CHAIN_DESC1 *pDesc, const DXGI_SWAP_CHAIN_FULLSCREEN_DESC *pFullscreenDesc, IDXGIOutput *pRestrictToOutput, IDXGISwapChain1 **ppSwapChain) override {

        const HRESULT hr=inner->CreateSwapChainForHwnd(pDevice, hWnd, pDesc, pFullscreenDesc, pRestrictToOutput, ppSwapChain);
        if(FAILED(hr)||!ppSwapChain||!*ppSwapChain||!pDesc||hWnd!=game||
            pDesc->Format!=DXGI_FORMAT_R10G10B10A2_UNORM||
            pDesc->Width!=3840||pDesc->Height!=2160||pDesc->SampleDesc.Count!=1||
            !(pDesc->BufferUsage&DXGI_USAGE_RENDER_TARGET_OUTPUT))return hr;
        ComPtr<IDXGISwapChain4> chain;
        ComPtr<ID3D12CommandQueue> q;
        ComPtr<IUnknown> identity;
        if(SUCCEEDED((*ppSwapChain)->QueryInterface(IID_PPV_ARGS(&chain)))&&
           SUCCEEDED(pDevice->QueryInterface(IID_PPV_ARGS(&q)))&&
           q->GetDesc().Type==D3D12_COMMAND_LIST_TYPE_DIRECT&&
           SUCCEEDED(q->GetDevice(IID_PPV_ARGS(&identity)))&&identity.Get()==device.Get()) {
            auto view=new(std::nothrow) HdrSurface(chain.Get());
            if(!view)return hr;
            view->queue=q;
            local_hdr_target(chain.Get());
            (*ppSwapChain)->Release();
            *ppSwapChain=view;
        }
        return hr;
    }
    HRESULT STDMETHODCALLTYPE CreateSwapChainForCoreWindow(IUnknown *pDevice, IUnknown *pWindow, const DXGI_SWAP_CHAIN_DESC1 *pDesc, IDXGIOutput *pRestrictToOutput, IDXGISwapChain1 **ppSwapChain) override {
        return inner->CreateSwapChainForCoreWindow(pDevice, pWindow, pDesc, pRestrictToOutput, ppSwapChain);
    }
    HRESULT STDMETHODCALLTYPE GetSharedResourceAdapterLuid(HANDLE hResource, LUID *pLuid) override {
        return inner->GetSharedResourceAdapterLuid(hResource, pLuid);
    }
    HRESULT STDMETHODCALLTYPE RegisterStereoStatusWindow(HWND WindowHandle, UINT wMsg, DWORD *pdwCookie) override {
        return inner->RegisterStereoStatusWindow(WindowHandle, wMsg, pdwCookie);
    }
    HRESULT STDMETHODCALLTYPE RegisterStereoStatusEvent(HANDLE hEvent, DWORD *pdwCookie) override {
        return inner->RegisterStereoStatusEvent(hEvent, pdwCookie);
    }
    void STDMETHODCALLTYPE UnregisterStereoStatus(DWORD dwCookie) override {
        return inner->UnregisterStereoStatus(dwCookie);
    }
    HRESULT STDMETHODCALLTYPE RegisterOcclusionStatusWindow(HWND WindowHandle, UINT wMsg, DWORD *pdwCookie) override {
        return inner->RegisterOcclusionStatusWindow(WindowHandle, wMsg, pdwCookie);
    }
    HRESULT STDMETHODCALLTYPE RegisterOcclusionStatusEvent(HANDLE hEvent, DWORD *pdwCookie) override {
        return inner->RegisterOcclusionStatusEvent(hEvent, pdwCookie);
    }
    void STDMETHODCALLTYPE UnregisterOcclusionStatus(DWORD dwCookie) override {
        return inner->UnregisterOcclusionStatus(dwCookie);
    }
    HRESULT STDMETHODCALLTYPE CreateSwapChainForComposition(IUnknown *pDevice, const DXGI_SWAP_CHAIN_DESC1 *pDesc, IDXGIOutput *pRestrictToOutput, IDXGISwapChain1 **ppSwapChain) override {
        return inner->CreateSwapChainForComposition(pDevice, pDesc, pRestrictToOutput, ppSwapChain);
    }
    UINT STDMETHODCALLTYPE GetCreationFlags() override {
        return inner->GetCreationFlags();
    }
    HRESULT STDMETHODCALLTYPE EnumAdapterByLuid(LUID AdapterLuid, REFIID riid, void **ppvAdapter) override {
        return inner->EnumAdapterByLuid(AdapterLuid, riid, ppvAdapter);
    }
    HRESULT STDMETHODCALLTYPE EnumWarpAdapter(REFIID riid, void **ppvAdapter) override {
        return inner->EnumWarpAdapter(riid, ppvAdapter);
    }
    HRESULT STDMETHODCALLTYPE CheckFeatureSupport(DXGI_FEATURE Feature, void *pFeatureSupportData, UINT FeatureSupportDataSize) override {
        return inner->CheckFeatureSupport(Feature, pFeatureSupportData, FeatureSupportDataSize);
    }
    HRESULT STDMETHODCALLTYPE EnumAdapterByGpuPreference(UINT Adapter, DXGI_GPU_PREFERENCE GpuPreference, REFIID riid, void **ppvAdapter) override {
        return inner->EnumAdapterByGpuPreference(Adapter, GpuPreference, riid, ppvAdapter);
    }
    HRESULT STDMETHODCALLTYPE RegisterAdaptersChangedEvent(HANDLE hEvent, DWORD *pdwCookie) override {
        return inner->RegisterAdaptersChangedEvent(hEvent, pdwCookie);
    }
    HRESULT STDMETHODCALLTYPE UnregisterAdaptersChangedEvent(DWORD dwCookie) override {
        return inner->UnregisterAdaptersChangedEvent(dwCookie);
    }

    HWND game{};
    ComPtr<IUnknown> device;
};
extern "C" IDXGIFactory2* local_hdr_factory(IDXGIFactory2* f,HWND game,ID3D12Device* dev){
    ComPtr<IDXGIFactory7> base;
    ComPtr<IUnknown> identity;
    if (!game||!dev||FAILED(dev->QueryInterface(IID_PPV_ARGS(&identity)))||
        FAILED(f->QueryInterface(IID_PPV_ARGS(&base)))) return nullptr;
    auto result=new(std::nothrow) HdrFactory(base.Get());
    if(!result)return nullptr;
    result->game=game;
    result->device=identity;
    return result;
}
