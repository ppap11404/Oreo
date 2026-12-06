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
