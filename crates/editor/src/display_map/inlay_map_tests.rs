use super::*;
use crate::{
    MultiBuffer,
    display_map::{HighlightKey, InlayHighlights},
    hover_links::InlayHighlight,
};
use collections::HashMap;
use gpui::{App, AppContext as _, HighlightStyle};
use language::Buffer;
use multi_buffer::{Anchor, PathKey};
use project::{InlayHint, InlayHintLabel, ResolveState};
use rand::prelude::*;
use settings::SettingsStore;
use std::{cmp::Reverse, env, sync::Arc};
use sum_tree::TreeMap;
use text::{BufferId, Patch, Rope};
use util::RandomCharIter;
use util::post_inc;

#[test]
fn test_inlay_properties_label_padding() {
    assert_eq!(
        Inlay::hint(
            InlayId::Hint(0),
            Anchor::Min,
            &InlayHint {
                label: InlayHintLabel::String("a".to_string()),
                position: text::Anchor::min_for_buffer(BufferId::new(1).unwrap()),
                padding_left: false,
                padding_right: false,
                tooltip: None,
                kind: None,
                resolve_state: ResolveState::Resolved,
            },
        )
        .text()
        .to_string(),
        "a",
        "Should not pad label if not requested"
    );

    assert_eq!(
        Inlay::hint(
            InlayId::Hint(0),
            Anchor::Min,
            &InlayHint {
                label: InlayHintLabel::String("a".to_string()),
                position: text::Anchor::min_for_buffer(BufferId::new(1).unwrap()),
                padding_left: true,
                padding_right: true,
                tooltip: None,
                kind: None,
                resolve_state: ResolveState::Resolved,
            },
        )
        .text()
        .to_string(),
        " a ",
        "Should pad label for every side requested"
    );

    assert_eq!(
        Inlay::hint(
            InlayId::Hint(0),
            Anchor::Min,
            &InlayHint {
                label: InlayHintLabel::String(" a ".to_string()),
                position: text::Anchor::min_for_buffer(BufferId::new(1).unwrap()),
                padding_left: false,
                padding_right: false,
                tooltip: None,
                kind: None,
                resolve_state: ResolveState::Resolved,
            },
        )
        .text()
        .to_string(),
        " a ",
        "Should not change already padded label"
    );

    assert_eq!(
        Inlay::hint(
            InlayId::Hint(0),
            Anchor::Min,
            &InlayHint {
                label: InlayHintLabel::String(" a ".to_string()),
                position: text::Anchor::min_for_buffer(BufferId::new(1).unwrap()),
                padding_left: true,
                padding_right: true,
                tooltip: None,
                kind: None,
                resolve_state: ResolveState::Resolved,
            },
        )
        .text()
        .to_string(),
        " a ",
        "Should not change already padded label"
    );
}

#[gpui::test]
fn test_inlay_hint_padding_with_multibyte_chars() {
    assert_eq!(
        Inlay::hint(
            InlayId::Hint(0),
            Anchor::Min,
            &InlayHint {
                label: InlayHintLabel::String("🎨".to_string()),
                position: text::Anchor::min_for_buffer(BufferId::new(1).unwrap()),
                padding_left: true,
                padding_right: true,
                tooltip: None,
                kind: None,
                resolve_state: ResolveState::Resolved,
            },
        )
        .text()
        .to_string(),
        " 🎨 ",
        "Should pad single emoji correctly"
    );
}

