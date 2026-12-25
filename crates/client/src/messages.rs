use std::collections::VecDeque;

const LOG_LINES: usize = 4;
const LOG_TIME: f64 = 4.0;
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

    pub fn log(&self, time: f64) -> impl Iterator<Item = &str> {
        let recent = self.log.iter().filter(move |(t, _)| time - t < LOG_TIME);
        recent.map(|(_, line)| line.as_str())
    }

    pub fn centered(&self, time: f64) -> Option<&str> {
        let (_, text) = self.center.as_ref().filter(|(until, _)| time < *until)?;
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_pieces_and_forgets_old_lines() {
        let mut messages = Messages::default();
        let log = |messages: &Messages, time| messages.log(time).collect::<Vec<_>>().join("|");
        messages.print("You got ", 1.0);
        assert_eq!(log(&messages, 1.0), "");
        messages.print("the key\n", 1.0);
        messages.print("one\ntwo\nthree\n", 2.0);
        assert_eq!(log(&messages, 2.0), "You got the key|one|two|three");
        assert_eq!(log(&messages, 5.5), "one|two|three");
        assert_eq!(log(&messages, 9.0), "");
    }
}
