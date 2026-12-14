$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
$src=(Get-Content crates/larp-gpu/src/host.rs -Raw).Replace("`r","")
function Get-QueueCode([string]$a,[string]$b){
 $i=$src.IndexOf($a)
 $j=$src.IndexOf($b,$i)
 if($i -lt 0 -or $j -le $i){throw "Missing $a"}
 $src.Substring($i,$j-$i)
}
$code=@'
use std::collections::{HashMap as FastMap, HashSet as FastSet};
use std::sync::{OnceLock,Mutex,MutexGuard,atomic::{AtomicU64,Ordering}};
type TouchRanges=Vec<(usize,usize)>;
struct TexUse { write:bool, bracket:bool }
struct Flight { queue:usize, fence:u64, touch:Option<Touch> }
impl Flight { fn touch_ref(&self)->Option<&Touch>{ self.touch.as_ref() } }
enum Late { Run(Flight), Write }
struct Line {line:Vec<Late>}
static LINE:Mutex<Line>=Mutex::new(Line{line:vec![]});
fn line()->MutexGuard<'static,Line>{LINE.lock().unwrap()}
struct Fence(u64);
impl Fence { #[allow(non_snake_case)] unsafe fn GetCompletedValue(&self)->u64{self.0} }
struct Host{signalled:[AtomicU64;2], waited:Mutex<[u64;2]>, fences:[Fence;2], sends_at:AtomicU64}
fn flow_on()->bool{true}
mod queues{
 pub const WHY_TITLE:usize=0;pub const WHY_SETUP:usize=4;pub const WHY_SEND:usize=2;
 pub const GRAPHICS:usize=0;pub const COMPUTE:usize=1;
 pub const WHY_SHARED:usize=1;pub const WHY_UNTOLD:usize=3;
 pub fn other(q:usize)->usize{1-q}
 pub fn unordered(_:usize,_:[u64;3]){}
 pub fn untold_textures(_:usize,_:[u32;2],_:bool){}
}
'@
$code+=Get-QueueCode 'const WHY_RT_ONLY:' 'static CARD_CLOCK_US:'
$code+=Get-QueueCode "#[derive(Default)]`nstruct Touch {" 'impl Touch {'
$code+="impl Touch {"
$code+=Get-QueueCode '    fn names(&self, shadow:' '/// One thing in the line of what waits'
$code+=@'
impl Host{
 fn order(&self,q:usize,v:u64,_:usize)->bool{
  let mut w=self.waited.lock().unwrap();
  if v<=w[q]||v<=self.fences[1-q].0{return false}
  w[q]=v;true
 }
'@
$code+=Get-QueueCode '    fn flights<R>' '    /// Before a send of the layer'
$code+=Get-QueueCode '    fn graphics_lists(' '    /// Fast path for [`Host::compute_lists`]'
$code+=@'
}
fn main(){
 assert!(prune_orders());
 assert_eq!(CROSS_US.len(),2);
 let mut seed=0xd74ab2u64;
 let mut rnd=|n:u64|{seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;seed%n};
 let samples:Vec<_>=(0..128).map(|k|{
  let mut t=Touch::default();t.rt_read=k&1!=0;t.rt_write=k&2!=0;
  if k&4!=0 {t.textures.insert(k%7,TexUse{write:k&8!=0,bracket:k&16!=0});}
  if k&32!=0 {t.writes.insert(1,vec![(k,k+20)]);}
  if k&64!=0 {t.reads.insert(1,vec![(k,k+10)]);}
  t
 }).collect();
 for _ in 0..100000 {
  let (done,waited,floor)=(rnd(32),rnd(32),rnd(32));
  let g=&samples[rnd(128) as usize];
  let (title,sends,setup)=(rnd(floor+1),rnd(36),rnd(8)==0);
  let h=Host{signalled:[AtomicU64::new(36),AtomicU64::new(36)],waited:Mutex::new([waited,waited]),fences:[Fence(done),Fence(done)],sends_at:AtomicU64::new(sends)};
  let mut expected_compute=title.max(sends).max(if setup{36}else{0});
  let (mut original,mut upload)=(waited,None);
  {
   let mut l=line();l.line.clear();
   for i in 1..=rnd(17) {
    let queue=rnd(2) as usize;
    let mut t=Touch{from:2*i-2,..Touch::default()};
    let k=rnd(128) as usize;
    t.rt_read=k&1!=0;t.rt_write=k&2!=0;
    if k&4!=0{t.textures.insert(k%7,TexUse{write:k&8!=0,bracket:k&16!=0});}
    if k&32!=0{t.reads.insert(1,vec![(k,k+10)]);}
    if k&64!=0{t.writes.insert(1,vec![(k,k+20)]);}
    l.line.push(Late::Run(Flight{queue,fence:i*2,touch:(rnd(12)!=0).then_some(t)}));
    l.line.push(Late::Write);
   }
   let mut all=vec![]; let mut graphics=vec![];
   for item in &l.line{if let Late::Run(f)=item{
     if f.queue==0 && f.fence>floor.max(done){graphics.push((f.fence,f.touch_ref()));}
     if f.queue!=1||f.fence<=done{continue}
     if f.fence>waited {upload=Some(f.fence)}
     if f.fence>floor{all.push((f.fence,f.touch_ref()))}
   }}
   let (shared,_,unknown)=across(0,g,&all,waited,floor);
   original=original.max(shared).max(unknown.map_or(0,|x|x.0));
   let (common,_,implicit)=across(1,g,&graphics,waited,floor);
   expected_compute=expected_compute.max(common).max(implicit.map_or(0,|x|x.0));
  }
  assert_eq!(h.latest_compute_send(),upload);
  h.graphics_lists(g,floor);
  assert_eq!(h.waited.lock().unwrap()[0],original);
  h.compute_lists(g,title,floor,setup);
  assert_eq!(h.waited.lock().unwrap()[1],if expected_compute<=done{waited}else{waited.max(expected_compute)});
 }
 let counts=PRUNED.each_ref().map(|x|x.load(Ordering::Relaxed));
 assert!(counts.iter().all(|n|*n>0));
 println!("PASS 100000 queue cases, covered/fast/merged = {counts:?}");
}
'@
Set-Content target/sync_checks.rs $code -Encoding utf8NoBOM
$env:LARP_QUEUE_PRUNE='1'
cmd /c 'call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && .local-rustup\toolchains\1.98.1-x86_64-pc-windows-msvc\bin\rustc.exe --edition=2024 -O target\sync_checks.rs -o target\sync_checks.exe && target\sync_checks.exe'
if($LASTEXITCODE -ne 0){throw 'Queue checks failed'}