#[gpui::test]
fn test_basic_inlays(cx: &mut App) {
    let buffer = MultiBuffer::build_simple("abcdefghi", cx);
    let buffer_edits = buffer.update(cx, |buffer, _| buffer.subscribe());
    let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer.read(cx).snapshot(cx));
    assert_eq!(inlay_snapshot.text(), "abcdefghi");
    let mut next_inlay_id = 0;

    let (inlay_snapshot, _) = inlay_map.splice(
        &[],
        vec![Inlay::mock_hint(
            post_inc(&mut next_inlay_id),
            buffer
                .read(cx)
                .snapshot(cx)
                .anchor_after(MultiBufferOffset(3)),
            "|123|",
        )],
    );
    assert_eq!(inlay_snapshot.text(), "abc|123|defghi");
    assert_eq!(
        inlay_snapshot.to_inlay_point(Point::new(0, 0)),
        InlayPoint::new(0, 0)
    );
    assert_eq!(
        inlay_snapshot.to_inlay_point(Point::new(0, 1)),
        InlayPoint::new(0, 1)
    );
    assert_eq!(
        inlay_snapshot.to_inlay_point(Point::new(0, 2)),
        InlayPoint::new(0, 2)
    );
    assert_eq!(
        inlay_snapshot.to_inlay_point(Point::new(0, 3)),
        InlayPoint::new(0, 3)
    );
    assert_eq!(
        inlay_snapshot.to_inlay_point(Point::new(0, 4)),
        InlayPoint::new(0, 9)
    );
    assert_eq!(
        inlay_snapshot.to_inlay_point(Point::new(0, 5)),
        InlayPoint::new(0, 10)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 0), Bias::Left),
        InlayPoint::new(0, 0)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 0), Bias::Right),
        InlayPoint::new(0, 0)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 3), Bias::Left),
        InlayPoint::new(0, 3)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 3), Bias::Right),
        InlayPoint::new(0, 3)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 4), Bias::Left),
        InlayPoint::new(0, 3)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 4), Bias::Right),
        InlayPoint::new(0, 9)
    );

    // Edits before or after the inlay should not affect it.
    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [
                (MultiBufferOffset(2)..MultiBufferOffset(3), "x"),
                (MultiBufferOffset(3)..MultiBufferOffset(3), "y"),
                (MultiBufferOffset(4)..MultiBufferOffset(4), "z"),
            ],
            None,
            cx,
        )
    });
    let (inlay_snapshot, _) = inlay_map.sync(
        buffer.read(cx).snapshot(cx),
        buffer_edits.consume().into_inner(),
    );
    assert_eq!(inlay_snapshot.text(), "abxy|123|dzefghi");

    // An edit surrounding the inlay should invalidate it.
    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [(MultiBufferOffset(4)..MultiBufferOffset(5), "D")],
            None,
            cx,
        )
    });
    let (inlay_snapshot, _) = inlay_map.sync(
        buffer.read(cx).snapshot(cx),
        buffer_edits.consume().into_inner(),
    );
    assert_eq!(inlay_snapshot.text(), "abxyDzefghi");

    let (inlay_snapshot, _) = inlay_map.splice(
        &[],
        vec![
            Inlay::mock_hint(
                post_inc(&mut next_inlay_id),
                buffer
                    .read(cx)
                    .snapshot(cx)
                    .anchor_before(MultiBufferOffset(3)),
                "|123|",
            ),
            Inlay::mock_hint(
                post_inc(&mut next_inlay_id),
                buffer
                    .read(cx)
                    .snapshot(cx)
                    .anchor_after(MultiBufferOffset(3)),
                "|456|",
            ),
        ],
    );
    assert_eq!(inlay_snapshot.text(), "abx|123||456|yDzefghi");

    // Edits ending where the inlay starts should not move it if it has a left bias.
    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [(MultiBufferOffset(3)..MultiBufferOffset(3), "JKL")],
            None,
            cx,
        )
    });
    let (inlay_snapshot, _) = inlay_map.sync(
        buffer.read(cx).snapshot(cx),
        buffer_edits.consume().into_inner(),
    );
    assert_eq!(inlay_snapshot.text(), "abx|123|JKL|456|yDzefghi");

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 0), Bias::Left),
        InlayPoint::new(0, 0)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 0), Bias::Right),
        InlayPoint::new(0, 0)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 1), Bias::Left),
        InlayPoint::new(0, 1)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 1), Bias::Right),
        InlayPoint::new(0, 1)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 2), Bias::Left),
        InlayPoint::new(0, 2)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 2), Bias::Right),
        InlayPoint::new(0, 2)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 3), Bias::Left),
        InlayPoint::new(0, 2)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 3), Bias::Right),
        InlayPoint::new(0, 8)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 4), Bias::Left),
        InlayPoint::new(0, 2)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 4), Bias::Right),
        InlayPoint::new(0, 8)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 5), Bias::Left),
        InlayPoint::new(0, 2)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 5), Bias::Right),
        InlayPoint::new(0, 8)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 6), Bias::Left),
        InlayPoint::new(0, 2)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 6), Bias::Right),
        InlayPoint::new(0, 8)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 7), Bias::Left),
        InlayPoint::new(0, 2)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 7), Bias::Right),
        InlayPoint::new(0, 8)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 8), Bias::Left),
        InlayPoint::new(0, 8)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 8), Bias::Right),
        InlayPoint::new(0, 8)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 9), Bias::Left),
        InlayPoint::new(0, 9)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 9), Bias::Right),
        InlayPoint::new(0, 9)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 10), Bias::Left),
        InlayPoint::new(0, 10)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 10), Bias::Right),
        InlayPoint::new(0, 10)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 11), Bias::Left),
        InlayPoint::new(0, 11)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 11), Bias::Right),
        InlayPoint::new(0, 11)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 12), Bias::Left),
        InlayPoint::new(0, 11)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 12), Bias::Right),
        InlayPoint::new(0, 17)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 13), Bias::Left),
        InlayPoint::new(0, 11)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 13), Bias::Right),
        InlayPoint::new(0, 17)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 14), Bias::Left),
        InlayPoint::new(0, 11)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 14), Bias::Right),
        InlayPoint::new(0, 17)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 15), Bias::Left),
        InlayPoint::new(0, 11)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 15), Bias::Right),
        InlayPoint::new(0, 17)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 16), Bias::Left),
        InlayPoint::new(0, 11)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 16), Bias::Right),
        InlayPoint::new(0, 17)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 17), Bias::Left),
        InlayPoint::new(0, 17)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 17), Bias::Right),
        InlayPoint::new(0, 17)
    );

    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 18), Bias::Left),
        InlayPoint::new(0, 18)
    );
    assert_eq!(
        inlay_snapshot.clip_point(InlayPoint::new(0, 18), Bias::Right),
        InlayPoint::new(0, 18)
    );

    // The inlays can be manually removed.
    let (inlay_snapshot, _) = inlay_map.splice(
        &inlay_map
            .inlays
            .iter()
            .map(|inlay| inlay.id)
            .collect::<Vec<InlayId>>(),
        Vec::new(),
    );
    assert_eq!(inlay_snapshot.text(), "abxJKLyDzefghi");
}

