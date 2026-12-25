use std::collections::VecDeque;

use render::{Place, Text};
use server::Totals;

const LOG_LINES: usize = 4;
const LOG_TIME: f64 = 3.0;
const CENTER_TIME: f64 = 3.0;

/// Texts that the game shows for a while.
#[derive(Default)]
pub struct Messages {
    log: VecDeque<(f64, String)>,
    /// The last part of the log, still without a line break.
    unfinished: String,
    center: Option<(f64, String)>,
}

impl Messages {
    /// The game prints lines in pieces.
    pub fn print(&mut self, text: &str, time: f64) {
        self.unfinished.push_str(text);
        while let Some((line, rest)) = self.unfinished.split_once('\n') {
            if !line.is_empty() {
                self.log.push_back((time, line.into()));
            }
            self.unfinished = rest.into();
        }
        while self.log.len() > LOG_LINES {
            self.log.pop_front();
        }
    }

    pub fn center(&mut self, text: String, time: f64) {
        self.center = Some((time + CENTER_TIME, text));
    }

    pub fn at(&self, time: f64) -> Vec<Text> {
        let log = self.log.iter().filter(|(t, _)| time - t < LOG_TIME);
        let log: Vec<&str> = log.map(|(_, line)| line.as_str()).collect();
        let mut texts = vec![Text {
            place: Place::TopLeft,
            text: log.join("\n"),
        }];
        if let Some((_, text)) = self.center.as_ref().filter(|(until, _)| time < *until) {
            texts.push(Text {
                place: Place::Middle,
                text: text.clone(),
            });
        }
        texts
    }
}

pub fn results(title: &str, totals: &Totals) -> String {
    let [secrets, all_secrets] = totals.secrets;
    let [monsters, all_monsters] = totals.monsters;
    format!(
        "{title}\n\ntime {}:{:02}\nsecrets {secrets} of {all_secrets}\nmonsters {monsters} of {all_monsters}",
        totals.seconds / 60,
        totals.seconds % 60,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_pieces_and_forgets_old_lines() {
        let mut messages = Messages::default();
        messages.print("You got ", 1.0);
        assert_eq!(messages.at(1.0)[0].text, "");
        messages.print("the key\n", 1.0);
        messages.print("one\ntwo\nthree\n", 2.0);
        assert_eq!(messages.at(2.0)[0].text, "You got the key\none\ntwo\nthree");
        assert_eq!(messages.at(4.5)[0].text, "one\ntwo\nthree");
        assert_eq!(messages.at(9.0)[0].text, "");
    }
}
