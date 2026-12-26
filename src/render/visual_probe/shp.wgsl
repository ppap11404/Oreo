fn probe_covered(v: VertexOutput) -> bool {
    let index=textureLoad(source_indices,source_texel(v.uv),0).r;
    let color=sampled_source_color(v.uv,index,v.source_palette);
    return !source_alpha_hidden(color.a) && v.alpha>0.;
}