#[gpui::test]
fn test_inlay_buffer_rows(cx: &mut App) {
    let buffer = MultiBuffer::build_simple("abc\ndef\nghi", cx);
    let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer.read(cx).snapshot(cx));
    assert_eq!(inlay_snapshot.text(), "abc\ndef\nghi");
    let mut next_inlay_id = 0;

    let (inlay_snapshot, _) = inlay_map.splice(
        &[],
        vec![
            Inlay::mock_hint(
                post_inc(&mut next_inlay_id),
                buffer
                    .read(cx)
                    .snapshot(cx)
                    .anchor_before(MultiBufferOffset(0)),
                "|123|\n",
            ),
            Inlay::mock_hint(
                post_inc(&mut next_inlay_id),
                buffer
                    .read(cx)
                    .snapshot(cx)
                    .anchor_before(MultiBufferOffset(4)),
                "|456|",
            ),
            Inlay::mock_hint(
                post_inc(&mut next_inlay_id),
                buffer
                    .read(cx)
                    .snapshot(cx)
                    .anchor_before(MultiBufferOffset(7)),
                "\n|567|\n",
            ),
        ],
    );
    assert_eq!(inlay_snapshot.text(), "|123|\nabc\n|456|def\n|567|\n\nghi");
    assert_eq!(
        inlay_snapshot
            .row_infos(0)
            .map(|info| info.buffer_row)
            .collect::<Vec<_>>(),
        vec![Some(0), None, Some(1), None, None, Some(2)]
    );
}

