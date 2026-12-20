//! Bounded, in-memory mod-console delivery. File export is a separate command.
use std::collections::VecDeque;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Debug,
    Error,
}
impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Error => "ERR",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub level: Level,
    pub message: String,
}
#[derive(Default)]
pub struct Buffer {
    lines: VecDeque<Line>,
}
impl Buffer {
    pub fn push(&mut self, line: Line) {
        if self.lines.len() == 512 {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }
    pub fn take(&mut self) -> Vec<Line> {
        self.lines.drain(..).collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn console_delivery_is_bounded_and_drains_once_without_collapsing_equal_lines() {
        let mut buffer = Buffer::default();
        for _ in 0..900 {
            buffer.push(Line {
                level: Level::Debug,
                message: "same event".into(),
            });
        }
        let lines = buffer.take();
        assert_eq!(lines.len(), 512);
        assert!(lines.iter().all(|line| line.message == "same event"));
        assert!(buffer.take().is_empty());
    }
}
