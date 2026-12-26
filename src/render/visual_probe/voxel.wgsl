fn probe_covered(v: VertexOutput) -> bool {
    if (v.fx_flags & 128u) != 0u && v.world_pos.y >= v.sinking_row { return false; }
    return v.alpha>0. && voxel_byte(v)!=0u;
}
