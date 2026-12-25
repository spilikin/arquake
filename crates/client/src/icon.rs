use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::NSData;

/// Without an app bundle, macOS shows a generic icon unless the running program
/// brings its own.
pub fn show_in_dock() {
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(include_bytes!("../assets/icon.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        let app = NSApplication::sharedApplication(main_thread);
        // SAFETY: the image is complete and AppKit keeps its own reference.
        unsafe { app.setApplicationIconImage(Some(&image)) };
    }
}
