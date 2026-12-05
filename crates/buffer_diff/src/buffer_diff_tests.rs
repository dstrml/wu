use std::{fmt::Write as _, sync::mpsc};

use super::*;
use gpui::TestAppContext;
use pretty_assertions::{assert_eq, assert_ne};
use rand::{Rng as _, rngs::StdRng};
use text::{Buffer, BufferId, ReplicaId, Rope};
use unindent::Unindent as _;
use util::test::marked_text_ranges;

#[ctor::ctor(unsafe)]
fn init_logger() {
    zlog::init_test();
}

#[gpui::test]
async fn test_buffer_diff_simple(cx: &mut gpui::TestAppContext) {
    let diff_base = "
            one
            two
            three
        "
    .unindent();

    let buffer_text = "
            one
            HELLO
            three
        "
    .unindent();

    let mut buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text);
    let mut diff = BufferDiffSnapshot::new_sync(&buffer, diff_base.clone(), cx);
    assert_hunks(
        diff.hunks_intersecting_range(
            Anchor::min_max_range_for_buffer(buffer.remote_id()),
            &buffer,
        ),
        &buffer,
        &diff_base,
        &[(1..2, "two\n", "HELLO\n", DiffHunkStatus::modified_none())],
    );

    buffer.edit([(0..0, "point five\n")]);
    diff = BufferDiffSnapshot::new_sync(&buffer, diff_base.clone(), cx);
    assert_hunks(
        diff.hunks_intersecting_range(
            Anchor::min_max_range_for_buffer(buffer.remote_id()),
            &buffer,
        ),
        &buffer,
        &diff_base,
        &[
            (0..1, "", "point five\n", DiffHunkStatus::added_none()),
            (2..3, "two\n", "HELLO\n", DiffHunkStatus::modified_none()),
        ],
    );

    diff = cx.update(|cx| BufferDiff::new(&buffer, None, None, cx).snapshot(cx));
    assert_hunks::<&str, _>(
        diff.hunks_intersecting_range(
            Anchor::min_max_range_for_buffer(buffer.remote_id()),
            &buffer,
        ),
        &buffer,
        &diff_base,
        &[],
    );
}

#[gpui::test]
async fn test_buffer_diff_with_secondary(cx: &mut gpui::TestAppContext) {
    let head_text = "
            zero
            one
            two
            three
            four
            five
            six
            seven
            eight
            nine
        "
    .unindent();

    let index_text = "
            zero
            one
            TWO
            three
            FOUR
            five
            six
            seven
            eight
            NINE
        "
    .unindent();

    let buffer_text = "
            zero
            one
            TWO
            three
            FOUR
            FIVE
            six
            SEVEN
            eight
            nine
        "
    .unindent();

    let buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text);
    let unstaged_diff = BufferDiffSnapshot::new_sync(&buffer, index_text, cx);
    let mut uncommitted_diff = BufferDiffSnapshot::new_sync(&buffer, head_text.clone(), cx);
    uncommitted_diff.secondary_diff = Some(Arc::new(unstaged_diff));

    let expected_hunks = vec![
        (2..3, "two\n", "TWO\n", DiffHunkStatus::modified_none()),
        (
            4..6,
            "four\nfive\n",
            "FOUR\nFIVE\n",
            DiffHunkStatus::modified(DiffHunkSecondaryStatus::OverlapsWithSecondaryHunk),
        ),
        (
            7..8,
            "seven\n",
            "SEVEN\n",
            DiffHunkStatus::modified(DiffHunkSecondaryStatus::HasSecondaryHunk),
        ),
    ];

    assert_hunks(
        uncommitted_diff.hunks_intersecting_range(
            Anchor::min_max_range_for_buffer(buffer.remote_id()),
            &buffer,
        ),
        &buffer,
        &head_text,
        &expected_hunks,
    );
}

#[gpui::test]
async fn test_buffer_diff_range(cx: &mut TestAppContext) {
    let diff_base = "
            one
            two
            three
            four
            five
            six
            seven
            eight
            nine
            ten
        "
    .unindent();

    let buffer_text = "
            A
            one
            B
            two
            C
            three
            HELLO
            four
            five
            SIXTEEN
            seven
            eight
            WORLD
            nine

            ten

        "
    .unindent();

    let buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text);
    let diff = BufferDiffSnapshot::new_sync(buffer.snapshot(), diff_base.clone(), cx);
    assert_eq!(
        diff.hunks_intersecting_range(
            Anchor::min_max_range_for_buffer(buffer.remote_id()),
            &buffer
        )
        .count(),
        8
    );

    assert_hunks(
        diff.hunks_intersecting_range(
            buffer.anchor_before(Point::new(7, 0))..buffer.anchor_before(Point::new(12, 0)),
            &buffer,
        ),
        &buffer,
        &diff_base,
        &[
            (6..7, "", "HELLO\n", DiffHunkStatus::added_none()),
            (9..10, "six\n", "SIXTEEN\n", DiffHunkStatus::modified_none()),
            (12..13, "", "WORLD\n", DiffHunkStatus::added_none()),
        ],
    );
}

