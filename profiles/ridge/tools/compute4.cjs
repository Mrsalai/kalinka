// Rebuild the four compute3 variants from their original compact programs.
// --bench writes descriptor-only probes compatible with compute.cpp.
const fs = require('node:fs')
const cp = require('node:child_process')
const assert = require('node:assert/strict')
const { root, dxc, work, assembler, validator } = require('./context.cjs')
const read = f => fs.readFileSync(f, 'utf8').replaceAll('\r', '')
const dump = f => cp.execFileSync(dxc,['-dumpbin', f], {encoding:'utf8',maxBuffer:30e6}).replaceAll('\r','')
const ids = new Map([
    ['2dc364df5d3278b8',24], ['f0c91b4d2578f5bf',23],
    ['915ed81ea580a276',44], ['1f1fbd86759b3da2',9],
])
const manifest = read(root+'compute3/manifest.csv').trim().split('\n')
const entries = read(root+'dispatch/entries.rs')
const cases = []
process.chdir(work)
console.log('Build directory',work)
if (process.argv.includes('--bench')) fs.mkdirSync('probe')
for (const [id,count] of ids) {
    const group = id === '915ed81ea580a276' ? 'compute5' : 'compute3'
    assert(entries.includes('entry!("'+group+'","'+id+'")'))
    const src = root+'compute/'+id, dst = root+'compute3/'+id
    const rows = manifest.filter(l=>l.startsWith(id+','))
    assert.equal(rows.length,1)
    if(group==='compute3')assert(read(root+'dispatch/manifest.csv').split('\n').includes(rows[0]))
    const [key,stage,zero,start,words] = rows[0].split(',')
    assert.deepEqual([key,stage,zero,start],[id,'compute','4294967295','0'])
    const layout = words.split(';').map(w=>w.replace(/:u$/,':r'))
    assert(layout.length<=64 && layout.every(w=>w==='-' || /^\d+:\d+:r$/.test(w)))
    const {txt,saved} = optimize(dump(src+'.dxil'),layout)
    assert.equal(saved,count)
    assert.equal(layout.join(';'),words)
    fs.writeFileSync(id+'.ll',txt)
    cp.execFileSync(assembler,[id+'.ll',id+'.dxil'])
    cp.execFileSync(validator,[id+'.dxil',id+'.check'])
    assert.deepEqual(fs.readFileSync(src+'.base.dxil'),fs.readFileSync(dst+'.base.dxil'))
    assert.deepEqual(fs.readFileSync(id+'.dxil'),fs.readFileSync(dst+'.dxil'))
    if (!process.argv.includes('--bench')) continue
    const idx=layout.map(w=>w==='-'?0:(+w.split(':')[0]-4)*1024+(+w.split(':')[1])+(w.endsWith('u')?10000:0))
    assert(idx.every(i=>i>=0 && i%10000<3072))
    cases.push([id,saved,layout.length,...idx].join(' '))
    for(let mode of [0,1]){
        const lines=['RWByteAddressBuffer sink:register(u0);cbuffer Tiny:register(b1,space1){uint4 tiny[16];};',
            '[numthreads(64,1,1)]void main(uint lane:SV_DispatchThreadID){uint4 a=uint4(lane,lane+1,lane+2,lane+3);']
        for(let [k,w]of layout.entries())if(w!=='-'){
            let val='tiny['+(k>>2)+']['+(k%4)+']'
            if(!mode&&w.endsWith('u'))val='min('+val+',999999u)'
            lines.push('a['+(k%4)+']=a['+(k%4)+']*1664525u^'+val+';')
        }
        lines.push('sink.Store4(lane*16,a);}')
        let file='probe/'+id+'.'+mode
        fs.writeFileSync(file+'.hlsl',lines.join('\n'))
        cp.execFileSync(dxc,['-T','cs_6_6','-Fo',file+'.dxil',file+'.hlsl'])
    }
}
if(cases.length) fs.writeFileSync('probe/cases.txt',cases.join('\n'))
console.log('Verified four compute3 variants, 100 descriptor clamps precomputed')

// Fail closed on any other use of a compact dword, including a use through
// another extraction. Leave all address/offset clamps and comparisons intact.
function optimize(txt,layout) {
    const lines=txt.split('\n'), uses=new Map(), regs=new Map(), refs=new Map()
    for (const [i,line] of lines.entries()) {
        const op=line.split(';')[0].trim()
        const [,x,body]=op.match(/^(%\w+) = (.*)$/)||[null,null,op]
        const row=body.match(/^call %dx\.types\.CBufRet\.i32 @dx\.op\.cbufferLoadLegacy\.i32\(i32 59, %dx\.types\.Handle %tiny, i32 (\d+)\)$/)
        if(row) regs.set(x,+row[1])
        else assert(!body.includes('Handle %tiny,'))
        for(const v of body.match(/%\w+/g)||[]){
            if(!uses.has(v))uses.set(v,[])
            uses.get(v).push({i,x,body})
        }
    }
    for(const [reg,row] of regs) for(const {x,body} of uses.get(reg)||[]){
        const m=body.match(/^extractvalue %dx\.types\.CBufRet\.i32 (%\d+), ([0-3])$/)
        assert(m && m[1]===reg)
        const k=row*4+(+m[2])
        if(!refs.has(k))refs.set(k,[])
        refs.get(k).push(x)
    }
    const remove=new Set(),alias=new Map()
    for(const [k,values] of refs){
        if(!values.every(v=>uses.has(v) && uses.get(v).every(u=>u.x &&
            u.body==='call i32 @dx.op.binary.i32(i32 40, i32 '+v+', i32 999999)')))continue
        assert(layout[k]?.endsWith(':r'))
        layout[k]=layout[k].slice(0,-1)+'u'
        for(const v of values)for(const u of uses.get(v)){
            remove.add(u.i)
            alias.set(u.x,v)
        }
    }
    const map=new Map([['0',0]])
    const kept=lines.filter((l,i)=>!remove.has(i))
    for(const l of kept){
        const n=l.match(/^(?:  %|; <label>:)(\d+)/)?.[1]
        if(n)map.set(n,map.size)
    }
    const out=kept.map(l=>l.split('; preds')[0].replace(/(%|<label>:)(\d+)\b/g,(_,p,x)=>{
        const src=alias.get('%'+x)?.slice(1)??x
        assert(map.has(src),x)
        return p+map.get(src)
    })).join('\n')
    return {txt:out,saved:remove.size}
}
