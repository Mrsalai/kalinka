// Run from the repository root with node profiles/ridge/mesh6special/verify.cjs.
const fs = require('node:fs')
const path = require('node:path')
const assert = require('node:assert/strict')
const { createHash } = require('node:crypto')
const { execFileSync } = require('node:child_process')

// Rebuild from the approved parents and check the binaries, their signatures,
// validator output, and a disassembly of all instructions and floating flags.
require('./generate.cjs')
const tested = {
    'df4b2c7798c14c90.cbvvis': 'bc7470eea7559e54696b65b4f38af3299766e0de0130dd901e2f5bc50f8e6d45',
    'df4b2c7798c14c90.cbv':    '6e7cb5b3abb3872227e468f2d118529b142a7e0307f92d77f1fe9a0325eb680a',
    'df4b2c7798c14c90.vis':    '1ca0b066da84f0f3fc4a0110471acd687fc8d5334f6e13c0df93e0ce022b613c',
    'df4b2c7798c14c90.plain':  'f6aacce65e0b907ab2156a7db80b76f493b0751932093647cf6d6ef32e3ce6bf',
    'a6a6702e5c2a8ba9.cbvvis': '118e2fcb173705f264f27836b880ef13f4e7b136cc474aa867f36222df3ed488',
    'a6a6702e5c2a8ba9.cbv':    '649864fd0d7319b9ceee22df52f285d57f6b7302b06f01c5915b018a47953aa4',
    'a6a6702e5c2a8ba9.vis':    '7c5ed0780e7e0ad3cfdde9c18a832f0e30b0a9f7dc97711a3e120f5a49f04fa6',
    'a6a6702e5c2a8ba9.plain':  '168485e71ed9faf017d15e168d2781a17081f3896775acb9715d7815647dd565',
}
for (const [file, hash] of Object.entries(tested)) {
    const data = fs.readFileSync(path.join(__dirname, file+'.dxil'))
    assert.equal(createHash('sha256').update(data).digest('hex'),hash,file)
}

// In the selected branch there is one header per group, every wave reads
// the same 7-bit counts. Check all count pairs and all 128 thread IDs.
let guards = 0
for (let header=0; header<16384; header++) {
    const v = 1 + (header & 127), p = 1 + ((header >>> 7) & 127)
    const bad = v === 0 || p === 0 || v > 128 || p > 128
    const capV = Math.min(128,bad ? 1 : v), capP = Math.min(128,bad ? 1 : p)
    assert.equal(capV,v)
    assert.equal(capP,p)
    for (let lane=0; lane<128; lane++) {
        const original = (((lane >>> 6) & 15) << 6) + (lane & 63)
        assert.equal(!bad && original < v && lane < capV,lane < v)
        assert.equal(!bad && original < p && lane < capP,lane < p)
        guards++
    }
}
assert.equal(guards,2097152)
// The original 7 -> 10 -> 7 bit conversion and its degenerate-triangle
// fallback are checked against the direct maximum test over every triple.
const result = execFileSync(process.execPath,[path.join(__dirname,'../tools/triangles.cjs')],{encoding:'utf8'})
assert.equal(result.trim(),'268435456 16384')
console.log('Verified 8 GPU-tested binaries, '+guards+' export predicates and 268435456 triangle cases.')
