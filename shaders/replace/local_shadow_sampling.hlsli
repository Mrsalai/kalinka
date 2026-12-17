// Local-light visibility only. The original ray runs last and supplies all
// non-visibility outputs, including hit metadata. The extra directions must
// never terminate the original ray or allocate additional atlas slots.
uint local_shadow_seed(uint seed, uint tap)
{
    // Opposite and quarter turns around the center of the two 8-bit axes.
    // Keep the high bits used by the original ray generator.
    uint x = seed & 255u;
    uint y = (seed >> 8u) & 255u;
    uint high = seed & 0xffff0000u;
    if (tap == 0u) return seed ^ 0xffffu;
    if (tap == 1u) return high | (255u - y) | (x << 8u);
    if (tap == 2u) return high | y | ((255u - x) << 8u);
    return seed;
}

void local_shadow_limit(inout float x, inout float y, float projectedUnit)
{
    // Limit excessive footprints in projection space. Scale both axes equally
    // and keep at least 12% of the original radius for very large emitters.
    float major = max(x, y);
    if (isfinite(projectedUnit) && projectedUnit > 1e-7f && major > 0.0f)
    {
        float ratio = clamp(projectedUnit * 12.0f / major, 0.12f, 1.0f);
        x *= ratio;
        y *= ratio;
    }
}

void local_shadow_add(float visibility, inout float sum, inout uint count)
{
    if (isfinite(visibility) && visibility >= 0.0f && visibility <= 1.0f)
    {
        sum += visibility;
        ++count;
    }
}

// The existing valid-measurement blend has a sample count in [1, 3].
// Give the current four-ray measurement full weight. Missing measurements
// continue through the original reconstruction and history fallback paths.
float local_shadow_weight(float count)
{
    return max(1.0f, 1.0f / count);
}