#[gpui::test]
async fn test_stage_hunk(cx: &mut TestAppContext) {
    struct Example {
        name: &'static str,
        head_text: String,
        index_text: String,
        buffer_marked_text: String,
        final_index_text: String,
    }

    let table = [
        Example {
            name: "uncommitted hunk straddles end of unstaged hunk",
            head_text: "
                    one
                    two
                    three
                    four
                    five
                "
            .unindent(),
            index_text: "
                    one
                    TWO_HUNDRED
                    three
                    FOUR_HUNDRED
                    five
                "
            .unindent(),
            buffer_marked_text: "
                    ZERO
                    one
                    two
                    «THREE_HUNDRED
                    FOUR_HUNDRED»
                    five
                    SIX
                "
            .unindent(),
            final_index_text: "
                    one
                    two
                    THREE_HUNDRED
                    FOUR_HUNDRED
                    five
                "
            .unindent(),
        },
        Example {
            name: "uncommitted hunk straddles start of unstaged hunk",
            head_text: "
                    one
                    two
                    three
                    four
                    five
                "
            .unindent(),
            index_text: "
                    one
                    TWO_HUNDRED
                    three
                    FOUR_HUNDRED
                    five
                "
            .unindent(),
            buffer_marked_text: "
                    ZERO
                    one
                    «TWO_HUNDRED
                    THREE_HUNDRED»
                    four
                    five
                    SIX
                "
            .unindent(),
            final_index_text: "
                    one
                    TWO_HUNDRED
                    THREE_HUNDRED
                    four
                    five
                "
            .unindent(),
        },
        Example {
            name: "uncommitted hunk strictly contains unstaged hunks",
            head_text: "
                    one
                    two
                    three
                    four
                    five
                    six
                    seven
                "
            .unindent(),
            index_text: "
                    one
                    TWO
                    THREE
                    FOUR
                    FIVE
                    SIX
                    seven
                "
            .unindent(),
            buffer_marked_text: "
                    one
                    TWO
                    «THREE_HUNDRED
                    FOUR
                    FIVE_HUNDRED»
                    SIX
                    seven
                "
            .unindent(),
            final_index_text: "
                    one
                    TWO
                    THREE_HUNDRED
                    FOUR
                    FIVE_HUNDRED
                    SIX
                    seven
                "
            .unindent(),
        },
        Example {
            name: "uncommitted deletion hunk",
            head_text: "
                    one
                    two
                    three
                    four
                    five
                "
            .unindent(),
            index_text: "
                    one
                    two
                    three
                    four
                    five
                "
            .unindent(),
            buffer_marked_text: "
                    one
                    ˇfive
                "
            .unindent(),
            final_index_text: "
                    one
                    five
                "
            .unindent(),
        },
        Example {
            name: "one unstaged hunk that contains two uncommitted hunks",
            head_text: "
                    one
                    two

                    three
                    four
                "
            .unindent(),
            index_text: "
                    one
                    two
                    three
                    four
                "
            .unindent(),
            buffer_marked_text: "
                    «one

                    three // modified
                    four»
                "
            .unindent(),
            final_index_text: "
                    one

                    three // modified
                    four
                "
            .unindent(),
        },
        Example {
            name: "one uncommitted hunk that contains two unstaged hunks",
            head_text: "
                    one
                    two
                    three
                    four
                    five
                "
            .unindent(),
            index_text: "
                    ZERO
                    one
                    TWO
                    THREE
                    FOUR
                    five
                "
            .unindent(),
            buffer_marked_text: "
                    «one
                    TWO_HUNDRED
                    THREE
                    FOUR_HUNDRED
                    five»
                "
            .unindent(),
            final_index_text: "
                    ZERO
                    one
                    TWO_HUNDRED
                    THREE
                    FOUR_HUNDRED
                    five
                "
            .unindent(),
        },
    ];

    for example in table {
        let (buffer_text, ranges) = marked_text_ranges(&example.buffer_marked_text, false);
        let buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text);
        let hunk_range = buffer.anchor_before(ranges[0].start)..buffer.anchor_before(ranges[0].end);

        let unstaged_diff =
            cx.new(|cx| BufferDiff::new_with_base_text(&example.index_text, &buffer, cx));

        let uncommitted_diff = cx.new(|cx| {
            let mut diff = BufferDiff::new_with_base_text(&example.head_text, &buffer, cx);
            diff.set_secondary_diff(unstaged_diff);
            diff
        });

        uncommitted_diff.update(cx, |diff, cx| {
            let hunks = diff
                .snapshot(cx)
                .hunks_intersecting_range(hunk_range.clone(), &buffer)
                .collect::<Vec<_>>();
            for hunk in &hunks {
                assert_ne!(
                    hunk.secondary_status,
                    DiffHunkSecondaryStatus::NoSecondaryHunk
                )
            }

            let new_index_text = diff
                .stage_or_unstage_hunks(true, &hunks, &buffer, true, cx)
                .unwrap()
                .to_string();

            let hunks = diff
                .snapshot(cx)
                .hunks_intersecting_range(hunk_range.clone(), &buffer)
                .collect::<Vec<_>>();
            for hunk in &hunks {
                assert_eq!(
                    hunk.secondary_status,
                    DiffHunkSecondaryStatus::SecondaryHunkRemovalPending
                )
            }

            pretty_assertions::assert_eq!(
                new_index_text,
                example.final_index_text,
                "example: {}",
                example.name
            );
        });
    }
}

#[gpui::test]
async fn test_stage_all_with_nested_hunks(cx: &mut TestAppContext) {
    // This test reproduces a crash where staging all hunks would cause an underflow
    // when there's one large unstaged hunk containing multiple uncommitted hunks.
    let head_text = "
            aaa
            bbb
            ccc
            ddd
            eee
            fff
            ggg
            hhh
            iii
            jjj
            kkk
            lll
        "
    .unindent();

    let index_text = "
            aaa
            bbb
            CCC-index
            DDD-index
            EEE-index
            FFF-index
            GGG-index
            HHH-index
            III-index
            JJJ-index
            kkk
            lll
        "
    .unindent();

    let buffer_text = "
            aaa
            bbb
            ccc-modified
            ddd
            eee-modified
            fff
            ggg
            hhh-modified
            iii
            jjj
            kkk
            lll
        "
    .unindent();

    let buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text);

    let unstaged_diff = cx.new(|cx| BufferDiff::new_with_base_text(&index_text, &buffer, cx));
    let uncommitted_diff = cx.new(|cx| {
        let mut diff = BufferDiff::new_with_base_text(&head_text, &buffer, cx);
        diff.set_secondary_diff(unstaged_diff);
        diff
    });

    uncommitted_diff.update(cx, |diff, cx| {
        diff.stage_or_unstage_all_hunks(true, &buffer, true, cx);
    });
}

