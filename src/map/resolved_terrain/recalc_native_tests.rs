// Included inside resolved_terrain::tests to share its real TMP/loader fixture.
// Native outputs: tools/spatial_oracle/terrain_recalc, original47D2B0 and callees.

/// Real resident TMP input matching the original bridge-constructor fixture.
/// Kept with the loader fixture so sim tests don't duplicate asset construction.
pub fn bridge_constructor_terrain() -> ResolvedTerrainGrid {
    let theater = synthetic_theater_from_ini(
        b"[TileSet0000]\nTilesInSet=1\nFileName=source\nSetName=Plain\n",
    );
    let tmp = gsi_04_02_last_tiles_tmp_bytes(11, [0; 3], [0; 3]);
    let (_directory, assets) = gsi_04_02_asset_manager_with_loose_tmps(&[("source01.tem", &tmp)]);
    let rules = TerrainRules::from_ini(&IniFile::from_str(
        "[Clear]\nWheel=100%\n[Road]\nWheel=100%\n",
    ));
    let cells = (0..33)
        .flat_map(|y| {
            (0..33).map(move |x| {
                let mut cell = make_test_cell(x, y);
                cell.final_tile_index = 0;
                cell.final_sub_tile = 0;
                cell.level = 6;
                cell
            })
        })
        .collect();
    let mut grid = ResolvedTerrainGrid::from_cells(33, 33, cells);
    grid.native_allocated = Some(
        (0..33)
            .flat_map(|y| (0..33).map(move |x| (12..=20).contains(&x) && (12..=20).contains(&y)))
            .collect::<Vec<_>>()
            .into(),
    );
    grid.bridge_recalc_catalog = Some(Arc::new(BridgeRecalcCatalog::for_tiles(
        &theater,
        &assets,
        &rules,
        false,
        0,
        [0],
    )));
    grid
}

/// Real resident inputs for bridge_hierarchy's original586990/Recalc corpus.
/// Tile2 is invalid against the two-entry registry; tile0 has the supplied
/// slope used by the second-pass admission discriminator. No Recalc substitute.
pub fn install_bridge_batch_test_catalog(grid: &mut ResolvedTerrainGrid, slope: bool) {
    install_repair_test_catalog(grid, (11, u8::from(slope)), (11, 0), true);
}

pub fn install_ordinary_repair_test_catalog(grid: &mut ResolvedTerrainGrid) {
    install_repair_test_catalog(grid, (11, 0), (11, 0), false);
}

/// Bind the supplied empty IsoTileType array from the Jumpjet native fixture.
/// Its Cell+38=0 is unregistered, so original Recalc47D2B0 reads Clear land
/// through the supplied retail TerrainRules. No TMP metadata is substituted.
pub fn install_no_registered_tiles_test_catalog(
    grid: &mut ResolvedTerrainGrid,
    rules: &TerrainRules,
) {
    let theater = synthetic_theater_from_ini(b"");
    assert_eq!(theater.lookup.len(), 0);
    let (_directory, assets) = gsi_04_02_asset_manager_with_loose_tmps(&[]);
    grid.bridge_recalc_catalog = Some(Arc::new(BridgeRecalcCatalog::for_tiles(
        &theater,
        &assets,
        rules,
        false,
        0,
        [],
    )));
}

/// Sparse physical TMP headers for supplied-state native587410 comparisons.
/// Use the production registered-file reader; no query-origin substitution.
pub fn install_bridge_query_test_catalog(grid: &mut ResolvedTerrainGrid, width: u8, tiles: &[u16]) {
    let theater = synthetic_theater_from_ini(
        b"[TileSet0000]\nTilesInSet=1\nFileName=source\nSetName=Plain\n",
    );
    let mut tmp = vec![0u8; 16 + usize::from(width) * 4];
    tmp[0..4].copy_from_slice(&u32::from(width).to_le_bytes());
    tmp[4..8].copy_from_slice(&1u32.to_le_bytes());
    tmp[8..12].copy_from_slice(&60u32.to_le_bytes());
    tmp[12..16].copy_from_slice(&30u32.to_le_bytes());
    let (_directory, assets) = gsi_04_02_asset_manager_with_loose_tmps(&[("source01.tem", &tmp)]);
    let rules = TerrainRules::from_ini(&IniFile::from_str("[Clear]\nFoot=100%\n"));
    let mut catalog = BridgeRecalcCatalog::for_tiles(&theater, &assets, &rules, false, 0, [0]);
    for &tile in tiles {
        catalog = catalog.with_fixture_files(tile, &assets, &["source01.tem"], [0; 64]);
    }
    grid.bridge_recalc_catalog = Some(Arc::new(catalog));
}

/// The ordinary catalog with a Tunnel tile1 (TMP terrain type 5): a Cell on it
/// keeps Cell+EC = Tunnel through the Recalc(-1) its Mark runs.
pub fn install_tunnel_repair_test_catalog(grid: &mut ResolvedTerrainGrid) {
    install_repair_test_catalog(grid, (11, 0), (5, 0), false);
}

