const fs=require('fs'),cp=require('child_process')
const {root,dxc}=require('./context.cjs')
for(let l of fs.readFileSync(root+'geometry2/manifest.csv','utf8').trim().split(/\r?\n/).slice(1)){
 let [id,st,z,start,raw]=l.split(',');
 fs.writeFileSync(id+'.txt',raw.split(';').map(token=>{if(token==='-')return '-1 0';let [idx,word,mode]=token.split(':');let at=({8:0,9:192,10:208})[idx]+ +word;if(!Number.isFinite(at)||at>=212)throw Error(token);return at+' '+({r:0,b:1,z:2,s:3,n:2})[mode]}).join('\n'))
 const txt=cp.execFileSync(dxc,['-dumpbin',root+'geometry2/'+id+'.dxil'],{encoding:'utf8',maxBuffer:24e6})
let fields=[...txt.split('; Output signature:')[1].split('; shader hash:')[0].matchAll(/^; (SV_Position|COLOR|TEXCOORD)\s+(\d+)\s+([xyzw]+)\s+\d+\s+\S+\s+float/gm)]
let h='struct I{\n'+fields.map(([l,name,n,mask],i)=>'float'+mask.length+' a'+i+':'+name+n+';').join('\n')+'\n};float4 main(I i):SV_Target{return '+fields.flatMap(([l,name,n,mask],i)=>[...'xyzw'.slice(0,mask.length)].map(k=>'i.a'+i+'.'+k)).join('+')+';}'
fs.writeFileSync(id+'.hlsl',h)
cp.execFileSync(dxc,['-T','ps_6_6','-E','main',id+'.hlsl','-Fo',id+'.ps'])
}