#[gpui::test(iterations = 100)]
fn test_random_inlays(cx: &mut App, mut rng: StdRng) {
    init_test(cx);

    let operations = env::var("OPERATIONS")
        .map(|i| i.parse().expect("invalid `OPERATIONS` variable"))
        .unwrap_or(10);

    let len = rng.random_range(0..30);
    let buffer = if rng.random() {
        let text = util::RandomCharIter::new(&mut rng)
            .take(len)
            .collect::<String>();
        MultiBuffer::build_simple(&text, cx)
    } else {
        MultiBuffer::build_random(&mut rng, cx)
    };
    let mut buffer_snapshot = buffer.read(cx).snapshot(cx);
    let mut next_inlay_id = 0;
    log::info!("buffer text: {:?}", buffer_snapshot.text());
    let (mut inlay_map, mut inlay_snapshot) = InlayMap::new(buffer_snapshot.clone());
    for _ in 0..operations {
        let mut inlay_edits = Patch::default();

        let mut prev_inlay_text = inlay_snapshot.text();
        let mut buffer_edits = Vec::new();
        match rng.random_range(0..=100) {
            0..=50 => {
                let (snapshot, edits) = inlay_map.randomly_mutate(&mut next_inlay_id, &mut rng);
                log::info!("mutated text: {:?}", snapshot.text());
                inlay_edits = Patch::new(edits);
            }
            _ => buffer.update(cx, |buffer, cx| {
                let subscription = buffer.subscribe();
                let edit_count = rng.random_range(1..=5);
                buffer.randomly_mutate(&mut rng, edit_count, cx);
                buffer_snapshot = buffer.snapshot(cx);
                let edits = subscription.consume().into_inner();
                log::info!("editing {:?}", edits);
                buffer_edits.extend(edits);
            }),
        };

        let (new_inlay_snapshot, new_inlay_edits) =
            inlay_map.sync(buffer_snapshot.clone(), buffer_edits);
        inlay_snapshot = new_inlay_snapshot;
        inlay_edits = inlay_edits.compose(new_inlay_edits);

        log::info!("buffer text: {:?}", buffer_snapshot.text());
        log::info!("inlay text: {:?}", inlay_snapshot.text());

        let inlays = inlay_map
            .inlays
            .iter()
            .filter(|inlay| inlay.position.is_valid(&buffer_snapshot))
            .map(|inlay| {
                let offset = inlay.position.to_offset(&buffer_snapshot);
                (offset, inlay.clone())
            })
            .collect::<Vec<_>>();
        let mut expected_text = Rope::from(&buffer_snapshot.text());
        for (offset, inlay) in inlays.iter().rev() {
            expected_text.replace(offset.0..offset.0, &inlay.text().to_string());
        }
        assert_eq!(inlay_snapshot.text(), expected_text.to_string());

        let expected_buffer_rows = inlay_snapshot.row_infos(0).collect::<Vec<_>>();
        assert_eq!(
            expected_buffer_rows.len() as u32,
            expected_text.max_point().row + 1
        );
        for row_start in 0..expected_buffer_rows.len() {
            assert_eq!(
                inlay_snapshot
                    .row_infos(row_start as u32)
                    .collect::<Vec<_>>(),
                &expected_buffer_rows[row_start..],
                "incorrect buffer rows starting at {}",
                row_start
            );
        }

        let mut text_highlights = HashMap::default();
        let text_highlight_count = rng.random_range(0_usize..10);
        let mut text_highlight_ranges = (0..text_highlight_count)
            .map(|_| buffer_snapshot.random_byte_range(MultiBufferOffset(0), &mut rng))
            .collect::<Vec<_>>();
        text_highlight_ranges.sort_by_key(|range| (range.start, Reverse(range.end)));
        log::info!("highlighting text ranges {text_highlight_ranges:?}");
        text_highlights.insert(
            HighlightKey::ColorizeBracket(0),
            Arc::new((
                HighlightStyle::default(),
                text_highlight_ranges
                    .into_iter()
                    .map(|range| {
                        buffer_snapshot.anchor_before(range.start)
                            ..buffer_snapshot.anchor_after(range.end)
                    })
                    .collect(),
            )),
        );
        let text_highlights = Arc::new(text_highlights);

        let mut inlay_highlights = InlayHighlights::default();
        if !inlays.is_empty() {
            let inlay_highlight_count = rng.random_range(0..inlays.len());
            let mut inlay_indices = BTreeSet::default();
            while inlay_indices.len() < inlay_highlight_count {
                inlay_indices.insert(rng.random_range(0..inlays.len()));
            }
            let new_highlights = TreeMap::from_ordered_entries(
                inlay_indices
                    .into_iter()
                    .filter_map(|i| {
                        let (_, inlay) = &inlays[i];
                        let inlay_text_len = inlay.text().len();
                        match inlay_text_len {
                            0 => None,
                            1 => Some(InlayHighlight {
                                inlay: inlay.id,
                                inlay_position: inlay.position,
                                range: 0..1,
                            }),
                            n => {
                                let inlay_text = inlay.text().to_string();
                                let mut highlight_end = rng.random_range(1..n);
                                let mut highlight_start = rng.random_range(0..highlight_end);
                                while !inlay_text.is_char_boundary(highlight_end) {
                                    highlight_end += 1;
                                }
                                while !inlay_text.is_char_boundary(highlight_start) {
                                    highlight_start -= 1;
                                }
                                Some(InlayHighlight {
                                    inlay: inlay.id,
                                    inlay_position: inlay.position,
                                    range: highlight_start..highlight_end,
                                })
                            }
                        }
                    })
                    .map(|highlight| (highlight.inlay, (HighlightStyle::default(), highlight))),
            );
            log::info!("highlighting inlay ranges {new_highlights:?}");
            inlay_highlights.insert(HighlightKey::Editor, new_highlights);
        }

        for _ in 0..5 {
            let mut end = rng.random_range(0..=inlay_snapshot.len().0.0);
            end = expected_text.clip_offset(end, Bias::Right);
            let mut start = rng.random_range(0..=end);
            start = expected_text.clip_offset(start, Bias::Right);

            let range = InlayOffset(MultiBufferOffset(start))..InlayOffset(MultiBufferOffset(end));
            log::info!("calling inlay_snapshot.chunks({range:?})");
            let actual_text = inlay_snapshot
                .chunks(
                    range,
                    LanguageAwareStyling {
                        tree_sitter: false,
                        diagnostics: false,
                    },
                    Highlights {
                        text_highlights: Some(&text_highlights),
                        inlay_highlights: Some(&inlay_highlights),
                        ..Highlights::default()
                    },
                )
                .map(|chunk| chunk.chunk.text)
                .collect::<String>();
            assert_eq!(
                actual_text,
                expected_text.slice(start..end).to_string(),
                "incorrect text in range {:?}",
                start..end
            );

            assert_eq!(
                inlay_snapshot.text_summary_for_range(
                    InlayOffset(MultiBufferOffset(start))..InlayOffset(MultiBufferOffset(end))
                ),
                MBTextSummary::from(expected_text.slice(start..end).summary())
            );
        }

        for edit in inlay_edits {
            prev_inlay_text.replace_range(
                edit.new.start.0.0..edit.new.start.0.0 + edit.old_len(),
                &inlay_snapshot.text()[edit.new.start.0.0..edit.new.end.0.0],
            );
        }
        assert_eq!(prev_inlay_text, inlay_snapshot.text());

        assert_eq!(expected_text.max_point(), inlay_snapshot.max_point().0);
        assert_eq!(expected_text.len(), inlay_snapshot.len().0.0);

        let mut buffer_point = Point::default();
        let mut inlay_point = inlay_snapshot.to_inlay_point(buffer_point);
        let mut buffer_chars = buffer_snapshot.chars_at(MultiBufferOffset(0));
        loop {
            // Ensure conversion from buffer coordinates to inlay coordinates
            // is consistent.
            let buffer_offset = buffer_snapshot.point_to_offset(buffer_point);
            assert_eq!(
                inlay_snapshot.to_point(inlay_snapshot.to_inlay_offset(buffer_offset)),
                inlay_point
            );

            // No matter which bias we clip an inlay point with, it doesn't move
            // because it was constructed from a buffer point.
            assert_eq!(
                inlay_snapshot.clip_point(inlay_point, Bias::Left),
                inlay_point,
                "invalid inlay point for buffer point {:?} when clipped left",
                buffer_point
            );
            assert_eq!(
                inlay_snapshot.clip_point(inlay_point, Bias::Right),
                inlay_point,
                "invalid inlay point for buffer point {:?} when clipped right",
                buffer_point
            );

            if let Some(ch) = buffer_chars.next() {
                if ch == '\n' {
                    buffer_point += Point::new(1, 0);
                } else {
                    buffer_point += Point::new(0, ch.len_utf8() as u32);
                }

                // Ensure that moving forward in the buffer always moves the inlay point forward as well.
                let new_inlay_point = inlay_snapshot.to_inlay_point(buffer_point);
                assert!(new_inlay_point > inlay_point);
                inlay_point = new_inlay_point;
            } else {
                break;
            }
        }

        let mut inlay_point = InlayPoint::default();
        let mut inlay_offset = InlayOffset::default();
        for ch in expected_text.chars() {
            assert_eq!(
                inlay_snapshot.to_offset(inlay_point),
                inlay_offset,
                "invalid to_offset({:?})",
                inlay_point
            );
            assert_eq!(
                inlay_snapshot.to_point(inlay_offset),
                inlay_point,
                "invalid to_point({:?})",
                inlay_offset
            );

            let mut bytes = [0; 4];
            for byte in ch.encode_utf8(&mut bytes).as_bytes() {
                inlay_offset.0 += 1;
                if *byte == b'\n' {
                    inlay_point.0 += Point::new(1, 0);
                } else {
                    inlay_point.0 += Point::new(0, 1);
                }

                let clipped_left_point = inlay_snapshot.clip_point(inlay_point, Bias::Left);
                let clipped_right_point = inlay_snapshot.clip_point(inlay_point, Bias::Right);
                assert!(
                    clipped_left_point <= clipped_right_point,
                    "inlay point {:?} when clipped left is greater than when clipped right ({:?} > {:?})",
                    inlay_point,
                    clipped_left_point,
                    clipped_right_point
                );

                // Ensure the clipped points are at valid text locations.
                assert_eq!(
                    clipped_left_point.0,
                    expected_text.clip_point(clipped_left_point.0, Bias::Left)
                );
                assert_eq!(
                    clipped_right_point.0,
                    expected_text.clip_point(clipped_right_point.0, Bias::Right)
                );

                // Ensure the clipped points never overshoot the end of the map.
                assert!(clipped_left_point <= inlay_snapshot.max_point());
                assert!(clipped_right_point <= inlay_snapshot.max_point());

                // Ensure the clipped points are at valid buffer locations.
                assert_eq!(
                    inlay_snapshot
                        .to_inlay_point(inlay_snapshot.to_buffer_point(clipped_left_point)),
                    clipped_left_point,
                    "to_buffer_point({:?}) = {:?}",
                    clipped_left_point,
                    inlay_snapshot.to_buffer_point(clipped_left_point),
                );
                assert_eq!(
                    inlay_snapshot
                        .to_inlay_point(inlay_snapshot.to_buffer_point(clipped_right_point)),
                    clipped_right_point,
                    "to_buffer_point({:?}) = {:?}",
                    clipped_right_point,
                    inlay_snapshot.to_buffer_point(clipped_right_point),
                );
            }
        }
    }
}

