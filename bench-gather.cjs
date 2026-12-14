let state=0x4519BEDE
const rand=()=>((state=(Math.imul(state,1664525)+1013904223)>>>0)>>>8)/16777216;
function oldIndex(w){let j=0;for(let i=1;i<4;i++)if(w[i]<w[j])j=i;return j}
function fastIndex(w){return Math.min(w[2],w[3])<Math.min(w[0],w[1])?(w[3]<w[2]?3:2):(w[1]<w[0]?1:0)}
function probes(w,ids,trans,fast){
 let x=[],sum=0
 if(!fast){
  for(let i=0;i<4;i++)if(w[i]>0&&(trans||ids[i]!=-1)){x.push(ids[i]);sum+=w[i]}
  if(sum==0)x.push('fallback')
 }else{
  for(let i=0;i<(trans?4:5);i++){
   const fb=i===4||w[i]===0;
   if(fb&&(trans?i!==0:sum>0))break;
   if(fb){x.push('fallback');break}
   if(trans||ids[i]!=-1){x.push(ids[i]);sum+=w[i]}
  }
 }
 return JSON.stringify([x,sum])
}
let slots=0;
for(let n=0;n<100000;n++){
 let w=[0,0,0,0],ids=[-1,-1,-1,-1]
 for(let j=0;j<n%25;j++){
  const i=oldIndex(w)
  if(i!==fastIndex(w))throw Error('tie');slots++;
  if(rand()>w[i]){w[i]=(1+Math.floor(rand()*16))/16;ids[i]=rand()<0.05?-1:j}
 }
 for(let tr of [true,false])if(probes(w,ids,tr,true)!==probes(w,ids,tr,false))throw Error('fallback')
}
for(let i=0;i<=4096;i++){
 const mip=i/2048,lo=Math.floor(mip),hi=lo+1;
 if((8>>hi)!==(8>>lo)*0.5)throw Error('mip')
}
console.log(slots,'slot choices, 200000 probe sequences, 4097 mip values passed')
