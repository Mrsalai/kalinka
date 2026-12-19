// ray_counts.hlsli: counters around every ray query of a replacement, put before its source by
// scripts/count-rays.py (with LARP_RT_COUNTS and RAY_COUNTS_PROGRAM, the program's place in the folder's
// rays.txt). No build of the program includes it.
//
// The calls of a query are macros here, so a source needs no change: a trace counts its lanes, each
// Proceed() that gives a candidate counts it, a commit counts, and of the texture reads those between a
// candidate and the end of its walk (the alpha tests). Counted once a wave, 64 bits each.
//
// The counters (crates/larp-gpu/src/rt/counted.rs) lie from byte RAY_COUNTS_AT of the counts buffer, 16
// dwords a program: 0 lanes that traced, 1 lanes that were given a candidate, 2 candidates, 3 texture
// reads, 4 commits, low dword first.
RWByteAddressBuffer rt_counts : register(u252, space1);
#define RAY_COUNTS_AT 34064u

static bool ray_counts_in = false;
static bool ray_counts_met = false;

void ray_count(uint i)
{
    uint n = WaveActiveCountBits(true);
    if (WaveIsFirstLane())
    {
        uint at = RAY_COUNTS_AT + 64u * RAY_COUNTS_PROGRAM + 8u * i;
        uint was;
        rt_counts.InterlockedAdd(at, n, was);
        if (was + n < was)
            rt_counts.InterlockedAdd(at + 4u, 1u, was);
    }
}
RayDesc ray_traced(RayDesc ray)
{
    ray_counts_in = false;
    ray_counts_met = false;
    ray_count(0u);
    return ray;
}
bool ray_candidate()
{
    ray_counts_in = true;
    if (!ray_counts_met)
    {
        ray_counts_met = true;
        ray_count(1u);
    }
    ray_count(2u);
    return true;
}
bool ray_over()
{
    ray_counts_in = false;
    return false;
}
float2 ray_read(float2 at) { if (ray_counts_in) ray_count(3u); return at; }
float3 ray_read(float3 at) { if (ray_counts_in) ray_count(3u); return at; }

// (A macro's own name is not expanded again in what it stands for.)
#define TraceRayInline(scene, flags, mask, ray) TraceRayInline(scene, flags, mask, ray_traced(ray))
#define Proceed() Proceed() ? ray_candidate() : ray_over()
#define CommitNonOpaqueTriangleHit() CommitNonOpaqueTriangleHit(), ray_count(4u)
#define Abort() Abort(), ray_over()
#define SampleLevel(s, at, ...) SampleLevel(s, ray_read(at), __VA_ARGS__)
#define SampleGrad(s, at, ...) SampleGrad(s, ray_read(at), __VA_ARGS__)
