//! One log line in one `write` call. Services on different cores share the console, so a line that
//! takes several calls can end up inside the line of another service.

const CAPACITY: usize = 128;

/// Decimal digits of `n`.
pub fn decimal(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return &buf[i..];
        }
    }
}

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

    pub fn dec(self, v: u64) -> Self {
        self.text(decimal(v, &mut [0; 20]))
    }

    /// The low `digits` hex digits of `v`, with leading zeros.
    pub fn hex(mut self, v: u32, digits: usize) -> Self {
        for shift in (0..digits).rev().map(|i| 4 * i) {
            self = self.text(&[b"0123456789abcdef"[(v >> shift & 15) as usize]]);
        }
        self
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
    fn hex_has_a_fixed_width() {
        let mut line = Line::new(b"in=0x")
            .hex(0x81, 2)
            .text(b" sts=0x")
            .hex(0x00ab_0c0d, 8);
        assert_eq!(line.bytes(), b"in=0x81 sts=0x00ab0c0d\n");
    }

    #[test]
    fn long_line_keeps_its_newline() {
        let mut line = Line::new(&[b'a'; 200]).dec(7);
        assert_eq!(line.bytes().len(), 128);
        assert_eq!(line.bytes()[126..], *b"a\n");
    }
}
