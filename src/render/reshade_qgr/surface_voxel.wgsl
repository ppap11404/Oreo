fn surface_rect(v: VertexOutput) -> vec2f { return v.rect_top_height; }
fn normal_uv(v: VertexOutput) -> vec2f {
    if (v.fx_flags & 128u) != 0u && v.world_pos.y >= v.sinking_row { discard; }
    return v.atlas_uv;
}
