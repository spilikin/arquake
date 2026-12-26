//! Commands that the program gives to the consoles of server and players.
//!
//! They arrive in pieces, so they wait until the end of the tick.

use protocol::Event;

use crate::{Ent, Exit, Server};

#[derive(Default)]
pub(crate) struct Console {
    /// For the server.
    own: String,
    players: Vec<(Ent, String)>,
}

impl Console {
    pub fn add(&mut self, text: &str) {
        self.own.push_str(text);
    }

    pub fn add_for(&mut self, player: Ent, text: &str) {
        match self.players.iter_mut().find(|(ent, _)| *ent == player) {
            Some((_, waiting)) => waiting.push_str(text),
            None => self.players.push((player, text.into())),
        }
    }
}

impl Server {
    pub(crate) fn run_console(&mut self) {
        let console = std::mem::take(&mut self.console);
        for line in console.own.lines() {
            self.command(line);
        }
        for (player, text) in console.players {
            for line in text.lines() {
                self.player_command(player, line);
            }
        }
    }

    /// Only commands that end the level mean something here.
    fn command(&mut self, line: &str) {
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some("restart"), _) => {
                self.exit.get_or_insert(Exit::Restart);
            }
            (Some("map" | "changelevel"), Some(map)) => self.leave_to(map.into()),
            (Some("disconnect" | "menu_credits"), _) => {
                self.exit.get_or_insert(Exit::End);
            }
            _ => {}
        }
    }

    fn player_command(&mut self, player: Ent, line: &str) {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("bf") => self.tell(Some(player), Event::Flash),
            Some("fog") => {
                let numbers: Vec<f32> = words.filter_map(|word| word.parse().ok()).collect();
                let Some(&fog) = numbers.first_chunk::<4>() else {
                    return;
                };
                let seconds = numbers.get(4).copied().unwrap_or(0.0);
                if let Some(player) = &mut self.players[player - 1] {
                    player.fog = Some(fog);
                }
                self.tell(Some(player), Event::Fog(fog, seconds));
            }
            _ => {}
        }
    }

    /// The fog that the program has chosen for a player.
    pub(crate) fn fog(&self, player: Ent) -> Option<[f32; 4]> {
        self.players[player - 1].as_ref()?.fog
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_arrive_in_pieces() {
        let mut console = Console::default();
        for piece in ["change", "level map1", "\n"] {
            console.add(piece);
        }
        for (player, piece) in [(1, "\nfog "), (2, "bf\n"), (1, "0.05"), (1, " 1 0 0\n")] {
            console.add_for(player, piece);
        }
        assert_eq!(console.own, "changelevel map1\n");
        let expected = [(1, "\nfog 0.05 1 0 0\n"), (2, "bf\n")];
        assert_eq!(
            console.players,
            expected.map(|(ent, text)| (ent, text.into()))
        );
    }
}
