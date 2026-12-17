// no_rt_sun_shadow.hlsli: the sun-shadow traces (RTShadowTrace32*) for hosts without inline ray queries
// (DXR tier 1.1; the `no-rt/` build, apps/larp/build.rs). Each ray query is a stub whose ray hits an
// opaque triangle halfway along it, the answer the translation's walks give there
// (larp_shader::emit::by_hash::SHADOW_WALKS_HIT), with no candidate and no non-opaque body run. The
// translation's hit ran each pixel's alpha test on a triangle the host never built, read from title
// memory nothing fills: an answer that changed from frame to frame, which shimmered on hair and at
// shadow edges (GTX 1660 SUPER). Outside the `no-rt/` build this file is empty.
#ifdef LARP_NO_INLINE_RT
template<uint F> struct LarpNoRtSunQuery
{
    float t;
    void TraceRayInline(ByteAddressBuffer s, uint f, uint m, RayDesc r) { t = max(r.TMin, 0.0f) + (r.TMax - max(r.TMin, 0.0f)) * 0.5f; }
    bool Proceed() { return false; }
    void Abort() {}
    uint CandidateType() { return CANDIDATE_NON_OPAQUE_TRIANGLE; }
    float CandidateTriangleRayT() { return t; }
    uint CandidateInstanceID() { return 0u; }
    uint CandidateInstanceContributionToHitGroupIndex() { return 0u; }
    uint CandidateGeometryIndex() { return 0u; }
    void CommitNonOpaqueTriangleHit() {}
    uint CommittedStatus() { return COMMITTED_TRIANGLE_HIT; }
    float CommittedRayT() { return t; }
    float2 CommittedTriangleBarycentrics() { return float2(0.25f, 0.25f); }
    bool CommittedTriangleFrontFace() { return true; }
    uint CommittedInstanceContributionToHitGroupIndex() { return 0u; }
    uint CommittedGeometryIndex() { return 0u; }
    uint CommittedPrimitiveIndex() { return 0u; }
};
#define RayQuery LarpNoRtSunQuery
#endif
