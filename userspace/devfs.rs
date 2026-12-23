//! Device path protocol for scheduled EL0 clients. One decimal instance (v1).
pub const REGISTER: u64 = 0x52454700;
pub const OPEN: u64 = 0x4f504e00;
/// Instance id of the USB block endpoint `/bird/dev/sda`.
pub const SDA_ID: u64 = 48;
/// `usbd` reply to the registry when the bus has no storage interface ("NOD\0").
pub const NO_DEVICE: u64 = 0x4e4f_4400;
/// Low byte: instance id. The server lost the device ("REM\0"). Its sessions stay refused.
pub const REMOVED: u64 = 0x5245_4d00;
/// What a block server reports when it registers its device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockInfo {
    pub blocks: u64,
    pub block_len: u64,
    /// `backend | speed << 8 | port << 16 | hub_port << 24`.
    pub info: u64,
}
/// Message of the block server to the registry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Notice {
    Registered(BlockInfo),
    Removed,
    /// The server runs, but no device is present.
    NoDevice,
}
/// Assembles notices from single IPC words. A registration takes four words.
#[derive(Default)]
pub struct Notices {
    words: [u64; 3],
    missing: usize,
}
impl Notices {
    /// Takes the next word. `Ok(None)` means that more words follow. `Err` returns an unknown word.
    pub fn push(&mut self, word: u64) -> Result<Option<Notice>, u64> {
        if self.missing > 0 {
            self.words[self.words.len() - self.missing] = word;
            self.missing -= 1;
            let [blocks, block_len, info] = self.words;
            return Ok((self.missing == 0).then_some(Notice::Registered(BlockInfo {
                blocks,
                block_len,
                info,
            })));
        }
        const REGISTER_SDA: u64 = REGISTER | SDA_ID;
        const REMOVED_SDA: u64 = REMOVED | SDA_ID;
        match word {
            REGISTER_SDA => {
                self.missing = self.words.len();
                Ok(None)
            }
            REMOVED_SDA => Ok(Some(Notice::Removed)),
            NO_DEVICE => Ok(Some(Notice::NoDevice)),
            word => Err(word),
        }
    }
}
pub fn block_instance(path: &str) -> Option<u64> {
    (path == "/bird/dev/sda").then_some(SDA_ID)
}
pub fn instance(path: &str) -> Option<u8> {
    let [n] = path.strip_prefix("/bird/dev/i2c")?.as_bytes() else {
        return None;
    };
    n.is_ascii_digit().then(|| n - b'0')
}
pub fn arg(id: u8) -> Option<u64> {
    if id > 9 {
        return None;
    }
    Some(u64::from_le_bytes([
        b'-',
        b'i',
        b' ',
        b'0' + id,
        0,
        0,
        0,
        0,
    ]))
}
pub fn parse(arg: u64) -> Option<u8> {
    let id = arg.to_le_bytes()[3].checked_sub(b'0')?;
    (self::arg(id)? == arg).then_some(id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sda_path() {
        assert_eq!(block_instance("/bird/dev/sda"), Some(SDA_ID));
        assert_eq!(block_instance("/bird/dev/sdb"), None);
        assert_eq!(block_instance("/dev/sda"), None);
    }
    #[test]
    fn registration_takes_four_words() {
        let mut n = Notices::default();

        for word in [REGISTER | SDA_ID, 16384, 512] {
            assert_eq!(n.push(word), Ok(None));
        }
        let sda = BlockInfo {
            blocks: 16384,
            block_len: 512,
            info: 0x0101,
        };
        assert_eq!(n.push(0x0101), Ok(Some(Notice::Registered(sda))));
        assert_eq!(n.push(REMOVED | SDA_ID), Ok(Some(Notice::Removed)));
    }
    /// A value of the registration can look like a message.
    #[test]
    fn registration_words_are_not_messages() {
        let mut n = Notices::default();
        n.push(REGISTER | SDA_ID).unwrap();
        n.push(NO_DEVICE).unwrap();
        n.push(REMOVED | SDA_ID).unwrap();

        assert!(matches!(
            n.push(0),
            Ok(Some(Notice::Registered(BlockInfo {
                blocks: NO_DEVICE,
                ..
            })))
        ));
        assert_eq!(n.push(NO_DEVICE), Ok(Some(Notice::NoDevice)));
    }
    #[test]
    fn unknown_message_rejected() {
        assert_eq!(Notices::default().push(REGISTER), Err(REGISTER));
        assert_eq!(Notices::default().push(7), Err(7));
    }
    #[test]
    fn canonical() {
        for id in 0..10 {
            assert_eq!(parse(arg(id).unwrap()), Some(id))
        }
        assert_eq!(instance("/bird/dev/i2c0"), Some(0));
        for p in [
            "/dev/i2c0",
            "/bird/dev/i2c",
            "/bird/dev/i2c00",
            "/bird/dev/i2c0/",
            "/bird/dev/i2c-",
            "/bird/dev/i2cX",
        ] {
            assert_eq!(instance(p), None)
        }
        assert_eq!(parse(0), None);
        assert_eq!(arg(10), None);
    }
}
