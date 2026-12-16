//! On the machine's own card (run by name with `--ignored`): when the
//! generated and the title's pictures get to the swap chain's buffer on a
//! card kept busy, shown from the graphics queue on the CPU's clock and
//! from a queue of their own on the card's.

use super::*;
use std::time::{Duration, Instant};
use windows::core::s;

const WORK: &str = r#"
RWByteAddressBuffer dst : register(u0);
cbuffer P : register(b0) { uint loops; uint at; };
[numthreads(64, 1, 1)]
void main(uint3 t : SV_DispatchThreadID) {
    uint h = t.x + dst.Load((t.x * 64) & 0xFFFFC);
    [loop] for (uint i = 0; i < loops; i++) h = h * 1664525u + 1013904223u + (h >> 13);
    if (h == 7u) dst.Store(at, h);
}
"#;

const SUBMITS: usize = 10;
const FRAMES: usize = 60;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Now,
    CardClock,
    OwnQueue,
    OwnCompute,
}

struct Rig<'a> {
    host: &'a Host,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    buffer: ID3D12Resource,
    from: ID3D12Resource,
    to: ID3D12Resource,
    heap: ID3D12QueryHeap,
    stamps: ID3D12Resource,
    kept: std::sync::Mutex<Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList)>>,
}
unsafe impl Sync for Rig<'_> {}

impl Rig<'_> {
    fn go(&self, queue: &ID3D12CommandQueue, kind: D3D12_COMMAND_LIST_TYPE, record: impl FnOnce(&ID3D12GraphicsCommandList)) {
        unsafe {
            let alloc: ID3D12CommandAllocator = self.host.device.CreateCommandAllocator(kind).unwrap();
            let list: ID3D12GraphicsCommandList = self.host.device.CreateCommandList(0, kind, &alloc, None).unwrap();
            record(&list);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            self.kept.lock().unwrap().push((alloc, list));
        }
    }
    /// Work in dispatches of about a quarter of a millisecond, as the title's are small.
    fn work(&self, list: &ID3D12GraphicsCommandList, dispatches: u32, size: u32) {
        unsafe {
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pso);
            list.SetComputeRootUnorderedAccessView(1, self.buffer.GetGPUVirtualAddress());
            list.SetComputeRoot32BitConstants(0, 2, [6_000u32, 0].as_ptr().cast(), 0);
            for _ in 0..dispatches {
                list.Dispatch(size, 1, 1);
                list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
            }
        }
    }
    fn stamp(&self, list: &ID3D12GraphicsCommandList, at: usize) {
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, at as u32);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, at as u32, 1, &self.stamps, at as u64 * 8);
        }
    }
    fn show(&self, queue: &ID3D12CommandQueue, kind: D3D12_COMMAND_LIST_TYPE, at: usize) {
        self.go(queue, kind, |list| unsafe {
            list.CopyResource(&self.to, &self.from);
            self.stamp(list, at);
        });
    }
}

fn until(fence: &ID3D12Fence, value: u64) {
    while unsafe { fence.GetCompletedValue() } < value {
        std::thread::sleep(Duration::from_micros(100));
    }
}

