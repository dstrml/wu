use std::mem;

use super::*;
use crate::{
    MultiBuffer,
    display_map::{
        fold_map::{FoldMap, FoldOffset, FoldPlaceholder},
        inlay_map::InlayMap,
    },
};
use multi_buffer::MultiBufferOffset;
use rand::{Rng, prelude::StdRng};
use util;

impl TabSnapshot {
    fn expected_collapse_tabs(
        &self,
        chars: impl Iterator<Item = char>,
        column: u32,
        bias: Bias,
    ) -> (u32, u32, u32) {
        let tab_size = self.tab_size.get();

        let mut expanded_bytes = 0;
        let mut expanded_chars = 0;
        let mut collapsed_bytes = 0;
        for c in chars {
            if expanded_bytes >= column {
                break;
            }
            if collapsed_bytes >= self.max_expansion_column {
                break;
            }

            if c == '\t' {
                let tab_len = tab_size - (expanded_chars % tab_size);
                expanded_chars += tab_len;
                expanded_bytes += tab_len;
                if expanded_bytes > column {
                    expanded_chars -= expanded_bytes - column;
                    return match bias {
                        Bias::Left => (collapsed_bytes, expanded_chars, expanded_bytes - column),
                        Bias::Right => (collapsed_bytes + 1, expanded_chars, 0),
                    };
                }
            } else {
                expanded_chars += 1;
                expanded_bytes += c.len_utf8() as u32;
            }

            if expanded_bytes > column && matches!(bias, Bias::Left) {
                expanded_chars -= 1;
                break;
            }

            collapsed_bytes += c.len_utf8() as u32;
        }

        (
            collapsed_bytes + column.saturating_sub(expanded_bytes),
            expanded_chars,
            0,
        )
    }

    pub fn expected_to_tab_point(&self, input: FoldPoint) -> TabPoint {
        let chars = self.fold_snapshot.chars_at(FoldPoint::new(input.row(), 0));
        let expanded = self.expected_expand_tabs(chars, input.column());
        TabPoint::new(input.row(), expanded)
    }

    fn expected_expand_tabs(&self, chars: impl Iterator<Item = char>, column: u32) -> u32 {
        let tab_size = self.tab_size.get();

        let mut expanded_chars = 0;
        let mut expanded_bytes = 0;
        let mut collapsed_bytes = 0;
        let end_column = column.min(self.max_expansion_column);
        for c in chars {
            if collapsed_bytes >= end_column {
                break;
            }
            if c == '\t' {
                let tab_len = tab_size - expanded_chars % tab_size;
                expanded_bytes += tab_len;
                expanded_chars += tab_len;
            } else {
                expanded_bytes += c.len_utf8() as u32;
                expanded_chars += 1;
            }
            collapsed_bytes += c.len_utf8() as u32;
        }

        expanded_bytes + column.saturating_sub(collapsed_bytes)
    }

    fn expected_to_fold_point(&self, output: TabPoint, bias: Bias) -> (FoldPoint, u32, u32) {
        let chars = self.fold_snapshot.chars_at(FoldPoint::new(output.row(), 0));
        let expanded = output.column();
        let (collapsed, expanded_char_column, to_next_stop) =
            self.expected_collapse_tabs(chars, expanded, bias);
        (
            FoldPoint::new(output.row(), collapsed),
            expanded_char_column,
            to_next_stop,
        )
    }
}

#[gpui::test]
fn test_expand_tabs(cx: &mut gpui::App) {
    let input = "A\tBC\tDEF\tG\tHI\tJ\tK\tL\tM";

    let buffer = MultiBuffer::build_simple(input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (_, tab_snapshot) = TabMap::new(fold_snapshot, 4.try_into().unwrap());

    for (ix, _) in input.char_indices() {
        let fold_point = FoldPoint::new(0, ix as u32);

        assert_eq!(
            tab_snapshot.expected_to_tab_point(fold_point),
            tab_snapshot.fold_point_to_tab_point(fold_point),
            "Failed with fold_point at column {ix}"
        );
    }
}

#[gpui::test]
fn test_collapse_tabs(cx: &mut gpui::App) {
    let input = "A\tBC\tDEF\tG\tHI\tJ\tK\tL\tM";

    let buffer = MultiBuffer::build_simple(input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (_, tab_snapshot) = TabMap::new(fold_snapshot, 4.try_into().unwrap());

    for (ix, _) in input.char_indices() {
        let range = TabPoint::new(0, ix as u32)..tab_snapshot.max_point();

        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.start, Bias::Left),
            tab_snapshot.tab_point_to_fold_point(range.start, Bias::Left),
            "Failed with tab_point at column {ix}"
        );
        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.start, Bias::Right),
            tab_snapshot.tab_point_to_fold_point(range.start, Bias::Right),
            "Failed with tab_point at column {ix}"
        );

        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.end, Bias::Left),
            tab_snapshot.tab_point_to_fold_point(range.end, Bias::Left),
            "Failed with tab_point at column {ix}"
        );
        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.end, Bias::Right),
            tab_snapshot.tab_point_to_fold_point(range.end, Bias::Right),
            "Failed with tab_point at column {ix}"
        );
    }
}

