// Native executable comparison of the production lookup/playfield owners.
// Entries/fixture limits: tools/spatial_oracle/map_queries.py and
// docs/research/PHASE3_MAP_SPATIAL_NATIVE_COMPARISON_20260910.md.
// Included within cell_rect::tests to share its plain terrain fixture.

#[test]
fn retained_playfield_query_does_not_relookup_a_dummy_alias() {
    use crate::map::cell_index::NativeCellIdentity;
    let terrain = flat_terrain(33, 33);
    let real = terrain.native_cell_identity((11, 10));
    terrain.stamp_dummy_cell_requested_coord(11, 10);
    terrain.test_set_dummy_cell_level_slope(4, 0);
    let before = terrain.shared_cell_dummy().snapshot();
    let bounds = Some(PlayfieldBounds {
        base: 16,
        off_fc: 0,
        off_100: 2,
        off_104: 16,
        off_108: 16,
    });
    // unit_entry_boundary's original578540 calls admit level0 and refuse4
    // here. Retaining the dummy must read its own level, even though a fresh
    // coordinate lookup would select the allocated real Cell instead.
    let query = crate::map::resolved_terrain::NativeCellQuery::canonical(&terrain);
    assert!(retained_cell_is_in_playfield(real, bounds, &query));
    assert!(!retained_cell_is_in_playfield(
        NativeCellIdentity::Dummy,
        bounds,
        &query
    ));
    assert_eq!(terrain.shared_cell_dummy().snapshot(), before);
}
