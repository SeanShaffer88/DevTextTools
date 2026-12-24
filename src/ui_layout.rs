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

/// Clamp the initial outer frame to the current monitor's actual work area.
/// Everything is in the same egui point space; `pixel` is one physical pixel
/// in those points and supplies a rounding reserve only when correction is needed.
/// A window already wholly inside the work area retains its exact saved geometry.
pub fn startup_placement(
    outer: egui::Rect,
    inner: egui::Vec2,
    work: egui::Rect,
    pixel: f32,
) -> Option<(egui::Pos2, egui::Vec2)> {
    if !outer.is_finite()
        || !work.is_finite()
        || !inner.is_finite()
        || !pixel.is_finite()
        || pixel <= 0.0
        || inner.x <= 0.0
        || inner.y <= 0.0
        || outer.width() < inner.x
        || outer.height() < inner.y
        || work.width() <= 0.0
        || work.height() <= 0.0
    {
        return None;
    }
    if work.contains_rect(outer) {
        return Some((outer.min, inner));
    }
    let frame = outer.size() - inner;
    let available = work.size() - frame - egui::Vec2::splat(pixel);
    let min = egui::vec2(MIN_CLIENT[0], MIN_CLIENT[1]);
    let client = inner.min(available.max(min));
    let size = client + frame;
    // A physically smaller work area cannot satisfy the application's minimum.
    // Keep its title and origin available instead of inventing a zero-sized client.
    let upper = (work.max - size - egui::Vec2::splat(pixel)).max(work.min);
    let position = outer.min.clamp(work.min, upper);
    Some((position, client))
}

/// Find the work rectangle of the monitor with the largest overlap (or the
/// nearest monitor for a stale off-screen saved position). Winit supplies
/// the outer rectangle in physical pixels divided by pixels_per_point.
/// Query Win32 in physical coordinates, then convert back to the same units.
#[cfg(windows)]
pub fn startup_work_area(outer: egui::Rect, pixels_per_point: f32) -> Option<egui::Rect> {
    use std::ffi::c_void;

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct MonitorInfo {
        size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetThreadDpiAwarenessContext(context: *mut c_void) -> *mut c_void;
        fn MonitorFromRect(rect: *const Rect, flags: u32) -> *mut c_void;
        fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
    }
    if !outer.is_finite()
        || !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
        || outer.width() <= 0.0
        || outer.height() <= 0.0
    {
        return None;
    }
    let px = |v: f32| (v * pixels_per_point).round() as i32;
    let rect = Rect {
        left: px(outer.left()),
        top: px(outer.top()),
        right: px(outer.right()),
        bottom: px(outer.bottom()),
    };
    // SAFETY: all structures match the Win32 RECT/MONITORINFO ABI,
    // pointers stay alive for the synchronous calls, and the previous
    // thread DPI context is restored before returning on every path.
    unsafe {
        let previous = SetThreadDpiAwarenessContext(-4isize as *mut c_void);
        if previous.is_null() {
            return None;
        }
        let monitor = MonitorFromRect(&rect, 2); // MONITOR_DEFAULTTONEAREST
        let mut info = MonitorInfo {
            size: std::mem::size_of::<MonitorInfo>() as u32,
            monitor: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            work: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            flags: 0,
        };
        let success = !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0;
        SetThreadDpiAwarenessContext(previous);
        if !success || info.work.right <= info.work.left || info.work.bottom <= info.work.top {
            return None;
        }
        Some(egui::Rect::from_min_max(
            egui::pos2(info.work.left as f32, info.work.top as f32) / pixels_per_point,
            egui::pos2(info.work.right as f32, info.work.bottom as f32) / pixels_per_point,
        ))
    }
}

#[cfg(not(windows))]
pub fn startup_work_area(_outer: egui::Rect, _pixels_per_point: f32) -> Option<egui::Rect> {
    None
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
    fn startup_placement_corrects_observed_150_percent_right_overflow() {
        let scale = 1.5;
        let outer =
            egui::Rect::from_min_size(egui::pos2(152.0, 152.0), egui::vec2(1792.0, 1196.0)) / scale;
        let inner = egui::vec2(1770.0, 1140.0) / scale;
        let work = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1368.0)) / scale;
        assert!(!work.contains_rect(outer));
        let (position, client) = startup_placement(outer, inner, work, 1.0 / scale).unwrap();
        assert_eq!(client, inner);
        assert_eq!(position.y, outer.min.y);
        let corrected = egui::Rect::from_min_size(position, client + outer.size() - inner);
        assert!(work.contains_rect(corrected));
        assert!(position.x < outer.min.x);
    }

    #[test]
    fn startup_placement_caps_175_percent_frame_to_secondary_work_area() {
        let scale = 1.75;
        // Negative-coordinate secondary monitor with taskbar above its bottom.
        let work =
            egui::Rect::from_min_max(egui::pos2(-1920.0, 0.0), egui::pos2(0.0, 1356.0)) / scale;
        let outer =
            egui::Rect::from_min_size(egui::pos2(-1830.0, 140.0), egui::vec2(2089.0, 1390.0))
                / scale;
        let inner = egui::vec2(2065.0, 1330.0) / scale;
        let (position, client) = startup_placement(outer, inner, work, 1.0 / scale).unwrap();
        assert!(client.x < inner.x && client.y < inner.y);
        assert!(client.x >= MIN_CLIENT[0] && client.y >= MIN_CLIENT[1]);
        assert!(position.x < 0.0);
        assert!(work.contains_rect(egui::Rect::from_min_size(
            position,
            client + outer.size() - inner
        )));
    }

    #[test]
    fn startup_placement_preserves_valid_saved_rect_and_refuses_invalid_geometry() {
        let work = egui::Rect::from_min_max(egui::pos2(-1920.0, 0.0), egui::pos2(0.0, 1050.0));
        let outer = egui::Rect::from_min_size(egui::pos2(-1600.0, 80.0), egui::vec2(920.0, 640.0));
        let inner = egui::vec2(904.0, 600.0);
        assert_eq!(
            startup_placement(outer, inner, work, 1.0),
            Some((outer.min, inner))
        );
        assert_eq!(startup_placement(outer, egui::Vec2::ZERO, work, 1.0), None);
        assert_eq!(startup_placement(outer, inner, work, f32::NAN), None);
    }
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