#[gpui::test]
fn test_to_fold_point_panic_reproduction(cx: &mut gpui::App) {
    // This test reproduces a specific panic where to_fold_point returns incorrect results
    let _text = "use macro_rules_attribute::apply;\nuse serde_json::Value;\nuse smol::{\n    io::AsyncReadExt,\n    process::{Command, Stdio},\n};\nuse smol_macros::main;\nuse std::io;\n\nfn test_random() {\n    // Generate a random value\n    let random_value = std::time::SystemTime::now()\n        .duration_since(std::time::UNIX_EPOCH)\n        .unwrap()\n        .as_secs()\n        % 100;\n\n    // Create some complex nested data structures\n    let mut vector = Vec::new();\n    for i in 0..random_value {\n        vector.push(i);\n    }\n    ";

    let text = "γ\tw⭐\n🍐🍗 \t";
    let buffer = MultiBuffer::build_simple(text, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (_, tab_snapshot) = TabMap::new(fold_snapshot, 4.try_into().unwrap());

    // This should panic with the expected vs actual mismatch
    let tab_point = TabPoint::new(0, 9);
    let result = tab_snapshot.tab_point_to_fold_point(tab_point, Bias::Left);
    let expected = tab_snapshot.expected_to_fold_point(tab_point, Bias::Left);

    assert_eq!(result, expected);
}

#[gpui::test(iterations = 100)]
fn test_collapse_tabs_random(cx: &mut gpui::App, mut rng: StdRng) {
    // Generate random input string with up to 200 characters including tabs
    // to stay within the MAX_EXPANSION_COLUMN limit of 256
    let len = rng.random_range(0..=2048);
    let tab_size = NonZeroU32::new(rng.random_range(1..=4)).unwrap();
    let mut input = String::with_capacity(len);

    for _ in 0..len {
        if rng.random_bool(0.1) {
            // 10% chance of inserting a tab
            input.push('\t');
        } else {
            // 90% chance of inserting a random ASCII character (excluding tab, newline, carriage return)
            let ch = loop {
                let ascii_code = rng.random_range(32..=126); // printable ASCII range
                let ch = ascii_code as u8 as char;
                if ch != '\t' {
                    break ch;
                }
            };
            input.push(ch);
        }
    }

    let buffer = MultiBuffer::build_simple(&input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (_, mut tab_snapshot) = TabMap::new(fold_snapshot, 4.try_into().unwrap());
    tab_snapshot.max_expansion_column = rng.random_range(0..323);
    tab_snapshot.tab_size = tab_size;

    for (ix, _) in input.char_indices() {
        let range = TabPoint::new(0, ix as u32)..tab_snapshot.max_point();

        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.start, Bias::Left),
            tab_snapshot.tab_point_to_fold_point(range.start, Bias::Left),
            "Failed with input: {}, with idx: {ix}",
            input
        );
        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.start, Bias::Right),
            tab_snapshot.tab_point_to_fold_point(range.start, Bias::Right),
            "Failed with input: {}, with idx: {ix}",
            input
        );

        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.end, Bias::Left),
            tab_snapshot.tab_point_to_fold_point(range.end, Bias::Left),
            "Failed with input: {}, with idx: {ix}",
            input
        );
        assert_eq!(
            tab_snapshot.expected_to_fold_point(range.end, Bias::Right),
            tab_snapshot.tab_point_to_fold_point(range.end, Bias::Right),
            "Failed with input: {}, with idx: {ix}",
            input
        );
    }
}

