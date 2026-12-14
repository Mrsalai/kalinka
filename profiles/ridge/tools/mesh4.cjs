const fs = require('node:fs')
const assert = require('node:assert/strict')
const {execFileSync} = require('node:child_process')
const {root,work,dxc,assembler,validator} = require('./context.cjs')

// Only these two 128-thread kernels won across all three workloads.
const ids = ['792314eae4f7da77', 'b7a81f5b96f4ca93']
const source = root+'geometry2/', dest = root+'geometry4/'
const dump = f => execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6})
const before = '  %19 = add i32 %18, %11'
const after = '  %19 = add i32 %1, 0'

// UBFE(4,6,id) recovers bits 6..9. Bits 10..31 are zero for every
// flattened thread ID in this group. Keep the SSA numbering unchanged.
for (let t=0; t<128; ++t) assert.equal((((t>>>6)&15)<<6) + (t&63), t)
const manifest = fs.readFileSync(source+'manifest.csv','utf8').trim().split(/\r?\n/)
const rows = manifest.filter((line,i) => !i || ids.includes(line.split(',')[0]))
assert.equal(rows.length,3)
assert.deepEqual(rows,fs.readFileSync(dest+'manifest.csv','utf8').trim().split(/\r?\n/))
for (const id of ids) {
    const original = dump(source+id+'.dxil')
    const lines = original.split(/\r?\n/)
    for (const op of [
        '; NumThreads=(128,1,1)',
        '  %1 = call i32 @dx.op.flattenedThreadIdInGroup.i32(i32 96)  ; FlattenedThreadIdInGroup()',
        '  %11 = and i32 %1, 63',
        '  %12 = call i32 @dx.op.tertiary.i32(i32 52, i32 4, i32 6, i32 %1)  ; Ubfe(a,b,c)',
        '  %18 = shl i32 %12, 6', before
    ]) assert.equal(lines.filter(l=>l===op).length,1,op)
    const tmp = work+id
    fs.writeFileSync(tmp+'.ll',original.replace(before,after))
    execFileSync(assembler,[tmp+'.ll',tmp+'.dxil'])
    execFileSync(validator,[tmp+'.dxil',tmp+'.check'])
    const bytes=fs.readFileSync(tmp+'.dxil')
    assert.deepEqual(bytes,fs.readFileSync(tmp+'.check'))
    assert.deepEqual(bytes,fs.readFileSync(dest+id+'.dxil'))
    assert.deepEqual(fs.readFileSync(source+id+'.base.dxil'),fs.readFileSync(dest+id+'.base.dxil'))
    const normalize = s=>s.replace(/^; shader hash: .*$/m,'')
    assert.equal(normalize(dump(tmp+'.dxil')).replace(after,before),normalize(original))
}
console.log('Mesh group index verified for both programs and all 128 thread IDs')
