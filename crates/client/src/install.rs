//! Downloads a release, checks who made it and puts it in the place of the app.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use core_foundation::base::{OSStatus, TCFType};
use core_foundation::url::CFURL;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, msg_send};
use objc2_foundation::{NSDictionary, NSString};
use security_framework::os::macos::code_signing::{Flags, SecRequirement, SecStaticCode};

use crate::gamedata::Failure;
use crate::update::{Version, archive_name};

/// Releases can only be downloaded from here, whatever the list says.
const DOWNLOADS: &str = "https://github.com/spilikin/arquake/releases/download/";
/// Next to the app, because it has to be on the same disk.
const WORKPLACE: &str = ".arquake-update";
const MAX_ARCHIVE: u64 = 256 << 20;
const CONNECT_TIME: Duration = Duration::from_secs(15);
const DOWNLOAD_TIME: Duration = Duration::from_secs(600);

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecCodeCopyDesignatedRequirement(
        code: security_framework_sys::code_signing::SecStaticCodeRef,
        flags: u32,
        requirement: *mut security_framework_sys::code_signing::SecRequirementRef,
    ) -> OSStatus;
}

pub fn download(url: &str, max_size: u64) -> Result<Vec<u8>, Failure> {
    // The same encryption as for games. Fails if it is already set.
    let encryption = iroh_relay::tls::default_provider().as_ref().clone();
    let _ = encryption.install_default();
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .connect_timeout(CONNECT_TIME)
        .timeout(DOWNLOAD_TIME)
        // GitHub refuses clients without a name.
        .user_agent("arquake")
        .build()?;
    let response = client.get(url).send().and_then(|r| r.error_for_status());
    let response = response.map_err(|e| match e.status() {
        Some(status) => format!("GitHub answers {status}"),
        None if e.is_timeout() => "GitHub does not answer".into(),
        None => "GitHub cannot be reached".into(),
    })?;
    let mut data = Vec::new();
    let read = response.take(max_size + 1).read_to_end(&mut data);
    read.map_err(|_| "the connection to GitHub was lost")?;
    if data.len() as u64 > max_size {
        return Err("GitHub has sent too much".into());
    }
    Ok(data)
}

/// The numbers that an app on the disk carries.
pub fn version_of(app: &Path) -> Option<[u32; 3]> {
    let info = NSString::from_str(app.join("Contents/Info.plist").to_str()?);
    let key = NSString::from_str("CFBundleShortVersionString");
    // SAFETY: the methods have these signatures, and the file has text as keys.
    let value: Retained<AnyObject> = unsafe {
        let info: Option<Retained<NSDictionary<NSString, AnyObject>>> = msg_send![NSDictionary::<NSString, AnyObject>::class(), dictionaryWithContentsOfFile: &*info];
        info?.objectForKey(&key)?
    };
    let version = value.downcast::<NSString>().ok()?;
    Some(Version::parse(&version.to_string())?.numbers)
}

fn code_of(app: &Path) -> Result<SecStaticCode, Failure> {
    let url = CFURL::from_path(app, true).ok_or("the app lies in a folder with an unusual name")?;
    Ok(SecStaticCode::from_path(&url, Flags::NONE)?)
}

/// What every signature of a developer known to Apple fulfills.
fn known_developer() -> Result<SecRequirement, Failure> {
    Ok("anchor apple generic".parse()?)
}

/// What macOS demands of the next version of an app: the same name and the same
/// developer.
fn requirement(app: &Path) -> Result<SecRequirement, Failure> {
    let code = code_of(app)?;
    // Without a developer, the requirement only names this very build.
    code.check_validity(Flags::BASIC_VALIDATE_ONLY, &known_developer()?)
        .map_err(|_| "this build cannot update itself")?;
    let mut requirement = std::ptr::null_mut();
    // SAFETY: the code is valid during the call. The result belongs to the
    // caller if there was no error.
    unsafe {
        match SecCodeCopyDesignatedRequirement(code.as_concrete_TypeRef(), 0, &mut requirement) {
            0 if !requirement.is_null() => Ok(SecRequirement::wrap_under_create_rule(requirement)),
            status => Err(format!("the signature of the app cannot be read: {status}").into()),
        }
    }
}

pub fn install(app: &Path, version: &Version) -> Result<(), Failure> {
    let requirement = requirement(app)?;
    let dir = app.parent().ok_or("the app has no folder")?;
    // macOS runs apps that were never moved after the download from a copy.
    if app
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err("move ARQuake to the folder Applications first".into());
    }
    let workplace = dir.join(WORKPLACE);
    let result = install_from(&workplace, app, version, &requirement);
    let _ = fs::remove_dir_all(&workplace);
    result
}

fn install_from(
    workplace: &Path,
    app: &Path,
    version: &Version,
    requirement: &SecRequirement,
) -> Result<(), Failure> {
    if workplace.exists() {
        fs::remove_dir_all(workplace)?;
    }
    fs::create_dir(workplace).map_err(|e| format!("cannot change the app's folder: {e}"))?;
    let name = archive_name(version);
    let archive = workplace.join(&name);
    fs::write(
        &archive,
        download(&format!("{DOWNLOADS}v{version}/{name}"), MAX_ARCHIVE)?,
    )?;
    let unpacked = workplace.join("new");
    // Knows everything that apps need to stay signed.
    let mut ditto = Command::new("/usr/bin/ditto");
    let output = ditto
        .args(["-x", "-k"])
        .args([&archive, &unpacked])
        .output()?;
    if !output.status.success() {
        return Err("the download is damaged".into());
    }

    let new = unpacked.join("ARQuake.app");
    check(&new, version, requirement)?;
    swap(app, &new, &workplace.join("old.app"))
}

/// Accepts only an app of the same developer, and no older one under a new
/// name.
fn check(new: &Path, version: &Version, requirement: &SecRequirement) -> Result<(), Failure> {
    let flags = Flags::STRICT_VALIDATE | Flags::CHECK_NESTED_CODE | Flags::CHECK_ALL_ARCHITECTURES;
    let code = code_of(new)?;
    code.check_validity(flags, requirement)
        .map_err(|e| format!("the download is not genuine: {e}"))?;
    if version_of(new) != Some(version.numbers) {
        return Err("the download has another version".into());
    }
    Ok(())
}

fn swap(app: &Path, new: &Path, old: &Path) -> Result<(), Failure> {
    fs::rename(app, old).map_err(|e| format!("cannot replace the app: {e}"))?;
    if let Err(e) = fs::rename(new, app) {
        fs::rename(old, app)?;
        return Err(format!("cannot replace the app: {e}").into());
    }
    Ok(())
}

/// Opens the app once more. To be called when this one is about to end.
pub fn open_again(app: &Path) -> std::io::Result<()> {
    Command::new("/usr/bin/open").arg("-n").arg(app).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_swap_leaves_the_old_app() {
        let dir = std::env::temp_dir().join(format!("arquake-swap-{}", std::process::id()));
        let [app, new, old] = ["ARQuake.app", "new.app", "old.app"].map(|name| dir.join(name));
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("version"), "1").unwrap();
        assert!(swap(&app, &new, &old).is_err());
        assert_eq!(fs::read(app.join("version")).unwrap(), b"1");
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("version"), "2").unwrap();
        swap(&app, &new, &old).unwrap();
        assert_eq!(fs::read(app.join("version")).unwrap(), b"2");
        assert!(old.is_dir());
        fs::remove_dir_all(dir).unwrap();
    }
}