/// The ordinary catalog with a Water tile1 (TMP terrain type 9): a Cell on it
/// keeps LandType Water through the Recalc(-1) a Mark runs.
pub fn install_water_repair_test_catalog(grid: &mut ResolvedTerrainGrid) {
    install_repair_test_catalog(grid, (11, 0), (9, 0), false);
}

/// Clear ground (TMP terrain type 0) for scenes whose native map is Clear:
/// tile0 is flat and tile1 has ramp type `ramp`, so the Recalc(-1) a Mark
/// runs keeps a Cell's Clear land and a ramp on tile1.
pub fn install_clear_test_catalog(grid: &mut ResolvedTerrainGrid, ramp: u8) {
    install_repair_test_catalog(grid, (0, 0), (0, ramp), false);
}

/// The catalog depends only on these inputs and carries a supplied selector
/// table, so the grids share one copy per test process: building it writes
/// and loads a loose archive stack. Each tile is its TMP terrain type and
/// ramp type.
fn install_repair_test_catalog(
    grid: &mut ResolvedTerrainGrid,
    first: (u8, u8),
    second: (u8, u8),
    wheel_only: bool,
) {
    grid.bridge_recalc_catalog = crate::test_fixture::once_per_process(
        ("repair test catalog", first, second, wheel_only),
        || Some(Arc::new(repair_test_catalog(first, second, wheel_only))),
    );
}

fn repair_test_catalog(
    (first_terrain, first_ramp): (u8, u8),
    (second_terrain, second_ramp): (u8, u8),
    wheel_only: bool,
) -> BridgeRecalcCatalog {
    let theater = synthetic_theater_from_ini(
        b"[TileSet0000]\nTilesInSet=2\nFileName=source\nSetName=Plain\n",
    );
    let mut first = gsi_04_02_last_tiles_tmp_bytes(first_terrain, [0; 3], [0; 3]);
    first[62] = first_ramp;
    let mut second = gsi_04_02_last_tiles_tmp_bytes(second_terrain, [0; 3], [0; 3]);
    second[62] = second_ramp;
    let (_directory, assets) = gsi_04_02_asset_manager_with_loose_tmps(&[
        ("source01.tem", &first),
        ("source02.tem", &second),
    ]);
    let rules_text: String = crate::rules::terrain_rules::LandType::ALL
        .iter()
        .take(9)
        .map(|land| format!("[{}]\n{}", land.section_name(),if wheel_only {"Wheel=100%\n"} else {"Foot=100%\nTrack=100%\nWheel=100%\nFloat=100%\nHover=100%\nAmphibious=100%\nFloatBeach=100%\nBuildable=yes\n"}))
        .collect();
    let rules = TerrainRules::from_ini(&IniFile::from_str(&rules_text));
    BridgeRecalcCatalog::for_tiles(&theater, &assets, &rules, false, 0, [0, 1])
        // Live publication also refreshes presentation for the invalid
        // tile's clear fallback. Its single file always selects variant0;
        // supply the initialized process table required by that path.
        .with_fixture_files(0, &assets, &["source01.tem"], [0; 64])
}

#[test]
fn resident_recalc_distinguishes_uncached_unavailable_and_native_sparse() {
    let theater =
        synthetic_theater_from_ini(b"[TileSet0000]\nTilesInSet=5\nFileName=tile\nSetName=Plain\n");
    let valid = gsi_04_02_last_tiles_tmp_bytes(11, [0; 3], [0; 3]);
    let mut sparse = valid.clone();
    sparse[16..20].copy_from_slice(&0u32.to_le_bytes());
    let (_directory, assets) = gsi_04_02_asset_manager_with_loose_tmps(&[
        ("tile01.tem", &valid),
        ("tile02.tem", &sparse),
        ("tile04.tem", &[0; 4]),
    ]);
    let rules = TerrainRules::from_ini(&IniFile::from_str("[Clear]\nWheel=100%\n"));
    let catalog = Arc::new(BridgeRecalcCatalog::for_tiles(
        &theater,
        &assets,
        &rules,
        false,
        0,
        0..4,
    ));
    assert_eq!(
        catalog.metadata(0, 0).unwrap().unwrap().subtile_entry_valid,
        Some(true)
    );
    for (tile, sub) in [(0, 1), (0, 255), (1, 0)] {
        let metadata = catalog.metadata(tile, sub).unwrap().unwrap();
        assert!(metadata.tmp_file_valid);
        assert_eq!(metadata.subtile_entry_valid, Some(false));
    }
    for tile in [2, 3] {
        assert!(matches!(
            catalog.metadata(tile, 0),
            Err(BridgeRecalcCatalogError::Unavailable { .. })
        ));
    }
    assert!(matches!(
        catalog.metadata(4, 0),
        Err(BridgeRecalcCatalogError::Uncached { tile: 4 })
    ));
    for tile in [-1, 5, 0xFFFF, i32::MAX] {
        assert!(catalog.metadata(tile, 0).unwrap().is_none());
    }
    for tile in [2, 3, 4] {
        assert_resident_source_rejection_preserves_cell(catalog.clone(), tile);
    }
}

