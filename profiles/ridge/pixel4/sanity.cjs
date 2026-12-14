const b=new ArrayBuffer(4), f=new Float32Array(b), u=new Uint32Array(b);
const val=x=>(u[0]=x,f[0]),bits=x=>(f[0]=x,u[0]),F=Math.fround;
const edge=[0,1,0x7fffff,0x800000,0x800001,0x3f7fffff,0x3f800000,0x3f800001,0x7f7fffff,0x7f800000,0x7f800001,0x7fc00000].flatMap(x=>[val(x),val(x|0x80000000)]);
for(let flush of [false,true]){
 let n=0,signed=0;
 const round=x=>flush&&Math.abs(F(x))<2**-126?Math.sign(x)*0:F(x);
 const sat=x=>x!==x||x<0?0:x>1?1:x;
 function test(x,y){x=round(x);y=round(y);let p=round(x*y),a=sat(x===0||y===0?0:p),c=sat(p);
  if(bits(a)!==bits(c))signed++;
  if(bits(round(a*a))!==bits(round(c*c))||bits(round(3-2*a))!==bits(round(3-2*c)))throw Error('mismatch');
  n++;
 }
 for(let x of edge)for(let y of edge)test(x,y);
 let i=1234567;const rnd=()=>val(i=(Math.imul(i,1664525)+1013904223)>>>0);
 for(let k=0;k<1000000;k++)test(rnd(),rnd());
 console.log({flush,n,signed,consumerMismatch:0});
}
