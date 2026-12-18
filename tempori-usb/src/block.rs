//! Block request and reply words between a client and the `usbd` block endpoint.

/// Largest transfer of one request: one 4 KiB page of 512-byte blocks.
pub const MAX_BLOCKS: u8 = 8;

const OP_READ: u64 = 1;

/// Why a word is not a valid request or reply.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseError;

/// One request from a client.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request {
    /// Read `blocks` blocks starting at `lba` into the shared page of the client.
    Read { lba: u32, blocks: u8 },
}

impl From<Request> for u64 {
    fn from(req: Request) -> Self {
        let Request::Read { lba, blocks } = req;
        OP_READ << 56 | u64::from(blocks) << 40 | u64::from(lba)
    }
}

impl TryFrom<u64> for Request {
    type Error = ParseError;

    fn try_from(word: u64) -> Result<Self, ParseError> {
        let blocks = (word >> 40 & 0xff) as u8;
        let unused = word & 0x00ff_00ff_0000_0000 != 0;
        if word >> 56 != OP_READ || unused || blocks == 0 || blocks > MAX_BLOCKS {
            return Err(ParseError);
        }
        Ok(Request::Read {
            lba: word as u32,
            blocks,
        })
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
            _ => Err(ParseError),
        }
    }
}

/// Reply of the server: status in bits 63:56, byte count in bits 31:0.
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
    use super::{Reply, Request, Status};

    #[test]
    fn read_request_round_trip() {
        let req = Request::Read {
            lba: 0x0012_3456,
            blocks: 8,
        };

        let word = u64::from(req);

        assert_eq!(Request::try_from(word), Ok(req));
    }

    #[test]
    fn unknown_op_rejected() {
        assert!(Request::try_from(0xff00_0000_0000_0000).is_err());
        assert!(Request::try_from(u64::from(Request::Read { lba: 0, blocks: 0 })).is_err());
        assert!(Request::try_from(u64::from(Request::Read { lba: 0, blocks: 9 })).is_err());
    }

    #[test]
    fn reply_round_trip() {
        let r = Reply {
            status: Status::Ok,
            len: 512,
        };

        assert_eq!(Reply::try_from(u64::from(r)), Ok(r));
    }
}
