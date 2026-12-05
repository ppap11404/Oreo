#include "vera_reshade.hlsli"

// Replace the legacy DISTORT texture with a displacement field around each
// visible native laser. Effects later in the tactical draw order stay sharp.
float4 BlitLaser(VeraPixel input) : SV_Target
{
    float2 from = input.args.xy;
    float2 segment = input.args.zw - from;
    float2 p = input.position.xy;
    float along = saturate(dot(p - from, segment) / dot(segment, segment));
    float2 delta = p - from - segment * along;
    float distance = length(delta);
    float radius = input.params.x;
    if (distance >= radius)
        discard;

    float falloff = 1 - distance / radius;
    float strength = falloff * falloff * input.params.y * radius * 0.55;
    return VeraSampleColor(p + delta / max(distance, 0.5) * strength);
}

// Water-only tint, refraction and moving highlights. The engine supplies
// projected water diamonds and shore distance. Waves stay anchored to the map.
bool WaterColor(float3 rgb)
{
    return rgb.b > max(rgb.r, rgb.g) * 1.09 && rgb.b - rgb.r > 0.012;
}

float4 ShowWaterDepthMap(VeraPixel input) : SV_Target
{
    if (abs(input.local.x - 0.5) + abs(input.local.y - 0.5) > 0.5)
        discard;
    float2 p = input.position.xy;
    float4 base = VeraSampleColor(p);
    if (!WaterColor(base.rgb))
        discard;

    float2 world = p / VeraCamera.z + VeraCamera.xy;
    float time = VeraTargetTime.z;
    float depth = input.params.x;
    float ripple = sin(dot(world, float2(0.092, 0.21)) + time * 2.4);
    float crosswave = sin(dot(world, float2(-0.14, 0.073)) - time * 1.7);
    float2 offset = float2(ripple, crosswave) * VeraCamera.z * (0.8 + depth);
    float3 refracted = VeraSampleColor(p + offset).rgb;
    if (!WaterColor(refracted))
        refracted = base.rgb;
    float3 tint = lerp(float3(0.055, 0.15, 0.19), float3(0.025, 0.057, 0.16), depth);
    float highlight = pow(saturate(0.5 + 0.25 * (ripple + crosswave)), 6) * 0.095;
    return float4(lerp(refracted, tint, 0.24) + highlight * float3(0.6, 0.85, 1.0), base.a);
}
