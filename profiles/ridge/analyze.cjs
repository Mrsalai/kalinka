// node analyze.cjs [launcher.log] [output-directory] [firstSeq] [lastSeq] [csvDirectory] [pid]
const fs=require('fs'),p=require('path'),args=process.argv.slice(2)
const input=args[0]||p.join('logs','launcher.log')
const out=args[1]||p.join('target','ridge-report')
const lo=+(args[2]||1),hi=+(args[3]||Infinity)
let windows={},cpu=[],gpu={},passes={},extra=[],final=[],missed=0,bad=0,last=0
function reset(){windows={};cpu=[];gpu={};passes={};extra=[];final=[];missed=bad=last=0}
const fields=s=>Object.fromEntries([...s.matchAll(/(\w+)=("(?:\\.|[^"])*"|[^\s]+)/g)].map(([,k,v])=>[k,v.replace(/^"|"$/g,'')]))
for(const raw of fs.readFileSync(input,'utf8').split(/\r?\n/)){
 const line=raw.replace(/\x1b\[[\d;]*m/g,'')
 if(line.startsWith('[launcher] Play ')&&!line.includes('finished'))reset()
 const m=line.match(/\bridge_(window|compact|fed_cbv|prep|texture|cpu|thin_tail|thin|gpu_missed|gpu|pass|work|table|final)\b(.*)/)
 if(!m)continue
 const [,kind,s]=m,f=fields(s),seq=+f.seq
 if(kind==='fed_cbv')f.residuals=s.match(/residuals=\[([^\]]*)\]/)?.[1]||''
 const ts=line.match(/\d{4}-\d\d-\d\dT[0-9:.]+Z/)?.[0]
 if(ts)f.end_msk=new Date(Date.parse(ts)+10800000).toISOString().slice(0,23)
 if(kind==='final'){if(f.stage)final.push(f);continue}
 if(kind==='gpu_missed'){missed+=+f.lists;continue}
 if(kind==='window'){if(seq<=last)reset();last=seq}
 if(!seq||seq<lo||seq>hi)continue
 if(kind==='cpu'&&f.fields){
  try{const names=f.fields.split(',');for(const row of JSON.parse(s.split('rows=')[1]))cpu.push({seq,...Object.fromEntries(names.map((k,i)=>[k,row[i]]))})}catch{bad++}
 }else if(kind==='gpu'){
  const g=gpu[seq+'-'+f.q]??={seq,q:f.q,ids:new Set(),lists:0,rejected:0,marks:0,zero:0,total_us:0,other_us:0}
  for(const k of ['lists','rejected','marks','zero','total_us','other_us'])g[k]+=+f[k]
  for(const id of s.match(/frame_ids=\{([^}]*)\}/)?.[1].match(/\d+/g)||[])g.ids.add(id)
 }else if(kind==='pass'){
  const label=s.split(' scope=')[1],key=seq+'-'+f.q+'-'+label
  const r=passes[key]??={seq,q:f.q,label,n:0,us:0,max_us:0}
  r.n+=+f.n;r.us+=+f.us;r.max_us=Math.max(r.max_us,+f.max_us)
 }else if(kind==='window')windows[seq]=f
 else extra.push({kind,...f})
}
if(!last)throw Error('No Ridge trace windows')
fs.mkdirSync(out,{recursive:true})
function csv(name,rows){
 const keys=[...new Set(rows.flatMap(r=>Object.keys(r)))]
 const line=vals=>vals.map(v=>'"'+String(v??'').replaceAll('"','""')+'"').join(',')
 fs.writeFileSync(p.join(out,name+'.csv'),[line(keys),...rows.map(r=>line(keys.map(k=>r[k])))].join('\n'))
}
const avg=a=>a.reduce((x,y)=>x+y,0)/a.length
const fixed=n=>Number.isFinite(n)?+n.toFixed(4):null
for(const w of Object.values(windows)){
 const ts=cpu.filter(r=>r.seq===+w.seq).map(r=>r.dt_us/1000).sort((a,b)=>a-b)
 const pct=q=>ts[Math.ceil(ts.length*q)-1]
 Object.assign(w,{rows:ts.length,mean_ms:fixed(avg(ts)),fps:fixed(1000/avg(ts)),p99_ms:pct(.99),low1:fixed(1000/avg(ts.slice(-Math.ceil(ts.length*.01))))})
}
const cycles=[]
for(const w of Object.values(windows).filter(w=>+w.slot===1)){
 const four=[0,3,6,9].map(n=>windows[n+(+w.seq)])
 if(four.some(r=>!r||+r.draws<=0||r.rows<10||r.rows!==+r.frames))continue
 const [a,b,c,d]=four
 const ratio=(+b.draws + +c.draws)/(+a.draws + +d.draws)
 cycles.push({cycle:w.cycle,start:w.seq,control_ms:(a.mean_ms+d.mean_ms)/2,trace_ms:(b.mean_ms+c.mean_ms)/2,delta_ms:fixed((b.mean_ms+c.mean_ms-a.mean_ms-d.mean_ms)/2),draw_ratio:fixed(ratio),similar:Math.abs(ratio-1)<=.05})
}
let runs={},fusion=[],discrepancies=0
if(!Object.keys(passes).length){
 const dir=args[4]||p.dirname(input)
 const candidates=fs.readdirSync(dir).filter(n=>/^ridge-gpu-\d+\.csv$/.test(n)).map(n=>p.join(dir,n))
 const time=f=>fs.statSync(f).mtimeMs,dist=f=>Math.abs(time(f)-time(input))
 const file=args[5]?p.join(dir,'ridge-gpu-'+args[5]+'.csv'):candidates.sort((a,b)=>dist(a)-dist(b))[0]
 if(!file)throw Error('Missing GPU CSV')
 const read=(f,fn)=>{
  const lines=fs.readFileSync(f,'utf8').trim().split(/\r?\n/),cols=lines.shift().split(',')
  for(const l of lines){
   const parts=[...(l+',').matchAll(/("(?:[^"]|"")*"|[^,]*),/g)].map(m=>m[1].replace(/^"|"$/g,'').replaceAll('""','"'))
   if(parts.length!==cols.length){bad++;continue}
   const r=Object.fromEntries(cols.map((n,i)=>[n,parts[i]]))
   if(+r.seq>=lo&&+r.seq<=hi)fn(r)
  }
 }
 const sums={}
 read(file,r=>{
  let key=r.seq+'-'+r.q, label=JSON.stringify(r.scope)+' pass='+JSON.stringify(r.pass)
  const v=passes[key+'-'+label]??={seq:+r.seq,q:r.q,label,n:0,us:0,max_us:0}
  v.n+=+r.n;v.us+=+r.us;v.max_us=Math.max(v.max_us,1e6*r.max_ticks/r.hz)
  sums[key]=(sums[key]||0)+ +r.us
 })
 for(let [k,g] of Object.entries(gpu))if(Math.abs(g.total_us-(sums[k]||0))>.02)discrepancies++
 const ff=p.join(p.dirname(file),p.basename(file).replace('-gpu-','-fusion-'))
 if(fs.existsSync(ff))read(ff,r=>{
  if(!windows[r.seq])return
  fusion.push(r)
  let v=runs[r.mesh+'-'+r.pixel]??={mesh:r.mesh,pixel:r.pixel}
  for(let [k,n] of Object.entries(r))if(!['seq','cycle','mesh','pixel'].includes(k))
   v[k]=k.endsWith('_max')?Math.max(v[k]||0,+n):(v[k]||0)+ +n
 })
 console.log({file,discrepancies,fusion:fusion.length})
 if(discrepancies)process.exitCode=2
}
const compact=extra.filter(v=>v.kind==='compact'),coverage={}
const fed_cbv=extra.filter(v=>v.kind==='fed_cbv')
if(fed_cbv.length){
 const totals=Object.fromEntries(['binds','made','plain','plan','view','mismatch','bounds','hazard','slots'].map(k=>[k,fed_cbv.reduce((n,r)=>n+Number(r[k]||0),0)]))
 const attempts=Object.entries(totals).reduce((n,[k,v])=>n+(k==='binds'?0:v),0)
 console.log({fed_cbv:{...totals,attempts,accepted_pct:fixed(100*totals.made/attempts)}})
}
for(let k of ['binds','fallback','ms','ps','shared','ms_0a2e','fallback_0a2e','words','cs','fallback_cs','ms_df4b','fallback_df4b','ms_674e','fallback_674e','ms_fd08','fallback_fd08','ms_dbbc','fallback_dbbc','reused_cbv'])coverage[k]=compact.reduce((s,v)=>s+ +(v[k]||0),0)
const prep=extra.filter(v=>v.kind==='prep')
const breakdown=prep.map(v=>({...v,largest:Object.entries(v).filter(([k])=>k.endsWith('_us')&&!/^(dt|hitch|net|settled|peak)_us$/.test(k)).sort((a,b)=>+b[1]-a[1])[0]?.[0]}))
csv('prep',breakdown)
// A tail row is emitted when handing off translated lists is slow,
// including windows without GPU probes. Join by frame, not log order.
const frameIndex=new Map(cpu.map(v=>[v.id,v]))
const tails=extra.filter(v=>v.kind==='thin_tail')
csv('thin-tail',tails.map(v=>{
 const id=+v.frame, t=frameIndex.get(id)
 return {...v,dt_us:t?.dt_us,draws:t?.draws,thin_us:t?.thin,gpu_wait_us:t?.gpu_wait,
  prev_draws:frameIndex.get(id-1)?.draws,next_draws:frameIndex.get(id+1)?.draws}
}))
const texture=extra.filter(v=>v.kind==='texture')
const byFrame=new Map(prep.map(v=>[v.seq+'-'+v.frame,v]))
csv('texture',texture.map(v=>{
 const frame=byFrame.get(v.seq+'-'+v.frame)
 return {...v,dt_us:frame?.dt_us,hitch_us:frame?.hitch_us}
}))
console.log({coverage,tailRows:tails.length,prepRows:prep.length,textureRows:texture.length})

const totals={},ranking={}
for(const g of Object.values(gpu)){
 g.frames=g.ids.size;g.ids=[...g.ids].join(' ')
 totals[g.q]=(totals[g.q]||0)+g.frames
}
for(const r of Object.values(passes)){
 const row=ranking[r.q+'-'+r.label]??={q:r.q,label:r.label,us:0,n:0}
 row.us+=r.us;row.n+=r.n;row.visible_us_per_sample=fixed(row.us/totals[r.q])
}
const top=Object.values(ranking).sort((a,b)=>a.q-b.q||b.us-a.us)
for(const [k,v] of Object.entries({windows,cpu,gpu,passes,extra,final,cycles,top,compact,fed_cbv,fusion,runs}))csv(k,Object.values(v))
console.log({windows:Object.keys(windows).length,cpu:cpu.length,malformed:bad,missedLists:missed,queueSamples:totals,similarCycles:cycles.filter(c=>c.similar).length,observedDeltaMs:fixed(avg(cycles.filter(c=>c.similar).map(c=>c.delta_ms))),final:final.at(-1),top:top.slice(0,4)})
if(!cpu.length||!top.length||!final.length||bad)process.exitCode=2
