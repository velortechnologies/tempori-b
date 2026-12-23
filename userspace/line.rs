//! One log line in one `write` call. Services on different cores share the console, so a line that
//! takes several calls can end up inside the line of another service.

const CAPACITY: usize = 128;

/// Text of one line. Text beyond 127 bytes is dropped, the final newline never is.
pub struct Line {
    buf: [u8; CAPACITY],
    len: usize,
}

impl Line {
    pub fn new(text: &[u8]) -> Self {
        Self {
            buf: [0; CAPACITY],
            len: 0,
        }
        .text(text)
    }

    pub fn text(mut self, text: &[u8]) -> Self {
        let n = text.len().min(CAPACITY - 1 - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&text[..n]);
        self.len += n;
        self
    }

    pub fn dec(self, mut v: u64) -> Self {
        let mut digits = [0; 20];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                return self.text(&digits[i..]);
            }
        }
    }

    /// The line with its newline.
    pub fn bytes(&mut self) -> &[u8] {
        self.buf[self.len] = b'\n';
        &self.buf[..=self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_text_and_numbers() {
        let mut line = Line::new(b"blocks=")
            .dec(16384)
            .text(b" err=")
            .dec(0)
            .text(b" max=")
            .dec(u64::MAX);
        assert_eq!(
            line.bytes(),
            b"blocks=16384 err=0 max=18446744073709551615\n"
        );
        assert_eq!(
            line.bytes(),
            b"blocks=16384 err=0 max=18446744073709551615\n"
        );
    }

    #[test]
    fn long_line_keeps_its_newline() {
        let mut line = Line::new(&[b'a'; 200]).dec(7);
        assert_eq!(line.bytes().len(), 128);
        assert_eq!(line.bytes()[126..], *b"a\n");
    }
}
