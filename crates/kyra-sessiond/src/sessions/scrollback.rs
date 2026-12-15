//! Capped ring of raw output bytes.

use std::collections::VecDeque;

pub const MAX_LINES: usize = 10_000;
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Keeps the tail of the output; never decodes UTF-8.
pub struct Scrollback {
    bytes: VecDeque<u8>,
    newlines: usize,
    max_lines: usize,
    max_bytes: usize,
}

impl Scrollback {
    pub fn new(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            newlines: 0,
            max_lines,
            max_bytes,
        }
    }

    pub fn push(&mut self, data: &[u8]) {
        self.newlines += data.iter().filter(|&&b| b == b'\n').count();
        self.bytes.extend(data);
        self.trim_lines();
        self.trim_bytes();
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.bytes.iter().copied().collect()
    }

    /// Drops whole lines from the front until at most `max_lines` remain.
    fn trim_lines(&mut self) {
        while self.newlines > self.max_lines {
            self.pop_front();
        }
    }

    fn trim_bytes(&mut self) {
        while self.bytes.len() > self.max_bytes {
            self.pop_front();
        }
    }

    fn pop_front(&mut self) -> Option<u8> {
        let byte = self.bytes.pop_front()?;
        if byte == b'\n' {
            self.newlines -= 1;
        }
        Some(byte)
    }
}

impl Default for Scrollback {
    fn default() -> Self {
        Self::new(MAX_LINES, MAX_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_last_max_lines() {
        let mut sb = Scrollback::new(3, 1 << 20);
        for i in 0..10 {
            sb.push(format!("l{i}\n").as_bytes());
        }
        assert_eq!(sb.snapshot(), b"l7\nl8\nl9\n");
    }

    #[test]
    fn output_without_newlines_is_capped_by_bytes() {
        let mut sb = Scrollback::new(10_000, 1024);
        sb.push(&vec![b'x'; 5000]);
        assert_eq!(sb.snapshot().len(), 1024);
    }

    #[test]
    fn a_multibyte_char_split_across_pushes_survives() {
        let mut sb = Scrollback::new(10, 1024);
        sb.push(&[0xe2, 0x82]);
        sb.push(&[0xac, b'\n']);
        assert_eq!(sb.snapshot(), "€\n".as_bytes());
    }
}