fn assert_resident_source_rejection_preserves_cell(catalog: Arc<BridgeRecalcCatalog>, tile: i32) {
    let registry = OverlayTypeRegistry::from_ini(
        &IniFile::from_str(
            "[Road]\nWheel=37%\n[OverlayTypes]\n0=EARLY\n\
             [EARLY]\nLand=Road\nNoUseTileLandType=yes\n",
        ),
        None,
    );
    let mut cell = make_test_cell(0, 0);
    cell.final_tile_index = tile;
    let mut grid = ResolvedTerrainGrid::from_cells(1, 1, vec![cell]);
    grid.bridge_recalc_catalog = Some(catalog);
    let before = DynamicTerrainCellState::capture(&grid.cells[0]);
    assert!(matches!(
        grid.recalc_resident_bridge_cell(
            0,
            FinalizedOverlayCell::from_parts(0, 0),
            2,
            &registry,
            None,
        ),
        Err(LoadCellRecalcError::ResidentInput(_))
    ));
    assert_eq!(
        DynamicTerrainCellState::capture(&grid.cells[0]),
        before,
        "rejected early-overlay source {tile} must leave the live cell unchanged"
    );
}

#[test]
fn repair_tile_queries_use_registered_names_and_live_index_validity() {
    let grid = bridge_constructor_terrain();
    assert_eq!(grid.current_tile_dimensions(0).unwrap(), (1, 1));
    assert!(grid.current_tile_dimensions(-1).is_err());
    assert!(grid.current_tile_dimensions(1).is_err());
    assert_eq!(
        grid.resolve_registered_tile_name("SOURCE01").unwrap(),
        Some(0)
    );
    assert_eq!(
        grid.resolve_registered_tile_name("source01.tem").unwrap(),
        None
    );
    assert_eq!(grid.resolve_registered_tile_name("absent").unwrap(), None);
    assert!(!grid.tile_allows_morph_placement(0).unwrap());
    assert!(grid.tile_allows_morph_placement(-1).unwrap());
    assert!(grid.tile_allows_morph_placement(1).unwrap());
    assert!(grid.tile_allows_morph_placement(0xffff).unwrap());
}

/// A save can cache a variant this session registered no TMP file for. Both
/// save-load readers keep the save and use the pristine file.
#[test]
fn saved_variant_beyond_registered_files_restores_with_first_file() {
    let mut grid = bridge_constructor_terrain();
    let index = grid.index(16, 16).unwrap();
    grid.cells[index].variant = 3;
    grid.refresh_saved_cell_presentation(index)
        .expect("the saved cell restores");
    assert_eq!(grid.cells[index].variant, 0);

    grid.cells[index].variant = 3;
    let catalog = grid.bridge_recalc_catalog.clone().unwrap();
    grid.bind_saved_damaged_radar(&catalog)
        .expect("the saved baseline binds");
}

#[test]
fn recalc_resident_bridge_cell_is_noop_matches_fixed_point_and_clone() {
    let mut grid = bridge_constructor_terrain();
    let registry = OverlayTypeRegistry::empty();
    let overlay = FinalizedOverlayCell::default();
    let interior = grid.index(16, 16).unwrap();
    let edge = grid.index(12, 12).unwrap();

    // Edge of allocated 12..=20 diamond touches shared_cell_dummy: never clean.
    assert!(
        !grid.recalc_resident_bridge_cell_is_noop(edge, overlay, &registry, None),
        "edge cell touching shared_cell_dummy must not report recalc no-op"
    );

    // Reconcile interior cell once; afterwards read-only check must report no-op,
    // remain identical across Clone (where transient memo resets), and flip to
    // false if the cell diverges from its reconciled state.
    grid.recalc_resident_bridge_cell(interior, overlay, -1, &registry, None)
        .expect("reconcile interior cell");
    assert!(
        grid.recalc_resident_bridge_cell_is_noop(interior, overlay, &registry, None),
        "reconciled interior cell must report recalc no-op"
    );
    let cloned = grid.clone();
    assert!(
        cloned.recalc_resident_bridge_cell_is_noop(interior, overlay, &registry, None),
        "clone with cold TrackRecalcClean must return identical read-only no-op answer"
    );
    grid.cells[interior].slope_type = 5;
    assert!(
        !grid.recalc_resident_bridge_cell_is_noop(interior, overlay, &registry, None),
        "mutated cell must immediately report recalc needed"
    );
}
