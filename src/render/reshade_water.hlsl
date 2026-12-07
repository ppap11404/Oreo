#include "vera_reshade.hlsli"

[[vk::binding(0, 1)]] Texture2D<float2> WaterMask;

bool IsWater(int2 pixel)
{
    int2 lo = int2(VeraViewport.xy);
    int2 hi = lo + int2(VeraViewport.zw);
    return all(pixel >= lo) && all(pixel < hi) && WaterMask.Load(int3(pixel, 0)).r > 0.5;
}

float4 WaterTap(int2 pixel, float4 fallback)
{
    if (IsWater(pixel))
        return VeraColor.Load(int3(pixel, 0));
    return fallback;
}

// Bilinear interpolation along one axis. Both taps must be admitted by the
// original terrain mask to contribute. A tap across the shore keeps the
// destination's original color, including at the tactical viewport boundary.
float4 RefractAxis(int2 pixel, int2 axis, float offset)
{
    float4 base = VeraColor.Load(int3(pixel, 0));
    int whole = int(floor(offset));
    int2 source = pixel + axis * whole;
    return lerp(WaterTap(source, base), WaterTap(source + axis, base), frac(offset));
}

float2 WaterWaves(float2 position)
{
    float2 world = position / VeraCamera.z + VeraCamera.xy;
    float time = VeraTargetTime.z;
    return sin(float2(dot(world, float2(0.092, 0.21)) + time * 2.4,
                      dot(world, float2(-0.14, 0.073)) - time * 1.7));
}

float4 WaterRippleHorizontal(VeraPixel input) : SV_Target
{
    int2 pixel = int2(input.position.xy);
    if (!IsWater(pixel))
        discard;
    float wave = WaterWaves(input.position.xy).x;
    return RefractAxis(pixel, int2(1, 0), wave * VeraCamera.z * 1.5);
}

float4 WaterRippleVertical(VeraPixel input) : SV_Target
{
    int2 pixel = int2(input.position.xy);
    if (!IsWater(pixel))
        discard;
    float2 waves = WaterWaves(input.position.xy);
    float4 refracted = RefractAxis(pixel, int2(0, 1), waves.y * VeraCamera.z * 1.5);

    // Soften the gain near the shore using the same water provenance.
    int reach = max(1, int(round(6.0 * VeraCamera.z)));
    int2 dx = int2(reach, 0);
    int2 dy = int2(0, reach);
    float depth = 0.25 * (float(IsWater(pixel - dx)) + float(IsWater(pixel + dx))
                        + float(IsWater(pixel - dy)) + float(IsWater(pixel + dy)));
    float3 tint = lerp(float3(0.055, 0.15, 0.19), float3(0.025, 0.057, 0.16), depth);
    float highlight = pow(saturate(0.5 + 0.25 * (waves.x + waves.y)), 6) * 0.095 * depth;
    return float4(lerp(refracted.rgb, tint, 0.24 * depth)
                 + highlight * float3(0.6, 0.85, 1.0), refracted.a);
}