#[gpui::test(iterations = 100)]
fn test_random_chunk_bitmaps(cx: &mut gpui::App, mut rng: StdRng) {
    init_test(cx);

    // Generate random buffer using existing test infrastructure
    let text_len = rng.random_range(0..10000);
    let buffer = if rng.random() {
        let text = RandomCharIter::new(&mut rng)
            .take(text_len)
            .collect::<String>();
        MultiBuffer::build_simple(&text, cx)
    } else {
        MultiBuffer::build_random(&mut rng, cx)
    };

    let buffer_snapshot = buffer.read(cx).snapshot(cx);
    let (mut inlay_map, _) = InlayMap::new(buffer_snapshot.clone());

    // Perform random mutations to add inlays
    let mut next_inlay_id = 0;
    let mutation_count = rng.random_range(1..10);
    for _ in 0..mutation_count {
        inlay_map.randomly_mutate(&mut next_inlay_id, &mut rng);
    }

    let (snapshot, _) = inlay_map.sync(buffer_snapshot, vec![]);

    // Get all chunks and verify their bitmaps
    let chunks = snapshot.chunks(
        InlayOffset(MultiBufferOffset(0))..snapshot.len(),
        LanguageAwareStyling {
            tree_sitter: false,
            diagnostics: false,
        },
        Highlights::default(),
    );

    for chunk in chunks.into_iter().map(|inlay_chunk| inlay_chunk.chunk) {
        let chunk_text = chunk.text;
        let chars_bitmap = chunk.chars;
        let tabs_bitmap = chunk.tabs;

        // Check empty chunks have empty bitmaps
        if chunk_text.is_empty() {
            assert_eq!(
                chars_bitmap, 0,
                "Empty chunk should have empty chars bitmap"
            );
            assert_eq!(tabs_bitmap, 0, "Empty chunk should have empty tabs bitmap");
            continue;
        }

        // Verify that chunk text doesn't exceed 128 bytes
        assert!(
            chunk_text.len() <= 128,
            "Chunk text length {} exceeds 128 bytes",
            chunk_text.len()
        );

        // Verify chars bitmap
        let char_indices = chunk_text
            .char_indices()
            .map(|(i, _)| i)
            .collect::<Vec<_>>();

        for byte_idx in 0..chunk_text.len() {
            let should_have_bit = char_indices.contains(&byte_idx);
            let has_bit = chars_bitmap & (1 << byte_idx) != 0;

            if has_bit != should_have_bit {
                eprintln!("Chunk text bytes: {:?}", chunk_text.as_bytes());
                eprintln!("Char indices: {:?}", char_indices);
                eprintln!("Chars bitmap: {:#b}", chars_bitmap);
                assert_eq!(
                    has_bit, should_have_bit,
                    "Chars bitmap mismatch at byte index {} in chunk {:?}. Expected bit: {}, Got bit: {}",
                    byte_idx, chunk_text, should_have_bit, has_bit
                );
            }
        }

        // Verify tabs bitmap
        for (byte_idx, byte) in chunk_text.bytes().enumerate() {
            let is_tab = byte == b'\t';
            let has_bit = tabs_bitmap & (1 << byte_idx) != 0;

            if has_bit != is_tab {
                eprintln!("Chunk text bytes: {:?}", chunk_text.as_bytes());
                eprintln!("Tabs bitmap: {:#b}", tabs_bitmap);
                assert_eq!(
                    has_bit, is_tab,
                    "Tabs bitmap mismatch at byte index {} in chunk {:?}. Byte: {:?}, Expected bit: {}, Got bit: {}",
                    byte_idx, chunk_text, byte as char, is_tab, has_bit
                );
            }
        }
    }
}

