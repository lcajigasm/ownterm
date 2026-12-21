use byte_unit::Byte;

use super::*;
use crate::terminal::model::test_utils::TestBlockBuilder;
use crate::test_util::mock_blockgrid;

#[test]
fn test_memory_usage_stats_construction() {
    let total_application_usage_bytes = 1024;
    let mut stats = MemoryUsageStats::new(Byte::from_u64(total_application_usage_bytes));

    let now = Local::now();

    let mut block_with_content = TestBlockBuilder::new().build();
    block_with_content.set_prompt_and_command_grid(mock_blockgrid("line1\nline2"));
    block_with_content.set_output_grid(mock_blockgrid("line3"));
    block_with_content.update_last_painted_at(now);

    let inactive_5m_block = TestBlockBuilder::new().build();
    inactive_5m_block.update_last_painted_at(now - chrono::Duration::minutes(10));

    let inactive_1h_block1 = TestBlockBuilder::new().build();
    inactive_1h_block1.update_last_painted_at(now - chrono::Duration::minutes(70));

    let inactive_1h_block2 = TestBlockBuilder::new().build();
    inactive_1h_block2.update_last_painted_at(now - chrono::Duration::minutes(70));

    let blocks = [
        block_with_content,
        inactive_5m_block,
        inactive_1h_block1,
        inactive_1h_block2,
        TestBlockBuilder::new().build(),
    ];

    stats.add_blocks(now, blocks.iter());

    assert_eq!(
        stats.total_application_usage_bytes,
        total_application_usage_bytes as usize
    );
    assert_eq!(stats.total_blocks, 5);
    assert_eq!(stats.total_lines, 3);

    assert_eq!(stats.active_block_stats.num_blocks, 1);
    assert_eq!(stats.active_block_stats.num_lines, 3);

    assert_eq!(stats.inactive_5m_stats.num_blocks, 1);
    assert_eq!(stats.inactive_5m_stats.num_lines, 0);

    assert_eq!(stats.inactive_1h_stats.num_blocks, 2);
    assert_eq!(stats.inactive_1h_stats.num_lines, 0);

    assert_eq!(stats.inactive_24h_stats.num_blocks, 1);
    assert_eq!(stats.inactive_24h_stats.num_lines, 0);
}

#[test]
fn ownterm_memory_warning_stays_local_without_resource_samples() {
    use std::cell::Cell;
    use std::rc::Rc;

    App::test(crate::ASSETS, |mut app| async move {
        assert_eq!(ChannelState::channel(), Channel::Oss);
        let warnings = Rc::new(Cell::new(0));
        let received = warnings.clone();
        let info = app.update(|ctx| {
            let info = ctx.add_model(SystemInfo::new);
            ctx.subscribe_to_model(&info, move |_, event, _| {
                if matches!(event, SystemInfoEvent::MemoryUsageHigh) {
                    received.set(received.get() + 1);
                }
            });
            info
        });
        info.update(&mut app, |info, ctx| {
            info.handle_block_created();
            info.refresh(ctx);
            assert_eq!(
                info.resource_usage_reporter
                    .blocks_created_since_last_report,
                0
            );
            assert_eq!(info.stats.iter().count(), 0);
            let low = Byte::from_u64(1);
            let high = Byte::from_u64(MEMORY_USAGE_WARNING_THRESHOLD_BYTES);
            for size in [low, high, low, high] {
                info.check_for_excessive_memory_usage(low, size, ctx);
            }
            assert!(!info.has_emitted_memory_warning_event);
            for _ in 0..3 {
                info.check_for_excessive_memory_usage(low, high, ctx);
            }
            assert!(info.has_emitted_memory_warning_event);
        });
        assert_eq!(warnings.get(), 1);
    });
}