#[gpui::test]
async fn test_stage_all_with_stale_buffer(cx: &mut TestAppContext) {
    // Regression test for ZED-5R2: when the buffer is edited after the diff is
    // computed but before staging, anchor positions shift while diff_base_byte_range
    // values don't. If the primary (HEAD) hunk extends past the unstaged (index)
    // hunk, an edit in the extension region shifts the primary hunk end without
    // shifting the unstaged hunk end. The overshoot calculation then produces an
    // index_end that exceeds index_text.len().
    //
    // Setup:
    //   HEAD:   "aaa\nbbb\nccc\n"  (primary hunk covers lines 1-2)
    //   Index:  "aaa\nbbb\nCCC\n"  (unstaged hunk covers line 1 only)
    //   Buffer: "aaa\nBBB\nCCC\n"  (both lines differ from HEAD)
    //
    // The primary hunk spans buffer offsets 4..12, but the unstaged hunk only
    // spans 4..8. The pending hunk extends 4 bytes past the unstaged hunk.
    // An edit at offset 9 (inside "CCC") shifts the primary hunk end from 12
    // to 13 but leaves the unstaged hunk end at 8, making index_end = 13 > 12.
    let head_text = "aaa\nbbb\nccc\n";
    let index_text = "aaa\nbbb\nCCC\n";
    let buffer_text = "aaa\nBBB\nCCC\n";

    let mut buffer = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(1).unwrap(),
        buffer_text.to_string(),
    );

    let unstaged_diff = cx.new(|cx| BufferDiff::new_with_base_text(index_text, &buffer, cx));
    let uncommitted_diff = cx.new(|cx| {
        let mut diff = BufferDiff::new_with_base_text(head_text, &buffer, cx);
        diff.set_secondary_diff(unstaged_diff);
        diff
    });

    // Edit the buffer in the region between the unstaged hunk end (offset 8)
    // and the primary hunk end (offset 12). This shifts the primary hunk end
    // but not the unstaged hunk end.
    buffer.edit([(9..9, "Z")]);

    uncommitted_diff.update(cx, |diff, cx| {
        diff.stage_or_unstage_all_hunks(true, &buffer, true, cx);
    });
}

#[gpui::test]
async fn test_toggling_stage_and_unstage_same_hunk(cx: &mut TestAppContext) {
    let head_text = "
            one
            two
            three
        "
    .unindent();
    let index_text = head_text.clone();
    let buffer_text = "
            one
            three
        "
    .unindent();

    let buffer = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(1).unwrap(),
        buffer_text.clone(),
    );
    let unstaged_diff = cx.new(|cx| BufferDiff::new_with_base_text(&index_text, &buffer, cx));
    let uncommitted_diff = cx.new(|cx| {
        let mut diff = BufferDiff::new_with_base_text(&head_text, &buffer, cx);
        diff.set_secondary_diff(unstaged_diff.clone());
        diff
    });

    uncommitted_diff.update(cx, |diff, cx| {
        let hunk = diff.snapshot(cx).hunks(&buffer).next().unwrap();

        let new_index_text = diff
            .stage_or_unstage_hunks(true, std::slice::from_ref(&hunk), &buffer, true, cx)
            .unwrap()
            .to_string();
        assert_eq!(new_index_text, buffer_text);

        let hunk = diff.snapshot(cx).hunks(&buffer).next().unwrap();
        assert_eq!(
            hunk.secondary_status,
            DiffHunkSecondaryStatus::SecondaryHunkRemovalPending
        );

        let index_text = diff
            .stage_or_unstage_hunks(false, &[hunk], &buffer, true, cx)
            .unwrap()
            .to_string();
        assert_eq!(index_text, head_text);

        let hunk = diff.snapshot(cx).hunks(&buffer).next().unwrap();
        // optimistically unstaged (fine, could also be HasSecondaryHunk)
        assert_eq!(
            hunk.secondary_status,
            DiffHunkSecondaryStatus::SecondaryHunkAdditionPending
        );
    });
}

#[gpui::test]
async fn test_set_pending_hunks_change_covers_replaced_hunks(cx: &mut TestAppContext) {
    let base_text = "
            zero
            one
            two
            three
            four
            five
        "
    .unindent();
    let buffer_text = "
            ZERO
            one
            two
            THREE
            four
            FIVE
        "
    .unindent();
    let buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text);
    let diff = cx.new(|cx| BufferDiff::new_with_base_text(&base_text, &buffer, cx));

    // Install a whole-file pending hunk, as the no-HEAD staging paths do.
    let version = buffer.version();
    diff.update(cx, |diff, cx| {
        diff.set_pending_hunks(
            &[PendingHunk::new(
                Anchor::min_max_range_for_buffer(buffer.remote_id()),
                0..base_text.len(),
                version.clone(),
                PendingSense::SetSecondaryStatus { stage: true },
            )],
            &buffer,
            cx,
        )
    });

    let (tx, rx) = mpsc::channel();
    let subscription =
        cx.update(|cx| cx.subscribe(&diff, move |_, event, _| tx.send(event.clone()).unwrap()));

    // Replace it with a narrower hunk; the emitted change must still cover
    // the whole extent of the replaced hunk.
    diff.update(cx, |diff, cx| {
        diff.set_pending_hunks(
            &[PendingHunk::new(
                buffer.anchor_before(Point::new(3, 0))..buffer.anchor_before(Point::new(4, 0)),
                base_text.find("three").unwrap()..base_text.find("four").unwrap(),
                version,
                PendingSense::Suppress,
            )],
            &buffer,
            cx,
        )
    });

    drop(subscription);
    let events = rx.into_iter().collect::<Vec<_>>();
    match events.as_slice() {
        [
            BufferDiffEvent::DiffChanged(DiffChanged {
                changed_range: Some(changed_range),
                ..
            }),
        ] => {
            assert_eq!(
                changed_range.to_point(&buffer),
                Point::zero()..buffer.max_point(),
            );
        }
        _ => panic!("unexpected events: {:?}", events),
    }
}