/// Reproduces the "cannot summarize backward" crash family: when a path
/// key is reused for a different buffer, as happens when a diff's base
/// buffer is recreated, an inlay anchored in the departed buffer resolves
/// to the end of the reused path's region while still sorting before
/// anchors into the new buffer (same-path anchors order by buffer id).
/// That breaks the resolved-offset ordering `InlayMap::sync`'s binary
/// search over `self.inlays` relies on, so the scan reaches a valid inlay
/// belonging to a region before the edit and pushes it after content that
/// was already built, panicking in the rope layer.
#[gpui::test]
fn test_sync_after_path_key_reused_for_different_buffer(cx: &mut App) {
    init_test(cx);

    let buffer_x = cx.new(|cx| Buffer::local("xxx xxx xxx\nxxx\n", cx));
    let buffer_y = cx.new(|cx| Buffer::local("yyy yyy yyy\nyyy\n", cx));
    let path = PathKey::sorted(0);
    let multibuffer = cx.new(|_| MultiBuffer::new(language::Capability::ReadWrite));
    multibuffer.update(cx, |multibuffer, cx| {
        let max_point_x = buffer_x.read(cx).max_point();
        multibuffer.set_excerpts_for_path(
            path.clone(),
            buffer_x.clone(),
            [Point::zero()..max_point_x],
            0,
            cx,
        );
    });

    let subscription = multibuffer.update(cx, |multibuffer, _| multibuffer.subscribe());
    let snapshot = multibuffer.read(cx).snapshot(cx);
    let (mut inlay_map, _) = InlayMap::new(snapshot.clone());

    // Anchor two inlays in `buffer_x` while it holds the path. Two are
    // needed so that the binary search over the inlays probes one of them
    // and is steered away from the valid inlay added below.
    inlay_map.splice(
        &[],
        vec![
            Inlay::mock_hint(0, snapshot.anchor_after(MultiBufferOffset(5)), "|stale|"),
            Inlay::mock_hint(2, snapshot.anchor_after(MultiBufferOffset(7)), "|stale|"),
        ],
    );

    // Reuse the path for `buffer_y`. The stale inlay's anchor now resolves
    // to the end of the path's region while still sorting first.
    multibuffer.update(cx, |multibuffer, cx| {
        let max_point_y = buffer_y.read(cx).max_point();
        multibuffer.set_excerpts_for_path(
            path.clone(),
            buffer_y.clone(),
            [Point::zero()..max_point_y],
            0,
            cx,
        );
    });
    let snapshot = multibuffer.read(cx).snapshot(cx);
    let edits = subscription.consume().into_inner();
    inlay_map.sync(snapshot.clone(), edits);

    // Anchor a valid inlay early in `buffer_y`'s region.
    inlay_map.splice(
        &[],
        vec![Inlay::mock_hint(
            1,
            snapshot.anchor_after(MultiBufferOffset(2)),
            "|valid|",
        )],
    );

    // Append another buffer, producing an edit at the end of the
    // multibuffer: between the valid inlay's position and where the stale
    // inlay now resolves.
    let buffer_z = cx.new(|cx| Buffer::local("zzz zzz zzz\nzzz\n", cx));
    multibuffer.update(cx, |multibuffer, cx| {
        let max_point_z = buffer_z.read(cx).max_point();
        multibuffer.set_excerpts_for_path(
            PathKey::sorted(1),
            buffer_z.clone(),
            [Point::zero()..max_point_z],
            0,
            cx,
        );
    });
    let snapshot = multibuffer.read(cx).snapshot(cx);
    let edits = subscription.consume().into_inner();
    let (inlay_snapshot, _) = inlay_map.sync(snapshot, edits);
    inlay_snapshot.check_invariants();
}

