#ifndef VERA_RESHADE_HLSLI
#define VERA_RESHADE_HLSLI

[[vk::binding(0, 0)]] Texture2D<float4> VeraColor;
[[vk::binding(1, 0)]] cbuffer VeraFrame
{
    float4 VeraTargetTime; // Composition width, height, game clock in seconds, reserved.
    float4 VeraViewport;   // Battlefield x, y, width, height in composition pixels.
    float4 VeraCamera;     // Camera origin in world pixels, zoom, reserved.
};
[[vk::binding(2, 0)]] SamplerState VeraLinearClamp;

struct VeraPixel
{
    float4 position : SV_Position;
    [[vk::location(0)]] float2 local : TEXCOORD0;
    [[vk::location(1)]] nointerpolation float4 args : TEXCOORD1;
    [[vk::location(2)]] nointerpolation float4 params : TEXCOORD2;
};

float4 VeraSampleColor(float2 pixel)
{
    float2 lo = VeraViewport.xy + 0.5;
    float2 hi = lo + VeraViewport.zw - 1.0;
    return VeraColor.SampleLevel(VeraLinearClamp, clamp(pixel, lo, hi) / VeraTargetTime.xy, 0);
}

#endif
