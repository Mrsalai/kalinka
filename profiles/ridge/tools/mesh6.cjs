// Signed 16-bit Mesh attributes. Match only the measured geometry2 binary.
// Keep both sides of every format branch and the exact widths of all loads.
const fs = require('node:fs')
const assert = require('node:assert/strict')
const { createHash } = require('node:crypto')
const { execFileSync } = require('node:child_process')
const { root, work, assembler, validator, dxc } = require('./context.cjs')

const id = '674e860f9713b8ce'
const src = root+'geometry2/'+id, dst = root+'geometry6/'+id
const read = f => fs.readFileSync(f)
const dump = f => execFileSync(dxc, ['-dumpbin', f], {encoding:'utf8', maxBuffer:24e6}).replaceAll('\r','')
assert.equal(createHash('sha256').update(read(src+'.dxil')).digest('hex'),
    '0a15b4d7ecdc601c340e648095ce1d135a7efe37f4fc1fdb1cb41a5f9b2ebf97')
assert.deepEqual(read(src+'.base.dxil'),read(dst+'.base.dxil'))
const manifest = dir => read(root+dir+'/manifest.csv').toString().trim().split(/\r?\n/)
assert.deepEqual(manifest('geometry6'),manifest('dispatch').filter((s,i)=>!i||s.startsWith(id+',')))
const lines = dump(src+'.dxil').split('\n')
for (const word of [359,392,423,457]) {
    // Ibfe(16, 0, x & 65535) and Ibfe(16, 0, x >> 16) select the two
    // signed halves. Ibfe already discards bits outside its field.
    for (const [tmp, op, offset] of [[word+1,'and',0],[word+6,'lshr',16]]) {
        const i = lines.indexOf('  %'+tmp+' = '+op+' i32 %'+word+', '+(offset ? 16 : 65535))
        assert(i>=0)
        const arg = 'i32 51, i32 16, i32 0, i32 %'+tmp+')'
        assert(lines[i+1].includes('call i32 @dx.op.tertiary.i32('+arg))
        assert.equal(lines.filter(l=>new RegExp('%'+tmp+'\\b').test(l)).length,2)
        lines[i+1] = lines[i+1].replace(arg,'i32 51, i32 16, i32 '+offset+', i32 %'+word+')')
        lines[i] = ''
    }
}
const ids = new Map([['0',0]])
for (const l of lines) {
    const n = l.match(/^(?:  %|; <label>:)(\d+)/)?.[1]
    if (n) {
        assert(!ids.has(n))
        ids.set(n,ids.size)
    }
}
const text = lines.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{
    assert(ids.has(x),l)
    return p+ids.get(x)
})).join('\n')
const tmp = work+id
fs.writeFileSync(tmp+'.ll',text)
execFileSync(assembler,[tmp+'.ll',tmp+'.dxil'])
execFileSync(validator,[tmp+'.dxil',tmp+'.check'])
assert.deepEqual(read(tmp+'.dxil'),read(tmp+'.check'))
assert.deepEqual(read(tmp+'.dxil'),read(dst+'.dxil'))
const body = s => s.split('define void @main() {')[1].split('\n}')[0].split('\n')
    .map(l=>l.split('; preds')[0].split('  ;')[0].trim()).filter(Boolean)
assert.deepEqual(body(dump(tmp+'.dxil')),body(text))
// The two fields are independent. Visit every possible value of each.
for (let low=0; low<65536; ++low) {
    const high = 65535-low, x = (high<<16)|low
    const signed = n => n<32768?n:n-65536
    assert.equal(signed(x&65535),(x<<16)>>16)
    assert.equal(signed(x>>>16),x>>16)
}
console.log('Mesh 674e verified, 8 redundant operations removed, 131072 signed fields checked')
