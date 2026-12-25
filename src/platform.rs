//! Keeping the output window above everything on macOS (full-screen spaces
//! would otherwise hide it or show the menu bar).

/// `title` names the window (exactly); `frame` is the display the output belongs on: position and size in points,
/// top-left origin, as winit reports monitors (relative to the main display).
#[cfg(target_os = "macos")]
#[allow(unsafe_code, unused_unsafe)]
pub fn raise_output_windows(title: &str, frame: [f32; 4]) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSScreen, NSWindowCollectionBehavior};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: AppKit calls on the main thread with live window objects.
    unsafe {
        // AppKit counts from the bottom-left corner of the main display.
        let Some(main) = NSScreen::screens(mtm).firstObject() else {
            return;
        };
        let [x, y, w, h] = frame.map(f64::from);
        let want = NSRect::new(
            NSPoint::new(x, main.frame().size.height - y - h),
            NSSize::new(w, h),
        );
        let app = NSApplication::sharedApplication(mtm);
        for win in app.windows().iter() {
            if win.title().to_string() != title {
                continue;
            }
            if win.level() < 1000 {
                win.setLevel(1000);
                win.setCollectionBehavior(
                    NSWindowCollectionBehavior::CanJoinAllSpaces
                        | NSWindowCollectionBehavior::Stationary
                        | NSWindowCollectionBehavior::IgnoresCycle,
                );
                win.setHidesOnDeactivate(false);
                win.setHasShadow(false);
            }
            // When the window is shown, AppKit keeps it below the menu bar: it
            // comes out shifted down and shortened, leaving a strip of desktop
            // at the top. Setting the frame directly is not constrained.
            let f = win.frame();
            let off = (f.origin.x - want.origin.x).abs()
                + (f.origin.y - want.origin.y).abs()
                + (f.size.width - want.size.width).abs()
                + (f.size.height - want.size.height).abs();
            if off > 0.5 {
                win.setFrame_display(want, true);
            }
        }
    }
}

/// Quit (Cmd+Q) in the menu closes the main window instead of ending the program at once, so
/// that Lantern can ask first while a show is live. `true` when the menu was there.
#[cfg(target_os = "macos")]
#[allow(unsafe_code, unused_unsafe)]
pub fn quit_closes_window(title: &str) -> bool {
    use objc2::{sel, MainThreadMarker};
    use objc2_app_kit::NSApplication;
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    // SAFETY: AppKit calls on the main thread; the window lives as long as the program, and a
    // menu item holds its target weakly.
    unsafe {
        let app = NSApplication::sharedApplication(mtm);
        let windows = app.windows();
        let Some(win) = windows.iter().find(|w| w.title().to_string() == title) else {
            return false;
        };
        let Some(menu) = app.mainMenu() else {
            return false;
        };
        for top in menu.itemArray().iter() {
            let Some(sub) = top.submenu() else { continue };
            for item in sub.itemArray().iter() {
                if item.action() == Some(sel!(terminate:)) {
                    item.setAction(Some(sel!(performClose:)));
                    item.setTarget(Some(&win));
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(not(target_os = "macos"))]
pub fn quit_closes_window(_title: &str) -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
pub fn raise_output_windows(_title: &str, _frame: [f32; 4]) {}