#[gpui::test]
async fn test_buffer_diff_compare(cx: &mut TestAppContext) {
    let base_text = "
            zero
            one
            two
            three
            four
            five
            six
            seven
            eight
            nine
        "
    .unindent();

    let buffer_text_1 = "
            one
            three
            four
            five
            SIX
            seven
            eight
            NINE
        "
    .unindent();

    let mut buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text_1);

    let empty_diff = cx.update(|cx| BufferDiff::new(&buffer, None, None, cx).snapshot(cx));
    let diff_1 = BufferDiffSnapshot::new_sync(&buffer, base_text.clone(), cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_1.hunks,
        &empty_diff.hunks,
        &buffer,
        &buffer,
        &diff_1.base_text(),
        &diff_1.base_text(),
    );
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(0, 0)..Point::new(8, 0));
    let base_text_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_text_range.to_point(diff_1.base_text()),
        Point::new(0, 0)..Point::new(10, 0)
    );

    // Edit does affects the diff because it recalculates word diffs.
    buffer.edit_via_marked_text(
        &"
                one
                three
                four
                five
                «SIX.5»
                seven
                eight
                NINE
            "
        .unindent(),
    );
    let diff_2 = BufferDiffSnapshot::new_sync(&buffer, base_text.clone(), cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_2.hunks,
        &diff_1.hunks,
        &buffer,
        &buffer,
        diff_2.base_text(),
        diff_2.base_text(),
    );
    assert_eq!(
        changed_range.unwrap().to_point(&buffer),
        Point::new(4, 0)..Point::new(5, 0),
    );
    assert_eq!(
        base_text_changed_range
            .unwrap()
            .to_point(diff_2.base_text()),
        Point::new(6, 0)..Point::new(7, 0),
    );

    // Edit turns a deletion hunk into a modification.
    buffer.edit_via_marked_text(
        &"
                one
                «THREE»
                four
                five
                SIX.5
                seven
                eight
                NINE
            "
        .unindent(),
    );
    let diff_3 = BufferDiffSnapshot::new_sync(&buffer, base_text.clone(), cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_3.hunks,
        &diff_2.hunks,
        &buffer,
        &buffer,
        diff_3.base_text(),
        diff_3.base_text(),
    );
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(1, 0)..Point::new(2, 0));
    let base_text_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_text_range.to_point(diff_3.base_text()),
        Point::new(2, 0)..Point::new(4, 0)
    );

    // Edit turns a modification hunk into a deletion.
    buffer.edit_via_marked_text(
        &"
                one
                THREE
                four
                five«»
                seven
                eight
                NINE
            "
        .unindent(),
    );
    let diff_4 = BufferDiffSnapshot::new_sync(&buffer, base_text.clone(), cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_4.hunks,
        &diff_3.hunks,
        &buffer,
        &buffer,
        diff_4.base_text(),
        diff_4.base_text(),
    );
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(3, 4)..Point::new(4, 0));
    let base_text_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_text_range.to_point(diff_4.base_text()),
        Point::new(6, 0)..Point::new(7, 0)
    );

    // Edit introduces a new insertion hunk.
    buffer.edit_via_marked_text(
        &"
                one
                THREE
                four«
                FOUR.5
                »five
                seven
                eight
                NINE
            "
        .unindent(),
    );
    let diff_5 = BufferDiffSnapshot::new_sync(buffer.snapshot(), base_text.clone(), cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_5.hunks,
        &diff_4.hunks,
        &buffer,
        &buffer,
        diff_5.base_text(),
        diff_5.base_text(),
    );
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(3, 0)..Point::new(4, 0));
    let base_text_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_text_range.to_point(diff_5.base_text()),
        Point::new(5, 0)..Point::new(5, 0)
    );

    // Edit removes a hunk.
    buffer.edit_via_marked_text(
        &"
                one
                THREE
                four
                FOUR.5
                five
                seven
                eight
                «nine»
            "
        .unindent(),
    );
    let diff_6 = BufferDiffSnapshot::new_sync(buffer.snapshot(), base_text.clone(), cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_6.hunks,
        &diff_5.hunks,
        &buffer,
        &buffer,
        diff_6.base_text(),
        diff_6.base_text(),
    );
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(7, 0)..Point::new(8, 0));
    let base_text_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_text_range.to_point(diff_6.base_text()),
        Point::new(9, 0)..Point::new(10, 0)
    );

    buffer.edit_via_marked_text(
        &"
                one
                THREE
                four«»
                five
                seven
                eight
                «NINE»
            "
        .unindent(),
    );

    let diff_7 = BufferDiffSnapshot::new_sync(buffer.snapshot(), base_text.clone(), cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_7.hunks,
        &diff_6.hunks,
        &buffer,
        &buffer,
        diff_7.base_text(),
        diff_7.base_text(),
    );
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(2, 4)..Point::new(7, 0));
    let base_text_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_text_range.to_point(diff_7.base_text()),
        Point::new(5, 0)..Point::new(10, 0)
    );

    buffer.edit_via_marked_text(
        &"
                one
                THREE
                four
                five«»seven
                eight
                NINE
            "
        .unindent(),
    );

    let diff_8 = BufferDiffSnapshot::new_sync(buffer.snapshot(), base_text, cx);
    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &diff_8.hunks,
        &diff_7.hunks,
        &buffer,
        &buffer,
        diff_8.base_text(),
        diff_8.base_text(),
    );
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(3, 0)..Point::new(3, 4));
    let base_text_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_text_range.to_point(diff_8.base_text()),
        Point::new(5, 0)..Point::new(8, 0)
    );
}

