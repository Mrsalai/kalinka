let fs=require('fs'), cp=require('child_process'),crypto=require('crypto'),assert=require('assert/strict')
const {dxc}=require('./context.cjs')
let root=require('./context.cjs').root+'geometry2/'
let ids=fs.readFileSync(root+'manifest.csv','utf8').trim().split(/\r?\n/).slice(1).map(l=>l.split(',')[0])
let dump=f=>cp.execFileSync(dxc,['-dumpbin',f],{encoding:'utf8',maxBuffer:24e6}).split(/\r?\n/)
let sha=s=>crypto.createHash('sha256').update(s).digest('hex')
function fingerprint(f,old){
 let data=dump(f),values=new Map(),outputs=[],defs=new Map()
 let i=data.findIndex(l=>l.includes('call void @dx.op.setMeshOutputCounts'))

 let alias=new Map()
 if(old){
 for(let k=i-41;data[k].includes(' = phi ');k--){
 let m=data[k].match(/  (%\d+) = phi \w+ \[ .+, %(\d+) \], \[ (.+), %(\d+) \]/);assert(m);alias.set(m[1],m[3])}
 }
 for(let l of data){
  let m=l.split(';')[0].trim().match(/^(%[-.\w]+) = (.*)$/)
  if(m)defs.set(m[1],m[2])
 }
 function h(key){
 if(values.has(key))return values.get(key)
 if(alias.has(key))return h(alias.get(key))
 if(!defs.has(key))return key.match(/^%\d+$/)?'#block':key
 let s=defs.get(key)
 if(s.startsWith('type '))return key;values.set(key,'#cycle')
 let digest=sha(s.replace(/%[-.\w]+/g,h));values.set(key,digest);return digest
 }
 for(let l of data.filter(l=>l.includes('call void @dx.op.storeVertexOutput')))outputs.push(l.split(';')[0].trim().replace(/%[-.\w]+/g,h))
 return outputs
}
let rows=['id,outputs,sha256_of_vertex_dataflow']
for(let id of ids){
 let a=fingerprint('base/'+id+'.dxil',true),b=fingerprint(root+id+'.dxil',false)
 if(JSON.stringify(a)!=JSON.stringify(b)){let k=a.findIndex((l,i)=>l!=b[i]);throw Error(id+' '+k+' '+a[k]+' '+b[k])}
 rows.push([id,b.length,sha(b.join('\n'))].join(','))
}
fs.writeFileSync('vertex.csv',rows.join('\n'));console.log(rows.join('\n'))
