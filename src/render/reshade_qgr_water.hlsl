#include "water.hlsl"

[[vk::binding(0, 2)]] Texture2D<float4> QgrWave;
[[vk::binding(1, 2)]] Texture2D<float4> QgrSky;
[[vk::binding(2, 2)]] SamplerState QgrRepeat;
[[vk::binding(3, 2)]] cbuffer QgrWaterPreset
{
    float4 QgrWaveParams; // magnification, wave speed divisor in ms, sigma, sRGB target
    float4 QgrLand;      // shallow color, maximum shallow blend
    float4 QgrDeep;      // deep color, diffuse gain
    float4 QgrSpec;      // exponent, sky reflection gain, map shoreline flag, shore reflection gain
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

float QgrTerrainClass(int2 pixel)
{
    if (!QgrInViewport(pixel))
        return 0.0;
    return WaterMask.Load(int3(pixel, 0)).r;
}

bool QgrDry(float terrainClass)
{
    return terrainClass > 0.125 && terrainClass < 0.5;
}

float3 QgrBlurDryHorizontal(int2 pixel)
{
    float3 color = 0;
    float total = 0;
    [unroll]
    for (int i = -2; i <= 2; ++i)
    {
        int2 tap = pixel + int2(int(round(i * 4.0 * VeraCamera.z)), 0);
        if (QgrDry(QgrTerrainClass(tap)))
        {
            float weight = i == 0 ? 6.0 : (abs(i) == 1 ? 4.0 : 1.0);
            color += weight * VeraColor.Load(int3(tap, 0)).rgb;
            total += weight;
        }
    }
    return color / max(total, 1e-6);
}

// Water keeps its RGB. Visible dry terrain can store the first axis of the
// reflection blur in RGB. Alpha still carries the QGR water coverage.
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
    float3 color = VeraColor.Load(int3(pixel, 0)).rgb;
    if (QgrSpec.w > 0.0 && QgrDry(QgrTerrainClass(pixel)))
        color = QgrBlurDryHorizontal(pixel);
    return float4(color, covered / max(total, 1e-6));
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

// Walk upward through visible water to the first bank. Refine the coarse
// hit in screen pixels so the mirrored surface starts on the actual shore.
int QgrUpperBank(int2 pixel)
{
    int nearY = pixel.y;
    [loop]
    for (int step = 6; step <= 42; step += 6)
    {
        int farY = pixel.y - int(round(step * VeraCamera.z));
        float terrainClass = QgrTerrainClass(int2(pixel.x, farY));
        if (terrainClass <= 0.125)
            return -1;
        if (QgrDry(terrainClass))
        {
            [loop]
            while (nearY - farY > 1)
            {
                int midY = (nearY + farY) / 2;
                float midClass = QgrTerrainClass(int2(pixel.x, midY));
                if (midClass <= 0.125)
                    return -1;
                if (QgrDry(midClass))
                    farY = midY;
                else
                    nearY = midY;
            }
            // Skip isolated dry texels in a mixed water tile.
            int inland = max(1, int(round(5.0 * VeraCamera.z)));
            return QgrDry(QgrTerrainClass(int2(pixel.x, farY - inland))) ? farY : -1;
        }
        nearY = farY;
    }
    return -1;
}

float4 QgrShoreReflection(int2 pixel, float3 normal)
{
    int bankY = QgrUpperBank(pixel);
    if (bankY < 0)
        return 0;
    int depth = pixel.y - bankY;
    float distanceWorld = depth / VeraCamera.z;
    float fade = smoothstep(1.0, 8.0, distanceWorld)
               * (1.0 - smoothstep(15.0, 42.0, distanceWorld));
    int reflectedX = pixel.x + int(round(normal.x * 7.0 * VeraCamera.z));
    int reflectedY = bankY - depth;
    float3 color = 0;
    float total = 0;
    [unroll]
    for (int i = -1; i <= 1; ++i)
    {
        int2 tap = int2(reflectedX, reflectedY + int(round(i * 4.0 * VeraCamera.z)));
        if (QgrDry(QgrTerrainClass(tap)))
        {
            float weight = i == 0 ? 2.0 : 1.0;
            color += weight * VeraColor.Load(int3(tap, 0)).rgb;
            total += weight;
        }
    }
    return float4(color / max(total, 1e-6), fade * total * 0.25);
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
    if (QgrSpec.w > 0.0)
    {
        float4 shore = QgrShoreReflection(pixel, normal);
        float3 shoreColor = QgrWaveParams.w != 0.0 ? ToEncodedRgb(shore.rgb) : shore.rgb;
        color = lerp(color, shoreColor * float3(0.55, 0.70, 0.88), QgrSpec.w * shore.a);
    }
    color += QgrSpec.y * sky * specular * coverage;
    color = saturate(color);
    if (QgrWaveParams.w != 0.0)
        color = ToLinearRgb(color);
    return float4(color, 1.0);
}
