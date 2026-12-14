const fs=require('node:fs'),cp=require('node:child_process'),assert=require('node:assert/strict')
const {root,dxc,work,assembler,validator}=require('./context.cjs')
const read=f=>fs.readFileSync(f,'utf8').replaceAll('\r','')
const dump=f=>cp.execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6}).replaceAll('\r','')
const targets=[['8bbcbda6008eaa37','compute2'],['915ed81ea580a276','compute3']]
const bench=process.argv.includes('--bench')
const dest=root+'compute5/'
const cases=[]
process.chdir(work)
console.log('Build directory',work)
if(bench)fs.mkdirSync('probe')
const manifest=['id,stage,zero,start,layout']
for(const [id,g] of targets){
 const dir=root+g+'/'
 const line=read(dir+'manifest.csv').split('\n').find(l=>l.startsWith(id+','))
 const layout=line.split(',')[4].split(';')
 assert(layout.every(w=>/^\d+:\d+:[ru]$/.test(w)))
 const input=dump(dir+id+'.dxil')
 const {out,offset}=transform(input,layout)
 manifest.push([id,'compute',4294967295,0,layout.join(';')].join(','))
 fs.writeFileSync(id+'.ll',out)
 cp.execFileSync(assembler,[id+'.ll',id+'.dxil'])
 cp.execFileSync(validator,[id+'.dxil',id+'.check'])
 assert.deepEqual(fs.readFileSync(id+'.dxil'),fs.readFileSync(id+'.check'))
 fs.copyFileSync(dir+id+'.base.dxil',id+'.base.dxil')
 const text=dump(id+'.dxil')
 assert.equal(text.match(/call .*rawBufferLoad/g).length,input.match(/call .*rawBufferLoad/g).length)
 console.log(id,layout.length,offset.at(-1),layout.map((w,k)=>w.endsWith(':n')?k:'').filter(x=>x!==''))
 const normalize=t=>t.slice(t.indexOf('define void @main() {')).split('\n}')[0].split('\n').map(l=>l.split('; preds')[0].split('  ;')[0].trim()).filter(Boolean).join('\n')
 assert.equal(normalize(text),normalize(out))
 assert((text.match(/call .*cbufferLoadLegacy.*Handle %tiny,/g)||[]).length<=(input.match(/call .*cbufferLoadLegacy.*Handle %tiny,/g)||[]).length)
 for(const ext of ['.base.dxil','.dxil'])assert.deepEqual(fs.readFileSync(id+ext),fs.readFileSync(dest+id+ext))
 assert(read(root+'dispatch/entries.rs').includes('entry!("compute5","'+id+'")'))
 assert(read(root+'dispatch/manifest.csv').split('\n').includes(manifest.at(-1)))
 if(bench)probe(id,layout,offset)
}
fs.writeFileSync('manifest.csv',manifest.join('\n')+'\n')
assert.equal(read(dest+'manifest.csv'),read('manifest.csv'))
console.log('Verified two Compute 5 variants and 10 tagged descriptor pairs')
if(bench)fs.writeFileSync('probe/cases.txt',cases.join('\n'))

