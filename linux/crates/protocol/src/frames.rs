//! Binary frames (§6.2, §9): one kind byte, then the kind's own layout.

/// §6.2 file chunk.
pub const KIND_FILE_CHUNK: u8 = 0x01;
/// §3.6 encrypted envelope (outermost after `ready`).
pub const KIND_ENVELOPE: u8 = 0x02;
/// §8.7 video frame.
pub const KIND_VIDEO: u8 = 0x03;

/// Header length of a file chunk: kind, transfer id, file index, offset.
pub const CHUNK_HEADER: usize = 17;

/// One file chunk (§6.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk<'a> {
    pub transfer: u32,
    pub file: u32,
    pub offset: u64,
    pub payload: &'a [u8],
}

impl Chunk<'_> {
    /// The frame: `0x01 | u32 id | u32 file | u64 offset | payload`, all big-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CHUNK_HEADER + self.payload.len());
        out.push(KIND_FILE_CHUNK);
        out.extend_from_slice(&self.transfer.to_be_bytes());
        out.extend_from_slice(&self.file.to_be_bytes());
        out.extend_from_slice(&self.offset.to_be_bytes());
        out.extend_from_slice(self.payload);
        out
    }
}

/// Reads a chunk frame; `None` for another kind, a short header, an empty or oversized payload.
pub fn decode_chunk(frame: &[u8]) -> Option<Chunk<'_>> {
    if frame.len() <= CHUNK_HEADER || frame[0] != KIND_FILE_CHUNK {
        return None;
    }
    let payload = &frame[CHUNK_HEADER..];
    if payload.len() > crate::consts::MAX_CHUNK_PAYLOAD {
        return None;
    }
    Some(Chunk {
        transfer: u32::from_be_bytes(frame[1..5].try_into().ok()?),
        file: u32::from_be_bytes(frame[5..9].try_into().ok()?),
        offset: u64::from_be_bytes(frame[9..17].try_into().ok()?),
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_round_trip() {
        let c = Chunk { transfer: 7, file: 2, offset: 1 << 33, payload: &[0xAA, 0xBB] };
        let f = c.encode();
        assert_eq!(f.len(), CHUNK_HEADER + 2);
        assert_eq!(&f[..9], &[1, 0, 0, 0, 7, 0, 0, 0, 2]);
        assert_eq!(decode_chunk(&f), Some(c));
    }

    #[test]
    fn rejects_other_frames() {
        assert_eq!(decode_chunk(&[KIND_VIDEO; 30]), None);
        assert_eq!(decode_chunk(&[KIND_FILE_CHUNK; CHUNK_HEADER]), None, "a chunk carries at least one byte");
    }
}
