let fs=require('fs'),cp=require('child_process'),assert=require('assert/strict')
const {root,dxc,assembler,validator,work}=require('./context.cjs')
process.chdir(work)
const dump=f=>cp.execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6}).split(/\r?\n/)
for(let d of ['base','front','back','split'])fs.mkdirSync(d,{recursive:true})
let rs=['id,variant,ssa,branches,emit,stores,loads,bytes']
let files=fs.readFileSync(root+'geometry2/manifest.csv','utf8').trim().split(/\r?\n/).slice(1).map(l=>l.split(',')[0])
if(process.argv.includes('--bench')) require('./mesh-inputs.cjs')
const source = new Map(files.map(id => [id, /^(674e|fd08)/.test(id) ? 'geometry' : 'bind']))
const extra = fs.readFileSync(root+'geometry3/inputs.csv','utf8').trim().split(/\r?\n/).slice(1)
const guarded = new Set()
for (const line of extra) {
    const [id,group,mode] = line.split(',')
    assert(!source.has(id) && ['bind','extended'].includes(group))
    assert(['direct','guard'].includes(mode))
    if (mode === 'guard') guarded.add(id)
    source.set(id,group)
}
assert.equal(source.size,21)
for(let [id,group] of source){
let src=root+group+'/'+id+'.dxil',ls=dump(src),key=l=>Number(l.match(/^(?:  %|; <label>:)(\d+)/)?.[1]),pos=n=>ls.findIndex(x=>key(x)==n),at=n=>ls[pos(n)]
fs.copyFileSync(src,'base/'+id+'.dxil')
let stat=(mode,f,lines)=>{let c=r=>lines.filter(l=>r.test(l)).length
let data=[id,mode,c(/^  %/),c(/^  br i1/),c(/call void .*emitIndices/),c(/call void .*storeVertexOutput/),c(/call .*BufferLoad/),fs.statSync(f).size];rs.push(data.join(','));return data}
if (guarded.has(id)) {
    require('./mesh-guard.cjs')(ls,id)
} else {
let orig=stat('base',src,ls)
let set=ls.findIndex(l=>l.includes('call void @dx.op.setMeshOutputCounts')),start=key(ls[set-40]),n=+at(start).match(/add i32 %(\d+), 1$/)[1],v=n+2,p=start,vc=n+5
assert(at(v).includes('add i32 %'+(n-2)+', 1'));assert(at(n-2).includes(', 127'));assert(at(n).includes('i32 52, i32 7, i32 7, i32 '));assert(at(vc).includes('icmp ugt i32 %'+v+', %'))
let lane=+at(vc).match(/%(\d+)$/)[1];assert(at(start+2).endsWith('icmp ugt i32 %'+start+', %'+lane))
let [,lo,hi]=at(lane).match(/add i32 %(\d+), %(\d+)/);assert(at(+hi).includes('and i32 %1, 63'));let b=+at(+lo).match(/shl i32 %(\d+), 6/)[1];assert(at(b).includes('i32 52, i32 4, i32 6, i32 %1)'))
assert(ls.some(l=>l.includes('NumThreads=(128,1,1)')))
let join=+ls[pos(vc+1)+1].match(/br label %(\d+)/)[1];assert(ls[pos(vc)+1].includes('br i1 %'+vc+', label %'+(vc+2)+', label %'+(vc+1)))
let first=ls.slice(0,pos(vc)+1),vertex=ls.slice(pos(vc+2),pos(join)).filter(l=>l.trim())
assert.equal(vertex.pop(),'  br label %'+join)
let phi=new Map()
for(let l of ls.slice(pos(join)+1,pos(start))){let m=l.match(/  (%\d+) = phi \w+ \[ .+, %(\d+) \], \[ (.+), %(\d+) \]/);assert.equal(+m[2],vc+1);phi.set(m[1],m[3])}
let stores=ls.slice(set).filter(l=>/call void @dx.op.storeVertexOutput/.test(l));let firstStore=ls.indexOf(stores[0]);let ret=ls.indexOf('  ret void')
let tail=ls.slice(firstStore-1,ret).filter(l=>l.startsWith('  %')||l.startsWith('  call')).map(l=>l.replace(/%\d+\b/g,x=>phi.get(x)??x))
assert(tail.every(l=>/storeVertexOutput|bitcast |lshr |legacyF16ToF32/.test(l)),tail.find(l=>!/storeVertexOutput|bitcast |lshr |legacyF16ToF32/.test(l)))
assert(!ls.slice(pos(vc),pos(start)).some(l=>/atomic|bufferStore|textureStore|barrier\(|^  store /.test(l)))
let suffix=ls.slice(ret),header=[at(start),'  call void @dx.op.setMeshOutputCounts(i32 168, i32 %'+v+', i32 %'+start+')']
let test=[at(start+1),at(start+2),'  br i1 %'+(start+2)+', label %prim, label %primdone','prim:']
let word=ls.slice(pos(start+5),pos(start+12)+1);assert(word[5].includes('rawBufferLoad.f32'));assert(word[7].includes('bitcast float'));assert(at(start+15).includes('and i32 127'))
let emit=[
'  %ix = and i32 %tri, 127',
'  %iy = call i32 @dx.op.tertiary.i32(i32 52, i32 7, i32 7, i32 %tri)',
'  %iz = call i32 @dx.op.tertiary.i32(i32 52, i32 7, i32 14, i32 %tri)',
'  %maxxy = call i32 @dx.op.binary.i32(i32 39, i32 %ix, i32 %iy)',
'  %maxxyz = call i32 @dx.op.binary.i32(i32 39, i32 %maxxy, i32 %iz)',
'  %valid = icmp ult i32 %maxxyz, %'+v,
...['x','y','z'].map(a=>'  %out'+a+' = select i1 %valid, i32 %i'+a+', i32 0'),
'  call void @dx.op.emitIndices(i32 169, i32 %1, i32 %outx, i32 %outy, i32 %outz)']
let vbody=['  br i1 %'+vc+', label %'+(vc+2)+', label %vertdone',...vertex,...tail,'  br label %vertdone','vertdone:']
let prim=[...test,...word,...emit.map(l=>l.replaceAll('%tri','%'+(start+12))),'  br label %primdone','primdone:']
let label=first.filter(l=>l.startsWith('; <label>:')).at(-1);let old=label?key(label):0
for(let mode of files.includes(id) && process.argv.includes('--bench') ? ['front','back','split'] : ['front']){
let body=mode=='front'?[...prim,...vbody]:mode=='back'?[...vbody,...prim]:[
 ...test,...word,'  br label %primdone','primdone:','  %tri = phi i32 [ %'+(start+12)+', %prim ], [ 0, %'+old+' ]',
 ...vbody,'  br i1 %'+(start+2)+', label %finalprim, label %end','finalprim:',...emit,'  br label %end','end:']
let all=[...first,...header,...body,...suffix],map=new Map([[0,0]])
for(let l of all){let k=key(l);if(k){assert(!map.has(k));map.set(k,map.size)}}
let text=all.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{assert(map.has(+x),l);return p+map.get(+x)})).join('\n')
let f=mode+'/'+id;fs.writeFileSync(f+'.ll',text);cp.execFileSync(assembler,[f+'.ll',f+'.dxil']);cp.execFileSync(validator,[f+'.dxil',f+'.check'])
let after=stat(mode,f+'.dxil',dump(f+'.dxil'));assert.equal(after[5],orig[5]);assert.equal(after[4],1);assert.equal(after[6],orig[6]);assert.deepEqual(fs.readFileSync(f+'.dxil'),fs.readFileSync(f+'.check'))
}
}
const dest = root + (files.includes(id) ? 'geometry2/' : 'geometry3/')
assert.deepEqual(fs.readFileSync('front/'+id+'.dxil'),fs.readFileSync(dest+id+'.dxil'),id)
assert.deepEqual(fs.readFileSync(src.replace('.dxil','.base.dxil')),fs.readFileSync(dest+id+'.base.dxil'),id)
}
fs.writeFileSync('stats.csv',rs.join('\n'))

require('./vertex.cjs')
require('./triangles.cjs')
console.log('Build directory',work)
