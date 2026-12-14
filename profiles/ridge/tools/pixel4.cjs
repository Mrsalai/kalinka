// Reproduce the compact variants from their pre-optimization containers.
// Only these hashes have the audited smoothstep pattern.
const {execFileSync:run} = require('node:child_process')
const fs = require('node:fs')
const assert = require('node:assert/strict')
const {root,dxc,assembler,validator,work} = require('./context.cjs')
const dump = f => run(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:8e6}).replace(/\r/g,'')
const body = s => s.split('define void @main() {')[1].split('\n}')[0]
const normalize = s => body(s).replace(/; <label>:(\d+).*/g, '$1:').replace(/  ;.*/g,'')
const metadata = s => s.replace(body(s),'').replace(/shader hash: \w+/,'')
function optimize(input,count) {
    const lines = body(input).split('\n')
    const defs = new Map(), users = new Map(), dead = new Set(), edits = new Map()
    for (const line of lines) {
        const [lhs, rhs] = line.trim().split('  ;')[0].split(' = ')
        if (rhs) defs.set(lhs,rhs)
        for (const [v] of (rhs || lhs).matchAll(/%\d+\b/g)) {
            if (!users.has(v)) users.set(v,[])
            users.get(v).push(lhs)
        }
    }
    for (const [dst, op] of defs) {
        const sat = op.match(/^call float @dx\.op\.unary\.f32\(i32 7, float (%\d+)\)$/)
        if (!sat) continue
        const sel = defs.get(sat[1]).match(/^select i1 (%\d+), float 0\.000000e\+00, float (%\d+)$/)
        if (!sel) continue
        const both = defs.get(sel[1]).match(/^or i1 (%\d+), (%\d+)$/)
        const mul = defs.get(sel[2]).match(/^fmul float (%\d+), (%\d+)$/)
        if (!both || !mul) continue
        const cmp = both.slice(1).map(v => defs.get(v).match(/^fcmp oeq float (%\d+), 0\.000000e\+00$/)?.[1])
        if (cmp.sort().join() !== mul.slice(1).sort().join()) continue
        // At zero the strict product is signed zero or NaN. Saturate maps
        // NaN to zero. A zero sign is unobservable in BOTH consumers below.
        const allowed = new Set([
            'fmul fast float '+dst+', '+dst,
            'call float @dx.op.tertiary.f32(i32 46, float '+dst+', float -2.000000e+00, float 3.000000e+00)',
            'call float @dx.op.tertiary.f32(i32 46, float -2.000000e+00, float '+dst+', float 3.000000e+00)'
        ])
        if (!users.get(dst)?.every(k => allowed.has(defs.get(k)))) continue
        assert.deepEqual(users.get(sat[1]),[dst])
        assert.deepEqual(users.get(sel[1]),[sat[1]])
        for (const v of both.slice(1)) assert.deepEqual(users.get(v),[sel[1]])
        for (const v of [sat[1],sel[1],...both.slice(1)]) dead.add(v)
        edits.set(dst,op.replace(sat[1],sel[2]))
    }
    assert.equal(edits.size,count)
    assert.equal(dead.size,count*4)
    const rename=new Map([['%0','%0']])
    for(const line of lines){
        const id=line.match(/^(?:  %|; <label>:)(\d+)/)?.[1]
        if(id && !dead.has('%'+id)) rename.set('%'+id,'%'+rename.size)
    }
    const result = lines.flatMap(line=>{
        const label = line.match(/^; <label>:(\d+)/)
        if(label) return ['; <label>:'+rename.get('%'+label[1]).slice(1)]
        const name = line.match(/^  (%\d+) = /)?.[1]
        if(dead.has(name)) return []
        const value = edits.has(name) ? '  '+name+' = '+edits.get(name) : line
        return [value.replace(/%\d+\b/g,v=>{assert(rename.has(v),v);return rename.get(v)})]
    })
    return input.replace(body(input),()=>result.join('\n'))
}
for (const [id,count] of Object.entries({
    "1cd9bc634417a981": 3,
    "2af15279e972b948": 9,
    "2fdaf6ae28f14b0a": 8,
    "4479187af47f2660": 9,
    "4b3d2c8f7a15e7a1": 9,
    "60aa3af524b8e3d4": 3,
    "8866d7d19733564c": 9,
    "a6e15c9b7799fbf5": 8,
    "a9a0b814cd938ec0": 3,
    "19acd330dacc8f32": 9,
    "19acd330dacc8f32.shared": 9,
    "fb93cb23cbe58dc0": 9
})) {
    const dest = work+id
    const text = optimize(dump(root+'pixel4/'+id+'.dxil'), count)
    fs.writeFileSync(dest+'.ll',text)
    run(assembler,[dest+'.ll',dest+'.dxil'])
    run(validator,[dest+'.dxil',dest+'.check'])
    const assembled = dump(dest+'.dxil')
    assert.equal(normalize(assembled),normalize(text))
    assert.equal(metadata(assembled),metadata(text))
    assert.deepEqual(fs.readFileSync(dest+'.dxil'),fs.readFileSync(root+'bind/'+id+'.dxil'))
}
console.log('Verified twelve compact PS variants, 88 smoothstep rewrites')
run(process.execPath,[root+'pixel4/sanity.cjs'],{stdio:'inherit'})
if (process.argv.includes('--bench')) {
    const src = root+'pixel4/'
    const build = (file,args) => run(file,args,{cwd:work,stdio:'inherit'})
    build(dxc,['-T','vs_6_6','-E','vs',src+'bench.hlsl','-Fo','vs.bin'])
    for (const [i,file] of ['base.bin','guard.bin'].entries()) {
        build(dxc,['-T','ps_6_6','-E','ps','-DHELPER='+i,src+'bench.hlsl','-Fo',file])
    }
    build('cl',['/nologo','/EHsc','/std:c++20','/O2',src+'bench.cpp','d3d12.lib','dxgi.lib','/Fe:pixel.exe'])
    for(let i=1;i<=5;i++) {
        build(work+'pixel.exe',[])
        fs.renameSync(work+'pairs.csv',work+'pairs'+i+'.csv')
    }
    console.log('Build directory '+work)
}
