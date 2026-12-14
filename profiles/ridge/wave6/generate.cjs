const fs = require('node:fs')
const cp = require('node:child_process')
const assert = require('node:assert/strict')
const { createHash } = require('node:crypto')
const { dxc, work, assembler, validator } = require('../tools/context.cjs')
const sha = bytes => createHash('sha256').update(bytes).digest('hex')
const profiles = [
  ['be6ce5d849d51127','d0a069b8ff38dd53bf8c53258b299da5f06f3c8c1449d5e658d5b55a8dcfa58c',167,64],
  ['922e1d0ee1e19a85','f589e1ff6131e2f57340daf508449c628f0be03e4d7b7cd1f4d1569e443e339c',143,60]
]
process.chdir(work)
console.log('Build directory',work)

for (const [id,digest,before,after] of profiles) {
  const file = __dirname + '/' + id + '.base.dxil'
  assert.equal(sha(fs.readFileSync(file)),digest)
  const input = cp.execFileSync(dxc,['-dumpbin',file],{encoding:'utf8',maxBuffer:24e6}).replaceAll('\r','')
  assert(input.includes('WaveSize=32') && input.includes('NumThreads=(128,1,1)'))
  const output = transform(input)
  verify(input.split('\n'), output.split('\n'))
  const count = text => text.match(/call void @dx.op.barrier/g).length
  assert.deepEqual([count(input),count(output)],[before,after])
  fs.writeFileSync(id+'.ll',output)
  cp.execFileSync(assembler,[id+'.ll',id+'.dxil'])
  cp.execFileSync(validator,[id+'.dxil',id+'.checked'])
  const bytes = fs.readFileSync(id+'.dxil')
  assert(bytes.equals(fs.readFileSync(id+'.checked')))
  assert(bytes.equals(fs.readFileSync(__dirname+'/'+id+'.opt.dxil')))
  console.log(id,before,'->',after,'barriers, exact rebuild',sha(bytes))
}

// This pass only handles the two pinned native Wave32 modules. SSA numbers,
// scratch ownership and the counter layout are intentionally not generalized.
function transform(input) {
  // Coalesce two contiguous, independent half-wave exchanges. No instructions
  // cross a predicate. Reject any dependency on results of the first exchange.
  let l=input.split('\n'),B=i=>l[i]?.includes('call void @dx.op.barrier(i32 80, i32 9)'),S=i=>l[i]?.match(/^  store i32 %(\w+), i32 addrspace\(3\)\* %32,/),L=i=>l[i]?.match(/^  %(\w+) = load i32, i32 addrspace\(3\)\* %(34|35),/)

  for(let i=0;i<l.length;i++){
    if(!S(i)||!B(i+1)||!L(i+2)||!L(i+3)||!B(i+4)||!S(i+5)||!B(i+6)||!L(i+7)||!L(i+8)||!B(i+9)||[L(i+2)[1],L(i+3)[1]].includes(S(i+5)[1]))continue
    l[i]+='\n'+l[i+5].replace('* %32,','* %hi32,')
    for(let j of [7,8])l[i+j]=l[i+j].replace('* %3','* %hi3')
    for(let j of [4,5,6])l[i+j]=''
    i+=9
  }
  let pos=l.findIndex(s=>s.startsWith('  %35 = getelementptr'))
  assert(pos>0)
  for(let [n,v] of [[32,31],[34,29],[35,33]])l[pos]+='\n  %hiIdx'+n+' = add i32 %'+v+', 9\n  %hi'+n+' = getelementptr [9 x i32], [9 x i32] addrspace(3)* @lds, i32 0, i32 %hiIdx'+n
  let variant=l.join('\n').replaceAll('[9 x i32]','[13 x i32]')
  let lines=variant.split('\n'),bs=[],labels={},heads=new Map()
  for(let [n,s] of lines.entries()){
    if(s.includes('call void @dx.op.barrier'))bs.push(n)
    let f=s.match(/^; <label>:(\d+)/);if(f)labels[f[1]]=n
  }
  // After the counter sync, each exchange is stores -> sync -> reads -> sync.
  let spans=[]
  for(let k=1;k<bs.length;k+=2){
    let b=bs[k],e=bs[k+1],start=b-1
    while(lines[start-1].startsWith('  store '))start--
    let slots=lines.slice(start,b).map(s=>s.match(/addrspace\(3\)\* %(\w+),/)[1])
    assert(['32','32,hi32','52'].includes(slots.join(',')))
    let v={start,b,e,slots,kind:slots[0],succ:new Set(),adj:new Set()}
    spans.push(v);heads.set(start,v)
  }
  // Follow all CFG successors until the first subsequent scratch write.
  for(let a of spans){
    let seen=new Set(),pending=[a.e+1]
    while(pending.length){
      let n=pending.pop()
      if(seen.has(n))continue
      seen.add(n)
      if(heads.has(n)){
        let z=heads.get(n)
        a.succ.add(z)
        if(a.kind==z.kind){a.adj.add(z);z.adj.add(a)}
        continue
      }
      let s=lines[n]
      if(s.startsWith('  br ')){
        let targets=[...s.matchAll(/label %(\d+)/g)].map(m=>labels[m[1]])
        assert(targets.length&&targets.every(Number.isInteger))
        pending.push(...targets)
      }else if(!s.startsWith('  ret ')){
        assert(s.includes("getelementptr")||!/addrspace\(3\)|barrier|switch|unreachable/.test(s),s)
        pending.push(n+1)
      }
    }
  }
  // Assign distinct scratch banks to adjacent exchanges of the same kind.
  let offsets={},length=13
  for(let a of [...spans].sort((a,b)=>b.adj.size-a.adj.size)){
    let taken=new Set([...a.adj].map(v=>v.color)),color=0
    while(taken.has(color))color++
    a.color=color
    if(color){
      let key=a.kind+'color'+color
      if(!offsets[key]){offsets[key]=length-(a.kind==='52'?5:0);length+=a.kind==='52'?4:8}
    }
  }
  assert.equal(length,25)
  let names={}
  for(let [n,s] of lines.entries()){
    let m=s.match(/^  %(\w+) = getelementptr .*@lds, i32 0, i32 (\S+)/)
    if(m)names[m[1]]={n,x:m[2]}
  }
  let defs={}
  for(let a of spans){
    if(a.color){
      let key=a.kind+'color'+a.color
      for(let n=a.start;n<a.e;n++)lines[n]=lines[n].replace(/addrspace\(3\)\* %(\w+),/,(_,ptr)=>{
        let {x,n:q}=names[ptr],name='slot'+ptr+'bank'+a.color
        if(!defs[name]){
          let base=offsets[key]-(ptr.startsWith('hi')?5:0),idx=String(+x+base)
          if(x.startsWith('%')){
            idx='%'+name+'idx'
            lines[q]+='\n  '+idx+' = add i32 '+x+', '+base
          }
          lines[q]+='\n  %'+name+' = getelementptr [13 x i32], [13 x i32] addrspace(3)* @lds, i32 0, i32 '+idx
          defs[name]=true
        }
        return 'addrspace(3)* %'+name+','
      })
    }
    // Keep the read-completion barrier on any self edge.
    if(!a.succ.has(a)){
      assert([...a.succ].every(z=>z.kind!=a.kind||z.color!=a.color))
      lines[a.e]=''
    }
  }
  return lines.join('\n').replaceAll('[13 x i32]','['+length+' x i32]')
}

