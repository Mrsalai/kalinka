// Single-output tail for one audited mesh variant. Keep SetMeshOutputCounts at
// its original position after all vertex work. The previous primitive path
// initialized each in-range index to zero before optionally replacing it.
// The final value is the checked triple if the original guard passes, else zero.
const fs=require('node:fs')
const cp=require('node:child_process')
const assert=require('node:assert/strict')
const {createHash}=require('node:crypto')
const {root,work,dxc,assembler,validator}=require('./context.cjs')
const id='a6a6702e5c2a8ba9'
const src=root+'bind/'+id, dst=root+'geometry5/'+id
const read=f=>fs.readFileSync(f)
const dump=f=>cp.execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:12e6}).replace(/\r/g,'')
assert.equal(createHash('sha256').update(read(src+'.dxil')).digest('hex'),
    '61b03c3e618e64561b6cf0dfdce8470e933c57e8f071e716e19f4c065dca77a4')
assert.deepEqual(read(src+'.base.dxil'),read(dst+'.base.dxil'))
const manifest=d=>read(root+d+'/manifest.csv').toString().trim().split(/\r?\n/)
assert.deepEqual(manifest('geometry5'),manifest('dispatch').filter((s,i)=>!i||s.startsWith(id+',')))
const ls=dump(src+'.dxil').split('\n')
const key=l=>Number(l.match(/^(?:  %|; <label>:)(\d+)/)?.[1])
const emit=ls.filter(l=>l.includes('call void @dx.op.emitIndices'))
assert.equal(emit.length,3)
for(const l of emit.slice(0,2))assert(l.includes('(i32 169, i32 %1, i32 0, i32 0, i32 0)'))
const m=ls.findIndex(l=>l.includes('call void @dx.op.setMeshOutputCounts'))
const p=ls.indexOf(emit[2]), v=ls.findIndex(l=>l.includes('call void @dx.op.storeVertexOutput'))
const r=ls.lastIndexOf('  ret void')
assert(ls[m].includes('(i32 168, i32 %4733, i32 %4735)'))
assert(ls[m+1].endsWith('icmp ult i32 %1, %4735'))
const gate=ls.findIndex(l=>l.startsWith('  %4747 = select i1 %4746, i1 %4728, i1 true'))
assert(gate>m && gate<p)
const top=ls.slice(m+1,gate+1).filter(l=>l.startsWith('  %'))
const checks=ls.slice(gate+1,p).filter(l=>l.startsWith('  %'))
assert.equal(checks.length,28)
const vertexgate=ls.slice(p+1,v).filter(l=>l.startsWith('  %'))
assert(vertexgate.at(-1).endsWith('icmp ult i32 %1, %4733'))
assert(vertexgate.at(-2).endsWith('select i1 %4781, i1 %4728, i1 true'))
const tail=ls.slice(v,r)
assert(tail.filter(l=>l.startsWith('  br i1')).every(l=>l.startsWith('  br i1 %4784,')))
const body=tail.filter(l=>l.startsWith('  %')||l.startsWith('  call'))
assert(body.every(l=>/storeVertexOutput|bitcast |lshr |legacyF16ToF32/.test(l)))
assert.equal(body.filter(l=>l.includes('storeVertexOutput')).length,26)
const result=[...ls.slice(0,m+1),...top,
    '  br i1 %4736, label %emit, label %done','emit:',...checks,
    ...[4776,4777,4778].map((x,i)=>'  %out'+i+' = select i1 %4747, i32 0, i32 %'+x),
    '  call void @dx.op.emitIndices(i32 169, i32 %1, i32 %out0, i32 %out1, i32 %out2)',
    '  br label %done','done:',...vertexgate,
    '  %draw = select i1 %4782, i1 false, i1 %4784',
    '  br i1 %draw, label %vertex, label %end','vertex:',...body,'  br label %end','end:',...ls.slice(r)]
const map=new Map([[0,0]])
for(const l of result){const k=key(l);if(k){assert(!map.has(k));map.set(k,map.size)}}
const text=result.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{
    assert(map.has(+x),l);return p+map.get(+x)
})).join('\n')
const file=work+id
fs.writeFileSync(file+'.ll',text)
cp.execFileSync(assembler,[file+'.ll',file+'.dxil'])
cp.execFileSync(validator,[file+'.dxil',file+'.check'])
assert.deepEqual(read(file+'.dxil'),read(file+'.check'))
assert.deepEqual(read(file+'.dxil'),read(dst+'.dxil'))
console.log('Verified geometry5 mesh tail and 26 vertex outputs')
