use super::*;

fn row(index: usize) -> GridLine {
    let mut line = GridLine::new(20);
    assert!(line.write_plain_ascii_run(0, format!("{index}").as_bytes()));
    line
}

#[test]
fn large_history_uses_small_row_blocks_and_releases_them_on_clear() {
    let mut rows: HistoryRows = (0..100_000).map(row).collect();
    assert_eq!(rows.len(), 100_000);
    assert!(rows.blocks.len() > 1);
    for block in &rows.blocks {
        assert!(block.capacity() * std::mem::size_of::<GridLine>() < 128 * 1024);
    }
    assert!(rows.blocks.capacity() * std::mem::size_of::<VecDeque<GridLine>>() < 128 * 1024);
    for index in [0, 255, 256, 257, 99_999] {
        assert_eq!(rows.get(index).unwrap().render_text(), index.to_string());
    }
    rows.clear();
    assert!(rows.is_empty());
    assert_eq!(rows.blocks.capacity(), 0);
}

#[test]
fn mutations_match_a_flat_deque_across_partial_block_boundaries() {
    let mut rows = HistoryRows::new();
    let mut flat = VecDeque::new();
    let mut random = 276_u64;
    for index in 0..4_000 {
        let line = row(index);
        rows.push_back(line.clone());
        flat.push_back(line);
    }
    for index in 4_000..12_000 {
        random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
        match random % 5 {
            0 => assert_eq!(rows.pop_front(), flat.pop_front()),
            1 => assert_eq!(rows.pop_back(), flat.pop_back()),
            2 if !flat.is_empty() => {
                let at = (random >> 32) as usize % flat.len();
                assert_eq!(rows.remove(at), flat.remove(at));
            }
            _ => {
                let line = row(index);
                rows.push_back(line.clone());
                flat.push_back(line);
            }
        }
        assert_eq!(rows.len(), flat.len());
        assert!(rows.iter().eq(flat.iter()));
        assert!(rows.iter().rev().eq(flat.iter().rev()));
        assert_eq!(rows, flat.iter().cloned().collect());
        if !flat.is_empty() {
            let at = flat.len() / 2;
            assert_eq!(rows.get(at), flat.get(at));
            assert!(rows.range(at..).eq(flat.range(at..)));
        }
    }
    for line in rows.iter_mut() {
        line.clear(crate::input::COLOUR_DEFAULT);
    }
    assert!(rows.iter().all(|line| line.render_text().is_empty()));
    while !flat.is_empty() {
        rows.pop_front();
        flat.pop_front();
    }
    assert!(rows.is_empty());
    assert!(rows.get(0).is_none());
    assert!(rows.pop_front().is_none());
    assert!(rows.pop_back().is_none());
    assert!(rows.remove(0).is_none());
}
