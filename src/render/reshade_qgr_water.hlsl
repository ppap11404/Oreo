#include "water.hlsl"

[[vk::binding(0, 2)]] Texture2D<float4> QgrWave;
[[vk::binding(1, 2)]] Texture2D<float4> QgrSky;
[[vk::binding(2, 2)]] SamplerState QgrRepeat;
[[vk::binding(3, 2)]] cbuffer QgrWaterPreset
{
    float4 QgrWaveParams; // magnification, wave speed divisor in ms, sigma, sRGB target
    float4 QgrLand;      // shallow color, maximum shallow blend
    float4 QgrDeep;      // deep color, diffuse gain
    float4 QgrSpec;      // exponent, reflection gain, map shoreline flag, reserved
};

float QgrWeight(float offset)
{
    float normalized = offset / QgrWaveParams.z;
    return exp(-0.5 * normalized * normalized);
}

bool QgrInViewport(int2 pixel)
{
    int2 lo = int2(VeraViewport.xy);
    return all(pixel >= lo) && all(pixel < lo + int2(VeraViewport.zw));
}

// Keep RGB for the vertical pass and use alpha for the first axis of the
// QGR shoreline filter. Dry pixels can carry coverage from neighboring water.
float4 QgrWaterHorizontal(VeraPixel input) : SV_Target
{
    int2 pixel = int2(input.position.xy);
    float covered = 0.0;
    float total = 0.0;
    [unroll]
    for (int offset = -10; offset <= 10; offset += 2)
    {
        int2 tap = pixel + int2(int(round(offset * VeraCamera.z)), 0);
        if (QgrInViewport(tap))
        {
            float weight = QgrWeight(offset);
            covered += weight * float(IsWater(tap));
            total += weight;
        }
    }
    return float4(VeraColor.Load(int3(pixel, 0)).rgb, covered / max(total, 1e-6));
}

float3 QgrNormal(float2 uv)
{
    float3 sample = QgrWave.SampleLevel(QgrRepeat, uv, 0).rgb;
    return float3(sample.xy * 2.0 - 1.0, sample.z);
}

float3 QgrWaves(float2 world)
{
    float2 uv = world / float2(512.0, 256.0);
    float time = VeraTargetTime.z * 1000.0 / QgrWaveParams.y;
    float2 drift = float2(1.0, 0.5773502692) * time;
    float scale = QgrWaveParams.x;
    float3 normal =
          QgrNormal((uv + drift) / scale)
        + QgrNormal((uv + drift * float2(0.85, -0.44) * 1.63) / (scale * 0.74))
        + QgrNormal((uv + drift * float2(-0.72, -0.43) * 0.55) / (scale * 1.43))
        + QgrNormal((uv + drift * float2(-0.37, 0.99) * 2.61) / (scale * 2.35));
    normal.xy = float2(normal.y - normal.x, normal.x + normal.y) * 0.7071067812;
    return normalize(normal);
}

float3 ToEncodedRgb(float3 linear_color)
{
    return lerp(linear_color * 12.92, 1.055 * pow(max(linear_color, 0.0), 1.0 / 2.4) - 0.055,
                step(0.0031308, linear_color));
}

float3 ToLinearRgb(float3 encoded)
{
    return lerp(encoded / 12.92, pow((encoded + 0.055) / 1.055, 2.4),
                step(0.04045, encoded));
}

float4 QgrWaterVertical(VeraPixel input) : SV_Target
{
    int2 pixel = int2(input.position.xy);
    if (!IsWater(pixel))
        discard;
    float covered = 0.0;
    float total = 0.0;
    [unroll]
    for (int offset = -10; offset <= 10; offset += 2)
    {
        int2 tap = pixel + int2(0, int(round(offset * VeraCamera.z)));
        if (QgrInViewport(tap))
        {
            float weight = QgrWeight(offset);
            covered += weight * VeraColor.Load(int3(tap, 0)).a;
            total += weight;
        }
    }
    float coverage = saturate(covered / max(total, 1e-6));
    // The shore distance travels with the terrain mask. Coverage still
    // softens the reflection at the pixel boundary.
    float shallow = 1.0 - coverage;
    if (QgrSpec.z != 0.0)
        shallow = 1.0 - smoothstep(0.0, 1.0, WaterMask.Load(int3(pixel, 0)).g);
    float2 world = input.position.xy / VeraCamera.z + VeraCamera.xy;
    float3 normal = QgrWaves(world);
    float3 view = normalize(float3(1.0, 1.0, 0.8164965809));
    float3 reflected = reflect(float3(0.0, 0.0, -1.0), normal);
    float specular = pow(max(dot(reflected, view), 0.0), QgrSpec.x);
    float2 field_uv = (input.position.xy - VeraViewport.xy) / VeraViewport.zw;
    float3 sky = QgrSky.SampleLevel(QgrRepeat, field_uv * float2(0.5, 1.0), 0).rgb;

    float3 color = VeraColor.Load(int3(pixel, 0)).rgb;
    if (QgrWaveParams.w != 0.0)
        color = ToEncodedRgb(color);
    color = lerp(color, QgrLand.rgb, shallow * QgrLand.a);
    color *= lerp(QgrDeep.rgb, 1.0, shallow);
    color *= QgrDeep.a * max(normal.z, 0.0);
    color += QgrSpec.y * sky * specular * coverage;
    color = saturate(color);
    if (QgrWaveParams.w != 0.0)
        color = ToLinearRgb(color);
    return float4(color, 1.0);
}
