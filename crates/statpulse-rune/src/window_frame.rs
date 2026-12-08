use objc2::MainThreadMarker;
use objc2_app_kit::{NSScreen, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use rune::{WindowHandle, raw_window_handle::RawWindowHandle};

pub fn remember(handle: &WindowHandle, restore: bool) {
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let _ = handle.with_raw_handle(|raw| {
        let RawWindowHandle::AppKit(raw) = raw.as_raw() else {
            return;
        };
        // SAFETY: the borrowed AppKit handle is a live NSView on the main thread.
        let view = unsafe { &*raw.ns_view.cast::<NSView>().as_ptr() };
        let Some(window) = view.window() else {
            return;
        };
        let name = NSString::from_str("StatPulseMain");
        let _ = window.setFrameAutosaveName(&name);
        if restore {
            let _ = window.setFrameUsingName(&name);
            let screens = NSScreen::screens(main_thread);
            let frame = window.frame();
            let areas: Vec<_> = (0..screens.count())
                .map(|i| screens.objectAtIndex(i).visibleFrame())
                .collect();
            if let Some(fitted) = fit_frame(frame, &areas)
                && fitted != frame
            {
                window.setFrame_display(fitted, false);
            }
        }
    });
}

fn fit_frame(frame: NSRect, areas: &[NSRect]) -> Option<NSRect> {
    let overlap = |area: &NSRect| {
        let w = (frame.origin.x + frame.size.width).min(area.origin.x + area.size.width)
            - frame.origin.x.max(area.origin.x);
        let h = (frame.origin.y + frame.size.height).min(area.origin.y + area.size.height)
            - frame.origin.y.max(area.origin.y);
        w.max(0.0) * h.max(0.0)
    };
    let area = areas
        .iter()
        .rev()
        .max_by(|a, b| overlap(a).total_cmp(&overlap(b)))?;
    let width = frame.size.width.min(area.size.width);
    let height = frame.size.height.min(area.size.height);
    Some(NSRect::new(
        NSPoint::new(
            frame
                .origin
                .x
                .clamp(area.origin.x, area.origin.x + area.size.width - width),
            frame
                .origin
                .y
                .clamp(area.origin.y, area.origin.y + area.size.height - height),
        ),
        NSSize::new(width, height),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn restored_frame_fits_the_most_overlapped_visible_screen_or_primary() {
        let screens = [
            rect(0.0, 30.0, 1200.0, 800.0),
            rect(-900.0, 50.0, 900.0, 600.0),
        ];
        assert_eq!(
            fit_frame(rect(-850.0, 400.0, 500.0, 550.0), &screens),
            Some(rect(-850.0, 100.0, 500.0, 550.0))
        );
        assert_eq!(
            fit_frame(rect(3000.0, -900.0, 1500.0, 900.0), &screens),
            Some(screens[0])
        );
    }
}
