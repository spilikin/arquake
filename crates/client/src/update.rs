//! Replaces the app by a newer release from GitHub.
//!
//! Homebrew looks at the version inside the app, so both ways of updating can
//! be mixed. For that, the app must keep its place.

use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use crate::gamedata::Failure;
#[cfg(target_os = "macos")]
use crate::install::{download, install, version_of};

const RELEASES: &str = "https://api.github.com/repos/spilikin/arquake/releases?per_page=30";
const MAX_LIST: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub numbers: [u32; 3],
    /// Parts of "beta.1". Empty for a finished version.
    beta: Vec<String>,
}

impl Version {
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("Cargo checks it")
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (numbers, beta) = match text.split_once('-') {
            Some((numbers, beta)) => (numbers, beta.split('.').map(String::from).collect()),
            None => (text, Vec::new()),
        };
        let is_plain = |part: &String| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        let numbers: Vec<u32> = numbers
            .split('.')
            .map(|n| n.parse().ok())
            .collect::<Option<_>>()?;
        beta.iter().all(is_plain).then_some(Self {
            numbers: numbers.try_into().ok()?,
            beta,
        })
    }

    fn is_beta(&self) -> bool {
        !self.beta.is_empty()
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        if self.is_beta() {
            write!(f, "-{}", self.beta.join("."))?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        // Numbers come before words and are not compared as text.
        let parts = |version: &Self| -> Vec<(bool, u64, String)> {
            let parts = version.beta.iter();
            let part = |part: &String| match part.parse() {
                Ok(number) => (false, number, String::new()),
                Err(_) => (true, 0, part.clone()),
            };
            parts.map(part).collect()
        };
        self.numbers
            .cmp(&other.numbers)
            .then(other.is_beta().cmp(&self.is_beta()))
            .then_with(|| parts(self).cmp(&parts(other)))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Unknown,
    Checking,
    UpToDate,
    Available(Version),
    Installing(Version),
    /// Runs from the next start on.
    Installed(Version),
    Failed(String),
}

pub struct Updater {
    app: PathBuf,
    state: State,
    /// Whether the last check looked for betas, too.
    with_betas: bool,
    work: Option<Receiver<State>>,
}

impl Updater {
    /// Nothing if this program is not an installed app.
    pub fn for_this_app() -> Option<Self> {
        let program = std::env::current_exe().ok()?.canonicalize().ok()?;
        let app = program.parent()?.parent()?.parent()?;
        let is_app = cfg!(target_os = "macos")
            && app.extension().is_some_and(|e| e == "app")
            && program.parent()?.ends_with("Contents/MacOS");
        is_app.then(|| Self {
            app: app.into(),
            state: State::Unknown,
            with_betas: false,
            work: None,
        })
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn app(&self) -> &Path {
        &self.app
    }

    fn start(
        &mut self,
        state: State,
        work: impl FnOnce() -> Result<State, Failure> + Send + 'static,
    ) {
        let (sender, receiver) = channel();
        self.state = state;
        self.work = Some(receiver);
        std::thread::spawn(move || {
            let result = work().unwrap_or_else(|e| State::Failed(e.to_string()));
            // Nobody listens any more if the app was closed.
            let _ = sender.send(result);
        });
    }

    pub fn check(&mut self, with_betas: bool) {
        if self.work.is_some() || matches!(self.state, State::Installed(_)) {
            return;
        }
        self.with_betas = with_betas;
        self.start(State::Checking, move || {
            let list = download(RELEASES, MAX_LIST)?;
            let newest = newest_release(&list, with_betas)?;
            let newest = newest.filter(|version| *version > Version::current());
            Ok(newest.map_or(State::UpToDate, State::Available))
        });
    }

    pub fn install(&mut self) {
        let State::Available(version) = &self.state else {
            return;
        };
        let (version, app) = (version.clone(), self.app.clone());
        self.start(State::Installing(version.clone()), move || {
            // Homebrew may have been faster while this program was running.
            let is_done = version_of(&app).is_some_and(|installed| {
                installed > Version::current().numbers && installed >= version.numbers
            });
            if !is_done {
                install(&app, &version)?;
            }
            Ok(State::Installed(version))
        });
    }

    /// Takes the results of finished work.
    pub fn poll(&mut self, with_betas: bool) {
        if let Some(result) = self.work.as_ref().and_then(|work| work.try_recv().ok()) {
            self.state = result;
            self.work = None;
        }
        let is_outdated = matches!(self.state, State::UpToDate | State::Available(_));
        if is_outdated && with_betas != self.with_betas {
            self.check(with_betas);
        }
    }
}

fn newest_release(list: &[u8], with_betas: bool) -> Result<Option<Version>, Failure> {
    let list: serde_json::Value = serde_json::from_slice(list)?;
    let releases = list
        .as_array()
        .ok_or("GitHub has sent no list of releases")?;
    let versions = releases.iter().filter_map(|release| {
        let version = Version::parse(release["tag_name"].as_str()?)?;
        let is_beta = release["prerelease"].as_bool()? || version.is_beta();
        let archive = archive_name(&version);
        let mut files = release["assets"].as_array()?.iter();
        let is_complete = files.any(|file| file["name"] == *archive);
        let is_wanted = is_complete && !release["draft"].as_bool()? && (with_betas || !is_beta);
        is_wanted.then_some(version)
    });
    Ok(versions.max())
}

pub fn archive_name(version: &Version) -> String {
    format!("arquake-{version}.zip")
}

/// Only the app for macOS updates itself, see [`Updater::for_this_app`].
#[cfg(not(target_os = "macos"))]
mod elsewhere {
    use super::*;

    pub fn download(_: &str, _: u64) -> Result<Vec<u8>, Failure> {
        Err("this system has no updates".into())
    }

    pub fn install(_: &Path, _: &Version) -> Result<(), Failure> {
        Err("this system has no updates".into())
    }

    pub fn version_of(_: &Path) -> Option<[u32; 3]> {
        None
    }
}
#[cfg(not(target_os = "macos"))]
use elsewhere::{download, install, version_of};

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_have_an_order() {
        let sorted = [
            "0.2.0",
            "0.9.9",
            "0.10.0-beta.2",
            "0.10.0-beta.10",
            "0.10.0-rc.1",
            "0.10.0",
            "1.0.0",
        ];
        for (i, a) in sorted.iter().enumerate() {
            assert_eq!(version(a).to_string(), *a);
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(version(a).cmp(&version(b)), i.cmp(&j), "{a} {b}");
            }
        }
        assert_eq!(version("v1.2.3"), version("1.2.3"));
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.3-",
            "1.2.3-a/../b",
            "1.2.3-a b",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn betas_are_only_offered_on_request() {
        let release = |tag: &str, prerelease: bool, draft: bool, file: &str| {
            serde_json::json!({
                "tag_name": tag, "prerelease": prerelease, "draft": draft,
                "assets": [{ "name": "ARQuake.zip" }, { "name": file }],
            })
        };
        let list = serde_json::json!([
            release("v0.9.0", false, true, "arquake-0.9.0.zip"),
            release("v0.8.0", false, false, "unfinished.zip"),
            release("v0.7.0-beta.1", true, false, "arquake-0.7.0-beta.1.zip"),
            release("v0.5.1", false, false, "arquake-0.5.1.zip"),
            release("v0.6.0", false, false, "arquake-0.6.0.zip"),
            release("v0.6.5", true, false, "arquake-0.6.5.zip"),
            release("something", false, false, "arquake.zip"),
            { "tag_name": 5 },
        ]);
        let list = serde_json::to_vec(&list).unwrap();
        let newest = |with_betas| newest_release(&list, with_betas).unwrap();
        assert_eq!(newest(false), Some(version("0.6.0")));
        assert_eq!(newest(true), Some(version("0.7.0-beta.1")));
        assert_eq!(newest_release(b"[]", true).unwrap(), None);
        assert!(newest_release(b"{}", true).is_err());
        assert!(newest_release(b"<html>", true).is_err());
    }
}
