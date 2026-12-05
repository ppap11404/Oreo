#include "vera_reshade.hlsli"

[[vk::binding(0, 1)]] Texture2D<float4> QgrAux;
[[vk::binding(1, 1)]] SamplerState QgrRepeat;
[[vk::binding(2, 1)]] Texture2D<uint> QgrIndices;

float4 CloudMapMag(VeraPixel input) : SV_Target
{
    const float2 direction = float2(1, 0.57735027);
    const float2 mapSize = float2(512, 256);
    const float magnification = 5.288999;
    float2 world = input.position.xy / VeraCamera.z + VeraCamera.xy;
    float2 uv = (world / mapSize + direction * (VeraTargetTime.z / 30.0)) / magnification;
    float3 cloud = QgrAux.SampleLevel(QgrRepeat, uv, 0).rgb;

    // Pull only the bright side of the cloud image along the sunlight axis.
    // The directional taps fold QGR's repeated cloud light passes together.
    const float2 ray = float2(0.5, 0.8660254) / (mapSize * magnification);
    float3 shafts = 0;
    [unroll]
    for (int i = 1; i <= 8; ++i)
    {
        float3 light = QgrAux.SampleLevel(QgrRepeat, uv + ray * (i * 7.0), 0).rgb;
        shafts += max(light - 0.5, 0.0) * ((9.0 - i) / 36.0);
    }
    float3 factor = 1.0 + (2.0 * cloud - 1.0 + shafts * 0.55) * 0.361999;
    float4 scene = VeraSampleColor(input.position.xy);
    return float4(scene.rgb * factor, scene.a);
}

float4 IndexedEmit(VeraPixel input) : SV_Target
{
    float2 halfSize = ceil(VeraTargetTime.xy * 0.5);
    float2 pixel = input.position.xy * VeraTargetTime.xy / halfSize;
    if (any(pixel < VeraViewport.xy) || any(pixel >= VeraViewport.xy + VeraViewport.zw))
        discard;
    uint width, height;
    QgrIndices.GetDimensions(width, height);
    float2 uv = input.args.xy + input.local * input.args.zw;
    int2 texel = min(int2(uv * float2(width, height)), int2(width, height) - 1);
    if (QgrIndices.Load(int3(texel, 0)) == 0)
        discard;

    static const float3 filters[7] = {
        float3(1, 1, 1), float3(3, 0, 0), float3(0, 1, 0), float3(0, 0, 1.15),
        float3(1, 0, 0), float3(0.2, 1, 1), float3(1, 0.2, 1)
    };
    uint index = uint(input.params.y);
    float3 color = VeraSampleColor(pixel).rgb;
    float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
    float3 emission = saturate(lerp(luma.xxx, color, 3.0)) *
                      filters[index < 7 ? index : 0] * (input.params.x / 93.632995);
    return float4(emission, 1.0);
}

float4 Blur(float2 pixel, float2 direction)
{
    float2 halfSize = ceil(VeraTargetTime.xy * 0.5);
    float2 uv = pixel / halfSize;
    float2 stepUv = direction / halfSize;
    // A broad lobe carries distant glow without repeatedly blurring the core.
    static const float distances[4] = { 1.5, 3.5, 7.5, 14.0 };
    static const float weights[4] = { 0.22, 0.105, 0.048, 0.021 };
    float4 bloom = QgrAux.SampleLevel(VeraLinearClamp, uv, 0) * 0.212;
    [unroll]
    for (int i = 0; i < 4; ++i)
    {
        float2 offset = stepUv * distances[i];
        bloom += (QgrAux.SampleLevel(VeraLinearClamp, uv + offset, 0) +
                  QgrAux.SampleLevel(VeraLinearClamp, uv - offset, 0)) * weights[i];
    }
    return bloom;
}

float4 BloomHorizontal(VeraPixel input) : SV_Target
{
    return Blur(input.position.xy, float2(1, 0));
}

float4 BloomVertical(VeraPixel input) : SV_Target
{
    return Blur(input.position.xy, float2(0, 1));
}

float4 IndexedNeoBloom(VeraPixel input) : SV_Target
{
    float2 pixel = input.position.xy;
    float4 scene = VeraSampleColor(pixel);
    float4 bloom = QgrAux.SampleLevel(VeraLinearClamp, pixel / VeraTargetTime.xy, 0);
    float cycle = 0.5 + 0.5 * cos(VeraTargetTime.z * (6.2831853 / 1000.0) + 2.0);
    float terrainLight = lerp(0.749019, 1.0, cycle);
    float3 base = scene.rgb * lerp(terrainLight, 1.0, saturate(bloom.a * 2.0));
    return float4(base + bloom.rgb * 1.435999, scene.a);
}