fn init_test(cx: &mut App) {
    let store = SettingsStore::test(cx);
    cx.set_global(store);
    theme_settings::init(theme::LoadThemes::JustBase, cx);
}

/// Helper to create test highlights for an inlay
fn create_inlay_highlights(
    inlay_id: InlayId,
    highlight_range: Range<usize>,
    position: Anchor,
) -> TreeMap<HighlightKey, TreeMap<InlayId, (HighlightStyle, InlayHighlight)>> {
    let mut inlay_highlights = TreeMap::default();
    let mut type_highlights = TreeMap::default();
    type_highlights.insert(
        inlay_id,
        (
            HighlightStyle::default(),
            InlayHighlight {
                inlay: inlay_id,
                range: highlight_range,
                inlay_position: position,
            },
        ),
    );
    inlay_highlights.insert(HighlightKey::Editor, type_highlights);
    inlay_highlights
}

#[gpui::test]
fn test_inlay_utf8_boundary_panic_fix(cx: &mut App) {
    init_test(cx);

    // This test verifies that we handle UTF-8 character boundaries correctly
    // when splitting inlay text for highlighting. Previously, this would panic
    // when trying to split at byte 13, which is in the middle of the '…' character.
    //
    // See https://github.com/zed-industries/zed/issues/33641
    let buffer = MultiBuffer::build_simple("fn main() {}\n", cx);
    let (mut inlay_map, _) = InlayMap::new(buffer.read(cx).snapshot(cx));

    // Create an inlay with text that contains a multi-byte character
    // The string "SortingDirec…" contains an ellipsis character '…' which is 3 bytes (E2 80 A6)
    let inlay_text = "SortingDirec…";
    let position = buffer.read(cx).snapshot(cx).anchor_before(Point::new(0, 5));

    let inlay = Inlay {
        id: InlayId::Hint(0),
        position,
        content: InlayContent::Text(text::Rope::from(inlay_text)),
    };

    let (inlay_snapshot, _) = inlay_map.splice(&[], vec![inlay]);

    // Create highlights that request a split at byte 13, which is in the middle
    // of the '…' character (bytes 12..15). We include the full character.
    let inlay_highlights = create_inlay_highlights(InlayId::Hint(0), 0..13, position);

    let highlights = crate::display_map::Highlights {
        text_highlights: None,
        inlay_highlights: Some(&inlay_highlights),
        semantic_token_highlights: None,
        styles: crate::display_map::HighlightStyles::default(),
    };

    // Collect chunks - this previously would panic
    let chunks: Vec<_> = inlay_snapshot
        .chunks(
            InlayOffset(MultiBufferOffset(0))..inlay_snapshot.len(),
            LanguageAwareStyling {
                tree_sitter: false,
                diagnostics: false,
            },
            highlights,
        )
        .collect();

    // Verify the chunks are correct
    let full_text: String = chunks.iter().map(|c| c.chunk.text).collect();
    assert_eq!(full_text, "fn maSortingDirec…in() {}\n");

    // Verify the highlighted portion includes the complete ellipsis character
    let highlighted_chunks: Vec<_> = chunks
        .iter()
        .filter(|c| c.chunk.highlight_style.is_some() && c.chunk.is_inlay)
        .collect();

    assert_eq!(highlighted_chunks.len(), 1);
    assert_eq!(highlighted_chunks[0].chunk.text, "SortingDirec…");
}

