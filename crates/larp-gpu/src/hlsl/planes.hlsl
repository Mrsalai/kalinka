// The display planes drawn into the window's back buffer (crate::planes). Root signature (crate::planes, Pass::new):
// one table of t0, then 2 constants at b0, and the static sampler s0, all seen by the pixel stage.
#define VIEWS LARP_ONE(views, Texture2D<float4>, plane, t0, 0, sampled_float4)
#define PARAMS LARP_MEMBER(float, paper_white_nits) LARP_MEMBER(uint, flags)
#define ROOT \
    LARP_TABLE(views, VIEWS) \
    LARP_SAMPLER(stretch, s0, 0) \
    LARP_CONSTANTS(Params, b0, PARAMS)
LARP_HEAP(Texture2D<float4>, sampled_float4, SAMPLED_IMAGE)
LARP_ROOT(ROOT)
struct Corner {
    float4 at : SV_Position;
    // The location of its signature register (larp-bind): v1/o1, after the position.
    LARP_LOCATION(1) float2 uv : TEXCOORD0;
};
Corner corner(uint i : SV_VertexID) {
    Corner c;
    c.uv = float2(float(i & 1), float(i >> 1)) * 2.0;
    c.at = float4(c.uv.x * 2.0 - 1.0, 1.0 - c.uv.y * 2.0, 0.0, 1.0);
    return c;
}
float3 linear_to_pq(float3 nits) {
    float3 y = saturate(nits / 10000.0);
    float3 p = pow(y, 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), 78.84375);
}
float4 texel(Corner c) : SV_Target {
    float4 col = plane.Sample(stretch, c.uv);
    // flags & 2: SDR UI plane over HDR10 PQ back buffer (un-premultiply before sRGB->PQ, then re-premultiply)
    if ((flags & 2u) != 0u) {
        float alpha = saturate(col.a);
        float3 straight = col.rgb / max(alpha, 1e-4);
        float3 lin709 = pow(saturate(straight), 2.2);
        float3 lin2020 = float3(
            0.6274039 * lin709.r + 0.3292830 * lin709.g + 0.0433131 * lin709.b,
            0.0690973 * lin709.r + 0.9195404 * lin709.g + 0.0113623 * lin709.b,
            0.0163914 * lin709.r + 0.0880133 * lin709.g + 0.8955953 * lin709.b
        );
        col.rgb = linear_to_pq(lin2020 * paper_white_nits) * alpha;
        col.a = alpha;
    }
    return col;
}
