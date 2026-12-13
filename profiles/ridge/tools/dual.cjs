const fs=require('fs')
const {root,dxc,assembler,validator,work}=require('./context.cjs')
process.chdir(work)
const read=f=>fs.readFileSync(f,'utf8').replace(/\r/g,'')
const rows=f=>read(f).trim().split('\n').slice(1)
let profiles=Object.fromEntries(rows(root+'dispatch/manifest.csv').map(l=>{
let [id,stage,zero,start,layout]=l.split(',')
let size=layout.split(';').reduce((n,k)=>n+({b:2,z:2,s:3,n:2}[k.at(-1)]||1),0)
return [id,{stage,zero,start,layout,size}]
}))
let groups=Object.fromEntries([...read(root+'dispatch/entries.rs').matchAll(/entry!\("(\w+)","([^"]+)"/g)].map(m=>[m[2],m[1]]))
let cp=require('child_process'),assert=require('assert/strict')
const dump=f=>cp.execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:5e7}).replace(/\r/g,'')
const list=Object.keys(groups).filter(id=>groups[id]==='dual')
assert.equal(list.length,60)
for(let id of list){
 const [ps,start]=id.split('.dual'),fst=Number(start),len=profiles[ps].size
 assert(fst>0 && fst%4===0 && fst+len<=64)
 assert.equal(profiles[id].layout,profiles[ps].layout)
 assert.equal(+profiles[id].start,fst)
 let src=root+groups[ps]+'/'+ps, dest=root+'dual/'+id
 let orig=dump(src+'.dxil')
 const fix=(input,offset,sign)=>{
 let delta=offset*sign,x=input
 let size=+x.match(/%Tiny = type \{ \[(\d+) x i32\] \}/)[1]
 assert.equal(size,Math.ceil(len/4)*4+(sign===1?0:offset))
 let count=0
 function replace(pattern,a,b){
  assert.equal(x.split(pattern).length,2,pattern)
  x=x.replace(pattern,pattern.replace(a,b))
 }
 replace('%Tiny = type { ['+size+' x i32] }','['+size,'['+(size+delta))
 replace('%dx.types.Handle %tinyh, %dx.types.ResourceProperties { i32 13, i32 '+(4*size)+' }','i32 '+(4*size)+' }','i32 '+(4*size+4*delta)+' }')
 let md='%Tiny* undef, !"", i32 1, i32 1, i32 1, i32 '+(4*size)+', null'
 replace(md,'i32 '+(4*size)+', null','i32 '+(4*size+4*delta)+', null')
 const uses=x.match(/%tiny\b/g).length-1
 x=x.replace(/(@dx\.op\.cbufferLoadLegacy\.i32\(i32 59, %dx\.types\.Handle %tiny, i32 )(\d+)\)/g,(_,head,row)=>{
 count++
 assert(+row<size/4&&+row+delta/4>=0&&+row+delta/4<(size+delta)/4)
 return head+(+row+delta/4)+')'
 })
 assert(count>0&&uses===count)
 return x
 }
 let updated=fix(orig,fst,1)
 assert.equal(fix(updated,fst,-1),orig)
 fs.writeFileSync(id+'.ll',updated)
 cp.execFileSync(assembler,[id+'.ll',id+'.dxil'])
 cp.execFileSync(validator,[id+'.dxil',id+'.check'])
 let final=dump(id+'.dxil')
 let norm=s=>s.split('define void @main()')[1].split('!llvm.ident')[0].replace(/[ \t]+/g,' ')
 assert.equal(norm(fix(final,fst,-1)),norm(orig))
 assert.equal(norm(fix(final,fst,-1)).includes('%tiny,'),true)
 assert.deepEqual(fs.readFileSync(id+'.dxil'),fs.readFileSync(dest+'.dxil'),id)
 assert.deepEqual(fs.readFileSync(src+'.base.dxil'),fs.readFileSync(dest+'.base.dxil'),id)
}
console.log('Verified',list.length,'dual PS variants')