#[gpui::test]
fn test_inlay_utf8_boundaries(cx: &mut App) {
    init_test(cx);

    struct TestCase {
        inlay_text: &'static str,
        highlight_range: Range<usize>,
        expected_highlighted: &'static str,
        description: &'static str,
    }

    let test_cases = vec![
        TestCase {
            inlay_text: "Hello👋World",
            highlight_range: 0..7,
            expected_highlighted: "Hello👋",
            description: "Emoji boundary - rounds up to include full emoji",
        },
        TestCase {
            inlay_text: "Test→End",
            highlight_range: 0..5,
            expected_highlighted: "Test→",
            description: "Arrow boundary - rounds up to include full arrow",
        },
        TestCase {
            inlay_text: "café",
            highlight_range: 0..4,
            expected_highlighted: "café",
            description: "Accented char boundary - rounds up to include full é",
        },
        TestCase {
            inlay_text: "🎨🎭🎪",
            highlight_range: 0..5,
            expected_highlighted: "🎨🎭",
            description: "Multiple emojis - partial highlight",
        },
        TestCase {
            inlay_text: "普通话",
            highlight_range: 0..4,
            expected_highlighted: "普通",
            description: "Chinese characters - partial highlight",
        },
        TestCase {
            inlay_text: "Hello",
            highlight_range: 0..2,
            expected_highlighted: "He",
            description: "ASCII only - no adjustment needed",
        },
        TestCase {
            inlay_text: "👋",
            highlight_range: 0..1,
            expected_highlighted: "👋",
            description: "Single emoji - partial byte range includes whole char",
        },
        TestCase {
            inlay_text: "Test",
            highlight_range: 0..0,
            expected_highlighted: "",
            description: "Empty range",
        },
        TestCase {
            inlay_text: "🎨ABC",
            highlight_range: 2..5,
            expected_highlighted: "A",
            description: "Range starting mid-emoji skips the emoji",
        },
    ];

    for test_case in test_cases {
        let buffer = MultiBuffer::build_simple("test", cx);
        let (mut inlay_map, _) = InlayMap::new(buffer.read(cx).snapshot(cx));
        let position = buffer.read(cx).snapshot(cx).anchor_before(Point::new(0, 2));

        let inlay = Inlay {
            id: InlayId::Hint(0),
            position,
            content: InlayContent::Text(text::Rope::from(test_case.inlay_text)),
        };

        let (inlay_snapshot, _) = inlay_map.splice(&[], vec![inlay]);
        let inlay_highlights = create_inlay_highlights(
            InlayId::Hint(0),
            test_case.highlight_range.clone(),
            position,
        );

        let highlights = crate::display_map::Highlights {
            text_highlights: None,
            inlay_highlights: Some(&inlay_highlights),
            semantic_token_highlights: None,
            styles: crate::display_map::HighlightStyles::default(),
        };

        let chunks: Vec<_> = inlay_snapshot
            .chunks(
                InlayOffset(MultiBufferOffset(0))..inlay_snapshot.len(),
                LanguageAwareStyling {
                    tree_sitter: false,
                    diagnostics: false,
                },
                highlights,
            )
            .collect();

        // Verify we got chunks and they total to the expected text
        let full_text: String = chunks.iter().map(|c| c.chunk.text).collect();
        assert_eq!(
            full_text,
            format!("te{}st", test_case.inlay_text),
            "Full text mismatch for case: {}",
            test_case.description
        );

        // Verify that the highlighted portion matches expectations
        let highlighted_text: String = chunks
            .iter()
            .filter(|c| c.chunk.highlight_style.is_some() && c.chunk.is_inlay)
            .map(|c| c.chunk.text)
            .collect();
        assert_eq!(
            highlighted_text, test_case.expected_highlighted,
            "Highlighted text mismatch for case: {} (text: '{}', range: {:?})",
            test_case.description, test_case.inlay_text, test_case.highlight_range
        );
    }
}