#[gpui::test]
fn test_long_lines(cx: &mut gpui::App) {
    let max_expansion_column = 12;
    let input = "A\tBC\tDEF\tG\tHI\tJ\tK\tL\tM";
    let output = "A   BC  DEF G   HI J K L M";

    let buffer = MultiBuffer::build_simple(input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (_, mut tab_snapshot) = TabMap::new(fold_snapshot, 4.try_into().unwrap());

    tab_snapshot.max_expansion_column = max_expansion_column;
    assert_eq!(tab_snapshot.text(), output);

    for (ix, c) in input.char_indices() {
        assert_eq!(
            tab_snapshot
                .chunks(
                    TabPoint::new(0, ix as u32)..tab_snapshot.max_point(),
                    LanguageAwareStyling {
                        tree_sitter: false,
                        diagnostics: false,
                    },
                    Highlights::default(),
                )
                .map(|c| c.text)
                .collect::<String>(),
            &output[ix..],
            "text from index {ix}"
        );

        if c != '\t' {
            let input_point = Point::new(0, ix as u32);
            let output_point = Point::new(0, output.find(c).unwrap() as u32);
            assert_eq!(
                tab_snapshot.fold_point_to_tab_point(FoldPoint(input_point)),
                TabPoint(output_point),
                "to_tab_point({input_point:?})"
            );
            assert_eq!(
                tab_snapshot
                    .tab_point_to_fold_point(TabPoint(output_point), Bias::Left)
                    .0,
                FoldPoint(input_point),
                "to_fold_point({output_point:?})"
            );
        }
    }
}

#[gpui::test]
fn test_long_lines_with_character_spanning_max_expansion_column(cx: &mut gpui::App) {
    let max_expansion_column = 8;
    let input = "abcdefg⋯hij";

    let buffer = MultiBuffer::build_simple(input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (_, mut tab_snapshot) = TabMap::new(fold_snapshot, 4.try_into().unwrap());

    tab_snapshot.max_expansion_column = max_expansion_column;
    assert_eq!(tab_snapshot.text(), input);
}

#[gpui::test]
fn test_marking_tabs(cx: &mut gpui::App) {
    let input = "\t \thello";

    let buffer = MultiBuffer::build_simple(input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (_, tab_snapshot) = TabMap::new(fold_snapshot, 4.try_into().unwrap());

    assert_eq!(
        chunks(&tab_snapshot, TabPoint::zero()),
        vec![
            ("    ".to_string(), true),
            (" ".to_string(), false),
            ("   ".to_string(), true),
            ("hello".to_string(), false),
        ]
    );
    assert_eq!(
        chunks(&tab_snapshot, TabPoint::new(0, 2)),
        vec![
            ("  ".to_string(), true),
            (" ".to_string(), false),
            ("   ".to_string(), true),
            ("hello".to_string(), false),
        ]
    );

    fn chunks(snapshot: &TabSnapshot, start: TabPoint) -> Vec<(String, bool)> {
        let mut chunks = Vec::new();
        let mut was_tab = false;
        let mut text = String::new();
        for chunk in snapshot.chunks(
            start..snapshot.max_point(),
            LanguageAwareStyling {
                tree_sitter: false,
                diagnostics: false,
            },
            Highlights::default(),
        ) {
            if chunk.is_tab != was_tab {
                if !text.is_empty() {
                    chunks.push((mem::take(&mut text), was_tab));
                }
                was_tab = chunk.is_tab;
            }
            text.push_str(chunk.text);
        }

        if !text.is_empty() {
            chunks.push((text, was_tab));
        }
        chunks
    }
}

#[gpui::test]
fn test_empty_chunk_after_leading_tab_trim(cx: &mut gpui::App) {
    // We fold "hello" (offsets 1..6) so the fold map creates a
    // transform boundary at offset 1, producing a 1-byte fold chunk
    // for the tab.
    let text = "\thello";
    let buffer = MultiBuffer::build_simple(text, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let mut fold_map = FoldMap::new(inlay_snapshot.clone()).0;

    let (mut writer, _, _) = fold_map.write(inlay_snapshot.clone(), vec![]);
    writer.fold(vec![(
        MultiBufferOffset(1)..MultiBufferOffset(6),
        FoldPlaceholder::test(),
    )]);
    let (fold_snapshot, _) = fold_map.read(inlay_snapshot, vec![]);

    let tab_size = NonZeroU32::new(4).unwrap();
    let (_, tab_snapshot) = TabMap::new(fold_snapshot, tab_size);

    // The tab at column 0 expands to 4 spaces (columns 0‥4).
    // Seek starting at column 2 (middle of that tab) so that
    // `inside_leading_tab = true` and `to_next_stop = 2`.
    // Set the end just past the tab expansion so the iterator must
    // process the tab byte from the fold chunk.
    let max = tab_snapshot.max_point();
    let start = TabPoint::new(0, 2);
    let end = max;

    // This should not panic.
    let result: String = tab_snapshot
        .chunks(
            start..end,
            LanguageAwareStyling {
                tree_sitter: false,
                diagnostics: false,
            },
            Highlights::default(),
        )
        .map(|c| c.text)
        .collect();
    assert!(!result.is_empty());
}

#[gpui::test(iterations = 100)]
fn test_random_tabs(cx: &mut gpui::App, mut rng: StdRng) {
    let tab_size = NonZeroU32::new(rng.random_range(1..=4)).unwrap();
    let len = rng.random_range(0..30);
    let buffer = if rng.random() {
        let text = util::RandomCharIter::new(&mut rng)
            .take(len)
            .collect::<String>();
        MultiBuffer::build_simple(&text, cx)
    } else {
        MultiBuffer::build_random(&mut rng, cx)
    };
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    log::info!("Buffer text: {:?}", buffer_snapshot.text());

    let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    log::info!("InlayMap text: {:?}", inlay_snapshot.text());
    let (mut fold_map, _) = FoldMap::new(inlay_snapshot.clone());
    fold_map.randomly_mutate(&mut rng);
    let (fold_snapshot, _) = fold_map.read(inlay_snapshot, vec![]);
    log::info!("FoldMap text: {:?}", fold_snapshot.text());
    let (inlay_snapshot, _) = inlay_map.randomly_mutate(&mut 0, &mut rng);
    log::info!("InlayMap text: {:?}", inlay_snapshot.text());

    let (mut tab_map, _) = TabMap::new(fold_snapshot, tab_size);
    let tabs_snapshot = tab_map.set_max_expansion_column(32);

    let text = text::Rope::from(tabs_snapshot.text().as_str());
    log::info!(
        "TabMap text (tab size: {}): {:?}",
        tab_size,
        tabs_snapshot.text(),
    );

    for _ in 0..5 {
        let end_row = rng.random_range(0..=text.max_point().row);
        let end_column = rng.random_range(0..=text.line_len(end_row));
        let mut end = TabPoint(text.clip_point(Point::new(end_row, end_column), Bias::Right));
        let start_row = rng.random_range(0..=text.max_point().row);
        let start_column = rng.random_range(0..=text.line_len(start_row));
        let mut start = TabPoint(text.clip_point(Point::new(start_row, start_column), Bias::Left));
        if start > end {
            mem::swap(&mut start, &mut end);
        }

        let expected_text = text
            .chunks_in_range(text.point_to_offset(start.0)..text.point_to_offset(end.0))
            .collect::<String>();
        let expected_summary = TextSummary::from(expected_text.as_str());
        assert_eq!(
            tabs_snapshot
                .chunks(
                    start..end,
                    LanguageAwareStyling {
                        tree_sitter: false,
                        diagnostics: false,
                    },
                    Highlights::default()
                )
                .map(|c| c.text)
                .collect::<String>(),
            expected_text,
            "chunks({:?}..{:?})",
            start,
            end
        );

        let mut actual_summary = tabs_snapshot.text_summary_for_range(start..end);
        if tab_size.get() > 1 && inlay_snapshot.text().contains('\t') {
            actual_summary.longest_row = expected_summary.longest_row;
            actual_summary.longest_row_chars = expected_summary.longest_row_chars;
        }
        assert_eq!(actual_summary, expected_summary);
    }

    for row in 0..=text.max_point().row {
        assert_eq!(
            tabs_snapshot.line_len(row),
            text.line_len(row),
            "line_len({row})"
        );
    }
}

#[gpui::test(iterations = 100)]
fn test_to_tab_point_random(cx: &mut gpui::App, mut rng: StdRng) {
    let tab_size = NonZeroU32::new(rng.random_range(1..=16)).unwrap();
    let len = rng.random_range(0..=2000);

    // Generate random text using RandomCharIter
    let text = util::RandomCharIter::new(&mut rng)
        .take(len)
        .collect::<String>();

    // Create buffer and tab map
    let buffer = MultiBuffer::build_simple(&text, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (mut fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (mut tab_map, _) = TabMap::new(fold_snapshot, tab_size);

    let mut next_inlay_id = 0;
    let (inlay_snapshot, inlay_edits) = inlay_map.randomly_mutate(&mut next_inlay_id, &mut rng);
    let (fold_snapshot, fold_edits) = fold_map.read(inlay_snapshot, inlay_edits);
    let max_fold_point = fold_snapshot.max_point();
    let (mut tab_snapshot, _) = tab_map.sync(fold_snapshot.clone(), fold_edits, tab_size);

    // Test random fold points
    for _ in 0..50 {
        tab_snapshot.max_expansion_column = rng.random_range(0..=256);
        // Generate random fold point
        let row = rng.random_range(0..=max_fold_point.row());
        let max_column = if row < max_fold_point.row() {
            fold_snapshot.line_len(row)
        } else {
            max_fold_point.column()
        };
        let column = rng.random_range(0..=max_column + 10);
        let fold_point = FoldPoint::new(row, column);

        let actual = tab_snapshot.fold_point_to_tab_point(fold_point);
        let expected = tab_snapshot.expected_to_tab_point(fold_point);

        assert_eq!(
            actual, expected,
            "to_tab_point mismatch for fold_point {:?} in text {:?}",
            fold_point, text
        );
    }
}

#[gpui::test(iterations = 100)]
fn test_random_tab_point_cursor(cx: &mut gpui::App, mut rng: StdRng) {
    let tab_size = NonZeroU32::new(rng.random_range(1..=16)).unwrap();
    let len = rng.random_range(0..=2000);
    let text = util::RandomCharIter::new(&mut rng)
        .take(len)
        .collect::<String>();

    let buffer = MultiBuffer::build_simple(&text, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (mut fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (mut tab_map, _) = TabMap::new(fold_snapshot, tab_size);

    let mut next_inlay_id = 0;
    let (inlay_snapshot, inlay_edits) = inlay_map.randomly_mutate(&mut next_inlay_id, &mut rng);
    let (mut fold_snapshot, mut fold_edits) = fold_map.read(inlay_snapshot, inlay_edits);
    tab_map.sync(fold_snapshot.clone(), fold_edits, tab_size);
    for _ in 0..rng.random_range(0..=2) {
        for (snapshot, edits) in fold_map.randomly_mutate(&mut rng) {
            fold_snapshot = snapshot;
            fold_edits = edits;
            tab_map.sync(fold_snapshot.clone(), fold_edits, tab_size);
        }
    }
    let tab_snapshot = tab_map.set_max_expansion_column(rng.random_range(0..=256));
    log::info!("FoldMap text: {:?}", fold_snapshot.text());

    let max_fold_point = fold_snapshot.max_point();
    let mut fold_points = Vec::new();
    for _ in 0..50 {
        let row = rng.random_range(0..=max_fold_point.row());
        let max_column = if row < max_fold_point.row() {
            fold_snapshot.line_len(row)
        } else {
            max_fold_point.column()
        };
        let fold_point = FoldPoint::new(row, rng.random_range(0..=max_column + 10));
        fold_points.push(fold_point);
        if rng.random_bool(0.2) {
            fold_points.push(fold_point);
        }
    }
    fold_points.sort();

    let assert_maps = |cursor: &mut TabPointCursor, fold_point: FoldPoint, context: &str| {
        let actual = cursor.map(fold_point);
        assert_eq!(
            actual,
            tab_snapshot.expected_to_tab_point(fold_point),
            "{context}: cursor mismatch for {fold_point:?}"
        );
        assert_eq!(
            actual,
            tab_snapshot.fold_point_to_tab_point(fold_point),
            "{context}: cursor disagrees with fold_point_to_tab_point for {fold_point:?}"
        );
    };

    let mut cursor = tab_snapshot.tab_point_cursor();
    cursor.max_scan_chunks = rng.random_range(0..=3);
    for fold_point in &fold_points {
        assert_maps(&mut cursor, *fold_point, "forward");
    }

    cursor.reset();
    for fold_point in &fold_points {
        assert_maps(&mut cursor, *fold_point, "after reset");
    }

    for _ in 0..20 {
        let ix = rng.random_range(0..fold_points.len());
        assert_maps(&mut cursor, fold_points[ix], "unordered");
    }
}

#[gpui::test]
fn test_tab_map_sync_edits(cx: &mut gpui::App) {
    let buffer = MultiBuffer::build_simple("a\tb\nc\td\ne\tf\n", cx);
    let subscription = buffer.update(cx, |buffer, _| buffer.subscribe());
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (mut fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let tab_size = NonZeroU32::new(4).unwrap();
    let (mut tab_map, tab_snapshot) = TabMap::new(fold_snapshot, tab_size);
    assert_eq!(tab_snapshot.text(), "a   b\nc   d\ne   f\n");

    let buffer_snapshot = buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [
                (Point::new(0, 0)..Point::new(0, 0), "x"),
                (Point::new(1, 0)..Point::new(1, 0), "yz"),
                (Point::new(2, 3)..Point::new(2, 3), "w"),
            ],
            None,
            cx,
        );
        buffer.snapshot(cx)
    });
    let (inlay_snapshot, inlay_edits) =
        inlay_map.sync(buffer_snapshot, subscription.consume().into_inner());
    let (fold_snapshot, fold_edits) = fold_map.read(inlay_snapshot, inlay_edits);
    let (tab_snapshot, tab_edits) = tab_map.sync(fold_snapshot, fold_edits, tab_size);
    assert_eq!(tab_snapshot.text(), "xa  b\nyzc d\ne   fw\n");
    assert_eq!(
        tab_edits,
        vec![
            TabEdit {
                old: TabPoint::new(0, 0)..TabPoint::new(0, 4),
                new: TabPoint::new(0, 0)..TabPoint::new(0, 4),
            },
            TabEdit {
                old: TabPoint::new(1, 0)..TabPoint::new(1, 4),
                new: TabPoint::new(1, 0)..TabPoint::new(1, 4),
            },
            TabEdit {
                old: TabPoint::new(2, 5)..TabPoint::new(2, 5),
                new: TabPoint::new(2, 5)..TabPoint::new(2, 6),
            },
        ]
    );
}

#[gpui::test(iterations = 100)]
fn test_random_tab_map_sync(cx: &mut gpui::App, mut rng: StdRng) {
    let operations = std::env::var("OPERATIONS")
        .map(|i| i.parse().expect("invalid `OPERATIONS` variable"))
        .unwrap_or(10);

    let mut tab_size = NonZeroU32::new(rng.random_range(1..=4)).unwrap();
    let len = rng.random_range(0..200);
    let text = util::RandomCharIter::new(&mut rng)
        .take(len)
        .collect::<String>();
    let buffer = MultiBuffer::build_simple(&text, cx);
    let mut buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot.clone());
    let (mut fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let (mut tab_map, _) = TabMap::new(fold_snapshot, tab_size);
    let initial_snapshot = tab_map.set_max_expansion_column(32);
    log::info!("TabMap text: {:?}", initial_snapshot.text());

    let mut next_inlay_id = 0;
    let mut snapshot_edits = Vec::new();
    for _ in 0..operations {
        let mut buffer_edits = Vec::new();
        match rng.random_range(0..100) {
            0..=9 => {
                tab_size = NonZeroU32::new(rng.random_range(1..=4)).unwrap();
                log::info!("Setting tab size to {tab_size}");
            }
            10..=39 => {
                for (fold_snapshot, fold_edits) in fold_map.randomly_mutate(&mut rng) {
                    snapshot_edits.push(tab_map.sync(fold_snapshot, fold_edits, tab_size));
                }
            }
            40..=59 => {
                let (inlay_snapshot, inlay_edits) =
                    inlay_map.randomly_mutate(&mut next_inlay_id, &mut rng);
                let (fold_snapshot, fold_edits) = fold_map.read(inlay_snapshot, inlay_edits);
                snapshot_edits.push(tab_map.sync(fold_snapshot, fold_edits, tab_size));
            }
            _ => buffer.update(cx, |buffer, cx| {
                let subscription = buffer.subscribe();
                let edit_count = rng.random_range(1..=5);
                buffer.randomly_mutate(&mut rng, edit_count, cx);
                buffer_snapshot = buffer.snapshot(cx);
                buffer_edits.extend(subscription.consume());
            }),
        }

        let (inlay_snapshot, inlay_edits) = inlay_map.sync(buffer_snapshot.clone(), buffer_edits);
        let (fold_snapshot, fold_edits) = fold_map.read(inlay_snapshot, inlay_edits);
        let (tab_snapshot, tab_edits) = tab_map.sync(fold_snapshot, fold_edits, tab_size);
        log::info!("TabMap text: {:?}", tab_snapshot.text());
        snapshot_edits.push((tab_snapshot, tab_edits));
    }

    let mut expected_text = text::Rope::from(initial_snapshot.text().as_str());
    for (tab_snapshot, tab_edits) in snapshot_edits {
        let snapshot_text = text::Rope::from(tab_snapshot.text().as_str());
        for edit in &tab_edits {
            let old_start = expected_text.point_to_offset(edit.new.start.0);
            let old_end = expected_text
                .point_to_offset(edit.new.start.0 + (edit.old.end.0 - edit.old.start.0));
            let new_start = snapshot_text.point_to_offset(edit.new.start.0);
            let new_end = snapshot_text.point_to_offset(edit.new.end.0);
            let new_text = snapshot_text
                .chunks_in_range(new_start..new_end)
                .collect::<String>();
            expected_text.replace(old_start..old_end, &new_text);
        }
        assert_eq!(
            expected_text.to_string(),
            snapshot_text.to_string(),
            "tab edits {tab_edits:?} do not transform the previous text into the new text"
        );
    }
}

#[gpui::test]
fn test_tab_stop_cursor_utf8(cx: &mut gpui::App) {
    let text = "\tfoo\tbarbarbar\t\tbaz\n";
    let buffer = MultiBuffer::build_simple(text, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let chunks = fold_snapshot.chunks(
        FoldOffset(MultiBufferOffset(0))..fold_snapshot.len(),
        LanguageAwareStyling {
            tree_sitter: false,
            diagnostics: false,
        },
        Default::default(),
    );
    let mut cursor = TabStopCursor::new(chunks);
    assert!(cursor.seek_forward(0).is_none());
    let mut tab_stops = Vec::new();

    let mut all_tab_stops = Vec::new();
    let mut byte_offset = 0;
    for (offset, ch) in buffer.read(cx).snapshot(cx).text().char_indices() {
        byte_offset += ch.len_utf8() as u32;

        if ch == '\t' {
            all_tab_stops.push(TabStop {
                byte_offset,
                char_offset: offset as u32 + 1,
            });
        }
    }

    while let Some(tab_stop) = cursor.seek_forward(u32::MAX) {
        tab_stops.push(tab_stop);
    }
    pretty_assertions::assert_eq!(tab_stops.as_slice(), all_tab_stops.as_slice(),);

    assert_eq!(cursor.byte_offset(), byte_offset);
}

#[gpui::test]
fn test_tab_stop_with_end_range_utf8(cx: &mut gpui::App) {
    let input = "A\tBC\t"; // DEF\tG\tHI\tJ\tK\tL\tM

    let buffer = MultiBuffer::build_simple(input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);

    let chunks = fold_snapshot.chunks_at(FoldPoint::new(0, 0));
    let mut cursor = TabStopCursor::new(chunks);

    let mut actual_tab_stops = Vec::new();

    let mut expected_tab_stops = Vec::new();
    let mut byte_offset = 0;
    for (offset, ch) in buffer.read(cx).snapshot(cx).text().char_indices() {
        byte_offset += ch.len_utf8() as u32;

        if ch == '\t' {
            expected_tab_stops.push(TabStop {
                byte_offset,
                char_offset: offset as u32 + 1,
            });
        }
    }

    while let Some(tab_stop) = cursor.seek_forward(u32::MAX) {
        actual_tab_stops.push(tab_stop);
    }
    pretty_assertions::assert_eq!(actual_tab_stops.as_slice(), expected_tab_stops.as_slice(),);

    assert_eq!(cursor.byte_offset(), byte_offset);
}

#[gpui::test(iterations = 100)]
fn test_tab_stop_cursor_random_utf8(cx: &mut gpui::App, mut rng: StdRng) {
    // Generate random input string with up to 512 characters including tabs
    let len = rng.random_range(0..=2048);
    let mut input = String::with_capacity(len);

    let mut skip_tabs = rng.random_bool(0.10);
    for idx in 0..len {
        if idx % 128 == 0 {
            skip_tabs = rng.random_bool(0.10);
        }

        if rng.random_bool(0.15) && !skip_tabs {
            input.push('\t');
        } else {
            let ch = loop {
                let ascii_code = rng.random_range(32..=126); // printable ASCII range
                let ch = ascii_code as u8 as char;
                if ch != '\t' {
                    break ch;
                }
            };
            input.push(ch);
        }
    }

    // Build the buffer and create cursor
    let buffer = MultiBuffer::build_simple(&input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot.clone());
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);

    // First, collect all expected tab positions
    let mut all_tab_stops = Vec::new();
    let mut byte_offset = 1;
    let mut char_offset = 1;
    #[expect(
        clippy::explicit_counter_loop,
        reason = "Lint does not account for char_offset being needed after the loop"
    )]
    for ch in buffer_snapshot.text().chars() {
        if ch == '\t' {
            all_tab_stops.push(TabStop {
                byte_offset,
                char_offset,
            });
        }
        byte_offset += ch.len_utf8() as u32;
        char_offset += 1;
    }

    // Test with various distances
    let distances = vec![1, 5, 10, 50, 100, u32::MAX];
    // let distances = vec![150];

    for distance in distances {
        let chunks = fold_snapshot.chunks_at(FoldPoint::new(0, 0));
        let mut cursor = TabStopCursor::new(chunks);

        let mut found_tab_stops = Vec::new();
        let mut position = distance;
        while let Some(tab_stop) = cursor.seek_forward(position) {
            found_tab_stops.push(tab_stop);
            position = distance - tab_stop.byte_offset;
        }

        let expected_found_tab_stops: Vec<_> = all_tab_stops
            .iter()
            .take_while(|tab_stop| tab_stop.byte_offset <= distance)
            .cloned()
            .collect();

        pretty_assertions::assert_eq!(
            found_tab_stops,
            expected_found_tab_stops,
            "TabStopCursor output mismatch for distance {}. Input: {:?}",
            distance,
            input
        );

        let final_position = cursor.byte_offset();
        if !found_tab_stops.is_empty() {
            let last_tab_stop = found_tab_stops.last().unwrap();
            assert!(
                final_position >= last_tab_stop.byte_offset,
                "Cursor final position {} is before last tab stop {}. Input: {:?}",
                final_position,
                last_tab_stop.byte_offset,
                input
            );
        }
    }
}

#[gpui::test]
fn test_tab_stop_cursor_utf16(cx: &mut gpui::App) {
    let text = "\r\t😁foo\tb😀arbar🤯bar\t\tbaz\n";
    let buffer = MultiBuffer::build_simple(text, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot);
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);
    let chunks = fold_snapshot.chunks(
        FoldOffset(MultiBufferOffset(0))..fold_snapshot.len(),
        LanguageAwareStyling {
            tree_sitter: false,
            diagnostics: false,
        },
        Default::default(),
    );
    let mut cursor = TabStopCursor::new(chunks);
    assert!(cursor.seek_forward(0).is_none());

    let mut expected_tab_stops = Vec::new();
    let mut byte_offset = 0;
    for (i, ch) in fold_snapshot.chars_at(FoldPoint::new(0, 0)).enumerate() {
        byte_offset += ch.len_utf8() as u32;

        if ch == '\t' {
            expected_tab_stops.push(TabStop {
                byte_offset,
                char_offset: i as u32 + 1,
            });
        }
    }

    let mut actual_tab_stops = Vec::new();
    while let Some(tab_stop) = cursor.seek_forward(u32::MAX) {
        actual_tab_stops.push(tab_stop);
    }

    pretty_assertions::assert_eq!(actual_tab_stops.as_slice(), expected_tab_stops.as_slice(),);

    assert_eq!(cursor.byte_offset(), byte_offset);
}

#[gpui::test(iterations = 100)]
fn test_tab_stop_cursor_random_utf16(cx: &mut gpui::App, mut rng: StdRng) {
    // Generate random input string with up to 512 characters including tabs
    let len = rng.random_range(0..=2048);
    let input = util::RandomCharIter::new(&mut rng)
        .take(len)
        .collect::<String>();

    // Build the buffer and create cursor
    let buffer = MultiBuffer::build_simple(&input, cx);
    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (_, inlay_snapshot) = InlayMap::new(buffer_snapshot.clone());
    let (_, fold_snapshot) = FoldMap::new(inlay_snapshot);

    // First, collect all expected tab positions
    let mut all_tab_stops = Vec::new();
    let mut byte_offset = 0;
    for (i, ch) in buffer_snapshot.text().chars().enumerate() {
        byte_offset += ch.len_utf8() as u32;
        if ch == '\t' {
            all_tab_stops.push(TabStop {
                byte_offset,
                char_offset: i as u32 + 1,
            });
        }
    }

    // Test with various distances
    // let distances = vec![1, 5, 10, 50, 100, u32::MAX];
    let distances = vec![150];

    for distance in distances {
        let chunks = fold_snapshot.chunks_at(FoldPoint::new(0, 0));
        let mut cursor = TabStopCursor::new(chunks);

        let mut found_tab_stops = Vec::new();
        let mut position = distance;
        while let Some(tab_stop) = cursor.seek_forward(position) {
            found_tab_stops.push(tab_stop);
            position = distance - tab_stop.byte_offset;
        }

        let expected_found_tab_stops: Vec<_> = all_tab_stops
            .iter()
            .take_while(|tab_stop| tab_stop.byte_offset <= distance)
            .cloned()
            .collect();

        pretty_assertions::assert_eq!(
            found_tab_stops,
            expected_found_tab_stops,
            "TabStopCursor output mismatch for distance {}. Input: {:?}",
            distance,
            input
        );

        let final_position = cursor.byte_offset();
        if !found_tab_stops.is_empty() {
            let last_tab_stop = found_tab_stops.last().unwrap();
            assert!(
                final_position >= last_tab_stop.byte_offset,
                "Cursor final position {} is before last tab stop {}. Input: {:?}",
                final_position,
                last_tab_stop.byte_offset,
                input
            );
        }
    }
}
