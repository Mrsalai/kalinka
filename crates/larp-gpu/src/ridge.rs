//! Ridge frame windows. Only instrumentation changes across ABBA phases.
//! A recording can finish in a later window, so GPU rows carry recording IDs.
use std::sync::{OnceLock,atomic::{AtomicU64, Ordering::Relaxed}};

static FRAME: AtomicU64 = AtomicU64::new(1);
static SEQ: AtomicU64 = AtomicU64::new(1);
static THIN: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static FIRST: AtomicU64 = AtomicU64::new(1);

#[inline]
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_RIDGE_TRACE").as_deref()==Ok("1"))
}
#[inline]
pub(crate) fn seq() -> u64 { SEQ.load(Relaxed) }
#[inline]
pub(crate) fn frame_id() -> u64 { FRAME.load(Relaxed) }

fn active(s:u64) -> bool { matches!(((s-1)/3)%4, 1|2) }
#[inline]
pub(crate) fn measuring() -> bool { enabled() && active(seq()) }
#[inline]
pub(crate) fn sample_gpu() -> bool { measuring() && frame_id()%8==0 }

pub(crate) fn thin(total:u64, close:u64, inline:u64, sleep:u64, calls:usize, waits:usize, pending:usize) {
    for (counter,value) in THIN.iter().zip([total,close,inline,sleep,calls as u64,waits as u64,pending as u64,1]) {
        if value!=0 {counter.fetch_add(value,Relaxed);}
    }
}

// One producer, the present meter. No disk IO or lock on recording threads.
thread_local! {
    static ROWS: std::cell::RefCell<Vec<[u64;10]>> = std::cell::RefCell::new(Vec::with_capacity(128));
}
pub(crate) fn frame(dt:u32,draws:u64,h:&[u64;12]) {
    if !enabled(){return}
    let id=FRAME.fetch_add(1,Relaxed);
    ROWS.with(|r| {
        let mut r=r.borrow_mut();
        if r.len()<256 {r.push([id,u64::from(dt),draws,h[0],h[2],h[4],h[5],h[6],h[7],h[9]])}
    });
}

pub(crate) fn report(frames:u32,draws:f64) {
    if !enabled(){return}
    let start=std::time::Instant::now();
    crate::cardzones::ridge_report();
    let s=SEQ.fetch_add(1,Relaxed);
    let next=frame_id();
    let first=FIRST.swap(next,Relaxed);
    let last=next.saturating_sub(1);
    let measured=active(s);
    let cycle=(s-1)/12;
    let slot=(s-1)%12;
    let sampled=last/8-(first-1)/8;
    let [total,closed,inline,sleep,stolen,waits,pending,batches]=THIN.each_ref().map(|v|v.swap(0,Relaxed));
    crate::draw::ridge_report(s);
    if draws>0.0 {
        tracing::info!("ridge_thin seq={s} batches={batches} total_us={total} close_us={closed} inline_us={inline} sleep_us={sleep} inline_lists={stolen} waits={waits} pending={pending}");
    }
    ROWS.with(|r| {
        let mut r=r.borrow_mut();
        if draws>0.0 {
            tracing::info!("ridge_cpu seq={s} fields=id,dt_us,draws,present,prep,gpu_wait,thin,reflex,frame_wait,pso rows={:?}", &*r);
        }
        r.clear();
    });
    let report_us=start.elapsed().as_micros() as u64;
    let probes=if measured {sampled} else {0};
    tracing::info!("ridge_window seq={s} cycle={cycle} slot={slot} measured={measured} first={first} last={last} frames={frames} draws={draws:.1} sample_slots={probes} report_us={report_us}");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ridge_abba_has_balanced_windows() {
        for c in 0..15 {
            let v:Vec<_>=(1..=12).map(|s|active(c*12+s)).collect();
            assert_eq!(v,[false,false,false,true,true,true,true,true,true,false,false,false]);
        }
    }
}
