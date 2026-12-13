let fs=require('fs'),assert=require('assert/strict')
let tested=0, guard=0
for(let n=1;n<=128;n++){
 for(let i=0;i<128;i++){let j=(((i>>6)&15)<<6)+(i&63);assert.equal(i,j);assert.equal(i<n,(n>j&&i<n));guard++}
 for(let word=0;word<2097152;word++){
 let packed=(word&127)|((word<<3)&130048)|((word<<6)&133169152)
 let x=packed&1023,y=(packed>>10)&1023,z=(packed>>20)&1023
 let a=(x>=n||y>=n||z>=n)?-2147483648:packed
 let orig=(a<0||(a&1023)>=128||((a>>10)&1023)>=128||((a>>20)&1023)>=128||(a&1023)>=n||((a>>10)&1023)>=n||((a>>20)&1023)>=n)?0:a
 let alt=Math.max(word&127,(word>>7)&127,(word>>14)&127)<n?word:0
 if(((orig&127)|((orig>>3)&(127<<7))|((orig>>6)&(127<<14)))!=alt)throw Error([word,n])
 tested++
 }}
console.log(tested,guard)