#[test]
#[ignore = "needs a card"]
fn pictures_at_even_steps_on_a_busy_card() {
    let host = host().expect("a device");
    let device = &host.device;
    let game = &host.queues[crate::queues::GRAPHICS];
    unsafe {
        let make = |kind| -> ID3D12CommandQueue {
            device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0, ..Default::default() })
                .unwrap()
        };
        let own = make(D3D12_COMMAND_LIST_TYPE_DIRECT);
        let compute = make(D3D12_COMMAND_LIST_TYPE_COMPUTE);
        let root = root_signature_from_params(
            device,
            &[root_param_constants(0, 2), root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0)],
        )
        .unwrap();
        let bytes = compile(WORK, s!("main"), s!("cs_5_1")).unwrap();
        let pso = device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() },
                ..Default::default()
            })
            .unwrap();
        let resource = |heap, desc: D3D12_RESOURCE_DESC, state| -> ID3D12Resource {
            let mut made = None;
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    state,
                    None,
                    &mut made,
                )
                .unwrap();
            made.unwrap()
        };
        let buffer = |size: u64, flags| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        let picture = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 1920,
            Height: 1080,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let mut heap: Option<ID3D12QueryHeap> = None;
        device
            .CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 3 * FRAMES as u32, NodeMask: 0 }, &mut heap)
            .unwrap();
        let mut rig = Rig {
            host,
            root,
            pso,
            buffer: resource(D3D12_HEAP_TYPE_DEFAULT, buffer(4 << 20, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_COMMON),
            from: resource(D3D12_HEAP_TYPE_DEFAULT, picture, D3D12_RESOURCE_STATE_COMMON),
            to: resource(D3D12_HEAP_TYPE_DEFAULT, picture, D3D12_RESOURCE_STATE_COMMON),
            heap: heap.unwrap(),
            stamps: resource(D3D12_HEAP_TYPE_READBACK, buffer(8 * 3 * FRAMES as u64, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_COPY_DEST),
            kept: Default::default(),
        };
        let mut ticks = std::ptr::null_mut();
        rig.stamps.Map(0, None, Some(&mut ticks)).unwrap();
        let ticks = ticks.cast::<u64>();
        let hz = game.GetTimestampFrequency().unwrap() as f64;
        let per_submit = std::env::var("BENCH_DISPATCHES").ok().and_then(|v| v.parse().ok()).unwrap_or(20u32);
        let size = std::env::var("BENCH_SIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(850u32);
        // How far the card is behind the CPU at a present, in submissions of the frame.
        for (title, behind) in [(true, 2u64), (true, 3), (true, 4), (false, 5)] {
            for mode in [Mode::Now, Mode::CardClock, Mode::OwnQueue, Mode::OwnCompute] {
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                let made: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                let shown: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                let (send, take) = std::sync::mpsc::channel::<(usize, Instant, Duration)>();
                let rig_ref = &rig;
                let (own, compute, made_ref) = (&own, &compute, &made);
                let direct = D3D12_COMMAND_LIST_TYPE_DIRECT;
                std::thread::scope(|scope| {
                    struct Free<T>(T);
                    unsafe impl<T> Send for Free<T> {}
                    impl<T> Free<T> { fn get(self) -> T { self.0 } }
                    let free = Free((rig_ref, game, own, compute, made_ref));
                    scope.spawn(move || {
                        let (rig, game, own, compute, made) = free.get();
                        let mut last = Instant::now();
                        let mut step = Duration::from_millis(22);
                        for (frame, at, interval) in take {
                            let (queue, kind) = match mode {
                                Mode::OwnQueue => (own, direct),
                                Mode::OwnCompute => (compute, D3D12_COMMAND_LIST_TYPE_COMPUTE),
                                _ => (game, direct),
                            };
                            let due = if mode == Mode::Now {
                                at + interval / 2
                            } else {
                                until(made, frame as u64 + 1);
                                let now = Instant::now();
                                step = (step * 3 + now.duration_since(last).min(Duration::from_millis(100)) / 2) / 4;
                                last = now;
                                rig.show(queue, kind, 3 * frame + 1);
                                now + step
                            };
                            std::thread::sleep(due.saturating_duration_since(Instant::now()));
                            rig.show(queue, kind, 3 * frame + 2);
                        }
                    });
                    let mut value = 0u64;
                    let mut last = Instant::now();
                    let mut interval = Duration::from_millis(45);
                    for frame in 0..FRAMES {
                        // The title's: nothing while it waits for the card, then
                        // pieces that come ever closer together up to the present.
                        let began = Instant::now();
                        for k in 0..SUBMITS {
                            if title {
                                let at = Duration::from_micros([7, 12, 16, 19, 22, 25, 27, 29, 31, 33][k] * 1000);
                                std::thread::sleep(at.saturating_sub(began.elapsed()));
                            }
                            rig_ref.go(game, direct, |list| rig_ref.work(list, per_submit, size));
                            value += 1;
                            game.Signal(&fence, value).unwrap();
                            // The CPU records the next piece while the card works: in step with it, `behind` ahead.
                            if !title && k + 1 < SUBMITS {
                                until(&fence, value.saturating_sub(behind));
                            }
                        }
                        if !title {
                            until(&fence, value.saturating_sub(behind));
                        }
                        let now = Instant::now();
                        interval = (interval + now.duration_since(last)) / 2;
                        last = now;
                        rig_ref.go(game, direct, |list| {
                            rig_ref.work(list, 12, size);
                            rig_ref.stamp(list, 3 * frame);
                        });
                        game.Signal(made_ref, frame as u64 + 1).unwrap();
                        if mode == Mode::Now {
                            rig_ref.show(game, direct, 3 * frame + 1);
                        }
                        send.send((frame, now, interval)).unwrap();
                        // The title's thread has its own work after a present.
                        if title {
                            until(&fence, value.saturating_sub(behind));
                        } else {
                            std::thread::sleep(Duration::from_millis(8));
                        }
                    }
                    drop(send);
                });
                for (i, queue) in [game, own, compute].into_iter().enumerate() {
                    queue.Signal(&shown, i as u64 + 1).unwrap();
                    until(&shown, i as u64 + 1);
                }
                rig.kept.get_mut().unwrap().clear();
                let t = std::slice::from_raw_parts(ticks, 3 * FRAMES);
                let ms = |a: u64, b: u64| (b as f64 - a as f64) * 1e3 / hz;
                let mut first: Vec<f64> = (10..FRAMES - 1).map(|f| ms(t[3 * f + 1], t[3 * f + 2])).collect();
                let mut second: Vec<f64> = (10..FRAMES - 1).map(|f| ms(t[3 * f + 2], t[3 * f + 4])).collect();
                let mut late: Vec<f64> = (10..FRAMES - 1).map(|f| ms(t[3 * f], t[3 * f + 1])).collect();
                let frame = ms(t[30], t[3 * (FRAMES - 1)]) / (FRAMES - 11) as f64;
                let say = |v: &mut Vec<f64>| {
                    v.sort_by(f64::total_cmp);
                    format!("{:5.1} (10%: {:5.1}, 90%: {:5.1})", v[v.len() / 2], v[v.len() / 10], v[v.len() * 9 / 10])
                };
                println!(
                    "title {title} behind {behind} {mode:?}: frame {frame:.1} ms; generated to real {}; real to generated {}; made to shown {}",
                    say(&mut first),
                    say(&mut second),
                    say(&mut late)
                );
            }
        }
    }
}

/// Where [`mark`] puts the times of the layer's own shows, and how many.
struct Marks {
    heap: ID3D12QueryHeap,
    to: ID3D12Resource,
    kinds: Vec<bool>,
}
unsafe impl Send for Marks {}
static MARKS: std::sync::Mutex<Option<Marks>> = std::sync::Mutex::new(None);
const MARKED: usize = 4096;

/// At the end of the layer's list that puts a picture into the swap
/// chain's buffer: `kept`, the title's own.
pub(crate) fn mark(list: &ID3D12GraphicsCommandList, kept: bool) {
    let mut marks = MARKS.lock().unwrap();
    let Some(m) = marks.as_mut().filter(|m| m.kinds.len() < MARKED) else { return };
    let at = m.kinds.len() as u32;
    unsafe {
        list.EndQuery(&m.heap, D3D12_QUERY_TYPE_TIMESTAMP, at);
        list.ResolveQueryData(&m.heap, D3D12_QUERY_TYPE_TIMESTAMP, at, 1, &m.to, u64::from(at) * 8);
    }
    m.kinds.push(kept);
}

/// The layer's own presenting side (`crate::dlssfg`'s lists, pacer and
/// swap chain in a window), with the title's pattern of sends and the
/// FSR's work in its place. `LARP_SHOW_QUEUE=0` for the old way.
#[test]
#[ignore = "needs a card and a screen"]
fn the_layers_pictures_at_even_steps() {
    // As settings.ini's frame_generation does before the swap chain is made.
    crate::dlssfg::ask(1);
    let host = host().expect("a device");
    let device = &host.device;
    let game = &host.queues[crate::queues::GRAPHICS];
    let (w, h) = (1280u32, 720u32);
    unsafe {
        let root = root_signature_from_params(
            device,
            &[root_param_constants(0, 2), root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0)],
        )
        .unwrap();
        let bytes = compile(WORK, s!("main"), s!("cs_5_1")).unwrap();
        let pso = device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() },
                ..Default::default()
            })
            .unwrap();
        let buffer = |heap, size: u64, flags, state| -> ID3D12Resource {
            let mut made = None;
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: size,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        Flags: flags,
                        ..Default::default()
                    },
                    state,
                    None,
                    &mut made,
                )
                .unwrap();
            made.unwrap()
        };
        let mut heap: Option<ID3D12QueryHeap> = None;
        let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: MARKED as u32, NodeMask: 0 };
        device.CreateQueryHeap(&desc, &mut heap).unwrap();
        let to = buffer(D3D12_HEAP_TYPE_READBACK, 8 * MARKED as u64, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        let mut ticks = std::ptr::null_mut();
        to.Map(0, None, Some(&mut ticks)).unwrap();
        let rig = Rig {
            host,
            root,
            pso,
            buffer: buffer(D3D12_HEAP_TYPE_DEFAULT, 4 << 20, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON),
            from: to.clone(),
            to: to.clone(),
            heap: heap.clone().unwrap(),
            stamps: to.clone(),
            kept: Default::default(),
        };
        let presenter = host.presenter(w, h, DXGI_FORMAT_R8G8B8A8_UNORM).unwrap();
        println!("show queue: {}", crate::showqueue::get().is_some());
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let mut value = 0u64;
        let direct = D3D12_COMMAND_LIST_TYPE_DIRECT;
        let hz = game.GetTimestampFrequency().unwrap() as f64;
        for (name, size, behind, uneven, plain_every) in [
            ("47 ms, even", 850u32, 3u64, false, 0usize),
            ("uneven", 850, 3, true, 0),
            ("light", 250, 3, false, 0),
            ("heavy, far behind", 1300, 9, false, 0),
            ("each tenth plain", 850, 3, false, 10),
        ] {
            *MARKS.lock().unwrap() = Some(Marks { heap: heap.clone().unwrap(), to: to.clone(), kinds: Vec::new() });
            let began = Instant::now();
            const N: usize = 120;
            let mut blocked = Duration::ZERO;
            for frame in 0..N {
                let start = Instant::now();
                let size = if uneven && frame % 3 == 0 { size * 3 / 2 } else { size };
                for k in 0..SUBMITS {
                    let at = Duration::from_micros([7, 12, 16, 19, 22, 25, 27, 29, 31, 33][k] * if size < 400 { 300 } else { 1000 });
                    std::thread::sleep(at.saturating_sub(start.elapsed()));
                    rig.go(game, direct, |list| rig.work(list, 20, size));
                    value += 1;
                    game.Signal(&fence, value).unwrap();
                }
                let called = Instant::now();
                let plain = plain_every != 0 && frame % plain_every == plain_every - 1;
                let ours = crate::dlssfg::present_with(
                    host,
                    &presenter.swap_chain,
                    [w, h],
                    DXGI_FORMAT_R8G8B8A8_UNORM,
                    plain,
                    |list, _, _| rig.work(list, 12, size),
                );
                assert_eq!(ours, !plain);
                if plain {
                    // As the plain path of `present` does.
                    let back: ID3D12Resource =
                        presenter.swap_chain.GetBuffer(presenter.swap_chain.GetCurrentBackBufferIndex()).unwrap();
                    let show = crate::showqueue::get();
                    if let Some(show) = show {
                        show.before_copy(host);
                    }
                    rig.go(game, direct, |list| {
                        list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST)]);
                        list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT)]);
                    });
                    if let Some(show) = show {
                        show.after_copy(host);
                    }
                    crate::showqueue::present(&presenter.swap_chain, 0, present_params().1).ok().unwrap();
                }
                blocked += called.elapsed();
                until(&fence, value.saturating_sub(behind));
            }
            until(&fence, value);
            std::thread::sleep(Duration::from_millis(200));
            let took = began.elapsed() - Duration::from_millis(200);
            let kinds = std::mem::take(&mut MARKS.lock().unwrap().as_mut().unwrap().kinds);
            rig.kept.lock().unwrap().clear();
            let t = std::slice::from_raw_parts(ticks.cast::<u64>(), kinds.len());
            let mut steps = [Vec::new(), Vec::new()];
            for i in kinds.len() / 4..kinds.len() {
                assert!(t[i] >= t[i - 1], "shown out of order at {i}");
                steps[usize::from(kinds[i])].push((t[i] - t[i - 1]) as f64 * 1e3 / hz);
            }
            let [generated, own] = steps.map(|mut v| {
                v.sort_by(f64::total_cmp);
                format!("{:5.1} (10%: {:5.1}, 90%: {:5.1})", v[v.len() / 2], v[v.len() / 10], v[v.len() * 9 / 10])
            });
            println!(
                "{name}: frame {:.1} ms; {} shown of {}; to real {own}; to generated {generated}; in the present call {:.2} ms",
                took.as_secs_f64() * 1e3 / N as f64,
                kinds.len(),
                2 * N,
                blocked.as_secs_f64() * 1e3 / N as f64,
            );
        }
        // As a change of the window's size does.
        crate::dlssfg::before_resize();
        if let Some(show) = crate::showqueue::get() {
            show.wait();
        }
        presenter.swap_chain.ResizeBuffers(0, 960, 540, DXGI_FORMAT_UNKNOWN, swap_chain_flags()).unwrap();
        println!("resized");
    }
}
