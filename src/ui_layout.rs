/// Native workbench geometry in egui logical points. No persisted UI state.
pub const MIN_CLIENT: [f32; 2] = [880.0, 500.0];
pub const DEFAULT_CLIENT: [f32; 2] = [1180.0, 760.0];
pub const NAV_WIDTH: f32 = 207.0;
pub const HISTORY_WIDTH: f32 = 280.0;

pub fn compact_chrome(width: f32) -> bool {
    width < 1100.0
}

pub fn dual_editors(width: f32) -> bool {
    width >= 650.0
}

/// One rail at compact widths; opening history wins over a stale browser
/// toggle from another window size. Desktop permits both rails.
pub fn browser_visible(
    compact: bool,
    desktop_open: bool,
    compact_open: bool,
    history: bool,
) -> bool {
    if compact {
        compact_open && !history
    } else {
        desktop_open
    }
}

/// Prioritize the selected operation without reordering the full More menu.
/// Measure only the maximum number of actions that can be shown.
pub fn quick_tools<'a>(
    items: &'a [(usize, &'static str)],
    selected: Option<usize>,
) -> Vec<&'a (usize, &'static str)> {
    items
        .iter()
        .find(|(i, _)| Some(*i) == selected)
        .into_iter()
        .chain(items.iter().filter(|(i, _)| Some(*i) != selected))
        .take(5)
        .collect()
}

/// Reserve frame and taskbar room when the native monitor size is known.
/// This is a conservative startup size cap, not a work-area measurement.
pub fn startup_client(current: [f32; 2], monitor: [f32; 2]) -> [f32; 2] {
    if !monitor.iter().all(|v| v.is_finite() && *v > 0.0) {
        return current;
    }
    [
        current[0].min((monitor[0] - 24.0).max(MIN_CLIENT[0])),
        current[1].min((monitor[1] - 80.0).max(MIN_CLIENT[1])),
    ]
}

/// Keep the scroll viewport bounded regardless of document length or
/// parameter presence. The surrounding content scrolls at very short heights.
pub fn editor_height(available: f32) -> f32 {
    (available - 24.0).max(90.0)
}

/// Admit only complete quick actions, reserving a More button at all widths.
pub fn quick_count(available: f32, widths: &[f32], spacing: f32, reserved: f32) -> usize {
    let mut used = reserved;
    widths
        .iter()
        .take_while(|&&width| {
            used += width + spacing;
            used <= available
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_and_desktop_by_logical_size_not_dpi_assumptions() {
        assert!(!compact_chrome(1180.0));
        assert!(compact_chrome(1000.0));
        assert!(compact_chrome(MIN_CLIENT[0]));
        assert!(dual_editors(960.0));
        assert!(!dual_editors(500.0));
    }

    #[test]
    fn oversized_saved_client_is_capped_for_high_scale() {
        let result = startup_client(DEFAULT_CLIENT, [1920.0 / 1.75, 1080.0 / 1.75]);
        assert!(result[0] < 1100.0 && result[1] < 550.0);
        assert!(result[0] >= MIN_CLIENT[0] && result[1] >= MIN_CLIENT[1]);
        assert_eq!(
            startup_client(DEFAULT_CLIENT, [1920.0, 1080.0]),
            DEFAULT_CLIENT
        );
        assert_eq!(
            startup_client(DEFAULT_CLIENT, [f32::NAN, 1080.0]),
            DEFAULT_CLIENT
        );
    }

    #[test]
    fn tool_strip_preserves_more_and_never_admits_partial_labels() {
        let widths = [130.0, 120.0, 200.0, 100.0];
        assert_eq!(quick_count(520.0, &widths, 8.0, 110.0), 2);
        assert_eq!(quick_count(110.0, &widths, 8.0, 110.0), 0);
        assert_eq!(quick_count(800.0, &widths, 8.0, 110.0), 4);
    }

    #[test]
    fn compact_history_wins_over_stale_browser_without_changing_desktop_toggle() {
        assert!(browser_visible(false, true, false, true));
        assert!(browser_visible(true, false, true, false));
        assert!(!browser_visible(true, true, true, true));
        assert!(!browser_visible(true, true, false, false));
    }

    #[test]
    fn selected_quick_action_appears_once_and_full_menu_order_is_unchanged() {
        let tools = [
            (0, "Uppercase"),
            (1, "Lowercase"),
            (2, "Title Case"),
            (3, "Sentence"),
            (4, "Camel"),
            (5, "Snake"),
        ];
        let quick = quick_tools(&tools, Some(5));
        assert_eq!(
            quick.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            vec![5, 0, 1, 2, 3]
        );
        assert_eq!(tools[0], (0, "Uppercase"));
        assert_eq!(quick_tools(&tools, None).len(), 5);
        assert!(quick_tools(&[], None).is_empty());
    }

    #[test]
    fn bounded_editor_uses_surplus_height_without_zero_or_negative_extent() {
        assert_eq!(editor_height(428.0), 404.0);
        assert_eq!(editor_height(204.0), 180.0);
        assert_eq!(editor_height(0.0), 90.0);
    }
}
