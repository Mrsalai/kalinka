let fs=require('fs'), cp=require('child_process'),crypto=require('crypto'),assert=require('assert/strict')
const {dxc}=require('./context.cjs')
const root=require('./context.cjs').root
let manifest=['geometry2','geometry3'].flatMap(dir=>fs.readFileSync(root+dir+'/manifest.csv','utf8').trim().split(/\r?\n/).slice(1))
const ids=manifest.map(line=>line.split(',')[0])
let fast=id=>fs.readFileSync('front/'+id+'.ll','utf8').includes('primdone:')
let dump=f=>cp.execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6}).split(/\r?\n/)
let sha=s=>crypto.createHash('sha256').update(s).digest('hex')
function fingerprint(f,old,single){
 let data=dump(f),values=new Map(),outputs=[],defs=new Map()
 let i=data.findIndex(l=>l.includes('call void @dx.op.setMeshOutputCounts')),j=i-41
 if(old){while(data[j].includes(' = phi '))j++}
 let alias=new Map()
 if(old && single){
 for(let k=i-41;data[k].includes(' = phi ');k--){
 let m=data[k].match(/  (%\d+) = phi \w+ \[ .+, %(\d+) \], \[ (.+), %(\d+) \]/);assert(m);alias.set(m[1],m[3])}
 }
 for(let l of data){
  let m=l.split(';')[0].trim().match(/^(%[-.\w]+) = (.*)$/)
  if(m)defs.set(m[1],m[2])
 }
 function h(key){
 if(values.has(key))return values.get(key)
 if(alias.has(key))return h(alias.get(key))
 if(!defs.has(key))return key.match(/^%\d+$/)?'#block':key
 let s=defs.get(key)
 if(s.startsWith('type '))return key;values.set(key,'#cycle')
 let digest=sha(s.replace(/%[-.\w]+/g,h));values.set(key,digest);return digest
 }
 for(let l of data.filter(l=>l.includes('call void @dx.op.storeVertexOutput')))outputs.push(l.split(';')[0].trim().replace(/%[-.\w]+/g,h))
 let gates=[]
 if(!single){
 let get=(s)=>s.split(';')[0].trim().replace(/%[-.\w]+/g,h)
 gates.push(get(data[i]))
 let emit=data.findLastIndex(l=>l.includes('call void @dx.op.emitIndices'))
 let val=data[emit].match(/i32 169, i32 %1, i32 (%\w+), i32 (%\w+), i32 (%\w+)\)/)
 let guard,skipV,vc,count
 if(old){
 guard=data.slice(i,emit).find(l=>l.includes(' = select i1')&&l.endsWith(', i1 true')).trim().split(' ')[0]
 let between=data.slice(emit+1,data.findIndex(l=>l.includes('call void @dx.op.storeVertexOutput'))).filter(l=>l.startsWith('  %'))
 skipV=between.at(-2).trim().split(' ')[0];vc=between.at(-1).trim().split(' ')[0];count=data[i+1].trim().split(' ')[0]

 }else{
 let info=defs.get('%draw').match(/select i1 (%\w+), i1 false, i1 (%\w+)/)
 skipV=info[1];vc=info[2];count=data.find(l=>l.includes('label %emit, label %done')).match(/br i1 (%\w+)/)[1]
 for(let j=1;j<=3;j++){
 let origin=defs.get(val[j]).match(/select i1 (%\w+), i32 0, i32 (%\w+)/);assert(origin)
 if(guard)assert.equal(guard,origin[1]);guard=origin[1];val[j]=origin[2]
 }}
 gates.push(...[guard,skipV,vc,count,...val.slice(1)].map(h))
 }
 return {outputs,gates}
}
let rows=['id,outputs,sha256_of_vertex_dataflow']
for(let id of ids){
 let old=fingerprint('base/'+id+'.dxil',true,fast(id)),neo=fingerprint('front/'+id+'.dxil',false,fast(id));let a=old.outputs,b=neo.outputs;assert.deepEqual(old.gates,neo.gates)
 let row=manifest.find(l=>l.startsWith(id+',')),n=row.split(',').at(-1).split(';').reduce((n,t)=>n+({s:3,b:2,n:2,z:2}[t.at(-1)]||1),0)
 let refs=f=>dump(f).filter(l=>l.includes('cbufferLoadLegacy.i32(i32 59, %dx.types.Handle %tiny,')).map(l=>+l.match(/%tiny, i32 (\d+)/)[1]).sort((a,b)=>a-b)
 let regs=refs('base/'+id+'.dxil');assert(regs.length);assert(Math.max(...regs)<Math.ceil(n/4));assert.deepEqual(regs,refs('front/'+id+'.dxil'))
 assert(fs.readFileSync('front/'+id+'.dxil').equals(fs.readFileSync('front/'+id+'.check')))
 if(JSON.stringify(a)!=JSON.stringify(b)){let k=a.findIndex((l,i)=>l!=b[i]);throw Error(id+' '+k+' '+a[k]+' '+b[k])}
 rows.push([id,b.length,sha(b.join('\n'))].join(','))
}
fs.writeFileSync('vertex.csv',rows.join('\n'));console.log(rows.join('\n'))