#[gpui::test(iterations = 100)]
async fn test_staging_and_unstaging_hunks(cx: &mut TestAppContext, mut rng: StdRng) {
    fn gen_line(rng: &mut StdRng) -> String {
        if rng.random_bool(0.2) {
            "\n".to_owned()
        } else {
            let c = rng.random_range('A'..='Z');
            format!("{c}{c}{c}\n")
        }
    }

    fn gen_working_copy(rng: &mut StdRng, head: &str) -> String {
        let mut old_lines = {
            let mut old_lines = Vec::new();
            let old_lines_iter = head.lines();
            for line in old_lines_iter {
                assert!(!line.ends_with("\n"));
                old_lines.push(line.to_owned());
            }
            if old_lines.last().is_some_and(|line| line.is_empty()) {
                old_lines.pop();
            }
            old_lines.into_iter()
        };
        let mut result = String::new();
        let unchanged_count = rng.random_range(0..=old_lines.len());
        result += &old_lines
            .by_ref()
            .take(unchanged_count)
            .fold(String::new(), |mut s, line| {
                writeln!(&mut s, "{line}").unwrap();
                s
            });
        while old_lines.len() > 0 {
            let deleted_count = rng.random_range(0..=old_lines.len());
            let _advance = old_lines
                .by_ref()
                .take(deleted_count)
                .map(|line| line.len() + 1)
                .sum::<usize>();
            let minimum_added = if deleted_count == 0 { 1 } else { 0 };
            let added_count = rng.random_range(minimum_added..=5);
            let addition = (0..added_count).map(|_| gen_line(rng)).collect::<String>();
            result += &addition;

            if old_lines.len() > 0 {
                let blank_lines = old_lines.clone().take_while(|line| line.is_empty()).count();
                if blank_lines == old_lines.len() {
                    break;
                };
                let unchanged_count = rng.random_range((blank_lines + 1).max(1)..=old_lines.len());
                result +=
                    &old_lines
                        .by_ref()
                        .take(unchanged_count)
                        .fold(String::new(), |mut s, line| {
                            writeln!(&mut s, "{line}").unwrap();
                            s
                        });
            }
        }
        result
    }

    fn uncommitted_diff(
        working_copy: &language::BufferSnapshot,
        index_text: &Rope,
        head_text: String,
        cx: &mut TestAppContext,
    ) -> Entity<BufferDiff> {
        let secondary = cx.new(|cx| {
            BufferDiff::new_with_base_text(&index_text.to_string(), &working_copy.text, cx)
        });
        cx.new(|cx| {
            let mut diff = BufferDiff::new_with_base_text(&head_text, &working_copy.text, cx);
            diff.secondary_diff = Some(secondary);
            diff
        })
    }

    let operations = std::env::var("OPERATIONS")
        .map(|i| i.parse().expect("invalid `OPERATIONS` variable"))
        .unwrap_or(10);

    let rng = &mut rng;
    let head_text = ('a'..='z').fold(String::new(), |mut s, c| {
        writeln!(&mut s, "{c}{c}{c}").unwrap();
        s
    });
    let working_copy = gen_working_copy(rng, &head_text);
    let working_copy = cx.new(|cx| {
        language::Buffer::local_normalized(
            Rope::from(working_copy.as_str()),
            text::LineEnding::default(),
            cx,
        )
    });
    let working_copy = working_copy.read_with(cx, |working_copy, _| working_copy.snapshot());
    let mut index_text = if rng.random() {
        Rope::from(head_text.as_str())
    } else {
        working_copy.as_rope().clone()
    };

    let mut diff = uncommitted_diff(&working_copy, &index_text, head_text.clone(), cx);
    let mut hunks = diff.update(cx, |diff, cx| {
        diff.snapshot(cx)
            .hunks_intersecting_range(
                Anchor::min_max_range_for_buffer(diff.buffer_id),
                &working_copy,
            )
            .collect::<Vec<_>>()
    });
    if hunks.is_empty() {
        return;
    }

    for _ in 0..operations {
        let i = rng.random_range(0..hunks.len());
        let hunk = &mut hunks[i];
        let hunk_to_change = hunk.clone();
        let stage = match hunk.secondary_status {
            DiffHunkSecondaryStatus::HasSecondaryHunk => {
                hunk.secondary_status = DiffHunkSecondaryStatus::NoSecondaryHunk;
                true
            }
            DiffHunkSecondaryStatus::NoSecondaryHunk => {
                hunk.secondary_status = DiffHunkSecondaryStatus::HasSecondaryHunk;
                false
            }
            _ => unreachable!(),
        };

        index_text = diff.update(cx, |diff, cx| {
            diff.stage_or_unstage_hunks(stage, &[hunk_to_change], &working_copy, true, cx)
                .unwrap()
        });

        diff = uncommitted_diff(&working_copy, &index_text, head_text.clone(), cx);
        let found_hunks = diff.update(cx, |diff, cx| {
            diff.snapshot(cx)
                .hunks_intersecting_range(
                    Anchor::min_max_range_for_buffer(diff.buffer_id),
                    &working_copy,
                )
                .collect::<Vec<_>>()
        });
        assert_eq!(hunks.len(), found_hunks.len());

        for (expected_hunk, found_hunk) in hunks.iter().zip(&found_hunks) {
            assert_eq!(
                expected_hunk.buffer_range.to_point(&working_copy),
                found_hunk.buffer_range.to_point(&working_copy)
            );
            assert_eq!(
                expected_hunk.diff_base_byte_range,
                found_hunk.diff_base_byte_range
            );
            assert_eq!(expected_hunk.secondary_status, found_hunk.secondary_status);
        }
        hunks = found_hunks;
    }
}

#[gpui::test]
async fn test_changed_ranges(cx: &mut gpui::TestAppContext) {
    let base_text = "
            one
            two
            three
            four
            five
            six
        "
    .unindent();
    let buffer_text = "
            one
            TWO
            three
            four
            FIVE
            six
        "
    .unindent();
    let buffer = cx.new(|cx| language::Buffer::local(buffer_text, cx));
    let diff = cx
        .new(|cx| BufferDiff::new_with_base_text(&base_text, &buffer.read(cx).text_snapshot(), cx));
    cx.run_until_parked();
    let (tx, rx) = mpsc::channel();
    let subscription =
        cx.update(|cx| cx.subscribe(&diff, move |_, event, _| tx.send(event.clone()).unwrap()));

    let snapshot = buffer.update(cx, |buffer, cx| {
        buffer.set_text(
            "
                ONE
                TWO
                THREE
                FOUR
                FIVE
                SIX
            "
            .unindent(),
            cx,
        );
        buffer.text_snapshot()
    });
    let base_text_snapshot = diff.read_with(cx, |diff, cx| diff.base_text(cx));
    let update = diff
        .update(cx, |diff, cx| {
            diff.update_diff(
                snapshot.clone(),
                &base_text_snapshot,
                Some(Arc::from(base_text_snapshot.text())),
                cx,
            )
        })
        .await;
    diff.update(cx, |diff, cx| diff.set_snapshot(update, cx));
    cx.run_until_parked();
    drop(subscription);
    let events = rx.into_iter().collect::<Vec<_>>();
    match events.as_slice() {
        [
            BufferDiffEvent::DiffChanged(DiffChanged {
                changed_range: _,
                base_text_changed_range,
                extended_range: _,
                base_text_changed: _,
            }),
        ] => {
            // TODO(cole) this seems like it should pass but currently fails (see compare_hunks)
            // assert_eq!(
            //     *changed_range,
            //     Some(Anchor::min_max_range_for_buffer(
            //         buffer.read_with(cx, |buffer, _| buffer.remote_id())
            //     ))
            // );
            assert_eq!(*base_text_changed_range, Some(0..base_text.len()));
        }
        _ => panic!("unexpected events: {:?}", events),
    }
}

