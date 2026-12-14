// Experimental SSA transform for a private PSO, never install in shader-replace.
// Private tiny word is CBV descriptor index in low20 and residual in high4.
// Only a matching host path may send this word, after bounds and state checks.
const fs=require('fs'),cp=require('child_process'),assert=require('assert/strict')
const {root,work,assembler,dxc:dx}=require('./context.cjs')
const dump=f=>cp.execFileSync(dx,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6}).replace(/\r/g,'')
process.chdir(work)
function promote(src,id,stage,base,handle,expected){
 let srcLines=src.split('\n'),defs={},uses={},tiny=new Map()
 for(let l of srcLines){
  let s=l.split(';')[0],r=s.match(/^  (%\w+) = (.*)/)
  if(r)defs[r[1]]=r[2].trim()
  for(let m of (r?r[2]:s).matchAll(/%\w+/g))(uses[m[0]]??=[]).push(r?.[1]||'other')
  let t=s.match(/^  (%\w+) = call %dx.types.CBufRet.i32 @dx.op.cbufferLoadLegacy.i32\(i32 59, %dx.types.Handle %tiny, i32 (\d+)\)/)
  if(t)tiny.set(t[1],+t[2])
 }
 let line=+handle.slice(1),key=i=>'%'+(line+i)
 let slot=defs[key(-2)]?.match(/^call i32 @dx.op.binary.i32\(i32 40, i32 (%\w+), i32 999999\)$/)?.[1]
 let s=defs[slot]?.match(/^select i1 (%\w+), i32 606783, i32 (%\w+)$/)
 assert(s,'not tagged slots')
 let cmp=s[1],clean=s[2],word=defs[clean].match(/^and i32 (%\w+), -805306369$/)?.[1]||clean
 let srcTiny=defs[word].match(/^extractvalue %dx.types.CBufRet.i32 (%\w+), (\d)$/)
 assert(srcTiny&&tiny.has(srcTiny[1]),'noncanonical tiny source')
 let reg=tiny.get(srcTiny[1]),wordNo=reg*4+(+srcTiny[2])
 for(let [t,i] of tiny)if(i===reg)for(let u of uses[t]||[]){
  let m=defs[u]?.match(/^extractvalue %dx.types.CBufRet.i32 %\w+, (\d)$/)
  assert(m,'unrecognised tiny use');if(m[1]===srcTiny[2])assert(u===word,'tiny word reused')
 }
 assert((src.match(/%tiny\b/g)||[]).length===tiny.size+1,'other tiny use')
 assert.equal(defs[cmp],'icmp slt i32 '+clean+', 0')
 assert(defs[key(-1)].includes('i32 218, i32 '+key(-2)+', i1 false, i1 false)'))
 assert(defs[handle].includes('i32 11, i32 0 }'))
 let drop=new Set([cmp,slot,key(-2)]), map=new Map(),add=new Map()
 if(clean!==word)drop.add(clean)
 for(let shl of uses[clean]){
  if(defs[shl]!=='shl i32 '+clean+', 4')continue
  drop.add(shl)
  for(let b of uses[shl]){
   assert(defs[b]==='select i1 '+cmp+', i32 '+shl+', i32 0','nonzero fallback')
   add.set(b,0);drop.add(b)
   for(let u of uses[b]||[])if(defs[u]?.startsWith('add i32 '+b+', ')){
    let n=+defs[u].split(', ')[1]
    assert(n%16===0&&n>=0&&n<=3840,'offset');add.set(u,n);drop.add(u)
   }
  }
 }
 assert(add.has(base))
 for(let u of uses[handle]){
  let m=defs[u]?.match(/^call %dx.types.ResRet.(i32|f32) @dx.op.rawBufferLoad.\w+\(i32 139, %dx.types.Handle (%\w+), i32 (%\w+), i32 undef, i8 (\d+), i32 4\)/)
  assert(m&&m[2]===handle&&add.has(m[3]),'alternate handle use')
  map.set(u,{off:add.get(m[3]),mask:+m[4],type:m[1]})
  for(let z of uses[u]||[])assert(defs[z]?.startsWith('extractvalue %dx.types.ResRet.'),'unhandled raw aggregate')
 }
 assert(map.size>=expected)
 for(let t of [word,...drop])for(let u of uses[t]||[])assert(drop.has(u)||map.has(u)||u===key(-1),'alternate value use')
 let all=[],ext=0,counts=new Set()
 for(let line of srcLines){
 let out=line.match(/^  (%\w+) = /)?.[1],r=map.get(out)
 if(out===key(-1))all.push('  %index = and i32 '+word+', 1048575','  %bias = lshr i32 '+word+', 28')
 if(drop.has(out))continue
 if(out===key(-1))line=line.replace('i32 '+key(-2)+',','i32 %index,')
 if(out===handle)line=line.replace('i32 11, i32 0','i32 13, i32 4096').replace('resource: ByteAddressBuffer','resource: CBuffer')
 if(r){
  counts.add(r.off)
  all.push('  %word'+out.slice(1)+' = add i32 %bias, '+r.off/16)
  line='  '+out+' = call %dx.types.CBufRet.i32 @dx.op.cbufferLoadLegacy.i32(i32 59, %dx.types.Handle '+handle+', i32 %word'+out.slice(1)+')'
 }
 let ex=line.match(/^  (%\w+) = extractvalue %dx.types.ResRet.(i32|f32) (%\w+), (\d+)/)
 if(ex&&map.has(ex[3])){
  let r=map.get(ex[3])
  assert.equal(r.type,ex[2]);assert(+ex[4]<4&&(r.mask&(1<<+ex[4]))!==0)
  ext++
  line='  '+ex[1]+' = extractvalue %dx.types.CBufRet.i32 '+ex[3]+', '+ex[4]
  if(r.type==='f32'){let temp='%read'+ex[1].slice(1);all.push(line.replace(ex[1],temp));line='  '+ex[1]+' = bitcast i32 '+temp+' to float'}
 }
 all.push(line)
}
let ren=new Map(),ord=1
for(let line of all){let n=line.match(/^(?:  %|; <label>:)(\d+)/)?.[1];if(n)ren.set(n,ord++)}
let ir=all.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{if(x==='0')return p+x;assert(ren.has(x),l);return p+ren.get(x)})).join('\n')
let name='validated/'+id
fs.writeFileSync(name+'.ll',ir)
cp.execFileSync(assembler,[name+'.ll',name+'.dxil'],{stdio:'pipe'})
cp.execFileSync(assembler,[name+'.dxil',name+'.check'],{stdio:'pipe'})
assert(fs.readFileSync(name+'.dxil').equals(fs.readFileSync(name+'.check')))
let final=dump(name+'.dxil')
const count=(s,n)=>s.split(n).length-1
for(let op of ['rawBufferLoad','cbufferLoadLegacy','textureStore','barrier','sample','textureLoad','br i1','discard','quad','storeVertexOutput','emitIndices']){
 let x=count(src,'@dx.op.'+op),y=count(final,'@dx.op.'+op)
 if(op==='br i1'){x=count(src,'br i1');y=count(final,'br i1')}
 assert.equal(y-x,op==='rawBufferLoad'?-map.size:op==='cbufferLoadLegacy'?map.size:0)
}
let checks=0
for(let shift=0;shift<16;shift++)for(let idx of [0,1,606783,999999]){
 let w=(shift<<28)|idx
 assert.equal(w&0xfffff,idx)
 for(let r of map.values()){
   let end=(w>>>28)*16+r.off+16
   assert.equal((r.off/16+(w>>>28))*16,r.off+shift*16)
   assert(end<=4096);checks++
 }
}
return [id,stage,wordNo,map.size,counts.size,Math.max(...counts)+16,ext,checks,src.match(/shader hash: (\w+)/)?.[1]]
}
fs.mkdirSync('validated',{recursive:true})

