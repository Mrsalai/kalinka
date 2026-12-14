// Keep wave-derived counts and both guards. Skipped primitives must emit zero indices.
const fs=require('node:fs'), cp=require('node:child_process'), assert=require('node:assert/strict')
const {assembler,validator}=require('./context.cjs')
module.exports=function guarded(ls,id) {
 const key=l=>Number(l.match(/^(?:  %|; <label>:)(\d+)/)?.[1]),pos=n=>ls.findIndex(x=>key(x)==n),at=n=>ls[pos(n)]
 let m=ls.findIndex(l=>l.includes('call void @dx.op.setMeshOutputCounts')),p=ls.findLastIndex(l=>l.includes('call void @dx.op.emitIndices')),v=ls.findIndex(l=>l.includes('call void @dx.op.storeVertexOutput')),r=ls.lastIndexOf('  ret void')
 let [,nv,np]=ls[m].match(/i32 168, i32 %(\d+), i32 %(\d+)\)/)
 let z=ls.slice(0,m).findLastIndex(l=>l.includes(' = phi i32 '));assert(m-z==13||m-z==15||m-z==21)
 let pi=key(ls[z]),rawv=+ls[z+1].match(/icmp eq i32 %(\d+), 0/)[1],rawp=+ls[z+2].match(/icmp eq i32 %(\d+), 0/)[1]
 let h=ls.slice(z+1,m+1),early=pos(rawp)
 let anchor=early
 if(m-z==13||m-z==21){assert(at(rawp).endsWith(', 1'));anchor=pos(+at(rawp).match(/add i32 %(\d+), 1/)[1]);h.unshift(at(rawp));ls[early]=''}
 if(ls.slice(anchor+1,m).some(l=>/\bret |atomic|barrier\(|bufferStore|textureStore|^  store /.test(l))){assert(m-z==15);anchor=z}
 assert(pos(rawv)<=anchor || h[0].includes('add i32 '))
 if(pos(rawv)>anchor)anchor=pos(rawv)
 assert(ls[m+1].endsWith('icmp ult i32 %1, %'+np))
 let gate=ls.slice(m+2,p).findIndex(l=>l.includes(' = select i1')&&l.endsWith(', i1 true'))+m+2
 assert(gate>m+1&&ls[gate+1].startsWith('  br i1 %'+key(ls[gate])+','))
 let top=ls.slice(m+1,gate+1).filter(l=>l.startsWith('  %'))
 let checks=ls.slice(gate+1,p).filter(l=>l.startsWith('  %'))
 assert.equal(checks.length,28)
 let ret=ls[p].match(/i32 169, i32 %1, i32 (%\d+), i32 (%\d+), i32 (%\d+)\)/).slice(1)
 let vertexgate=ls.slice(p+1,v).filter(l=>l.startsWith('  %'))
 assert(vertexgate.at(-1).endsWith('icmp ult i32 %1, %'+nv))
 assert(vertexgate.at(-2).endsWith(', i1 true'))
 let gate2=key(vertexgate.at(-1)),skip=key(vertexgate.at(-2))
 let tail=ls.slice(v,r)
 assert(tail.filter(l=>l.startsWith('  br i1')).every(l=>l.startsWith('  br i1 %'+gate2+',')))
 let body=tail.filter(l=>l.startsWith('  %')||l.startsWith('  call'))
 assert(body.every(l=>/storeVertexOutput|bitcast |lshr |legacyF16ToF32/.test(l)))
 let out=[...ls.slice(0,anchor+1),...h,...ls.slice(anchor+1,z+1),...top,
 '  br i1 %'+key(ls[m+1])+', label %emit, label %done','emit:',...checks,
 ...ret.map((x,i)=>'  %out'+i+' = select i1 %'+key(ls[gate])+', i32 0, i32 '+x),
 '  call void @dx.op.emitIndices(i32 169, i32 %1, i32 %out0, i32 %out1, i32 %out2)',
 '  br label %done','done:',...vertexgate,
 '  %draw = select i1 %'+skip+', i1 false, i1 %'+gate2,
 '  br i1 %draw, label %vertex, label %end','vertex:',...body,'  br label %end','end:',...ls.slice(r)]
 let map=new Map([[0,0]])
 for(let l of out){let k=key(l);if(k){assert(!map.has(k));map.set(k,map.size)}}
 let text=out.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{assert(map.has(+x),l);return p+map.get(+x)})).join('\n')
 let f='front/'+id;fs.writeFileSync(f+'.ll',text);cp.execFileSync(assembler,[f+'.ll',f+'.dxil']);cp.execFileSync(validator,[f+'.dxil',f+'.check']);assert(fs.readFileSync(f+'.check').equals(fs.readFileSync(f+'.dxil')))
}
