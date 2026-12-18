//! Experimental, opt-in direct NGX producer and exclusive presentation worker.
//! Fixed bounded storage. Content times are host-arrival proxies, not input latency.
use super::*;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{atomic::{AtomicU64, Ordering}, mpsc};
use std::thread::JoinHandle;
use super::scheduler_core::Core;

const MAX_BATCHES: usize = 4;
const MAX_CANDIDATES: usize = 16;
#[derive(Clone, Copy)]
struct Config { hz: f64, base: f64, extra: f64 }
impl Config {
    fn read() -> Result<Self, String> {
        fn number(name: &str, default: f64) -> Result<f64, String> {
            match std::env::var(name) {
                Ok(s) => s.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("invalid {name}")),
                Err(std::env::VarError::NotPresent) => Ok(default),
                Err(_) => Err(format!("invalid {name}")),
            }
        }
        let c = Self { hz: number("LARP_SCHEDULER_HZ",60.)?, base: number("LARP_SCHEDULER_BASE_DELAY_MS",50.)?, extra: number("LARP_SCHEDULER_BUFFER_MS",0.)? };
        if !(20. ..=240.).contains(&c.hz) || !(0. ..=100.).contains(&c.base) || c.extra < 0. || c.extra > 1000./c.hz { return Err("scheduler timing outside supported bounds".into()); }
        Ok(c)
    }
}
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_FRAME_SCHEDULER").as_deref()==Ok("direct-ngx"))
}
fn config() -> Result<Config,String> {
    static CONFIG: OnceLock<Result<Config,String>> = OnceLock::new();
    CONFIG.get_or_init(Config::read).clone()
}
fn accepts_settings() -> bool { asked()!=0 && ASKED_GENERATOR.load(Relaxed)<=1 && !crate::xefg::presents() }
fn ms(origin: Instant) -> f64 { origin.elapsed().as_secs_f64()*1000. }