#[gpui::test]
async fn test_extended_range(cx: &mut TestAppContext) {
    let base_text = "
            aaa
            bbb





            ccc
            ddd
        "
    .unindent();

    let buffer_text = "
            aaa
            bbb





            CCC
            ddd
        "
    .unindent();

    let mut buffer = Buffer::new(ReplicaId::LOCAL, BufferId::new(1).unwrap(), buffer_text);
    let old_buffer = buffer.snapshot().clone();
    let diff_a = BufferDiffSnapshot::new_sync(&buffer, base_text.clone(), cx);

    buffer.edit([(Point::new(1, 3)..Point::new(1, 3), "\n")]);
    let diff_b = BufferDiffSnapshot::new_sync(&buffer, base_text, cx);

    let DiffChanged {
        changed_range,
        base_text_changed_range: _,
        extended_range,
        base_text_changed: _,
    } = compare_hunks(
        &diff_b.hunks,
        &diff_a.hunks,
        &old_buffer,
        &buffer,
        &diff_a.base_text(),
        &diff_a.base_text(),
    );

    let changed_range = changed_range.unwrap();
    assert_eq!(
        changed_range.to_point(&buffer),
        Point::new(7, 0)..Point::new(9, 0),
        "changed_range should span from old hunk position to new hunk end"
    );

    let extended_range = extended_range.unwrap();
    assert_eq!(
        extended_range.start.to_point(&buffer),
        Point::new(1, 3),
        "extended_range.start should extend to include the edit outside changed_range"
    );
    assert_eq!(
        extended_range.end.to_point(&buffer),
        Point::new(9, 0),
        "extended_range.end should collapse to changed_range.end when no edits in end margin"
    );

    let base_text_2 = "
            one
            two
            three
            four
            five
            six
            seven
            eight
        "
    .unindent();

    let buffer_text_2 = "
            ONE
            two
            THREE
            four
            FIVE
            six
            SEVEN
            eight
        "
    .unindent();

    let mut buffer_2 = Buffer::new(ReplicaId::LOCAL, BufferId::new(2).unwrap(), buffer_text_2);
    let old_buffer_2 = buffer_2.snapshot().clone();
    let diff_2a = BufferDiffSnapshot::new_sync(&buffer_2, base_text_2.clone(), cx);

    buffer_2.edit([(Point::new(4, 0)..Point::new(4, 4), "FIVE_CHANGED")]);
    let diff_2b = BufferDiffSnapshot::new_sync(&buffer_2, base_text_2, cx);

    let DiffChanged {
        changed_range,
        base_text_changed_range: _,
        extended_range,
        base_text_changed: _,
    } = compare_hunks(
        &diff_2b.hunks,
        &diff_2a.hunks,
        &old_buffer_2,
        &buffer_2,
        &diff_2a.base_text(),
        &diff_2a.base_text(),
    );

    let changed_range = changed_range.unwrap();
    assert_eq!(
        changed_range.to_point(&buffer_2),
        Point::new(4, 0)..Point::new(5, 0),
        "changed_range should be just the hunk that changed (FIVE)"
    );

    let extended_range = extended_range.unwrap();
    assert_eq!(
        extended_range.to_point(&buffer_2),
        Point::new(4, 0)..Point::new(5, 0),
        "extended_range should equal changed_range when edit is within the hunk"
    );
}

