// Narrow only the audited single-header paths. The original wave vote can
// succeed only when all vertices fit in one wave. Never use a partial vote.
const fs=require('fs'),cp=require('child_process'),assert=require('assert/strict'),path=require('path')
const root=path.resolve(__dirname,'../../..'),dir=path.resolve(process.env.RIDGE_MESH_WORK||root+'/target/ridge7-geometry/visbench')+'/'
const dxc=process.env.DXC||'C:/Program Files (x86)/Windows Kits/10/bin/10.0.26100.0/x64/dxc.exe'
process.env.DXC=path.resolve(dxc)
const tool=process.env.DXIL_ASSEMBLER||root+'/target/ridge-tools/dxil.exe'
const dump=f=>cp.execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6}).replaceAll('\r','')
function fold(s,width,split){
 assert(s.includes('NumThreads=(128,1,1)'))
 assert(!/barrier\(|atomic|addrspace\(3\)|bufferStore|textureStore|^  store /im.test(s))
 const pivot=s.indexOf('  %eligible.v = icmp ult i32 %1, %118')
 assert(pivot>0 && s.slice(0,pivot).includes('setMeshOutputCounts(i32 168, i32 %118, i32 %119)'))
 assert.equal((s.slice(0,pivot).match(/%1\b/g)||[]).length,1)
 assert.equal((s.match(/call .*@dx.op.wave/g)||[]).length,1)
 assert(s.includes('%vis.cover = icmp eq i32 %vis.count, %118'))
 let head=s.slice(0,pivot),body=s.slice(pivot).replace(/%1\b/g,'%logical')
 const loop=(key,prior,tail)=>'  br label %'+key+'.loop\n\n'+key+'.loop:\n  %'+key+'.base = phi i32 [ 0, %'+prior+' ], [ %'+key+'.next, %'+tail+' ]\n  %'+key+' = add i32 %'+key+'.base, %1\n'
 const end=(key,count,after)=>'  %'+key+'.next = add i32 %'+key+'.base, '+width+'\n  %'+key+'.more = icmp ult i32 %'+key+'.next, '+count+'\n  br i1 %'+key+'.more, label %'+key+'.loop, label %'+after+'\n\n'+after+':\n'
 if(split){
   let i=body.indexOf('  %eligible = icmp ult i32 %logical, %119')
   assert(i>0)
   body=body.slice(0,i)+end('logical','%118','prim.start')+loop('prim','prim.start','tri.done')+body.slice(i).replaceAll('%logical','%prim').replace('  ret void',end('prim','%119','done')+'  ret void')
 }else{
   head+='  %larger = icmp ugt i32 %118, %119\n  %limit = select i1 %larger, i32 %118, i32 %119\n'
   body=body.replace('  ret void',end('logical','%limit','done')+'  ret void')
 }
 let result=head+loop('logical','0',split?'skip':s.match(/br label %(\S+)\n\n[^\n]+\n  ret void/)[1])+body
 assert.equal((result.match(/!\{i32 128, i32 1, i32 1\}/g)||[]).length,1)
 return result.replace('!{i32 128, i32 1, i32 1}','!{i32 '+width+', i32 1, i32 1}')
}
for(let id of ['df4b2c7798c14c90','a6a6702e5c2a8ba9']){
 let parent=__dirname+'/'+id+'.vis.dxil',s=dump(parent)
 fs.copyFileSync(parent,dir+'ref-'+id+'.dxil')
 for(let w of [32,64])for(let split of [false,true]){
 let f=dir+(split?'sep':'joint')+w+'-'+id+'.dxil'
 fs.writeFileSync(f+'.ll',fold(s,w,split))
 cp.execFileSync(tool,[f+'.ll',f])
 cp.execFileSync(tool,[f,f+'.check'])
 assert.deepEqual(fs.readFileSync(f),fs.readFileSync(f+'.check'))
 assert(dump(f).includes('NumThreads=('+w+',1,1)'))
 console.log(id,w,split,'validated')
 }
}

function probe(s,lane){
 let i=0
 const store=(k,v)=>'  %adr'+i+' = add i32 %voff, '+k*4+'\n  call void @dx.op.rawBufferStore.i32(i32 140, %dx.types.Handle %uav, i32 %adr'+(i++)+', i32 undef, i32 '+v+', i32 undef, i32 undef, i32 undef, i8 1, i32 4)'
 s=s.replace('  %eligible.v =','  %uavh = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 999997, i1 false, i1 false)\n  %uav = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %uavh, %dx.types.ResourceProperties { i32 4107, i32 0 })\n  %voff = shl i32 '+lane+', 8\n'+store(44,'%118')+'\n'+store(45,'%119')+'\n  %eligible.v =')
 s=s.replace(/  call void @dx.op.storeVertexOutput.\w+\(i32 171, i32 (\d+), i32 0, i8 (\d+), (float|i32) (%\w+), i32 %\w+\).*/g,(l,k,c,ty,v)=>{
 let conv=ty==='float'?'  %bits'+i+' = bitcast float '+v+' to i32\n':''
 return conv+store(+k*4+ +c,conv?'%bits'+i:v)+'\n'+l})
 s=s.replace(/  call void @dx.op.emitIndices\(.*/,(l)=>[0,1,2].map(n=>store(40+n,'%index.'+n)).join('\n')+'\n'+l)
 s=s.replace('  br i1 %vis.skip,','  %did = zext i1 %vis.skip to i32\n'+store(46,'%did')+'\n  br i1 %vis.skip,')
 assert.equal(i,31)
 return s.replace('declare void @dx.op.setMeshOutputCounts','declare void @dx.op.rawBufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8, i32) #2\n\ndeclare void @dx.op.setMeshOutputCounts')
}
for(let id of ['df4b2c7798c14c90','a6a6702e5c2a8ba9'])for(let flavor of ['vis','cbvvis',...(id.startsWith('a6')?['0']:[])]){
 let input=(flavor==='0'?__dirname+'/../material6/':__dirname+'/')+id+'.'+flavor+'.dxil',s=dump(input)
 for(let mode of ['ref','joint32']){
 let f=dir+flavor+'-'+mode+'-'+id+'.dxil'
 if(mode==='ref')fs.copyFileSync(input,f)
 else{
 fs.writeFileSync(f+'.ll',fold(s,32,false))
 cp.execFileSync(tool,[f+'.ll',f])
 cp.execFileSync(tool,[f,f+'.check'])
 assert.deepEqual(fs.readFileSync(f),fs.readFileSync(f+'.check'))
 }
 if(mode==='joint32')assert(fs.readFileSync(f).equals(fs.readFileSync(__dirname+'/'+id+'.'+flavor+'32.dxil')),f)
 const test=f+'.test'
 fs.writeFileSync(test+'.ll',probe(dump(f),mode==='ref'?'%1':'%logical'))
 cp.execFileSync(tool,[test+'.ll',test])
 console.log('probe',id,flavor,mode)
 }
}

for(let kind of ['124','0']){
 const id='df4b2c7798c14c90',parent=__dirname+'/../material6/'+id+'.'+kind+'.dxil',f=dir+'terrain-'+kind+'-'+id+'.dxil'
 fs.writeFileSync(f+'.ll',fold(dump(parent),32,false))
 cp.execFileSync(tool,[f+'.ll',f])
 cp.execFileSync(tool,[f,f+'.check'])
 assert.deepEqual(fs.readFileSync(f),fs.readFileSync(f+'.check'))
}
