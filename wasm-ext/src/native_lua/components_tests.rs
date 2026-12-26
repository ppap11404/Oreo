use super::*;

#[test]
fn gameplay_component_slot_generation_paging_and_field_projection() {
    let mut db = Components::default();
    for i in (1..=290).rev() {
        assert_eq!(db.request([1, 1, i, 3, 0], &[1, -i]), Ok(vec![1]));
    }
    let other = 1 + (1 << 32);
    db.request([1, 1, other, 9, 0], &[0]).unwrap();
    db.request([1, 1, other, 3, 0], &[2, -44]).unwrap();
    db.request([1, 2, 1, 3, 0], &[7]).unwrap();
    assert_eq!(db.request([5, 1, 0, 0, 12], &[9, 3]), Ok(vec![256]));
    assert_eq!(db.request([5, 1, 256, 0, 12], &[9, 3]), Ok(vec![0, other]));
    assert_eq!(db.request([5, 1, 0, 0, 3], &[3]), Ok(vec![3, 1, 2, 3]));
    assert_eq!(
        db.request([8, 1, 0, 3, 2], &[7, other, 500, 7]),
        Ok(vec![1, -7, 1, -44, 0, 0, 1, -7])
    );
    assert_eq!(db.request([1, 1, 1, 3, 0], &[25]), Err(BAD_REQUEST));
    assert_eq!(db.request([6, 1, 1, 0, 0], &[]), Ok(vec![1]));
    assert_eq!(db.request([2, 1, other, 3, 0], &[]), Ok(vec![2, -44]));
    assert_eq!(db.request([2, 2, 1, 3, 0], &[]), Ok(vec![7]));
    assert_eq!(db.request([9, 1, 0, 0, 0], &[]), Ok(vec![]));
    assert_eq!((db.rows, db.words), (1, 1));
}

#[test]
fn gameplay_component_quota_and_no_partial_mutation() {
    let mut db = Components::default();
    assert_eq!(db.request([1, 1, 0, 1, 0], &[1]), Err(BAD_REQUEST));
    assert_eq!(db.request([1, 1, 1 << 47, 1, 0], &[1]), Err(BAD_REQUEST));
    assert_eq!(db.request([1, 0, 1, 1, 0], &[1]), Err(BAD_REQUEST));
    assert_eq!(db.request([1, 1, 1, 1, 0], &[1; 17]), Err(BAD_REQUEST));
    let mut scratch = [0; 8192];
    assert_eq!(
        db.dispatch(&[1, 1, 1, 1, 0, 1, 0, 0], &mut scratch, &mut 1),
        None
    );
    assert_eq!(db.rows, 0);
    db.request([1, 1, 3, 5, 0], &[1]).unwrap();
    db.rows = MAX_ROWS;
    assert_eq!(db.request([1, 1, 3, 5, 0], &[9]), Ok(vec![0]));
    assert_eq!(db.request([1, 1, 3, 4, 0], &[1]), Err(LIMIT));
    assert_eq!(db.request([2, 1, 3, 5, 0], &[]), Ok(vec![9]));
    assert_eq!(db.request([7, 1, 0, 0, 0], &[]), Ok(vec![1, 1, 1]));
}

#[test]
fn gameplay_component_native_schedule_bounded_sorted_and_reschedulable() {
    let mut db = Components::default();
    for id in (1..=MAX_AGENTS as i64).rev() {
        db.request([10, 1, id, 0, 13], &[]).unwrap();
    }
    assert_eq!(db.request([10, 1, 9001, 0, 14], &[]), Err(LIMIT));
    db.request([10, 1, 7, 0, 3], &[]).unwrap();
    db.request([10, 1, 8, 0, 4], &[]).unwrap();
    db.request([10, 2, 7, 0, 7], &[]).unwrap();
    db.request([11, 1, 2, 0, 0], &[]).unwrap();
    assert_eq!(db.request([12, 1, 2, 0, 5], &[]), Ok(Vec::new()));
    assert_eq!(db.request([13, 1, 0, 0, 0], &[]), Ok(vec![4095, 3]));
    assert_eq!(
        db.request([12, 1, 14, 0, 3], &[]),
        Ok(vec![7, 3, 8, 4, 1, 13])
    );
    assert_eq!(
        db.request([12, 1, 14, 0, 5], &[]),
        Ok(vec![3, 13, 4, 13, 5, 13, 6, 13, 9, 13])
    );
    db.request([9, 1, 0, 0, 0], &[]).unwrap();
    assert_eq!(db.request([13, 1, 0, 0, 0], &[]), Ok(vec![0, -1]));
    assert_eq!(db.request([12, 2, 14, 0, 1], &[]), Ok(vec![7, 7]));
}

#[test]
fn gameplay_component_batch_commit_has_no_partial_writes() {
    let mut db = Components::default();
    for id in [11, 22] {
        db.request([1, 1, id, 8, 0], &[90, 3]).unwrap();
    }
    let apply = [14, 1, 0, 8, 2];
    assert_eq!(db.request(apply, &[11, 10, 33, 20]), Ok(vec![0]));
    assert_eq!(db.request(apply, &[11, 10, 11, 30]), Err(BAD_REQUEST));
    assert_eq!(db.request([2, 1, 11, 8, 0], &[]), Ok(vec![90, 3]));
    assert_eq!(db.request(apply, &[22, 12, 11, -9]), Ok(vec![1]));
    assert_eq!(
        db.request([8, 1, 0, 8, 2], &[11, 22]),
        Ok(vec![1, -9, 1, 12])
    );
    assert_eq!(db.request([7, 1, 0, 0, 0], &[]), Ok(vec![2, 2, 4]));
}

#[test]
fn gameplay_component_all_page_boundaries_are_exclusive_even_on_an_exact_final_page() {
    let mut db = Components::default();
    let mut ids = vec![];
    for i in 1..=512 {
        let id = 3 * i + 77;
        ids.push(id);
        db.request([1, 1, id, 1, 0], &[i]).unwrap();
        if i % 32 == 0 {
            db.request([1, 1, id, 2, 0], &[1]).unwrap();
        }
    }
    for n in [1, 2, 3, 7, 8, 12, 16, 64, 127, 128, 256] {
        for cols in [vec![], vec![1], vec![2], vec![1, 2], vec![3]] {
            let expected: Vec<_> = ids
                .iter()
                .enumerate()
                .filter_map(|(i, &id)| {
                    (!cols.contains(&3) && (!cols.contains(&2) || (i + 1) % 32 == 0)).then_some(id)
                })
                .collect();
            let mut actual = vec![];
            let mut after = 0;
            loop {
                let page = db.request([5, 1, after, 0, n], &cols).unwrap();
                assert!(page.len() <= n as usize + 1);
                actual.extend_from_slice(&page[1..]);
                if page[0] == 0 {
                    break;
                }
                assert!(page[0] > after && page[0] < *ids.last().unwrap());
                after = page[0];
            }
            assert_eq!(actual, expected, "{cols:?} with page size {n}");
        }
    }
}