// Re-evaluate the generated addresses, independently of the interference graph.
function verify(input,out) {
  function normalize(a){
    return a.filter(s=>s.trim()&&!/addrspace\(3\)|@dx.op.barrier|^  %(?:slot|hiIdx)/.test(s))
  }
  assert.deepEqual(normalize(out),normalize(input))
  function events(a,lane){
    let ptr={},idx={29:2*(lane>>6),31:lane>>5,33:2*(lane>>6)+1,50:5+(lane>>5),54:5+((lane>>5)^1)},evt=[]
    function evalx(v){let r=v.startsWith('%')?idx[v.slice(1)]:Number(v);assert(Number.isInteger(r),v);return r}
    for(let [i,s] of a.entries()){
      let add=s.match(/^  %((?:hiIdx|slot)\w+) = add i32 (%\w+), (\d+)/)
      if(add)idx[add[1]]=evalx(add[2])+evalx(add[3])
      let g=s.match(/^  %(\w+) = getelementptr \[(\d+) x i32\].*@lds, i32 0, i32 (\S+)/)
      if(g){
        let v=evalx(g[3]);assert(v>=0&&v<+g[2],s+" "+v);ptr[g[1]]=v
      }
      let op=s.match(/^(?:  store i32 %(\w+),|  %(\w+) = load i32,) i32 addrspace\(3\)\* %(\w+),/)
      if(op){assert(Object.hasOwn(ptr,op[3]));evt.push({kind:op[1]?'W':'R',id:op[1]||op[2],i,p:ptr[op[3]]})}
    }
    return evt
  }
  let lanes=Array.from({length:4},(_,k)=>events(out,k*32))
  for(let l=0;l<128;l++){
    let source=events(input,l),target=events(out,l)
    for(let type of ['W','R']){
      let get=a=>a.filter(x=>x.kind===type)
      let x=get(source),y=get(target)
      assert.deepEqual(x.map(v=>v.id),y.map(v=>v.id))
      if(l%32)assert.deepEqual(y,get(lanes[l>>5]))
    }
    let src=source.filter(x=>x.kind==='R'),dst=target.filter(x=>x.kind==='R')
    let current
    for(let j=0;j<source.length;j++){
      let op=source[j]
      if(op.kind==='W')current=target.filter(x=>x.kind==='W')[source.slice(0,j).filter(x=>x.kind==='W').length]
      else{
        let r=dst[src.indexOf(op)],origW=source.slice(0,j).findLast(x=>x.kind==='W')
        assert.equal(r.p-current.p,op.p-origW.p)
        assert.equal(out.slice(current.i,r.i).filter(s=>s.includes('call void @dx.op.barrier')).length,1)
      }
    }
  }
  let labels={},evs=new Map(),edges=0
  for(let [n,s] of out.entries()){
    let m=s.match(/^; <label>:(\d+)/);if(m)labels[m[1]]=n
  }
  for(let a of lanes)for(let ev of a){
    if(!evs.has(ev.i))evs.set(ev.i,new Set())
    evs.get(ev.i).add(ev.p)
  }
  for(let {i} of lanes[0].filter(x=>x.kind==='R')){
    let queue=[i+1],seen=new Set()
    while(queue.length){
      let n=queue.pop()
      if(seen.has(n))continue
      seen.add(n)
      let s=out[n]
      if(s.includes('call void @dx.op.barrier')||s.startsWith('  ret '))continue
      if(s.startsWith('  br ')){
        for(let label of s.matchAll(/label %(\d+)/g))queue.push(labels[label[1]])
      }else{
        if(s.startsWith('  store ')){
          assert(evs.get(n).isDisjointFrom(evs.get(i)));edges++
        }
        queue.push(n+1)
      }
    }
  }
  console.log('Checked 128 lanes and',edges,'read-to-write paths')
}
