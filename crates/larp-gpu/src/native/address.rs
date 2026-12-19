//! One range of addresses for all buffers of the title.
//!
//! A reserved buffer covers the whole range, so where the card finds a byte
//! is the title's address plus a constant. Memory of either kind is mapped
//! into it: the card's own, and card memory the CPU writes, which a placed
//! buffer in the same heap maps (D3D12 maps no reserved buffer).
//!
//! Microsoft's pages (read 2026-12-19) do not say whether tiles may come from
//! a `GPU_UPLOAD` heap, nor whether the CPU may write through the one buffer
//! while the card reads through the other. The test here asks the driver and
//! the debug layer. On an RTX 4070, in a range of 1 TiB, at its start, middle
//! and end (on an RTX 5080 in one of 512 GiB), both kinds work **by address**:
//! root views read and write there, and what the CPU wrote is seen by the next
//! submission. What names a place by an offset in the buffer does not work past
//! 4 GiB:
//!
//! - `CreateShaderResourceView` is refused by the debug layer, and the device
//!   is removed;
//! - `CopyBufferRegion` reads zeros, and nobody says so.
//!
//! So views and copies name the placed buffers, and all else an address.
//!
//! **The range is 512 GiB at most.** The driver of the RTX 5080 (621.47) says
//! it has 40 address bits for a resource, as the 4070's does, but a reserved
//! buffer of 1 TiB removes the device (`DXGI_ERROR_DRIVER_INTERNAL_ERROR`).
//! `LARP_TEST_BITS` sets another size for the test.
//!
//! The same holds for the PC's own memory the CPU has cached (a custom heap,
//! write-back, pool L0): the card reads and writes it as a buffer of any
//! use, and the CPU sees that through a pointer mapped once, after the fence.
//! The pages say the first for no custom heap and leave the second open.

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_TYPELESS, DXGI_SAMPLE_DESC};
    use windows::core::Interface;

    const TILE: u64 = 64 << 10;
    const HEAP: u64 = 4 << 20;

    fn buffer(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        }
    }

    fn properties(kind: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
        // The PC's memory, cached by the CPU, which the card reaches over the bus.
        if kind == D3D12_HEAP_TYPE_CUSTOM {
            return D3D12_HEAP_PROPERTIES {
                Type: kind,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            };
        }
        D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() }
    }

    /// Prints what the debug layer said; how much of it is a warning or worse.
    unsafe fn said(messages: &ID3D12InfoQueue) -> u32 {
        let mut bad = 0;
        // SAFETY: each message into memory of its length.
        unsafe {
            for i in 0..messages.GetNumStoredMessages() {
                let mut len = 0;
                let _ = messages.GetMessage(i, None, &mut len);
                let mut text = vec![0u64; len.div_ceil(8)];
                let message = text.as_mut_ptr().cast::<D3D12_MESSAGE>();
                messages.GetMessage(i, Some(message), &mut len).unwrap();
                let m = &*message;
                println!("{:?}: {}", m.Severity, std::ffi::CStr::from_ptr(m.pDescription.cast()).to_string_lossy());
                bad += u32::from(m.Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0);
            }
            messages.ClearStoredMessages();
        }
        bad
    }

    #[test]
    #[ignore = "requires a D3D12 device with resizable BAR"]
    fn one_reserved_buffer_takes_every_kind_of_memory() {
        // SAFETY: every object lives until the queue has finished.
        unsafe {
            let mut debug: Option<ID3D12Debug> = None;
            D3D12GetDebugInterface(&mut debug).expect("the debug layer");
            debug.unwrap().EnableDebugLayer();
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let messages: ID3D12InfoQueue = device.cast().unwrap();

            let mut o16 = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
            device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, (&raw mut o16).cast(), size_of_val(&o16) as u32).unwrap();
            let mut o0 = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
            device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, (&raw mut o0).cast(), size_of_val(&o0) as u32).unwrap();
            let mut va = D3D12_FEATURE_DATA_GPU_VIRTUAL_ADDRESS_SUPPORT::default();
            device
                .CheckFeatureSupport(D3D12_FEATURE_GPU_VIRTUAL_ADDRESS_SUPPORT, (&raw mut va).cast(), size_of_val(&va) as u32)
                .unwrap();
            println!(
                "GPU_UPLOAD {}, tiled tier {}, address bits: {} a resource, {} a process",
                o16.GPUUploadHeapSupported.as_bool(),
                o0.TiledResourcesTier.0,
                va.MaxGPUVirtualAddressBitsPerResource,
                va.MaxGPUVirtualAddressBitsPerProcess
            );
            assert!(o16.GPUUploadHeapSupported.as_bool());

            let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
            let heap = |kind| {
                let mut heap: Option<ID3D12Heap> = None;
                let desc = D3D12_HEAP_DESC {
                    SizeInBytes: HEAP,
                    Properties: properties(kind),
                    Alignment: TILE,
                    Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                };
                device.CreateHeap(&desc, &mut heap).unwrap();
                heap.unwrap()
            };
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let mut at_fence = 0;
            let mut back: Option<ID3D12Resource> = None;
            let readback = buffer(HEAP, D3D12_RESOURCE_FLAG_NONE);
            let kind = properties(D3D12_HEAP_TYPE_READBACK);
            device
                .CreateCommittedResource(&kind, D3D12_HEAP_FLAG_NONE, &readback, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
                .unwrap();
            let back = back.unwrap();
            let mut seen = std::ptr::null_mut();
            back.Map(0, None, Some(&mut seen)).unwrap();
            let seen = seen.cast::<u32>();
            let parameters = [
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_CBV, 0),
                crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
                D3D12_ROOT_PARAMETER {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                    Anonymous: D3D12_ROOT_PARAMETER_0 {
                        DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                            NumDescriptorRanges: 1,
                            pDescriptorRanges: &D3D12_DESCRIPTOR_RANGE {
                                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                                NumDescriptors: 1,
                                BaseShaderRegister: 1,
                                ..Default::default()
                            },
                        },
                    },
                    ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
                },
            ];
            let root = crate::host::root_signature_from_params(&device, &parameters).unwrap();
            let code = crate::host::compile(
                "ByteAddressBuffer a : register(t0); ByteAddressBuffer v : register(t1);
                 cbuffer C : register(b0) { uint4 c; } RWByteAddressBuffer o : register(u0);
                 [numthreads(1, 1, 1)] void main() { o.Store4(32, uint4(a.Load(0), v.Load(0), c.x, a.Load(4))); }",
                windows::core::s!("main"),
                windows::core::s!("cs_5_1"),
            )
            .unwrap();
            let pipeline: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
                .unwrap();
            let views: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();

            let bits: u32 = std::env::var("LARP_TEST_BITS").ok().and_then(|v| v.parse().ok()).unwrap_or(39);
            let mut whole: Option<ID3D12Resource> = None;
            if let Err(e) = device.CreateReservedResource(&buffer(1 << bits, uav), D3D12_RESOURCE_STATE_COMMON, None, &mut whole) {
                said(&messages);
                panic!("no reserved buffer of 2^{bits} bytes: {e}, removed: {:?}", device.GetDeviceRemovedReason());
            }
            let whole = whole.unwrap();
            let base = whole.GetGPUVirtualAddress();
            for kind in [D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_CUSTOM] {
                for at in [0, (1u64 << bits) / 2 + 5 * HEAP, (1 << bits) - HEAP] {
                    let heap = heap(kind);
                    let tiles = (HEAP / TILE) as u32;
                    let start = D3D12_TILED_RESOURCE_COORDINATE { X: (at / TILE) as u32, ..Default::default() };
                    let size = D3D12_TILE_REGION_SIZE { NumTiles: tiles, ..Default::default() };
                    queue.UpdateTileMappings(
                        &whole, 1, Some(&start), Some(&size), &heap, 1, None, Some(&0), Some(&tiles), D3D12_TILE_MAPPING_FLAG_NONE,
                    );
                    let mut placed: Option<ID3D12Resource> = None;
                    let desc = buffer(HEAP, uav);
                    device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut placed).unwrap();
                    let placed = placed.unwrap();
                    let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                        Format: DXGI_FORMAT_R32_TYPELESS,
                        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_SRV {
                                FirstElement: 0,
                                NumElements: 64,
                                StructureByteStride: 0,
                                Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                            },
                        },
                    };
                    device.CreateShaderResourceView(&placed, Some(&view), views.GetCPUDescriptorHandleForHeapStart());
                    let mut run = |record: &dyn Fn(&ID3D12GraphicsCommandList4)| {
                        let allocator: ID3D12CommandAllocator =
                            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                        let list: ID3D12GraphicsCommandList4 =
                            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                        record(&list);
                        list.Close().unwrap();
                        queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                        at_fence += 1;
                        queue.Signal(&fence, at_fence).unwrap();
                        fence.SetEventOnCompletion(at_fence, Default::default()).unwrap();
                        if device.GetDeviceRemovedReason().is_err() {
                            said(&messages);
                            panic!("device removed at {at:#x}, kind {kind:?}, submission {at_fence}");
                        }
                    };
                    let mut map = std::ptr::null_mut();
                    if kind != D3D12_HEAP_TYPE_DEFAULT {
                        placed.Map(0, None, Some(&mut map)).unwrap();
                    }
                    let map = map.cast::<u32>();
                    for round in 1..=4u32 {
                        let (first, second) = (0x1234_0000 | round, 0xCAFE_0000 | round);
                        let address = base + at;
                        if !map.is_null() {
                            map.write_volatile(first);
                        } else {
                            let w = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: address, Value: first };
                            run(&|list| list.WriteBufferImmediate(1, &w, None));
                        }
                        let w = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: address + 4, Value: second };
                        run(&|list| list.WriteBufferImmediate(1, &w, None));
                        run(&|list| {
                            list.SetDescriptorHeaps(&[Some(views.clone())]);
                            list.SetComputeRootSignature(&root);
                            list.SetPipelineState(&pipeline);
                            list.SetComputeRootShaderResourceView(0, address);
                            list.SetComputeRootConstantBufferView(1, address);
                            list.SetComputeRootUnorderedAccessView(2, address);
                            list.SetComputeRootDescriptorTable(3, views.GetGPUDescriptorHandleForHeapStart());
                            list.Dispatch(1, 1, 1);
                        });
                        run(&|list| list.CopyBufferRegion(&back, 0, &placed, 0, 64));
                        let got = std::slice::from_raw_parts(seen.add(8), 4);
                        assert_eq!(got, [first, first, first, second], "kind {kind:?} at {at:#x}, round {round}");
                        if !map.is_null() {
                            let seen: [u32; 4] = std::array::from_fn(|i| map.add(8 + i).read_volatile());
                            assert_eq!(seen, got, "by the CPU's pointer, mapped once: kind {kind:?} at {at:#x}, round {round}");
                        }
                    }
                }
            }
            assert_eq!(said(&messages), 0, "the debug layer objects");
            device.GetDeviceRemovedReason().unwrap();
        }
    }
}
