//! Request and reply words of a block endpoint such as `/bird/dev/sda`.
//!
//! The words name no USB type: any EL0 block driver can serve them. The data of a request goes
//! through one page that the client shares with the server. [`super::blockdev`] is the client.

/// Page that carries the data of one request.
pub const PAGE_LEN: usize = 4096;
/// Block length of the endpoint.
pub const BLOCK_LEN: usize = 512;
/// Largest transfer of one request: one page.
pub const MAX_BLOCKS: u8 = (PAGE_LEN / BLOCK_LEN) as u8;

const OP_READ: u8 = 1;
const OP_WRITE: u8 = 2;
const OP_FLUSH: u8 = 3;
const OP_CAPACITY: u8 = 4;

/// Why a word is not a valid request or reply.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseError;

/// One request from a client: op in bits 63:56, block count in bits 47:40, LBA in bits 31:0.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request {
    /// Read `blocks` blocks starting at `lba` into the shared page.
    Read { lba: u32, blocks: u8 },
    /// Write `blocks` blocks starting at `lba` from the shared page.
    Write { lba: u32, blocks: u8 },
    /// Move the write cache of the device to the medium.
    Flush,
    /// Store the block count as a little-endian `u64` in the shared page.
    Capacity,
}

impl From<Request> for u64 {
    fn from(req: Request) -> Self {
        let (op, lba, blocks) = match req {
            Request::Read { lba, blocks } => (OP_READ, lba, blocks),
            Request::Write { lba, blocks } => (OP_WRITE, lba, blocks),
            Request::Flush => (OP_FLUSH, 0, 0),
            Request::Capacity => (OP_CAPACITY, 0, 0),
        };
        u64::from(op) << 56 | u64::from(blocks) << 40 | u64::from(lba)
    }
}

impl TryFrom<u64> for Request {
    type Error = ParseError;

    fn try_from(word: u64) -> Result<Self, ParseError> {
        let lba = word as u32;
        let blocks = (word >> 40) as u8;
        let req = match (word >> 56) as u8 {
            OP_READ => Request::Read { lba, blocks },
            OP_WRITE => Request::Write { lba, blocks },
            OP_FLUSH => Request::Flush,
            OP_CAPACITY => Request::Capacity,
            _ => return Err(ParseError),
        };
        if let Request::Read { blocks, .. } | Request::Write { blocks, .. } = req
            && !(1..=MAX_BLOCKS).contains(&blocks)
        {
            return Err(ParseError);
        }
        // Encoding again rejects every bit that the request does not use.
        if u64::from(req) != word {
            return Err(ParseError);
        }
        Ok(req)
    }
}

/// Result code of a reply.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ok = 0,
    Io = 1,
    Range = 2,
    BadRequest = 3,
    Gone = 4,
    /// The medium is write protected.
    Protected = 5,
}

impl TryFrom<u8> for Status {
    type Error = ParseError;

    fn try_from(code: u8) -> Result<Self, ParseError> {
        match code {
            0 => Ok(Status::Ok),
            1 => Ok(Status::Io),
            2 => Ok(Status::Range),
            3 => Ok(Status::BadRequest),
            4 => Ok(Status::Gone),
            5 => Ok(Status::Protected),
            _ => Err(ParseError),
        }
    }
}

/// Reply of the server: status in bits 63:56, byte count in bits 31:0.
///
/// The byte count is zero unless the status is [`Status::Ok`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reply {
    pub status: Status,
    pub len: u32,
}

impl From<Reply> for u64 {
    fn from(r: Reply) -> Self {
        (r.status as u64) << 56 | u64::from(r.len)
    }
}

impl TryFrom<u64> for Reply {
    type Error = ParseError;

    fn try_from(word: u64) -> Result<Self, ParseError> {
        if word & 0x00ff_ffff_0000_0000 != 0 {
            return Err(ParseError);
        }
        Ok(Reply {
            status: Status::try_from((word >> 56) as u8)?,
            len: word as u32,
        })
    }
}

#[cfg(test)]
mod test {
    use super::{MAX_BLOCKS, ParseError, Reply, Request, Status};

    #[test]
    fn request_round_trip() {
        let lba = 0x8012_3456;
        for req in [
            Request::Read { lba, blocks: 1 },
            Request::Read {
                lba,
                blocks: MAX_BLOCKS,
            },
            Request::Write { lba, blocks: 3 },
            Request::Flush,
            Request::Capacity,
        ] {
            assert_eq!(Request::try_from(u64::from(req)), Ok(req));
        }
    }

    #[test]
    fn request_words_keep_their_layout() {
        let read = Request::Read { lba: 7, blocks: 8 };
        let write = Request::Write { lba: 7, blocks: 8 };

        assert_eq!(u64::from(read), 0x0100_0800_0000_0007);
        assert_eq!(u64::from(write), 0x0200_0800_0000_0007);
    }

    #[test]
    fn invalid_requests_rejected() {
        for word in [
            0,
            0xff00_0000_0000_0000,
            // No blocks, or more than one page.
            u64::from(Request::Read { lba: 0, blocks: 0 }),
            u64::from(Request::Write { lba: 0, blocks: 9 }),
            // Unused bits.
            0x0101_0100_0000_0000,
            0x0100_0101_0000_0000,
            0x0300_0000_0000_0001,
            0x0400_0100_0000_0000,
        ] {
            assert_eq!(Request::try_from(word), Err(ParseError), "{word:#x}");
        }
    }

    #[test]
    fn reply_round_trip() {
        for status in [
            Status::Ok,
            Status::Io,
            Status::Range,
            Status::BadRequest,
            Status::Gone,
            Status::Protected,
        ] {
            let r = Reply { status, len: 512 };

            assert_eq!(Reply::try_from(u64::from(r)), Ok(r));
        }
        assert!(Reply::try_from(6 << 56).is_err());
        assert!(Reply::try_from(1 << 32).is_err());
    }
}