const folder=root+'cbv6/'
const entries=[]
const results=[]
const cases=fs.readFileSync(folder+'sources.csv','utf8').trim().split(/\r?\n/).slice(1)
for(let line of cases){
 const [id,stage,group,profile,base,handle,expected,offset,hash]=line.split(',')
 const src=dump(root+group+'/'+profile+'.dxil')
 assert(src.includes('shader hash: '+hash),'changed input for '+id)
 const data=promote(src,id,stage,base,handle,Number(expected))
 const [, ,word,loads,unique,end]=data
 const source=fs.readFileSync(root+'dispatch/manifest.csv','utf8').split(/\r?\n/).find(x=>x.startsWith(profile+',')).split(',')
 const words=source[4].split(';')
 assert.equal(source[1],stage)
 assert.equal(+source[3],+offset)
 assert(!words.some(t=>/:[sbzn]$/.test(t)))
 assert(words[word-offset].endsWith(':r'))
 assert(end+240<=4096)
 const generated='validated/'+id+'.dxil'
 const dest=folder+id+'.dxil'
 if(process.argv.includes('--write'))fs.copyFileSync(generated,dest)
 else assert(fs.readFileSync(generated).equals(fs.readFileSync(dest)),id+' differs')
 entries.push('    profile!("'+id+'", "'+stage+'", "'+profile+'", '+[word,end,loads].join(', ')+'),')
 results.push(data)
 if(['a6a6702e5c2a8ba9','df4b2c7798c14c90'].includes(id)){
   const vis=dump(root+'geometry6c/'+id+'.dxil')
   const alt=promote(vis,id,stage,base,handle,Number(expected))
   assert.deepEqual(alt.slice(0,-1),data.slice(0,-1))
   const combined=folder+id+'.vis.dxil'
   if(process.argv.includes('--write'))fs.copyFileSync(generated,combined)
   else assert(fs.readFileSync(generated).equals(fs.readFileSync(combined)),id+' combined differs')
 }
}
for(const [f,v] of [['entries.rs','[\n'+entries.join('\n')+'\n]\n'],['manifest.csv',['id,stage,word,loads,unique,end,components,checks,source',...results.map(t=>t.join(','))].join('\n')+'\n']]){
 if(process.argv.includes('--write'))fs.writeFileSync(folder+f,v)
 else assert.equal(fs.readFileSync(folder+f,'utf8').replace(/\r/g,''),v)
}
console.log('Ridge 6 CBV variants verified:',results.length,'address checks',results.reduce((a,t)=>a+t[7],0))
