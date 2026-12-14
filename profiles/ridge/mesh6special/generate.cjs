// An offline, byte-gated specialization. It is unsafe to install the result as
// a general replacement. At bind time b0[17] must be 0 and b0[13] >> 29 == 0.
const fs = require('node:fs')
const path = require('node:path')
const assert = require('node:assert/strict')
const { createHash } = require('node:crypto')
const { execFileSync } = require('node:child_process')
const { root, work, assembler, validator, dxc } = require('../tools/context.cjs')

const hashes = {
    df4b2c7798c14c90: {
        cbvvis: '0f756f14c40013ebc715606fac1d0c0c7b89d41856092d7974db81e985485898',
        cbv: '5107df738d9267535a6982849fa7b218a1423ad498f87f69c1fba8c06a960343',
        vis: '1c0f6a831bbb5059c0d8bb902535043be43ef25a59ee574cbc31a7401684fb16',
        plain: '9fc8f06cc5c9fefb7a1bcc680384532a71394993559e44fadcb6061977566a79',
    },
    a6a6702e5c2a8ba9: {
        cbvvis: '8f3d4a0e01a76c93f3e3e0b1938e81cefa48ed1254b45742f28ee5a48fa4b0e5',
        cbv: '21813db438743fef4dd5cdc18954dce19b0b00299f5bf51c9eec5c30a34fe13f',
        vis: '29208f09f681ce4dcec726ee04a984690ddb9c8153e96896ddf3ec785229521c',
        plain: 'd296647e812bc1cb4a845765cbc378cf3050ab4bc082a6326423580631934bef',
    },
}
const sha = data => createHash('sha256').update(data).digest('hex')
const dump = f => execFileSync(dxc, ['-dumpbin', f], {encoding:'utf8', maxBuffer:24e6}).replace(/\r/g, '')
const body = s => s.split('define void @main() {')[1].split('\n}')[0].split('\n')
    .map(l => l.split('; preds')[0].split('  ;')[0].trim()).filter(Boolean)
const input = (hash, kind) => {
    const source = kind.startsWith('cbv') ? 'cbv6' : kind === 'vis' ? 'geometry6c'
        : hash.startsWith('df') ? 'extended' : 'geometry5'
    return path.join(root, source, hash + (kind === 'cbvvis' ? '.vis' : '') + '.dxil')
}

// Unlike arbitrary untrusted DXIL, these eight inputs have no stores or
// side effects except for the known output intrinsics. Drop unused SSA only.
function renumber(lines) {
    for (;;) {
        const used = new Set(lines.flatMap(l =>
            l.replace(/^  %[\w.]+ = /,'').match(/%[\w.]+/g) || []))
        const keep = lines.filter(l => !/^  %[\w.]+ = /.test(l) || used.has(l.split(' = ')[0].trim()))
        if (lines.length === keep.length) break
        lines = keep
    }
    const ids = new Map([['0',0]])
    for (const l of lines) {
        const m = l.match(/^(?:  %|; <label>:)(\d+)/)
        if (!m) continue
        assert(!ids.has(m[1]), l)
        ids.set(m[1], ids.size)
    }
    return lines.map(l => l.replace(/(%|<label>:)(\d+)\b/g, (_,prefix,n) => {
        assert(ids.has(n),l)
        return prefix + ids.get(n)
    })).join('\n')
}

