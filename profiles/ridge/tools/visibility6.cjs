// Skip only the previous-position subgraph if this wave proves that *all*
// exported vertices are on the negative side of SV_ClipDistance[0].
// Each candidate uses its original flattened thread index, not its wave index.
const fs=require('node:fs'),assert=require('node:assert/strict')
const {createHash}=require('node:crypto'), {execFileSync}=require('node:child_process')
const {root,work,assembler,validator,dxc}=require('./context.cjs')
const out=root+'geometry6c/',read=f=>fs.readFileSync(f),dump=f=>execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6}).replaceAll('\r','')
const jobs=[
 ['df4b2c7798c14c90','extended','9fc8f06cc5c9fefb7a1bcc680384532a71394993559e44fadcb6061977566a79',3170,4827,262,[4523,4524,4525,4824,4825,4826,4827]],
 ['a6a6702e5c2a8ba9','geometry5','d296647e812bc1cb4a845765cbc378cf3050ab4bc082a6326423580631934bef',2830,4292,263,[4289,4290,4291,4292]]
]
function checkVisible(input,output){
 const norm=s=>s.split('define void @main() {')[1].split('\n}')[0].split('\n').map(l=>l.split('; preds')[0].split('  ;')[0].trim()).filter(Boolean)
 // The validator must round-trip every instruction and floating-point flag.
 assert.deepEqual(norm(input),norm(output))
}
for(let [id,folder,hash,first,last,v,live] of jobs){
 const prefix=root+folder+'/'+id, src=prefix+'.dxil',tmp=work+id,df=v===262
 assert.equal(createHash('sha256').update(read(src)).digest('hex'),hash)
 const full=dump(src),lines=full.split('\n'),pos=n=>lines.findIndex(l=>l.startsWith('  %'+n+' = '))
 assert(full.includes('SV_ClipDistance')&&full.includes('CLIPDST')&&full.includes('NumThreads=(128,1,1)'))
 assert(full.includes('%1 = call i32 @dx.op.flattenedThreadIdInGroup.i32'))
 assert(full.includes('%'+v+' = call i32 @dx.op.waveReadLaneFirst.i32'))
 assert(!/atomic|barrier\(|bufferStore|textureStore|^  store |addrspace\(3\)/im.test(full))
 for(let line of (df?['%1132 = icmp eq i32 0, %1127','br i1 %1132, label %6614, label %6613','%6702 = phi float [ -5.001000e+03, %6613 ]','%7033 = fcmp ogt float -5.000000e+03, %6702','%7045 = select i1 %7033, float -1.000000e+00','%7064 = phi float [ 0.000000e+00, %265 ], [ %7045, %6799 ]']:['%4428 = select i1 %1078, float -5.001000e+03','%4639 = fcmp ogt float -5.000000e+03, %4428','%4648 = select i1 %4639, float -1.000000e+00','%4680 = phi float [ 0.000000e+00, %266 ], [ %4648, %4288 ]']))assert(full.includes(line),line)
 const b=pos(first),e=pos(last),head=first-5,tail=last-4
 assert(b>0&&e>b&&lines[b-5].startsWith('; <label>:'+head+' ')&&lines[e-4].startsWith('; <label>:'+tail+' '))
 let region=lines.slice(b,e+1).join('\n')
 assert(!/wave|quad|@dx.op.(emit|store|setMesh|discard)|ret void/i.test(region))
 const tainted=new Set(live),refs=new Set(),outputs=[]
 for(let line of lines.slice(e+1)){
   const code=line.split(';')[0],lhs=code.match(/^  %(\d+) = /),ids=[...code.matchAll(/%(\d+)/g)].map(m=>+m[1]).filter(x=>x!=tail)
   ids.filter(x=>x>=first&&x<=last).forEach(x=>refs.add(x))
   if(!ids.some(x=>tainted.has(x)))continue
   // a6a6 reuses a temporary as the fallback index for out-of-range
   // primitives. Only skip when that fallback is masked to zero by %4738.
   if(!df && code.startsWith('  %4721 = phi i32 [ %4681, %4699 ], [ %4719, %4700 ]')){
     for(const s of ['%4698 = icmp ult i32 %19, %258','br i1 %4698, label %4700, label %4699','%4737 = icmp ugt i32 %264, %19','%4738 = select i1 %4737, i1 %4728, i1 true','%out0 = select i1 %4738, i32 0, i32 %4764','%out1 = select i1 %4738, i32 0, i32 %4765','%out2 = select i1 %4738, i32 0, i32 %4766'])assert(full.includes(s),s)
     continue
   }
   if(lhs){
     assert(!/call .*@dx.op.(sample|rawBufferLoad|texture|createHandle)/.test(code))
     tainted.add(+lhs[1])
   }else{
     let m=code.match(/@dx.op.storeVertexOutput.f32\(i32 171, i32 ([58]),/)
     assert(m,code);outputs.push(m[1])
   }
 }
 assert.deepEqual([...refs].sort(),[...live].sort())
 assert.equal(outputs.sort().join(''),'558')
 const guard=[
   '  %vis.in = icmp ult i32 %1, %'+v,
   df?'  %vis.dead = xor i1 %1132, true':'  %vis.dead = icmp ne i32 0, %989',
   '  %vis.prim = icmp eq i32 %'+(v-5)+', %'+(v+1),
   '  %vis.safe = and i1 %vis.in, %vis.prim',
   '  %vis.proven = and i1 %vis.safe, %vis.dead',
   '  %vis.count = call i32 @dx.op.waveAllOp(i32 135, i1 %vis.proven)',
   '  %vis.cover = icmp eq i32 %vis.count, %'+v,

   '  %vis.skip = and i1 %vis.proven, %vis.cover',
   '  br i1 %vis.skip, label %vis.join, label %vis.full','','vis.full:'
 ]
 const merge=['  br label %vis.join','','vis.join:',...live.map(x=>'  %vis.'+x+' = phi float [ %'+x+', %'+tail+' ], [ 0.000000e+00, %'+head+' ]')]
 region=region.replace(new RegExp('%'+head+'\\b','g'),'%vis.full')
 const after=lines.slice(e+1).map(l=>l.replace(/%(\d+)\b/g,(a,k)=>+k===tail?'%vis.join':live.includes(+k)?'%vis.'+k:a))
 // Eliminate the added branch for the full path, substitute the original
 // phi inputs, and require byte-for-byte identical instruction text.
 const restoredBody=region.replaceAll('%vis.full','%'+head)
 const restoredTail=after.map(l=>l.replaceAll('%vis.join','%'+tail).replace(/%vis\.(\d+)\b/g,'%$1'))
 assert.equal([...lines.slice(0,b),restoredBody,...restoredTail].join('\n'),full)
 const asm=[...lines.slice(0,b),...guard,region,...merge,...after].join('\n').replace('declare i32 @dx.op.waveReadLaneFirst','declare i32 @dx.op.waveAllOp(i32, i1) #2\n\ndeclare i32 @dx.op.waveReadLaneFirst')
 fs.writeFileSync(tmp+'.ll',asm)
 console.log(id,tmp,region.match(/@dx.op.(sampleLevel|textureGather)/g).length,'texture sites')
 execFileSync(assembler,[tmp+'.ll',tmp+'.dxil'])
 execFileSync(validator,[tmp+'.dxil',tmp+'.check'])
 assert.deepEqual(read(tmp+'.dxil'),read(tmp+'.check'))
 checkVisible(asm,dump(tmp+'.dxil'))
 fs.mkdirSync(out,{recursive:true})
 for(let [suffix,file] of [['.dxil',tmp+'.dxil'],['.base.dxil',prefix+'.base.dxil']]){
   const dst=out+id+suffix
   if(process.argv.includes('--generate'))fs.copyFileSync(file,dst)
   assert.deepEqual(read(file),read(dst))
 }
}
let layout=read(root+'dispatch/manifest.csv').toString().trim().split(/\r?\n/).filter((l,i)=>!i||jobs.some(([id])=>l.startsWith(id+',')))
assert.equal(layout.length,3)
if(process.argv.includes('--generate'))fs.writeFileSync(out+'manifest.csv',layout.join('\n')+'\n')
assert.deepEqual(read(out+'manifest.csv').toString().trim().split(/\r?\n/),layout)
