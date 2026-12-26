use std::io::{self, IsTerminal};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationWillFinishLaunchingNotification, NSImage, NSMenuItem,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSData, NSNotification, NSNotificationCenter,
    NSString,
};

use crate::gamedata::{self, Failure};

/// Event class and number of an opened link, and the parameter with its text.
const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

/// A link that was opened and waits for the game.
static LINK: Mutex<Option<String>> = Mutex::new(None);

/// Whether the item for the settings was chosen.
static SETTINGS: AtomicBool = AtomicBool::new(false);

/// Whether the item for updates was chosen.
static UPDATES: AtomicBool = AtomicBool::new(false);

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and there is no Drop.
    #[unsafe(super(NSObject))]
    struct Receiver;

    impl Receiver {
        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _: &NSNotification) {
            let manager = NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: the method below has the signature of such a handler, and
            // `receive_links` keeps the receiver forever.
            unsafe {
                let () = msg_send![
                    &manager,
                    setEventHandler: self,
                    andSelector: sel!(handleEvent:withReplyEvent:),
                    forEventClass: GET_URL,
                    andEventID: GET_URL,
                ];
            }
        }

        #[unsafe(method(showSettings:))]
        fn show_settings(&self, _: &NSMenuItem) {
            SETTINGS.store(true, Ordering::Relaxed);
        }

        #[unsafe(method(showUpdates:))]
        fn show_updates(&self, _: &NSMenuItem) {
            UPDATES.store(true, Ordering::Relaxed);
        }

        #[unsafe(method(handleEvent:withReplyEvent:))]
        fn handle_event(&self, event: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
            // SAFETY: both methods have these signatures.
            let text: Option<Retained<NSString>> = unsafe {
                let link: Option<Retained<NSAppleEventDescriptor>> =
                    msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT];
                link.and_then(|link| msg_send![&link, stringValue])
            };
            if let Some(text) = text {
                *LINK.lock().unwrap_or_else(PoisonError::into_inner) = Some(text.to_string());
            }
        }
    }
);

/// Listens for links of the app. To be called before the event loop runs,
/// because the link that starts the app arrives while it launches.
pub fn receive_links() {
    // SAFETY: NSObject can always be created like this.
    let receiver: Retained<Receiver> = unsafe { msg_send![Receiver::alloc(), init] };
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the receiver has this method and stays forever.
    unsafe {
        center.addObserver_selector_name_object(
            &receiver,
            sel!(willFinishLaunching:),
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
        );
    }
    std::mem::forget(receiver);
}

pub fn take_link() -> Option<String> {
    LINK.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Adds the usual items to the menu bar that winit has made.
pub fn add_menu_items() {
    /// Below the item about the app and a line.
    const POSITION: isize = 2;
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main_thread);
    let menu = app.mainMenu().and_then(|bar| bar.itemAtIndex(0)?.submenu());
    let Some(menu) = menu.filter(|menu| menu.numberOfItems() >= POSITION) else {
        return;
    };
    let item = |title: &str, action, key: &str| {
        // SAFETY: NSObject can always be created like this. The receiver has
        // the methods with this signature and stays forever.
        unsafe {
            let receiver: Retained<Receiver> = msg_send![Receiver::alloc(), init];
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                main_thread.alloc(),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            );
            item.setTarget(Some(&receiver));
            std::mem::forget(receiver);
            item
        }
    };
    let items = [
        item("Check for Updates…", sel!(showUpdates:), ""),
        item("Settings…", sel!(showSettings:), ","),
        NSMenuItem::separatorItem(main_thread),
    ];
    for (position, item) in (POSITION..).zip(items) {
        menu.insertItem_atIndex(&item, position);
    }
}

pub fn take_update_request() -> bool {
    UPDATES.swap(false, Ordering::Relaxed)
}

pub fn take_settings_request() -> bool {
    SETTINGS.swap(false, Ordering::Relaxed)
}

/// Without an app bundle, macOS shows a generic icon unless the running program
/// brings its own.
pub fn show_in_dock() {
    let Some(main_thread) = MainThreadMarker::new().filter(|_| !is_bundled()) else {
        return;
    };
    let data = NSData::with_bytes(include_bytes!("../assets/icon.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        let app = NSApplication::sharedApplication(main_thread);
        // SAFETY: the image is complete and AppKit keeps its own reference.
        unsafe { app.setApplicationIconImage(Some(&image)) };
    }
}

fn is_bundled() -> bool {
    let program = std::env::current_exe().and_then(|path| path.canonicalize());
    program.is_ok_and(|path| {
        path.parent()
            .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
    })
}

/// Whether the app was opened from the Finder or the Dock, where nobody sees
/// what it prints.
pub fn needs_dialogs() -> bool {
    is_bundled() && !io::stderr().is_terminal()
}

pub fn show_error(message: &str) {
    const SCRIPT: &str = "on run argv
        activate
        display alert \"ARQuake\" message (item 1 of argv) as critical
    end run";
    if let Err(e) = run_script("AppleScript", SCRIPT, &[message]) {
        eprintln!("cannot show a dialog: {e}");
    }
}

/// Asks for a Quake copy and imports it to `place`. Returns false if the user
/// gave up.
pub fn choose_game(place: &Path) -> Result<bool, Failure> {
    // The dialogs belong to another program, because winit insists on being the
    // first to set up AppKit in this one. AppleScript only has separate dialogs
    // for files and folders.
    const SCRIPT: &str = "ObjC.import('AppKit');
    function run(argv) {
        const app = $.NSApplication.sharedApplication;
        app.setActivationPolicy($.NSApplicationActivationPolicyAccessory);
        const panel = $.NSOpenPanel.openPanel;
        panel.canChooseFiles = true;
        panel.canChooseDirectories = true;
        panel.allowedFileTypes = $(['arq']);
        panel.message = argv[0];
        app.activateIgnoringOtherApps(true);
        const isChosen = panel.runModal == $.NSModalResponseOK;
        return isChosen ? ObjC.unwrap(panel.URL.path) : '';
    }";
    let mut prompt = "Choose the folder of your Quake copy, which contains the folder id1, \
                      or a game file with the ending arq.";
    loop {
        let answer = run_script("JavaScript", SCRIPT, &[prompt])?;
        let Some(answer) = answer.filter(|path| !path.is_empty()) else {
            return Ok(false);
        };
        if gamedata::import(Path::new(&answer), place)? {
            return Ok(true);
        }
        prompt = "There is no Quake in that folder. Choose the one that contains id1, \
                  or a game file with the ending arq.";
    }
}

/// Runs a script for macOS. Returns `None` if the user cancelled it.
fn run_script(language: &str, script: &str, args: &[&str]) -> io::Result<Option<String>> {
    let output = Command::new("/usr/bin/osascript")
        .args(["-l", language, "-e", script])
        .args(args)
        .output()?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        return Ok(Some(text.trim_end_matches('\n').into()));
    }
    let message = String::from_utf8_lossy(&output.stderr);
    if message.contains("(-128)") {
        Ok(None)
    } else {
        Err(io::Error::other(message.trim().to_string()))
    }
}
