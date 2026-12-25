use std::error::Error;
use std::io::{self, IsTerminal};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSApplicationWillFinishLaunchingNotification, NSImage};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSData, NSNotification, NSNotificationCenter,
    NSString,
};

use crate::options::GAME_FILE;

/// Event class and number of an opened link, and the parameter with its text.
const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

/// A link that was opened and waits for the game.
static LINK: Mutex<Option<String>> = Mutex::new(None);

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and there is no Drop.
    #[unsafe(super(NSObject))]
    struct LinkReceiver;

    impl LinkReceiver {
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
    let receiver: Retained<LinkReceiver> = unsafe { msg_send![LinkReceiver::alloc(), init] };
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
    if let Err(e) = run_script(SCRIPT, &[message]) {
        eprintln!("cannot show a dialog: {e}");
    }
}

/// Asks for the folder of a Quake copy and remembers it as a link at `place`.
/// Returns false if the user gave up.
pub fn choose_game(place: &Path) -> Result<bool, Box<dyn Error>> {
    // The dialogs belong to another program, because winit insists on being the
    // first to set up AppKit in this one.
    const SCRIPT: &str = "on run argv
        activate
        return POSIX path of (choose folder with prompt (item 1 of argv))
    end run";
    let mut prompt =
        "Choose the folder of your Quake copy. It contains the folder id1 or the file quake.arq.";
    loop {
        let Some(answer) = run_script(SCRIPT, &[prompt])? else {
            return Ok(false);
        };
        let Some(folder) = game_folder(Path::new(&answer)) else {
            prompt =
                "There is no Quake in that folder. Choose the one that contains id1 or quake.arq.";
            continue;
        };
        if let Some(parent) = place.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Only an old link may go, never a folder with files.
        if place.is_symlink() {
            std::fs::remove_file(place)?;
        }
        symlink(folder, place)?;
        return Ok(true);
    }
}

/// People may also pick `id1` itself or the folder of the rerelease.
fn game_folder(chosen: &Path) -> Option<PathBuf> {
    let mut candidates = chosen.ancestors().take(3);
    let found = candidates.find(|dir| {
        let has_pak = |id1: &str| dir.join(id1).join("pak0.pak").is_file();
        has_pak("rerelease/id1") || has_pak("id1") || dir.join(GAME_FILE).is_file()
    })?;
    let is_rerelease = found.file_name().is_some_and(|name| name == "rerelease");
    let folder = if is_rerelease { found.parent()? } else { found };
    Some(folder.to_path_buf())
}

/// Runs an AppleScript. Returns `None` if the user cancelled it.
fn run_script(script: &str, args: &[&str]) -> io::Result<Option<String>> {
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", script])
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_game_from_any_of_its_folders() {
        let root = std::env::temp_dir().join(format!("arquake-folders-{}", std::process::id()));
        for id1 in ["id1", "rerelease/id1"] {
            std::fs::create_dir_all(root.join("game").join(id1)).unwrap();
            std::fs::write(root.join("game").join(id1).join("pak0.pak"), "").unwrap();
        }
        std::fs::create_dir_all(root.join("other")).unwrap();
        let game = Some(root.join("game"));
        for chosen in ["game", "game/id1", "game/rerelease", "game/rerelease/id1"] {
            assert_eq!(game_folder(&root.join(chosen)), game, "{chosen}");
        }
        assert_eq!(game_folder(&root.join("other")), None);
        std::fs::write(root.join("other").join(GAME_FILE), "").unwrap();
        assert_eq!(game_folder(&root.join("other")), Some(root.join("other")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
