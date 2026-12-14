// Read-only summary of a selected launcher session, with both sampling modes separate.
// node schedule-report.cjs <launcher.log> [session from end, 1=last] [first seq] [last seq]
const fs = require('node:fs')
const [file, back='1', first='1', last='Infinity'] = process.argv.slice(2)
const sessions = fs.readFileSync(file,'utf8').split(/^\[launcher\] Play .*vodka\.exe\r?$/m)
const lines = sessions.at(-Number(back)).split(/\r?\n/)
const rows = new Map(), windows = [], samples = [], pools = [], transfers = []
const number = (l,k) => Number(l.match(new RegExp('\\b'+k+'=(\\d+)'))?.[1])
const sum = a => a.reduce((x,y)=>x+y,0)
const q = (a,v) => [...a].sort((x,y)=>x-y)[Math.max(0,Math.ceil(a.length*v)-1)]
const round = x => Math.round(x*100)/100
let seq = 0
for(const line of lines){
    if(line.includes('ridge_cpu seq=')){
        const key=number(line,'seq')
        try { rows.set(key,JSON.parse(line.split('rows=')[1])) } catch { /* truncated row */ }
    }
    if(line.includes('ridge_window seq=')){
        seq=number(line,'seq')
        if(seq>=+first && seq<=+last && rows.has(seq))
            windows.push({seq, probes:line.includes('measured=true'), rows:rows.get(seq)})
    }
    if(seq<+first || seq>+last)continue
    if(line.includes('ridge object pool'))pools.push([number(line,'hits'),number(line,'misses'),number(line,'bytes')])
    if(line.includes('ridge async feed'))transfers.push([number(line,'bytes'),number(line,'waits')])
    if(line.includes('ridge schedule replay')){
        const modes=[...line.matchAll(/\((3|4|6|8), (\d+), (\d+)\)/g)].map(m=>m.slice(1).map(Number))
        if(modes.length===4)samples.push({modes,longest:number(line,'longest_us')})
    }
}
for(const probes of [false,true]){
    const f=windows.filter(w=>w.probes===probes).flatMap(w=>w.rows).filter(a=>a[1]>0)
    if(!f.length)continue
    const dt=f.map(a=>a[1]), mean=k=>round(sum(f.map(a=>a[k]))/f.length/1000)
    console.log({probes,frames:f.length,fps:round(1e6*f.length/sum(dt)),ms_p50:round(q(dt,.5)/1000),
        ms_p99:round(q(dt,.99)/1000),over50:dt.filter(x=>x>50000).length,
        prep_ms:mean(4),gpu_wait_ms:mean(5),thin_ms:mean(6),pso_ms:mean(9)})
}
if(samples.length)for(const [i,workers] of [3,4,6,8].entries()){
    const median=k=>round(q(samples.map(s=>s.modes[i][k]),.5)/1000)
    console.log({samples:samples.length,workers,FIFO_model_ms:median(1),longest_first_model_ms:median(2),
        longest_list_ms:round(q(samples.map(s=>s.longest),.5)/1000)})
}
if(pools.length)console.log({pool_hits:sum(pools.map(p=>p[0])),misses:sum(pools.map(p=>p[1])),
    peak_idle_MiB:round(Math.max(...pools.map(p=>p[2]))/1048576)})
if(transfers.length)console.log({async_MiB:round(sum(transfers.map(p=>p[0]))/1048576),overlap_waits:sum(transfers.map(p=>p[1]))})
if(!windows.length)console.log('No Ridge frame samples for this interval.')
