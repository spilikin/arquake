use std::collections::HashMap;

use crate::game::Ping;

/// Connections over the internet begin at a relay and find the direct path
/// within a few seconds. Pings come every two seconds.
const PINGS_UNTIL_RELAYED: u32 = 4;

/// Tells people how each player is connected, once and whenever it changes.
#[derive(Default)]
pub struct Routes(HashMap<usize, Route>);

#[derive(Default)]
struct Route {
    told: Option<Way>,
    /// In a row.
    relayed_pings: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Direct,
    Relay,
}

impl Routes {
    /// Returns the way if there is news about it.
    pub fn update(&mut self, player: usize, ping: Ping) -> Option<Way> {
        let route = self.0.entry(player).or_default();
        let way = if ping.is_relayed {
            route.relayed_pings += 1;
            if route.relayed_pings < PINGS_UNTIL_RELAYED {
                return None;
            }
            Way::Relay
        } else {
            route.relayed_pings = 0;
            Way::Direct
        };
        let is_new = route.told != Some(way);
        route.told = Some(way);
        is_new.then_some(way)
    }

    /// Others can get the number of a player who has left.
    pub fn forget(&mut self, player: usize) {
        self.0.remove(&player);
    }

    pub fn keep_only(&mut self, is_there: impl Fn(usize) -> bool) {
        self.0.retain(|&player, _| is_there(player));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lasting_changes_are_told() {
        let mut routes = Routes::default();
        let mut told = |player, relayed: &[bool]| {
            let news = relayed.iter().map(|&is_relayed| {
                let ping = Ping {
                    milliseconds: 20,
                    is_relayed,
                };
                routes.update(player, ping)
            });
            news.collect::<Vec<_>>()
        };
        let direct = Some(Way::Direct);
        let relay = Some(Way::Relay);
        assert_eq!(told(1, &[true, false, false]), [None, direct, None]);
        assert_eq!(told(2, &[true; 5]), [None, None, None, relay, None]);
        assert_eq!(told(2, &[false, true, false]), [direct, None, None]);
        assert_eq!(told(1, &[true; 4]), [None, None, None, relay]);
        routes.forget(1);
        assert!(routes.0.len() == 1);
    }
}