function close(src, hash, vis) {
    const ls = src.split('\n'), d = hash.startsWith('df') ? 0 : 1
    const pos = n => ls.findIndex(x => x.startsWith('  %'+n+' = '))
    const def = n => { assert(pos(n) >= 0); return ls[pos(n)] }
    const V = 235+d, P = 236+d
    assert(src.includes('NumThreads=(128,1,1)'))
    assert(!/atomic|barrier\(|bufferStore|textureStore|^  store |addrspace\(3\)/im.test(src))
    assert(def(1).includes('@dx.op.flattenedThreadIdInGroup'))
    assert(def(16+d).includes('lshr i32 %'+(15+d)+', 29'))
    assert(def(85+d).includes('icmp eq i32 %'+(16+d)+', 0'))
    assert(def(229+d).includes('and i32 127, %'+(219+d)))
    assert(def(230+d).includes('i32 52, i32 7, i32 7, i32 %'+(219+d)))
    assert(def(V).includes('add i32 1, %'+(229+d)))
    assert(def(P).includes('add i32 1, %'+(230+d)))
    assert(def(260+d).includes('[ %'+V+', %'+(254+d)+' ]'))
    assert(def(257+d).includes('[ %'+P+', %'+(254+d)+' ]'))
    assert(def(262+d).includes('waveReadLaneFirst.i32(i32 118, i32 %'+(260+d)+')'))
    assert(def(263+d).includes('waveReadLaneFirst.i32(i32 118, i32 %'+(257+d)+')'))
    assert.equal(src.includes('@dx.op.waveAllOp'), vis)
    assert.equal((src.match(/call void @dx.op.setMeshOutputCounts/g)||[]).length,1)

    // Mode zero uses the per-group address directly, no multi-header
    // expansion. Keep the original division by the title's meshlet count
    // and all range guards on memory accesses.
    const header = [
        ...ls.slice(0,pos(85+d)), def(86+d), def(87+d), def(88+d),
        ...ls.slice(pos(152+d),pos(179+d)), def(181+d),
        ...ls.slice(pos(208+d),pos(240+d)+1),
    ]
    const alias = {}
    for (const [a,b] of [[148,12],[149,12],[257,236],[260,235],[262,235],[263,236],[259,229]]) {
        alias[a+d] = '%'+(b+d)
    }
    alias[18+d] = alias[258+d] = alias[261+d] = '%1'
    alias[256+d] = alias[151+d] = '0'

    const end = ls.lastIndexOf('  ret void')
    const set = ls.findIndex(l => l.includes('call void @dx.op.setMeshOutputCounts'))
    const stores = ls.findIndex(l => l.includes('call void @dx.op.storeVertexOutput'))
    const m = ls[set].match(/i32 168, i32 %(\d+), i32 %(\d+)/)
    assert.equal(+m[2], +m[1]+2)
    const cmp = +m[1]-35
    const split = cmp-23
    assert(def(cmp).includes('icmp ult i32 %'+(18+d)+', %'+(257+d)))
    const first = pos(267+d)
    const last = ls.indexOf('  br label %'+split, first)
    assert(first > 0 && first < last && last < set && set < stores && stores < end)
    // Each original merge chose between this thread's computed attributes
    // and dummy values for lanes outside [0,V). Only the former export.
    for (let k=split+1; k<cmp; k++) {
        const incoming = def(k).match(/, \[ (%\d+),/)
        assert(incoming && def(k).includes(' = phi '), def(k))
        alias[k] = incoming[1]
    }
    const outputs = ls.slice(stores,end).filter(l => /^  (%|call )/.test(l))
    assert.equal(outputs[0],outputs[1])
    assert(outputs[0].includes('storeVertexOutput.f32(i32 171, i32 0,'))
    outputs.shift()
    assert(outputs.every(l => /storeVertexOutput|bitcast |lshr |legacyF16ToF32/.test(l)))
    assert.equal(outputs.filter(l => l.includes('storeVertexOutput')).length,25)

    // One header per group, so each local 7-bit index is already the
    // export index. Invalid triples still become (0,0,0).
    const raw = Array.from({length:12},(_,k) => def(cmp+3+k))
    assert(raw[6].includes('rawBufferLoad'))
    assert(raw[9].includes('and i32 127,'))
    assert(raw[10].includes('i32 7, i32 7,'))
    assert(raw[11].includes('i32 7, i32 14,'))
    const result = [
        ...header,
        '  call void @dx.op.setMeshOutputCounts(i32 168, i32 %'+V+', i32 %'+P+')',
        '  %eligible.v = icmp ult i32 %1, %'+V,
        '  br i1 %eligible.v, label %'+(266+d)+', label %skip',
        '; <label>:'+(266+d),
        ...ls.slice(first,last), ...outputs,
        '  br label %skip',
        'skip:',
        '  %eligible = icmp ult i32 %1, %'+P,
        '  br i1 %eligible, label %triangle, label %tri.done',
        'triangle:',
        ...raw,
        '  %max1 = call i32 @dx.op.binary.i32(i32 39, i32 %'+(cmp+12)+', i32 %'+(cmp+13)+')',
        '  %max2 = call i32 @dx.op.binary.i32(i32 39, i32 %max1, i32 %'+(cmp+14)+')',
        '  %valid = icmp ult i32 %max2, %'+V,
        ...[0,1,2].map(i=>'  %index.'+i+' = select i1 %valid, i32 %'+(cmp+12+i)+', i32 0'),
        '  call void @dx.op.emitIndices(i32 169, i32 %1, i32 %index.0, i32 %index.1, i32 %index.2)',
        '  br label %tri.done',
        'tri.done:',
        ...ls.slice(end),
    ].filter(l => !l.startsWith('declare i32 @dx.op.waveReadLaneFirst') &&
        !l.startsWith('  %'+(18+d)+' = '))
        .map(l => l.split('; preds')[0].replace(/%(\d+)\b/g,(a,k)=>alias[k]??a))
    let text = renumber(result)
    if (!vis) {
        assert(!text.includes('@dx.op.wave'))
        // The visibility predicate is the only remaining consumer of WaveOps.
        assert(text.includes('i64 3221749776,'))
        text = text.replace('i64 3221749776,','i64 3221225488,')
    }
    return text
}

const write = process.argv.includes('--write'), outputs = []
for (const [id,variants] of Object.entries(hashes)) {
    for (const [kind,expected] of Object.entries(variants)) {
        const parent = input(id, kind), file = id+'.'+kind+'.dxil', tmp = path.join(work,file)
        assert.equal(sha(fs.readFileSync(parent)), expected, parent)
        const src = dump(parent), text = close(src,id,kind.endsWith('vis'))
        fs.writeFileSync(tmp+'.ll',text)
        execFileSync(assembler,[tmp+'.ll',tmp])
        execFileSync(validator,[tmp,tmp+'.check'])
        const bin = fs.readFileSync(tmp), verified = dump(tmp)
        assert.deepEqual(bin,fs.readFileSync(tmp+'.check'))
        assert.deepEqual(body(verified),body(text))
        for (const [start,stop] of [['; Output signature:', '; shader hash:'], ['; Resource Bindings:', '; ViewId state:']]) {
            assert(src.includes(start) && verified.includes(start))
            assert.equal(verified.split(start)[1].split(stop)[0],src.split(start)[1].split(stop)[0])
        }
        outputs.push({file,bin,expected})
        console.log(file,sha(bin))
    }
}
for (const {file,bin} of outputs) {
    const dest = path.join(__dirname,file)
    if (write) fs.writeFileSync(dest,bin)
    else assert.deepEqual(bin,fs.readFileSync(dest))
}