function transform(s,layout){
 const defs={},users={},idx={},reg={},all={},kill=new Set(),chains={},alias={}
 for(const l of s.split('\n')){
  const t=l.split(';')[0].trim(),[,x,op]=t.match(/^(%\w+) = (.*)$/)||[null,'!',t]
  if(x!=='!')defs[x]=op
  for(const m of op.matchAll(/%\w+/g))(users[m[0]]??=[]).push(x)
  const r=op.match(/^call %dx\.types\.CBufRet\.i32 @dx\.op\.cbufferLoadLegacy\.i32\(i32 59, %dx\.types\.Handle %tiny, i32 (\d+)\)$/)
  if(r)reg[x]=+r[1]
  else assert(!op.includes('Handle %tiny,'))
 }
 for(const [x,row] of Object.entries(reg)){
  kill.add(x)
  for(const u of users[x]){
   const m=defs[u].match(/^extractvalue %dx\.types\.CBufRet\.i32 (%\d+), ([0-3])$/)
   assert(m&&m[1]===x)
   const k=4*row+(+m[2]);assert(k<layout.length)
   idx[u]=k;(all[k]??=[]).push(u)
  }
 }
 const get=(x,op)=>users[x]?.find(y=>defs[y]===op)
 const strict=(x,ys)=>ys.length===users[x]?.length&&ys.every(y=>y&&users[x].includes(y))
 for(const [x,k] of Object.entries(idx)){
  const c=get(x,'icmp slt i32 '+x+', 0'),a=get(c,'select i1 '+c+', i32 606783, i32 '+x),b=get(x,'shl i32 '+x+', 4'),d=get(c,'select i1 '+c+', i32 '+b+', i32 0'),m=get(a,'call i32 @dx.op.binary.i32(i32 40, i32 '+a+', i32 999999)')
  if(!m||!d||!strict(x,[c,a,b])||!strict(c,[a,d])||!strict(a,[m])||!strict(b,[d]))continue
  assert(layout[k].endsWith(':r'))
  chains[x]=[c,a,b,d,m]
 }
 const offset=[0]
 for(let k=0;k<layout.length;k++){
  if(all[k]?.every(x=>chains[x])){
   layout[k]=layout[k].slice(0,-1)+'n'
   for(const x of all[k]){
    const [c,a,b,d,m]=chains[x]
    for(const v of [c,a,b,d,m])kill.add(v)
    alias[m]=x;alias[d]='%off'+x.slice(1)
   }
  }
  offset.push(offset[k]+(layout[k].endsWith(':n')?2:1))
 }
 assert.equal(offset.at(-1),layout.length+5)
 assert(offset.at(-1)<=64)
 const old=Math.ceil(layout.length/4)*4,next=Math.ceil(offset.at(-1)/4)*4
 const fix=(a,b)=>{assert.equal(s.split(a).length,2);s=s.replace(a,b)}
 fix('%Tiny = type { ['+old+' x i32] }','%Tiny = type { ['+next+' x i32] }')
 fix('i32 13, i32 '+old*4+' }','i32 13, i32 '+next*4+' }')
 fix('%Tiny* undef, !"", i32 1, i32 1, i32 1, i32 '+old*4+', null','%Tiny* undef, !"", i32 1, i32 1, i32 1, i32 '+next*4+', null')
 // Share nearby compact reads only within the same basic block.
 // The source is immutable for the duration of this dispatch.
 let last=new Map(),line=0
 const kept=s.split('\n').flatMap(l=>{
  line++
  if(l.startsWith('; <label>:')||l.startsWith('  br ')||l.endsWith(':'))last.clear()
  const x=l.match(/^  (%\d+) = /)?.[1]
  if(kill.has(x))return []
  if(!(x in idx))return [l]
  const k=idx[x],out=[]
  let prev=-1,h
  for(let i=offset[k];i<offset[k+1];i++){
   if((i>>2)!==prev){
    prev=i>>2;h='%r'+x.slice(1)+'_'+prev
    if(last.has(prev)&&line-last.get(prev).at<=32)h=last.get(prev).handle
    else {
    last.set(prev,{at:line,handle:h})
    out.push('  '+h+' = call %dx.types.CBufRet.i32 @dx.op.cbufferLoadLegacy.i32(i32 59, %dx.types.Handle %tiny, i32 '+prev+')')
    }
   }
   out.push('  '+(i===offset[k]?x:'%off'+x.slice(1))+' = extractvalue %dx.types.CBufRet.i32 '+h+', '+i%4)
  }
  return out
 })
 const map=new Map([['0',0]])
 for(const l of kept){const id=l.match(/^(?:  %|; <label>:)(\d+)/)?.[1];if(id)map.set(id,map.size)}
 const out=kept.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{
   const src=alias['%'+x]?.slice(1)??x
   if(src.startsWith('off'))return '%'+src
   assert(map.has(src),x);return p+map.get(src)
 })).join('\n')
 return {out,offset}
}
function probe(id,layout,offset){
 cases.push([id,5,layout.length,...layout.map((w,k)=>k+(w.endsWith(':n')?30000:0))].join(' '))
 for(let mode=0;mode<2;mode++){
  const lines=['RWByteAddressBuffer sink:register(u0);cbuffer Tiny:register(b1,space1){uint4 tiny[16];};',
   '[numthreads(64,1,1)]void main(uint lane:SV_DispatchThreadID){uint4 a=lane+uint4(0,1,2,3);']
  const load=i=>'tiny['+(i>>2)+']['+i%4+']'
  const mix=(k,word)=>lines.push('a['+(k%4)+']=a['+(k%4)+']*1664525u^('+word+');')
  for(let [k,w]of layout.entries()){
   let i=offset[k],v=load(mode?i:k)
   if(w.endsWith(':n')){
    mix(i,mode?v:'(int)'+v+'<0?606783u:min('+v+',999999u)')
    mix(i+1,mode?load(i+1):'(int)'+v+'<0?('+v+'<<4):0u')
   }else mix(i,v)
  }
  lines.push('sink.Store4(lane*16,a);}')
  const f='probe/'+id+'.'+mode
  fs.writeFileSync(f+'.hlsl',lines.join('\n'))
  cp.execFileSync(dxc,['-T','cs_6_6','-Fo',f+'.dxil',f+'.hlsl'])
 }
}
if(bench){
 const src=read(root+'tools/compute.cpp')
 const prior=src.indexOf('    for (UINT j = 0; j < len; ++j) {'),end=src.indexOf('    for (UINT groups :',prior)
 assert(prior>0&&end>prior)
 fs.writeFileSync('gather5.cpp',src.slice(0,prior)+`
    unsigned to=3200;
    for(UINT j=0;j<len;j++){
      unsigned idx;
      if(!(cases>>idx)||idx%10000!=j)return 4;
      unsigned w=v[j];
      if(j%3==0)w&=0x7ffff;
      v[3072+j]=w;
      if(idx>=30000){
        bool tag=(w>>31)!=0;
        v[to++]=tag?606783u:min(w,999999u);
        v[to++]=tag?(w<<4):0;
      }else v[to++]=w;
    }
    if(to!=3200+len+5)return 4;
`+src.slice(end))
 cp.execFileSync('cl',['/nologo','/std:c++20','/EHsc','/O2','gather5.cpp','d3d12.lib','dxgi.lib','/Fe:gather5.exe'])
 for(let i=0;i<8;i++){
   cp.execFileSync(work+'gather5.exe',[],{stdio:'inherit'})
   fs.renameSync('pairs.csv','pairs'+i+'.csv')
 }
}