#[gpui::test]
async fn test_buffer_diff_compare_with_base_text_change(_cx: &mut TestAppContext) {
    // Use a shared base text buffer so that anchors from old and new snapshots
    // share the same remote_id and resolve correctly across versions.
    let initial_base = "aaa\nbbb\nccc\nddd\neee\n";
    let mut base_text_buffer = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(99).unwrap(),
        initial_base.to_string(),
    );

    // --- Scenario 1: Base text gains a line, producing a new deletion hunk ---
    //
    // Buffer has a modification (ccc → CCC). When the base text gains
    // a new line "XXX" after "aaa", the diff now also contains a
    // deletion for that line, and the modification hunk shifts in the
    // base text.
    let buffer_text_1 = "aaa\nbbb\nCCC\nddd\neee\n";
    let buffer = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(1).unwrap(),
        buffer_text_1.to_string(),
    );

    let old_base_snapshot_1 = base_text_buffer.snapshot().clone();
    let old_hunks_1 = compute_hunks(
        Some((Arc::from(initial_base), Rope::from(initial_base))),
        buffer.snapshot(),
        None,
    );

    // Insert "XXX\n" after "aaa\n" in the base text.
    base_text_buffer.edit([(4..4, "XXX\n")]);
    let new_base_str_1: Arc<str> = Arc::from(base_text_buffer.text().as_str());
    let new_base_snapshot_1 = base_text_buffer.snapshot();

    let new_hunks_1 = compute_hunks(
        Some((new_base_str_1.clone(), Rope::from(new_base_str_1.as_ref()))),
        buffer.snapshot(),
        None,
    );

    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &new_hunks_1,
        &old_hunks_1,
        &buffer.snapshot(),
        &buffer.snapshot(),
        &old_base_snapshot_1,
        &new_base_snapshot_1,
    );

    // The new deletion hunk (XXX) starts at buffer row 1 and the
    // modification hunk (ccc → CCC) now has a different
    // diff_base_byte_range, so the changed range spans both.
    let range = changed_range.unwrap();
    assert_eq!(range.to_point(&buffer), Point::new(1, 0)..Point::new(3, 0),);
    let base_range = base_text_changed_range.unwrap();
    assert_eq!(
        base_range.to_point(&new_base_snapshot_1),
        Point::new(1, 0)..Point::new(4, 0),
    );

    // --- Scenario 2: Base text changes to match the buffer (hunk disappears) ---
    //
    // Start fresh with a simple base text.
    let simple_base = "one\ntwo\nthree\n";
    let mut base_buf_2 = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(100).unwrap(),
        simple_base.to_string(),
    );

    let buffer_text_2 = "one\nTWO\nthree\n";
    let buffer_2 = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(2).unwrap(),
        buffer_text_2.to_string(),
    );

    let old_base_snapshot_2 = base_buf_2.snapshot().clone();
    let old_hunks_2 = compute_hunks(
        Some((Arc::from(simple_base), Rope::from(simple_base))),
        buffer_2.snapshot(),
        None,
    );

    // The base text is edited so "two" becomes "TWO", now matching the buffer.
    base_buf_2.edit([(4..7, "TWO")]);
    let new_base_str_2: Arc<str> = Arc::from(base_buf_2.text().as_str());
    let new_base_snapshot_2 = base_buf_2.snapshot();

    let new_hunks_2 = compute_hunks(
        Some((new_base_str_2.clone(), Rope::from(new_base_str_2.as_ref()))),
        buffer_2.snapshot(),
        None,
    );

    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &new_hunks_2,
        &old_hunks_2,
        &buffer_2.snapshot(),
        &buffer_2.snapshot(),
        &old_base_snapshot_2,
        &new_base_snapshot_2,
    );

    // The old modification hunk (two → TWO) is now gone because the
    // base text matches the buffer. The changed range covers where the
    // old hunk used to be.
    let range = changed_range.unwrap();
    assert_eq!(
        range.to_point(&buffer_2),
        Point::new(1, 0)..Point::new(2, 0),
    );
    let base_range = base_text_changed_range.unwrap();
    // The old hunk's diff_base_byte_range covered "two\n" (bytes 4..8).
    // anchor_after(4) is right-biased at the start of the deleted "two",
    // so after the edit replacing "two" with "TWO" it resolves past the
    // insertion to Point(1, 3).
    assert_eq!(
        base_range.to_point(&new_base_snapshot_2),
        Point::new(1, 3)..Point::new(2, 0),
    );

    // --- Scenario 3: Base text edit changes one hunk but not another ---
    //
    // Two modification hunks exist. Only one of them is resolved by
    // the base text change; the other remains identical.
    let base_3 = "aaa\nbbb\nccc\nddd\neee\n";
    let mut base_buf_3 = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(101).unwrap(),
        base_3.to_string(),
    );

    let buffer_text_3 = "aaa\nBBB\nccc\nDDD\neee\n";
    let buffer_3 = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(3).unwrap(),
        buffer_text_3.to_string(),
    );

    let old_base_snapshot_3 = base_buf_3.snapshot().clone();
    let old_hunks_3 = compute_hunks(
        Some((Arc::from(base_3), Rope::from(base_3))),
        buffer_3.snapshot(),
        None,
    );

    // Change "ddd" to "DDD" in the base text so that hunk disappears,
    // but "bbb" stays, so its hunk remains.
    base_buf_3.edit([(12..15, "DDD")]);
    let new_base_str_3: Arc<str> = Arc::from(base_buf_3.text().as_str());
    let new_base_snapshot_3 = base_buf_3.snapshot();

    let new_hunks_3 = compute_hunks(
        Some((new_base_str_3.clone(), Rope::from(new_base_str_3.as_ref()))),
        buffer_3.snapshot(),
        None,
    );

    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &new_hunks_3,
        &old_hunks_3,
        &buffer_3.snapshot(),
        &buffer_3.snapshot(),
        &old_base_snapshot_3,
        &new_base_snapshot_3,
    );

    // Only the second hunk (ddd → DDD) disappeared; the first hunk
    // (bbb → BBB) is unchanged, so the changed range covers only line 3.
    let range = changed_range.unwrap();
    assert_eq!(
        range.to_point(&buffer_3),
        Point::new(3, 0)..Point::new(4, 0),
    );
    let base_range = base_text_changed_range.unwrap();
    // anchor_after(12) is right-biased at the start of deleted "ddd",
    // so after the edit replacing "ddd" with "DDD" it resolves past
    // the insertion to Point(3, 3).
    assert_eq!(
        base_range.to_point(&new_base_snapshot_3),
        Point::new(3, 3)..Point::new(4, 0),
    );

    // --- Scenario 4: Both buffer and base text change simultaneously ---
    //
    // The buffer gains an edit that introduces a new hunk while the
    // base text also changes.
    let base_4 = "alpha\nbeta\ngamma\ndelta\n";
    let mut base_buf_4 = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(102).unwrap(),
        base_4.to_string(),
    );

    let buffer_text_4 = "alpha\nBETA\ngamma\ndelta\n";
    let mut buffer_4 = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(4).unwrap(),
        buffer_text_4.to_string(),
    );

    let old_base_snapshot_4 = base_buf_4.snapshot().clone();
    let old_buffer_snapshot_4 = buffer_4.snapshot().clone();
    let old_hunks_4 = compute_hunks(
        Some((Arc::from(base_4), Rope::from(base_4))),
        buffer_4.snapshot(),
        None,
    );

    // Edit the buffer: change "delta" to "DELTA" (new modification hunk).
    buffer_4.edit_via_marked_text(
        &"
                alpha
                BETA
                gamma
                «DELTA»
            "
        .unindent(),
    );

    // Edit the base text: change "beta" to "BETA" (resolves that hunk).
    base_buf_4.edit([(6..10, "BETA")]);
    let new_base_str_4: Arc<str> = Arc::from(base_buf_4.text().as_str());
    let new_base_snapshot_4 = base_buf_4.snapshot();

    let new_hunks_4 = compute_hunks(
        Some((new_base_str_4.clone(), Rope::from(new_base_str_4.as_ref()))),
        buffer_4.snapshot(),
        None,
    );

    let DiffChanged {
        changed_range,
        base_text_changed_range,
        extended_range: _,
        base_text_changed: _,
    } = compare_hunks(
        &new_hunks_4,
        &old_hunks_4,
        &old_buffer_snapshot_4,
        &buffer_4.snapshot(),
        &old_base_snapshot_4,
        &new_base_snapshot_4,
    );

    // The old BETA hunk (line 1) is gone and a new DELTA hunk (line 3)
    // appeared, so the changed range spans from line 1 through line 4.
    let range = changed_range.unwrap();
    assert_eq!(
        range.to_point(&buffer_4),
        Point::new(1, 0)..Point::new(4, 0),
    );
    let base_range = base_text_changed_range.unwrap();
    // The old BETA hunk's base range started at byte 6 ("beta"). After
    // the base text edit replacing "beta" with "BETA", anchor_after(6)
    // resolves past the insertion to Point(1, 4).
    assert_eq!(
        base_range.to_point(&new_base_snapshot_4),
        Point::new(1, 4)..Point::new(4, 0),
    );
}