struct Batch {
    // Release the vendor feature before its referenced images on the final lease.
    _feature: Option<Arc<direct::Feature>>,
    pictures: Arc<Pictures>,
    fence: ID3D12Fence,
    signal: u64,
    epoch: u64,
    candidates: Vec<(u64,f64,Shown)>,
}
struct Shared {
    incoming: Mutex<VecDeque<Arc<Batch>>>,
    stop: AtomicBool,
    epoch: AtomicU64,
}
struct Producer {
    engine: Presenting,
    feature: Option<Arc<direct::Feature>>,
    render: Option<[u32;2]>,
    pool: Vec<Arc<Pictures>>,
    earlier: Option<(View,f64)>,
    resetting: bool,
    refused: bool,
    next_id: u64,
}
struct Session {
    size: [u32;2], format: DXGI_FORMAT, origin: Instant,
    shared: Arc<Shared>, producer: Producer,
    worker: Option<JoinHandle<()>>, done: mpsc::Receiver<()>,
}
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn drain(engine: &mut Presenting) {
    let end = Instant::now()+Duration::from_secs(15);
    while engine.reap()<engine.sent {
        if Instant::now()>=end { crate::host::fail(format_args!("direct scheduler GPU drain timed out; refusing in-flight destruction")); }
        std::thread::sleep(Duration::from_millis(1));
    }
    engine.pictures=None;
}
/// Must be called before acquiring Host.presenter, including capture handoff.
pub(crate) fn pause() {
    let old = held(&SESSION).take();
    if let Some(mut s)=old {
        s.shared.stop.store(true,Release);
        if s.done.recv_timeout(Duration::from_secs(20)).is_err() { crate::host::fail(format_args!("direct scheduler worker failed to quiesce")); }
        if s.worker.take().is_some_and(|w| w.join().is_err()) { crate::host::fail(format_args!("direct scheduler worker panicked")); }
        drain(&mut s.producer.engine);
        held(&s.shared.incoming).clear();
        s.producer.feature=None;
        s.producer.pool.clear();
        GENERATED_EACH.store(0,Relaxed);
        RUNNING.store(0,Relaxed);
        invalidate_inputs(true);
    }
}
pub(crate) fn prepare(size: [u32;2], format: DXGI_FORMAT) {
    if !enabled() { return; }
    let incompatible = !accepts_settings() || held(&SESSION).as_ref().is_some_and(|s| s.size!=size || s.format!=format);
    if incompatible { pause(); }
}
impl Session {
    fn start(host: &'static Host, chain: &IDXGISwapChain3, size:[u32;2], window:[u32;2], format:DXGI_FORMAT, c:Config) -> Result<Self,String> {
        direct::supported()?;
        let producer=Producer { engine: Presenting::new(Generator::Dlss,host,chain,(window,format)).ok_or("no generation fence")?, feature:None, render:None, pool:Vec::new(), earlier:None, resetting:true, refused:false, next_id:1 };
        let display=Presenting::new(Generator::Dlss,host,chain,(window,format)).ok_or("no presentation fence")?;
        let origin=Instant::now();
        let shared=Arc::new(Shared {incoming:Mutex::new(VecDeque::new()),stop:AtomicBool::new(false),epoch:AtomicU64::new(1)});
        let work=shared.clone();
        let (done_tx,done)=mpsc::channel();
        let worker=std::thread::Builder::new().name("larp-direct-selector".into()).spawn(move || { worker(host,display,work,origin,c); let _=done_tx.send(()); }).map_err(|e|e.to_string())?;
        tracing::warn!(hz=c.hz,base_delay_ms=c.base,buffer_ms=c.extra,"EXPERIMENTAL direct NGX owns presentation; host-arrival content proxies; no measured latency/performance claim");
        Ok(Self {size,format,origin,shared,producer,worker:Some(worker),done})
    }
}
fn new_core(c:Config) -> Core { Core::new(c.hz,c.base,c.extra,MAX_CANDIDATES).unwrap_or_else(|e| crate::host::fail(format_args!("direct scheduler core: {e}"))) }
struct Lease { batch:Arc<Batch>, shown:Shown, content:f64 }
fn worker(host:&'static Host, mut display:Presenting, shared:Arc<Shared>, origin:Instant,c:Config) {
    let mut core=new_core(c);
    let mut epoch=1;
    let mut waiting=Vec::<Arc<Batch>>::new();
    let mut candidates=BTreeMap::<u64,Lease>::new();
    let period=1000./c.hz;
    let mut deadline=period;
    let mut last:Option<Lease>=None;
    let mut reported=0u64;
    while !shared.stop.load(Acquire) {
        let now=ms(origin);
        // Skip elapsed slots after a long Present/stall; never burst stale frames.
        if now>=deadline+period { deadline += ((now-deadline)/period).floor()*period; }
        if now<deadline { std::thread::sleep(Duration::from_secs_f64(((deadline-now)/1000.).min(0.002))); continue; }
        display.reap();
        let current=shared.epoch.load(Acquire);
        if current!=epoch { core=new_core(c); epoch=current; candidates.clear(); waiting.clear(); }
        let arriving:Vec<_>=held(&shared.incoming).drain(..).collect();
        for batch in arriving { if batch.epoch==epoch { waiting.push(batch); } }
        let mut unready=Vec::new();
        for batch in waiting.drain(..) {
            let done=unsafe { batch.fence.GetCompletedValue() };
            if done==u64::MAX { crate::host::fail(format_args!("direct generation device removed")); }
            if done<batch.signal { unready.push(batch); continue; }
            let ready=ms(origin); // Conservative first-observed GPU completion, never guessed.
            for &(id,content,shown) in &batch.candidates {
                if core.push(id,content,ready,shown==Shown::Kept) { candidates.insert(id,Lease {batch:batch.clone(),shown,content}); }
            }
        }
        waiting=unready;
        let choice=core.present(deadline,deadline).unwrap_or_else(|e|crate::host::fail(format_args!("direct selector: {e}")));
        if let Some(id)=choice {
            let lease=candidates.remove(&id).unwrap_or_else(||crate::host::fail(format_args!("direct selector returned unknown lease {id}")));
            display.pictures=Some(lease.batch.pictures.clone());
            match display.show_scheduled(host,lease.shown) {
                Show::Called {hr:0,..} => {
                    candidates.retain(|_,v|v.content>lease.content);
                    // The selected batch stays pinned past its presentation copy.
                    display.retire(Box::new(lease.batch.clone()));
                    last=Some(lease);
                    reported+=1;
                }
                _ => crate::host::fail(format_args!("direct scheduler could not present selected output")),
            }
        }
        if reported>=300 { tracing::debug!(pending=candidates.len(),unready=waiting.len(),"direct scheduler completed 300 selected Present calls (not a scanout/latency measurement)"); reported=0; }
        deadline+=period;
    }
    drain(&mut display);
    drop(last); // Explicitly after all selected-image reads complete.
}
impl Producer {
    fn reset(&mut self, shared:&Shared) {
        self.earlier=None;
        if !self.resetting { shared.epoch.fetch_add(1,Ordering::AcqRel); }
        self.resetting=true;
    }
    fn pictures(&mut self,size:[u32;2],format:DXGI_FORMAT,count:usize,over:&[Over]) -> Option<Arc<Pictures>> {
        let over_key:Vec<_>=over.iter().map(|p|describe(&p.0.texture).1).collect();
        let free=self.pool.iter().position(|p|Arc::strong_count(p)==1);
        if let Some(i)=free {
            let p=&self.pool[i];
            if p.made_for==(size[0],size[1],format.0) && p.generated.len()==count && p.over_for==over_key { return Some(p.clone()); }
        }
        if free.is_none() && self.pool.len()>=MAX_BATCHES { return None; }
        self.engine.pictures=None;
        let p=self.engine.pictures_for(size,format,count,over)?;
        self.engine.pictures=None;
        if let Some(i)=free { self.pool[i]=p.clone(); } else { self.pool.push(p.clone()); }
        Some(p)
    }
    fn submit(&mut self,host:&'static Host,shared:&Arc<Shared>,origin:Instant,shown:&crate::resource::HostTexture,over:&[Over],size:[u32;2],format:DXGI_FORMAT,count:u32) {
        self.engine.reap();
        let Some(pictures)=self.pictures(size,format,count as usize,over) else { self.reset(shared); return; };
        let inputs=take_submitted();
        let view=inputs.as_ref().and_then(|i|i.camera.as_ref().and_then(|c|View::of(c,i)));
        let content=ms(origin);
        if inputs.as_ref().is_some_and(|i|self.render!=Some(i.render)) {
            if let Some(old)=self.feature.take() { self.engine.retire(Box::new(old)); }
            self.render=inputs.as_ref().map(|i|i.render);
            self.reset(shared);
        }
        let previous=self.earlier;
        let reset=inputs.as_ref().is_none_or(|i|i.reset) || previous.is_none_or(|(_,at)|content-at>100.) || view.is_none();
        if reset && !self.resetting { self.reset(shared); }
        let can_generate=!self.refused && inputs.is_some() && view.is_some();
        let mut feature=self.feature.clone();
        let mut failure=None;
        let mut generated=false;
        let ran=self.engine.run_picture(host,|list|unsafe {
            // Copy a real fallback into owned storage, including menu-only frames.
            let (read,unread)=crate::barriers::bracket(shown,crate::barriers::ACCESS_COPY_SOURCE);
            crate::barriers::record_textures(list,&read);
            list.ResourceBarrier(&[transition(&pictures.kept,PICTURE_REST,D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyResource(&pictures.kept,&shown.texture);
            list.ResourceBarrier(&[transition(&pictures.kept,D3D12_RESOURCE_STATE_COPY_DEST,PICTURE_REST)]);
            crate::barriers::record_textures(list,&unread);
            for ((ours,_),plane) in pictures.over.iter().zip(over) {
                let (read,unread)=crate::barriers::bracket(plane.0,crate::barriers::ACCESS_COPY_SOURCE);
                crate::barriers::record_textures(list,&read);
                list.ResourceBarrier(&[transition(ours,OVER_REST,D3D12_RESOURCE_STATE_COPY_DEST)]);
                list.CopyResource(ours,&plane.0.texture);
                list.ResourceBarrier(&[transition(ours,D3D12_RESOURCE_STATE_COPY_DEST,OVER_REST)]);
                crate::barriers::record_textures(list,&unread);
            }
            if can_generate {
                let i=inputs.as_ref().unwrap(); let v=view.as_ref().unwrap();
                if feature.is_none() {
                    match direct::Feature::new(list,size,format,i.render) { Ok(f)=>feature=Some(Arc::new(f)),Err(e)=>failure=Some(e) }
                }
                if let Some(f)=feature.as_ref() {
                    let (read,unread)=crate::barriers::bracket(shown,crate::barriers::ACCESS_SHADER_RESOURCE);
                    crate::barriers::record_textures(list,&read);
                    for out in pictures.generated.iter().chain(std::iter::once(&pictures.kept)) { list.ResourceBarrier(&[transition(out,PICTURE_REST,D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]); }
                    match f.record(list,i,v,previous.as_ref().map(|p|&p.0),&shown.texture,&pictures.generated,&pictures.kept,reset) { Ok(())=>generated=true,Err(e)=>failure=Some(e) }
                    for out in pictures.generated.iter().chain(std::iter::once(&pictures.kept)) { list.ResourceBarrier(&[transition(out,D3D12_RESOURCE_STATE_UNORDERED_ACCESS,PICTURE_REST)]); }
                    crate::barriers::record_textures(list,&unread);
                }
            }
        });
        self.feature=feature.clone();
        if !ran { self.reset(shared); return; }
        // Feature, copied inputs, owned outputs and source image all survive submission.
        self.engine.retire(Box::new((feature.clone(),inputs,pictures.clone(),shown.texture.clone(),over.iter().map(|p|p.0.texture.clone()).collect::<Vec<_>>())));
        if let Some(error)=failure {
            tracing::error!(%error,"direct NGX generation disabled for this session; owner holds last image, then presents real copies only");
            self.refused=true; self.reset(shared); return;
        }
        let mut candidates=Vec::new();
        if generated && !reset {
            let before=previous.unwrap().1;
            for n in 0..count as usize {
                let at=before+(content-before)*(n+1) as f64/(count+1) as f64;
                candidates.push((self.next_id,at,Shown::Generated(n))); self.next_id=self.next_id.checked_add(1).unwrap_or_else(||crate::host::fail(format_args!("scheduler IDs exhausted")));
            }
        }
        candidates.push((self.next_id,content,Shown::Kept)); self.next_id=self.next_id.checked_add(1).unwrap_or_else(||crate::host::fail(format_args!("scheduler IDs exhausted")));
        self.earlier=if generated { view.map(|v|(v,content)) } else { None };
        self.resetting=reset || !generated;
        let batch=Arc::new(Batch {_feature:feature,pictures,fence:self.engine.fence.clone(),signal:self.engine.sent,epoch:shared.epoch.load(Acquire),candidates});
        let mut queue=held(&shared.incoming);
        if queue.len()<MAX_BATCHES { queue.push_back(batch); } else { drop(queue); self.reset(shared); }
    }
}
/// True means the exclusive owner consumed this title present, even on drops.
pub(crate) fn present(host:&'static Host,chain:&IDXGISwapChain3,shown:&crate::resource::HostTexture,over:&[Over],size:[u32;2],window:[u32;2],format:DXGI_FORMAT) -> bool {
    if !enabled() || !accepts_settings() { return false; }
    let mut session=held(&SESSION);
    if session.is_none() {
        let made=config().and_then(|c|Session::start(host,chain,size,window,format,c));
        match made {
            Ok(s)=>*session=Some(s),
            Err(reason)=>{ static SAID:AtomicBool=AtomicBool::new(false); if !SAID.swap(true,Relaxed) { tracing::error!(%reason,"direct scheduler did not take ownership; native stock presentation only"); } return false; }
        }
    }
    let s=session.as_mut().unwrap();
    let most=direct::supported().unwrap_or(1);
    let count=asked().clamp(1,most.min(3));
    GENERATED_EACH.store(count,Relaxed); RUNNING.store(Generator::Dlss.index() as u32+1,Relaxed);
    s.producer.submit(host,&s.shared,s.origin,shown,over,size,format,count);
    true
}
