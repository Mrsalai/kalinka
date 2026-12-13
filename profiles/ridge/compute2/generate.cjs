// Run from this directory. Reads the exact final bytecode selected by the profile.
const fs=require('node:fs'),cp=require('node:child_process'),assert=require('node:assert/strict')
const {dxc,assembler,validator,work}=require('../tools/context.cjs')
const dest=__dirname+'/'
const read=p=>fs.readFileSync(p,'utf8').replaceAll('\r','')
const dump=p=>cp.execFileSync(dxc,['-dumpbin',p],{encoding:'utf8',maxBuffer:30000000}).replaceAll('\r','')
function analyze(txt){
 const def=new Map(),uses=new Map(),b0=new Set(),heap=new Set()
 const words=Number(txt.match(/^!\d+ = !\{i32 0, %UserData\* undef, !"", i32 0, i32 0, i32 1, i32 (\d+), null\}/m)?.[1])/4
 assert(words>=4&&words<=64,'invalid userdata type')
 for(const line of txt.split('\n')){
   const text=line.split(';')[0].trim()
   if(!text)continue
   const [,key,op]=text.match(/^(%\w+) = (.*)$/)||[null,null,text]
   if(key)def.set(key,op)
   for(const v of op.match(/%\w+/g)||[]){
     if(!uses.has(v))uses.set(v,[])
     uses.get(v).push({key,op})
   }
   if(op.includes('ResBind { i32 0, i32 0, i32 0, i8 2 }, i32 0, i1 false)'))b0.add(key)
   if(op.includes('ResBind { i32 252, i32 252, i32 1, i8 0 }, i32 252, i1 false)'))heap.add(key)
   const source=op.match(/annotateHandle\(i32 216, %dx.types.Handle (%\w+),/)?.[1]
   for(const set of [b0,heap])if(set.has(source))set.add(key)
 }
 const allowed=new Set(),lanes=new Set(),rows=[],reads=new Map()
 let zero
 for(const h of b0)for(const {key,op}of uses.get(h)){
    if(b0.has(key))continue
    let idx=op.match(/@dx.op.cbufferLoadLegacy.i32\(i32 59, %dx.types.Handle %\w+, i32 (%?\d+)\)$/)?.[1]
    assert(idx,'unknown b0 usage '+op)
    let row=Number(idx)
    assert(Number.isInteger(row),'relative index');zero=4294967295
    for(const use of uses.get(key)||[]){
      const col=use.op.match(/^extractvalue %dx.types.CBufRet.i32 %\w+, ([0-3])$/)
      assert(col,'unexpected row consumer')
      reads.set(use.key,row*4+Number(col[1]))
    }
 }
 for(const h of heap)for(const {key,op} of uses.get(h)){
    if(heap.has(key))continue
    let m=op.match(/^call %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32\(i32 139, %dx.types.Handle %\w+, i32 (%\w+), i32 undef, i8 (1|3|7|15), i32 4\)$/)
    assert(m,'unknown t252 use '+op)
    let x=m[1],width=Math.log2(+m[2]+1),offset=0
    const plus=def.get(x).match(/^add (?:nuw |nsw )*i32 (%\w+), (\d+)$/)
    if(plus){allowed.add(x);x=plus[1];offset=Number(plus[2]);assert.equal(offset%4,0)}
    allowed.add(x)
    const sh=def.get(x).match(/^shl (?:nuw |nsw )*i32 (%\w+), 2$/)
    assert(sh,'bad scale')
    allowed.add(sh[1])
    const shr=def.get(sh[1]).match(/^lshr (?:exact )?i32 (%\w+), 5$/)
    assert(shr,'bad shift')
    let root=shr[1]
    if(!reads.has(root)){
      let delta=def.get(root).match(/^add (?:nuw |nsw )*i32 (%\w+), (\d+)$/)
      assert(delta&&+delta[2]%32===0,'unaligned descriptor')
      allowed.add(root)
      root=delta[1]
      offset+=Number(delta[2])/8
    }
    assert(reads.has(root)&&offset/4+width<=65536,'bad root')
    let lane=reads.get(root)
    assert(lane<words&&lane!==zero)
    lanes.add(lane)
    allowed.add(key)
    const consumed=uses.get(key)
    assert(consumed?.length)
    for(const u of consumed){
      let ext=u.op.match(/^extractvalue %dx.types.ResRet.i32 %\w+, ([0-3])$/)
      assert(ext&&+ext[1]<width,'unsafe raw use')
    }
    rows.push({result:key,source:op,width,lane,word:offset/4})
 }
 assert(rows.length&&Number.isInteger(zero))
 // Search every alias of a table word, including constant row and USER_ZERO relative reads.
 for(const [x,lane]of reads)if(lanes.has(lane))for(const u of uses.get(x)||[])
    assert(allowed.has(u.key),'lane '+lane+' alias '+u.op)
 const end=new Set(rows.map(r=>r.result))
 for(const x of allowed)if(!end.has(x))for(const u of uses.get(x)||[])
    assert(allowed.has(u.key),'address escapes '+u.op)
 return {rows,zero}
}
const hash=f=>require('node:crypto').createHash('sha256').update(fs.readFileSync(f)).digest('hex')
fs.mkdirSync(work,{recursive:true})
const manifest=['id,stage,zero,start,layout'],entries=[]
function stable(file){
 let b=fs.readFileSync(file), parts={}
 for(let i=0;i<b.readUInt32LE(28);i++){
   const j=b.readUInt32LE(32+i*4),k=b.toString('ascii',j,j+4)
   if(['PSV0','DXIL','HASH','STAT','ILDB','ILDN'].includes(k))continue
   parts[k]=b.subarray(j+8,j+8+b.readUInt32LE(j+4))
 }
 return parts
}
const probes=process.argv.includes('--bench') ? require('../tools/compute-inputs.cjs') : null
function emit(filename,id,stage,rows,zero,txt){
 const before=txt
 const start=0,plan=[]
 for(let r of [...rows].sort((a,b)=>b.width-a.width)){
   let {width,lane}=r
   let keys=Array.from({length:width},(_,i)=>lane+':'+(r.word+i))
   let pos=plan.findIndex((k,i)=>i%4+width<=4&&keys.every((v,j)=>plan[i+j]===v))
   if(pos<0){while(plan.length%4+width>4)plan.push('-');pos=plan.length;plan.push(...keys)}
   pos+=start
   let ex='extractvalue %dx.types.ResRet.i32 '+r.result+', '
   assert(txt.includes(ex))
   assert(txt.includes(r.result+' = '+r.source))
   txt=txt.replace(r.result+' = '+r.source,r.result+' = call %dx.types.CBufRet.i32 @dx.op.cbufferLoadLegacy.i32(i32 59, %dx.types.Handle %tiny, i32 '+(pos>>2)+')')
   for(let i=0;i<width;i++)txt=txt.replaceAll(ex+i,'extractvalue %dx.types.CBufRet.i32 '+r.result+', '+(pos%4+i))
 }
 let size=Math.ceil(plan.length/4)*16
 assert(size<=512,'oversize '+plan.length)
 let md=Math.max(...[...txt.matchAll(/^!(\d+) = /gm)].map(m=>+m[1]))+1
 let cb=txt.match(/^!(\d+) = !\{i32 0, %UserData\* undef,/m)[1]
 let key=txt.match(new RegExp('^!\\d+ = !\\{!'+cb+'\\}$','m'))[0]
 txt=txt.replace('%UserData =','%Tiny = type { ['+size/4+' x i32] }\n%UserData =').replace(key,key.slice(0,-1)+', !'+md+'}')+'\n!'+md+' = !{i32 1, %Tiny* undef, !"", i32 1, i32 1, i32 1, i32 '+size+', null}\n'
 txt=txt.replace('define void @main() {','define void @main() {\n  %tinyh = call %dx.types.Handle @dx.op.createHandleFromBinding(i32 217, %dx.types.ResBind { i32 1, i32 1, i32 1, i8 2 }, i32 1, i1 false)\n  %tiny = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %tinyh, %dx.types.ResourceProperties { i32 13, i32 '+size+' })')
 if(!txt.includes('call %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32'))txt=txt.replace(/^declare .*@dx.op.rawBufferLoad.i32.*$/gm,'')
 let layout=plan.map(p=>p==='-'?p:p+':r')
 const dwords=layout.reduce((n,p)=>n+(p==='-'||p.endsWith(':r')?1:2),0)
 assert(start+dwords<=size/4)
 const compact=txt
 if(activeIDs.has(id))({txt,layout}=optimize(txt,layout))
 probes?.add(id,rows,layout,before,compact,activeIDs.has(id))
 let f=work+id
 fs.writeFileSync(f+'.ll',txt)
 cp.execFileSync(assembler,[f+'.ll',f+'.dxil'],{stdio:'pipe'})
 cp.execFileSync(validator,[f+'.dxil',f+'.check'],{stdio:'pipe'})
 const dx=dump(f+'.dxil')
 assert(dx.includes('i32 13, i32 '+size+' }'))
 assert(dx.includes('cb1,space1'))
 const indices=[...txt.matchAll(/cbufferLoadLegacy.i32\(i32 59, %dx.types.Handle %tiny, i32 (\d+)\)/g)].map(m=>Number(m[1]))
 assert.equal(indices.length,rows.length)
 assert(indices.every(i=>i*4>=start&&i*4<size/4))
 fs.copyFileSync(filename,f+'.base.dxil')
 assert.deepEqual(stable(filename),stable(f+'.dxil'),'container mismatch')
 entries.push(id)
 manifest.push([id,stage,zero,start,layout.join(';')].join(','))
}

// Strictly match only scalar descriptor clamps and all uses of each source word.
function optimize(txt,layout) {
 const lines=txt.split('\n'),uses=new Map(),reg=new Map(),candidates=new Map()
 lines.forEach((line,i)=>{
   let op=line.split(';')[0].trim()
   let [,x,body]=op.match(/^(%\w+) = (.*)$/)||[null,null,op]
   let m=body.match(/cbufferLoadLegacy.i32\(i32 59, %dx.types.Handle %tiny, i32 (\d+)\)/)
   if(m)reg.set(x,+m[1])
   let ex=body.match(/^extractvalue %dx.types.CBufRet.i32 (%\d+), ([0-3])$/)
   if(ex&&reg.has(ex[1])){
     const k=4*reg.get(ex[1])+(+ex[2])
     if(!candidates.has(k))candidates.set(k,[])
     candidates.get(k).push(x)
   }
   for(let v of body.match(/%\w+/g)||[]){
     if(!uses.has(v))uses.set(v,[])
     uses.get(v).push({i,x,body})
   }
 })
 let remove=new Set(),alias=new Map()
 for(let [k,refs]of candidates){
   let masks=[],clamps=[],mode
   const ok=refs.every(ref=>{
     const users=uses.get(ref)||[]
     if(!users.length)return false
     return users.every(u=>{
       const masked=u.body==='and i32 '+ref+', -805306369'
       const next=masked?'p':'u'
       if(mode&&mode!==next)return false
       mode=next
       let input=ref,target=[u]
       if(masked){
         masks.push(u);input=u.x;target=uses.get(u.x)||[]
       }
       if(!target.length)return false
       for(let v of target){
         if(!v.x||v.body!=='call i32 @dx.op.binary.i32(i32 40, i32 '+input+', i32 999999)')return false
         clamps.push({...v,ref})
       }
       return true
     })
   })
   if(!ok||!clamps.length)continue
   assert(layout[k]?.endsWith(':r'))
   layout[k]=layout[k].slice(0,-1)+mode
   for(let v of masks)remove.add(v.i)
   for(let v of clamps){remove.add(v.i);alias.set(v.x,v.ref)}
 }
 const map=new Map([['0',0]])
 const cleaned=lines.filter((l,i)=>!remove.has(i))
 for(let l of cleaned){let n=l.match(/^(?:  %|; <label>:)(\d+)/)?.[1];if(n)map.set(n,map.size)}
 const out=cleaned.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{
   const src=alias.get('%'+x)?.slice(1)??x
   assert(map.has(src),x)
   return p+map.get(src)
 })).join('\n')
 return {txt:out,saved:remove.size,layout}
}

