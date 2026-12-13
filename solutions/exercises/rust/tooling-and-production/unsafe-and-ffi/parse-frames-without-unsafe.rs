//! Frames on an internal pub/sub link. Wire format:
//! kind (1 byte) | stream id (4 bytes, big-endian) | topic length (1 byte) | topic (ASCII)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ping = 1,
    Data = 2,
    Close = 3,
}

impl TryFrom<u8> for Kind {
    type Error = u8;

    fn try_from(byte: u8) -> Result<Self, u8> {
        match byte {
            1 => Ok(Kind::Ping),
            2 => Ok(Kind::Data),
            3 => Ok(Kind::Close),
            other => Err(other),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub kind: Kind,
    pub stream: u32,
    pub topic: &'a str,
}

const HEADER: usize = 6;

/// Reads one frame from the front of `buf`, or `None` if it is malformed.
pub fn decode(buf: &[u8]) -> Option<Frame<'_>> {
    let &[kind, s0, s1, s2, s3, len, ref rest @ ..] = buf else {
        return None;
    };
    let kind = Kind::try_from(kind).ok()?;
    let stream = u32::from_be_bytes([s0, s1, s2, s3]);
    let topic = rest.get(..usize::from(len))?;
    let topic = std::str::from_utf8(topic).ok().filter(|t| t.is_ascii())?;
    Some(Frame {
        kind,
        stream,
        topic,
    })
}

/// The frame's bytes, or `None` if the topic is longer than 255 bytes or not ASCII.
pub fn encode(frame: &Frame<'_>) -> Option<Vec<u8>> {
    let len = u8::try_from(frame.topic.len()).ok()?;
    if !frame.topic.is_ascii() {
        return None;
    }
    let mut out = Vec::with_capacity(HEADER + frame.topic.len());
    out.push(frame.kind as u8);
    out.extend_from_slice(&frame.stream.to_be_bytes());
    out.push(len);
    out.extend_from_slice(frame.topic.as_bytes());
    Some(out)
}
