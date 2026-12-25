use std::fmt;

use data_encoding::BASE64URL_NOPAD;
use iroh::{EndpointId, SecretKey};

pub(crate) type Pass = [u8; 16];

/// The page in `docs/`. Most programs only make web links clickable. What follows
/// the `#` stays in the browser.
const PAGE: &str = "https://spilikin.github.io/arquake/#";
/// What the page opens.
const SCHEME: &str = "arquake://join/";
const KEY: usize = 32;
const INVITATION: usize = KEY + size_of::<Pass>();

/// What makes this computer recognizable. To be kept, and to be kept secret.
#[derive(Clone)]
pub struct Identity {
    pub(crate) host: SecretKey,
    /// Another one for joining, so that both work at the same time.
    pub(crate) guest: SecretKey,
    pub(crate) pass: Pass,
}

fn new_pass() -> Pass {
    let random = SecretKey::generate().to_bytes();
    std::array::from_fn(|i| random[i])
}

impl Identity {
    pub fn generate() -> Self {
        Self {
            host: SecretKey::generate(),
            guest: SecretKey::generate(),
            pass: new_pass(),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (host, rest) = bytes.split_first_chunk::<KEY>()?;
        let (guest, pass) = rest.split_first_chunk::<KEY>()?;
        Some(Self {
            host: SecretKey::from_bytes(host),
            guest: SecretKey::from_bytes(guest),
            pass: pass.try_into().ok()?,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let keys = [self.host.to_bytes(), self.guest.to_bytes()].concat();
        [keys.as_slice(), &self.pass].concat()
    }

    pub fn invitation(&self) -> Invitation {
        Invitation {
            host: self.host.public(),
            pass: self.pass,
        }
    }

    /// Makes all invitations so far useless.
    pub fn renew(&mut self) {
        self.pass = new_pass();
    }
}

/// Lets others join. Written as a link to a page that opens the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub(crate) host: EndpointId,
    pub(crate) pass: Pass,
}

impl Invitation {
    pub fn has_same_host(&self, other: &Self) -> bool {
        self.host == other.host
    }

    /// Finds an invitation in a text, such as a message that was copied whole.
    pub fn find(text: &str) -> Option<Self> {
        let mut starts = [PAGE, SCHEME].into_iter();
        let code = starts.find_map(|start| Some(text.split_once(start)?.1))?;
        let is_code = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        let end = code.find(|c| !is_code(c)).unwrap_or(code.len());
        let bytes = BASE64URL_NOPAD.decode(&code.as_bytes()[..end]).ok()?;
        let bytes: [u8; INVITATION] = bytes.try_into().ok()?;
        let (host, pass) = bytes.split_first_chunk::<KEY>()?;
        Some(Self {
            host: EndpointId::from_bytes(host).ok()?,
            pass: pass.try_into().ok()?,
        })
    }
}

impl fmt::Display for Invitation {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let bytes = [&self.host.as_bytes()[..], &self.pass].concat();
        write!(f, "{PAGE}{}", BASE64URL_NOPAD.encode(&bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitations_survive_a_message() {
        let mut identity = Identity::generate();
        let invitation = identity.invitation();
        let link = invitation.to_string();
        assert_eq!(link.len(), PAGE.len() + 64);
        let opened = link.replace(PAGE, SCHEME);
        assert_eq!(Invitation::find(&opened), Some(invitation));
        let message = format!("Komm, wir spielen: {link}.\nBis gleich!");
        assert_eq!(Invitation::find(&message), Some(invitation));
        let shorter = &link[..link.len() - 1];
        for text in ["", "arquake://join/", "192.168.0.7", shorter] {
            assert_eq!(Invitation::find(text), None, "{text}");
        }
        assert_eq!(Invitation::find(&format!("{link}AAAA")), None);

        let copy = Identity::from_bytes(&identity.to_bytes()).unwrap();
        assert_eq!(copy.invitation(), invitation);
        assert!(Identity::from_bytes(&identity.to_bytes()[1..]).is_none());
        identity.renew();
        assert_eq!(identity.invitation().host, invitation.host);
        assert_ne!(identity.invitation(), invitation);
    }
}
