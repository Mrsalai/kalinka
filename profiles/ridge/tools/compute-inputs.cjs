const fs=require('fs'),cp=require('child_process')
const {work,dxc}=require('./context.cjs')
process.chdir(work)
const assert=require('node:assert/strict')
fs.mkdirSync('probe')
const cases=[]
exports.add=function(id,rows,layout,before,after,active){
 const plan=layout
 const groups=[]
 for(let row of rows){
   const load=after.split('\n').find(l=>l.startsWith('  '+row.result+' = ')),reg=+load.match(/Handle %tiny, i32 (\d+)\)/)[1]

   const channel=new Map()

   const source=new Map([...before.matchAll(new RegExp('^  (%\\d+) = extractvalue %dx.types.ResRet.i32 '+row.result+', (\\d+)','gm'))].map(m=>[m[1],+m[2]]))
   const result=new Map([...after.matchAll(new RegExp('^  (%\\d+) = extractvalue %dx.types.CBufRet.i32 '+row.result+', (\\d+)','gm'))].map(m=>[m[1],+m[2]]))
   assert.equal(source.size,result.size)
   for(let [x,j] of source){
     const idx=reg*4+result.get(x)
     assert.equal(plan[idx].slice(0,-1),row.lane+':'+(row.word+j)+':')
     channel.set(j,idx)
   }
   groups.push({...row,channel})
 }
 cases.push(id+' '+rows.length+' '+plan.length+' '+plan.map(w=>w==='-'?0:(+w.split(':')[0]-4)*1024+(+w.split(':')[1])+(w.endsWith('p')?20000:w.endsWith('u')?10000:0)).join(' '))


 for(let mode of [0,1]){
 let out=['ByteAddressBuffer heap:register(t252,space1); RWByteAddressBuffer sink:register(u0);',
 'cbuffer Root:register(b0){ uint4 root[2]; }; cbuffer Tiny:register(b1,space1){ uint4 tiny['+(active?16:32)+']; };',
 '[numthreads(64,1,1)] void main(uint lane: SV_DispatchThreadID){uint4 acc=uint4(lane,lane+1,lane+2,lane+3);']
 let k=0
 for(let {lane,word,width,channel}of groups){
   let count=width===1?'':width

   if(!active&&!mode)out.push('uint'+count+' r'+k+'=heap.Load'+count+'((root[1]['+(lane-4)+']>>5)*4+'+4*word+');')
   for(let [j,idx]of channel){
     let expr='tiny['+(idx>>2)+']['+(idx%4)+']'
     if(!active&&!mode) expr='r'+k+(width===1?'':'['+j+']')
     if(!mode&&plan[idx].endsWith('p'))expr='min('+expr+' & 0xcfffffffu,999999u)'
     if(!mode&&plan[idx].endsWith('u'))expr='min('+expr+',999999u)'
     const c=(k+j)%4
     out.push('acc['+c+']=(acc['+c+']*1664525u)^('+expr+');')
   }
   k++
 }
 out.push('sink.Store4(lane*16,acc);}')
 let file='probe/'+id+'.'+mode
 fs.writeFileSync(file+'.hlsl',out.join('\n'))
 cp.execFileSync(dxc,['-T','cs_6_6','-Fo',file+'.dxil',file+'.hlsl'])
 }
}

exports.finish=()=>fs.writeFileSync('probe/cases.txt',cases.join('\n'))
