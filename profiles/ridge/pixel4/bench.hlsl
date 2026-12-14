cbuffer Config : register(b0) { uint tile; uint iterations; uint mode; uint seed; };
float4 vs(uint id:SV_VertexID):SV_Position {
 uint tri=id/3, v=id%3;
 uint cols=512/tile;
 float2 base=float2(tri%cols,tri/cols)*tile;
 float2 xy=base+float2(v==1?tile:0,v==2?tile:0)+0.25;
 if(mode==0) xy=float2(v==1?1024:0,v==2?512:0);
 return float4(xy*float2(2.0/512,-2.0/256)+float2(-1,1),0.5,1);
}

uint ps(float4 pos:SV_Position):SV_Target {
 uint vv=(uint)pos.y*512+(uint)pos.x;
 uint v=vv^seed;
 float a=0;
 [loop] for(uint i=0;i<iterations;i++){
  v=v*1664525u+1013904223u;
  uint code=(vv+i*13)&63;
  float x=asfloat(v);
  float y=asfloat(v*11936541u);
  if(code<8)x=asfloat((code&1)*0x80000000u);
  if(code>=8&&code<16)y=asfloat((code&1)*0x80000000u);
  if(code<4)y=asfloat(0x7f800000u+((code>>1)&1));
  if(code>=8&&code<12)x=asfloat(0xff800000u+((code>>1)&1));
  if(code>=16 && code<32){x=frac(v*(1.0/65536));y=frac(v*(1.0/1048576));}
  if(code==32){x=asfloat(1u); y=asfloat(0x7f7fffffu);}
  if(code==33){x=asfloat(0x807fffffu); y=asfloat(0xff7fffffu);}
  if(code==34){x=asfloat(1u); y=asfloat(0x7f800000u);}
  if(code==35){x=asfloat(0x7fc00000u);y=asfloat(0x80000000u);}
  precise float p=x*y;
#if HELPER
  float t=saturate(p);
#else
  float t=saturate((x==0 || y==0)?0:p);
#endif
  precise float value=t*t*(3-2*t);
  v^=asuint(value);
  a+=value;
 }
 return v^asuint(a);
}
