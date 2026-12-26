use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationWillFinishLaunchingNotification, NSImage, NSMenuItem,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSData, NSFileManager, NSNotification,
    NSNotificationCenter, NSString, NSURL,
};

use crate::gamedata::{self, Failure, Imported, Progress, Wanted};

/// Event class and number of an opened link.
const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
/// Class and number of the event for opened files.
const CORE_EVENT: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_FILES: u32 = u32::from_be_bytes(*b"odoc");
/// The parameter with the link or the files.
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

/// A link that was opened and waits for the game.
static LINK: Mutex<Option<String>> = Mutex::new(None);

/// Files that were opened and wait for the game.
static FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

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
            // SAFETY: the methods below have the signature of such a handler, and
            // `receive_events` keeps the receiver forever.
            unsafe {
                let () = msg_send![
                    &manager,
                    setEventHandler: self,
                    andSelector: sel!(handleEvent:withReplyEvent:),
                    forEventClass: GET_URL,
                    andEventID: GET_URL,
                ];
                let () = msg_send![
                    &manager,
                    setEventHandler: self,
                    andSelector: sel!(openFiles:withReplyEvent:),
                    forEventClass: CORE_EVENT,
                    andEventID: OPEN_FILES,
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

        #[unsafe(method(openFiles:withReplyEvent:))]
        fn open_files(&self, event: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
            // SAFETY: all methods have these signatures. The items of a list
            // count from 1.
            let urls: Vec<Retained<NSURL>> = unsafe {
                let list: Option<Retained<NSAppleEventDescriptor>> =
                    msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT];
                let len: isize = list.as_ref().map_or(0, |list| msg_send![list, numberOfItems]);
                let items = (1..=len).filter_map(|i| {
                    let item: Option<Retained<NSAppleEventDescriptor>> =
                        msg_send![list.as_ref()?, descriptorAtIndex: i];
                    msg_send![&item?, fileURLValue]
                });
                items.collect()
            };
            let paths = urls.iter().filter_map(|url| url.path());
            let paths = paths.map(|path| PathBuf::from(path.to_string()));
            FILES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(paths);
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

/// Listens for links and files of the app. To be called once and before the
/// event loop runs, because what starts the app arrives while it launches.
pub fn receive_events() {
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

pub fn take_files() -> Vec<PathBuf> {
    std::mem::take(&mut FILES.lock().unwrap_or_else(PoisonError::into_inner))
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

/// Asks for Quake or an expansion and imports it to `place`. Returns nothing if
/// the user gave up.
pub fn choose_data(
    wanted: Wanted,
    place: &Path,
    progress: &Progress,
) -> Result<Option<Imported>, Failure> {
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
    let (mut prompt, retry) = match wanted {
        Wanted::Quake => (
            "Choose the folder of your Quake copy, which contains the folder id1, \
             or a game file with the ending arq.",
            "There is no Quake in that folder. Choose the one that contains id1, \
             or a game file with the ending arq.",
        ),
        Wanted::Expansion => (
            "Choose the folder of Dawn of the Machine, which is called mg3, \
             or a file with the ending arq.",
            "There is no expansion that ARQuake knows. Choose the folder mg3 \
             or a file with the ending arq.",
        ),
    };
    loop {
        let answer = run_script("JavaScript", SCRIPT, &[prompt])?;
        let Some(answer) = answer.filter(|path| !path.is_empty()) else {
            return Ok(None);
        };
        let imported = gamedata::import(wanted, Path::new(&answer), place, progress)?;
        if imported.is_some() {
            return Ok(imported);
        }
        prompt = retry;
    }
}

/// Gets Quake before there is a window: from the files that somebody has opened,
/// from what was delivered with the app, or by asking. Returns false if the user
/// gave up.
pub fn get_first_game(opened: Vec<PathBuf>, place: &Path) -> Result<bool, Failure> {
    let mut files = opened;
    if files.is_empty() {
        files.extend(gamedata::find_delivered());
    }
    if !files.is_empty() {
        let place = place.to_owned();
        let result = show_progress(move |progress| open_data(&files, &place, progress));
        match result {
            Ok(Some(_)) => return Ok(true),
            Ok(None) => {}
            Err(e) => show_error(&e.to_string()),
        }
    }
    let place = place.to_owned();
    let result = show_progress(move |progress| choose_data(Wanted::Quake, &place, progress));
    Ok(result?.is_some())
}

/// Imports files that somebody has opened, see [`gamedata::open`].
pub fn open_data(
    files: &[PathBuf],
    place: &Path,
    progress: &Progress,
) -> Result<Option<Imported>, Failure> {
    const QUESTION: &str = "function run([text]) {
        const app = Application.currentApplication();
        app.includeStandardAdditions = true;
        app.activate();
        app.displayDialog(text, {
            withTitle: 'ARQuake', buttons: ['Cancel', 'Replace'],
            defaultButton: 'Replace', cancelButton: 'Cancel',
        });
    }";
    gamedata::open(files, place, progress, || {
        let text = "Replace the Quake in this app with the one that you have opened? \
                    Your original files, settings and saved games stay.";
        run_script("JavaScript", QUESTION, &[text]).is_ok_and(|answer| answer.is_some())
    })
}

/// Copying can take long, so a small panel shows how far it is.
fn show_progress(
    work: impl FnOnce(&Progress) -> Result<Option<Imported>, Failure> + Send + 'static,
) -> Result<Option<Imported>, Failure> {
    const PATIENCE: Duration = Duration::from_millis(700);
    const STEP: Duration = Duration::from_millis(100);
    let progress = Arc::new(Progress::default());
    let own_progress = Arc::clone(&progress);
    let import = std::thread::spawn(move || work(&own_progress));
    let mut panel = None;
    let mut copying_since = None;
    while !import.is_finished() {
        std::thread::sleep(STEP);
        let Some(text) = progress.text() else {
            // Another dialog is open.
            (panel, copying_since) = (None, None);
            continue;
        };
        let since = *copying_since.get_or_insert_with(Instant::now);
        if panel.is_none() && since.elapsed() > PATIENCE {
            panel = Panel::open().ok();
        }
        if let Some(panel) = &mut panel {
            panel.show(progress.share().unwrap_or(0.0), &text);
        }
    }
    import.join().map_err(|_| "copying the game failed")?
}

/// A window with a bar. It belongs to another program, see [`choose_data`].
struct Panel(Child);

impl Panel {
    fn open() -> io::Result<Self> {
        const SCRIPT: &str = "ObjC.import('AppKit');
        function run() {
            const app = $.NSApplication.sharedApplication;
            app.setActivationPolicy($.NSApplicationActivationPolicyAccessory);
            const titled = 1, buffered = 2;
            const window = $.NSWindow.alloc.initWithContentRectStyleMaskBackingDefer(
                $.NSMakeRect(0, 0, 360, 80), titled, buffered, false);
            window.title = 'ARQuake';
            const label = $.NSTextField.labelWithString('');
            label.frame = $.NSMakeRect(20, 44, 320, 20);
            const bar = $.NSProgressIndicator.alloc.initWithFrame($.NSMakeRect(20, 18, 320, 20));
            bar.indeterminate = false;
            bar.maxValue = 1;
            window.contentView.addSubview(label);
            window.contentView.addSubview(bar);
            window.center;
            window.makeKeyAndOrderFront(null);
            app.activateIgnoringOtherApps(true);
            const input = $.NSFileHandle.fileHandleWithStandardInput;
            while (true) {
                const data = input.availableData;
                if (data.length == 0) return;
                const text = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding);
                const lines = ObjC.unwrap(text).trim().split('\\n');
                const [share, ...words] = lines[lines.length - 1].split(' ');
                bar.doubleValue = Number(share);
                label.stringValue = words.join(' ');
                while (true) {
                    const event = app.nextEventMatchingMaskUntilDateInModeDequeue(
                        $.NSEventMaskAny, $.NSDate.dateWithTimeIntervalSinceNow(0.01),
                        $.NSDefaultRunLoopMode, true);
                    if (event.isNil()) break;
                    app.sendEvent(event);
                }
            }
        }";
        let child = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self(child))
    }

    fn show(&mut self, share: f32, text: &str) {
        if let Some(input) = &mut self.0.stdin {
            // Copying goes on even if nobody can see it.
            let _ = writeln!(input, "{share} {text}");
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        // The script ends with its input.
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// Asks the system to fetch a file from iCloud. Returns before it is there.
pub fn download(path: &Path) -> Result<(), String> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSFileManager::defaultManager()
        .startDownloadingUbiquitousItemAtURL_error(&url)
        .map_err(|e| e.localizedDescription().to_string())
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