#[gpui::test(iterations = 100)]
async fn test_patch_for_range_random(cx: &mut TestAppContext, mut rng: StdRng) {
    fn gen_line(rng: &mut StdRng) -> String {
        if rng.random_bool(0.2) {
            "\n".to_owned()
        } else {
            let c = rng.random_range('A'..='Z');
            format!("{c}{c}{c}\n")
        }
    }

    fn gen_text(rng: &mut StdRng, line_count: usize) -> String {
        (0..line_count).map(|_| gen_line(rng)).collect()
    }

    fn gen_edits_from(rng: &mut StdRng, base: &str) -> String {
        let mut old_lines: Vec<&str> = base.lines().collect();
        let mut result = String::new();

        while !old_lines.is_empty() {
            let unchanged_count = rng.random_range(0..=old_lines.len());
            for _ in 0..unchanged_count {
                if old_lines.is_empty() {
                    break;
                }
                result.push_str(old_lines.remove(0));
                result.push('\n');
            }

            if old_lines.is_empty() {
                break;
            }

            let deleted_count = rng.random_range(0..=old_lines.len().min(3));
            for _ in 0..deleted_count {
                if old_lines.is_empty() {
                    break;
                }
                old_lines.remove(0);
            }

            let minimum_added = if deleted_count == 0 { 1 } else { 0 };
            let added_count = rng.random_range(minimum_added..=3);
            for _ in 0..added_count {
                result.push_str(&gen_line(rng));
            }
        }

        result
    }

    fn random_point_in_text(rng: &mut StdRng, lines: &[&str]) -> Point {
        if lines.is_empty() {
            return Point::zero();
        }
        let row = rng.random_range(0..lines.len() as u32);
        let line = lines[row as usize];
        let col = if line.is_empty() {
            0
        } else {
            rng.random_range(0..=line.len() as u32)
        };
        Point::new(row, col)
    }

    fn random_range_in_text(rng: &mut StdRng, lines: &[&str]) -> RangeInclusive<Point> {
        let start = random_point_in_text(rng, lines);
        let end = random_point_in_text(rng, lines);
        if start <= end {
            start..=end
        } else {
            end..=start
        }
    }

    fn points_in_range(range: &RangeInclusive<Point>, lines: &[&str]) -> Vec<Point> {
        let mut points = Vec::new();
        for row in range.start().row..=range.end().row {
            if row as usize >= lines.len() {
                points.push(Point::new(row, 0));
                continue;
            }
            let line = lines[row as usize];
            let start_col = if row == range.start().row {
                range.start().column
            } else {
                0
            };
            let end_col = if row == range.end().row {
                range.end().column
            } else {
                line.len() as u32
            };
            for col in start_col..=end_col {
                points.push(Point::new(row, col));
            }
        }
        points
    }

    let rng = &mut rng;

    let line_count = rng.random_range(5..20);
    let base_text = gen_text(rng, line_count);
    let initial_buffer_text = gen_edits_from(rng, &base_text);

    let mut buffer = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(1).unwrap(),
        initial_buffer_text.clone(),
    );

    let diff = BufferDiffSnapshot::new_sync(&buffer, base_text.clone(), cx);

    let edit_count = rng.random_range(1..=5);
    for _ in 0..edit_count {
        let buffer_text = buffer.text();
        if buffer_text.is_empty() {
            buffer.edit([(0..0, gen_line(rng))]);
        } else {
            let lines: Vec<&str> = buffer_text.lines().collect();
            let start_row = rng.random_range(0..lines.len());
            let end_row = rng.random_range(start_row..=lines.len().min(start_row + 3));

            let start_col = if start_row < lines.len() {
                rng.random_range(0..=lines[start_row].len())
            } else {
                0
            };
            let end_col = if end_row < lines.len() {
                rng.random_range(0..=lines[end_row].len())
            } else {
                0
            };

            let start_offset = buffer
                .point_to_offset(Point::new(start_row as u32, start_col as u32))
                .min(buffer.len());
            let end_offset = buffer
                .point_to_offset(Point::new(end_row as u32, end_col as u32))
                .min(buffer.len());

            let (start, end) = if start_offset <= end_offset {
                (start_offset, end_offset)
            } else {
                (end_offset, start_offset)
            };

            let new_text = if rng.random_bool(0.3) {
                String::new()
            } else {
                let line_count = rng.random_range(0..=2);
                gen_text(rng, line_count)
            };

            buffer.edit([(start..end, new_text)]);
        }
    }

    let buffer_snapshot = buffer.snapshot();

    let buffer_text = buffer_snapshot.text();
    let buffer_lines: Vec<&str> = buffer_text.lines().collect();
    let base_lines: Vec<&str> = base_text.lines().collect();

    let test_count = 10;
    for _ in 0..test_count {
        let range = random_range_in_text(rng, &buffer_lines);
        let points = points_in_range(&range, &buffer_lines);

        let optimized_patch = diff.patch_for_buffer_range(range.clone(), &buffer_snapshot);
        let naive_patch = diff.patch_for_buffer_range_naive(&buffer_snapshot);

        for point in points {
            let optimized_edit = optimized_patch.edit_for_old_position(point);
            let naive_edit = naive_patch.edit_for_old_position(point);

            assert_eq!(
                optimized_edit,
                naive_edit,
                "patch_for_buffer_range mismatch at point {:?} in range {:?}\nbase_text: {:?}\ninitial_buffer: {:?}\ncurrent_buffer: {:?}",
                point,
                range,
                base_text,
                initial_buffer_text,
                buffer_snapshot.text()
            );
        }
    }

    for _ in 0..test_count {
        let range = random_range_in_text(rng, &base_lines);
        let points = points_in_range(&range, &base_lines);

        let optimized_patch = diff.patch_for_base_text_range(range.clone(), &buffer_snapshot);
        let naive_patch = diff.patch_for_base_text_range_naive(&buffer_snapshot);

        for point in points {
            let optimized_edit = optimized_patch.edit_for_old_position(point);
            let naive_edit = naive_patch.edit_for_old_position(point);

            assert_eq!(
                optimized_edit,
                naive_edit,
                "patch_for_base_text_range mismatch at point {:?} in range {:?}\nbase_text: {:?}\ninitial_buffer: {:?}\ncurrent_buffer: {:?}",
                point,
                range,
                base_text,
                initial_buffer_text,
                buffer_snapshot.text()
            );
        }
    }
}

#[gpui::test]
async fn test_set_base_text_with_crlf(cx: &mut gpui::TestAppContext) {
    let base_text_crlf = "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n";
    let base_text_lf = "one\ntwo\nthree\nfour\nfive\n";
    assert_ne!(base_text_crlf.len(), base_text_lf.len());

    let buffer_text = "one\nTWO\nthree\nfour\nfive\n";
    let buffer = Buffer::new(
        ReplicaId::LOCAL,
        BufferId::new(1).unwrap(),
        buffer_text.to_string(),
    );
    let buffer_snapshot = buffer.snapshot();

    let diff = cx.new(|cx| BufferDiff::new(&buffer_snapshot, None, None, cx));
    diff.update(cx, |diff, cx| {
        diff.set_base_text(Some(Arc::from(base_text_crlf)), buffer_snapshot.clone(), cx)
    })
    .await;
    cx.run_until_parked();

    let snapshot = diff.update(cx, |diff, cx| diff.snapshot(cx));
    snapshot.buffer_point_to_base_text_range(Point::new(0, 0), &buffer_snapshot);
    snapshot.buffer_point_to_base_text_range(Point::new(1, 0), &buffer_snapshot);
}
