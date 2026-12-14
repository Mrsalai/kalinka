const fs=require('fs')
const read=name=>fs.readFileSync('crates/larp-gpu/src/'+name+'.rs','utf8').replaceAll('\r','')
const h=read('heapfeed'),c=read('cardzones'),d=read('heapfeed/direct')
function fn(s,n){
 const start=s.indexOf('fn '+n+'(')
 if(start<0) throw Error(n)
 let i=s.indexOf('{',start),level=1;
 while(level){ i++; if(s[i]==='{')level++;if(s[i]==='}')level--;if(i>=s.length) throw Error(n) }
 return s.slice(start,i+1)
}
let code=`#![allow(dead_code)]
use std::sync::atomic::{AtomicU64, AtomicBool, Ordering};
mod host { pub fn finished()->u64 { 1 } }
mod direct {
${d.slice(0,d.indexOf('/// The meter')).replaceAll('//!','//')}
${d.slice(d.indexOf('#[cfg(test)]'))}
pub fn available(at:usize, end:usize, done:u64)->bool {
 MARKS.get().unwrap().check(at,end,done,done)==Verdict::InPlace
}
}
static SEQ:AtomicU64=AtomicU64::new(0);
static QUEUED:AtomicBool=AtomicBool::new(false);
struct Piece{buffer:u64,offset:u64,data:usize,arena:Option<usize>}
struct Queued{seq:u64,buffer:u64,offset:u64,arena:Option<usize>,data:usize,at:u64,len:u64,pieces:u32,room:u64}
struct Feed{direct:usize,queued:Vec<Queued>}
impl Feed { ${fn(h,'push_queued')} }
${fn(h,'next_seq')}
${fn(h,'can_coalesce_span')}
${h.slice(h.indexOf('fn merge_if_next<T>'),h.indexOf('\n}',h.indexOf('fn merge_if_next<T>'))+2)}
${fn(c,'mode')}
#[test]
${fn(c,'trial_balances_both_factors_and_time')}
#[test]
fn merged_suffix_blocks_later_direct_until_finished(){
 let mut f=Feed{direct:1,queued:vec![]};
 direct::start(4<<16);
 direct::sent([(0,4<<16)].into_iter(),1);
 for n in 1..=10000u64 {
   let edge=(1+n%3)<<16;
   let size=16*(1+n%64);
   for offset in [0,size] {
    f.push_queued(Piece{buffer:1,offset,data:0,arena:Some(1)},edge-size+offset,size);
   }
   assert_eq!(f.queued.len(),1);
   assert!(!direct::available(edge as usize,edge as usize+1,n));
   direct::sent(f.queued.drain(..).map(|q|(q.at,q.len)),n+1);
   assert!(!direct::available(edge as usize,edge as usize+1,n));
   assert!(direct::available(edge as usize,edge as usize+1,n+1));
 }
}`
fs.writeFileSync('target/trial_checks.rs',code)