const activeIDs=new Set(read(dest+'inputs.csv').trim().split('\n').slice(1).map(l=>l.split(',')).filter(r=>r[3]==='active').map(r=>r[0]))
console.log('Build directory',work)
for(const line of read(dest+'inputs.csv').trim().split('\n').slice(1)){
 const [id,baseSHA,variantSHA]=line.split(',')
 assert(/^[a-f0-9]{16}$/.test(id))
 const file=dest+id+'.base.dxil'
 assert.equal(hash(file),baseSHA)
 const txt=dump(file)
 const {rows,zero}=analyze(txt)
 emit(file,id,'compute',rows,zero,txt)
 assert.equal(hash(work+id+'.dxil'),variantSHA)
 assert.equal(hash(dest+id+'.dxil'),variantSHA)
}
probes?.finish()
assert.equal(entries.length,63)
assert.equal(new Set(entries).size,entries.length)
fs.writeFileSync(work+'manifest.csv',manifest.join('\n')+'\n')
fs.writeFileSync(work+'entries.rs','&[\n'+entries.map(id=>'    entry!("compute2","'+id+'"),').join('\n')+'\n]\n')
for(const name of ['manifest.csv','entries.rs'])assert.equal(read(work+name),read(dest+name))
console.log('Verified',entries.length,'DXIL variants and generated manifest')
