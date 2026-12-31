use thiserror::Error;

pub const MAGIC: [u8; 4] = *b"PIT1";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 20;
pub const MAX_CHUNK_PAYLOAD: usize = 60 * 1024;
pub const MAX_CHUNKS: usize = 64;
pub const MAX_FRAME_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameChunk {
    pub frame_id: u32,
    pub flags: u8,
    pub chunk_index: u16,
    pub chunk_count: u16,
    pub payload: Vec<u8>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PacketError {
    #[error("frame is empty")]
    EmptyFrame,
    #[error("frame is too large")]
    FrameTooLarge,
    #[error("frame needs too many chunks")]
    TooManyChunks,
    #[error("bad magic")]
    BadMagic,
    #[error("bad version")]
    BadVersion,
    #[error("bad header length")]
    BadHeaderLen,
    #[error("payload length mismatch")]
    PayloadLenMismatch,
    #[error("invalid chunk index")]
    BadChunkIndex,
    #[error("invalid chunk count")]
    BadChunkCount,
    #[error("chunk is too large")]
    ChunkTooLarge,
    #[error("mixed frames")]
    MixedFrames,
    #[error("missing chunks")]
    MissingChunks,
}

pub fn packetize(frame_id: u32, flags: u8, frame: &[u8]) -> Result<Vec<FrameChunk>, PacketError> {
    if frame.is_empty() {
        return Err(PacketError::EmptyFrame);
    }
    if frame.len() > MAX_FRAME_BYTES {
        return Err(PacketError::FrameTooLarge);
    }
    let chunk_count = frame.len().div_ceil(MAX_CHUNK_PAYLOAD);
    if chunk_count > MAX_CHUNKS {
        return Err(PacketError::TooManyChunks);
    }
    Ok(frame
        .chunks(MAX_CHUNK_PAYLOAD)
        .enumerate()
        .map(|(index, payload)| FrameChunk {
            frame_id,
            flags,
            chunk_index: index as u16,
            chunk_count: chunk_count as u16,
            payload: payload.to_vec(),
        })
        .collect())
}

pub fn encode_chunk(chunk: &FrameChunk) -> Result<Vec<u8>, PacketError> {
    if chunk.payload.len() > MAX_CHUNK_PAYLOAD {
        return Err(PacketError::ChunkTooLarge);
    }
    if chunk.chunk_count == 0 || chunk.chunk_count as usize > MAX_CHUNKS {
        return Err(PacketError::BadChunkCount);
    }
    if chunk.chunk_index >= chunk.chunk_count {
        return Err(PacketError::BadChunkIndex);
    }
    let mut bytes = Vec::with_capacity(HEADER_LEN + chunk.payload.len());
    bytes.extend_from_slice(&MAGIC);
    bytes.push(VERSION);
    bytes.push(chunk.flags);
    bytes.extend_from_slice(&(HEADER_LEN as u16).to_le_bytes());
    bytes.extend_from_slice(&chunk.frame_id.to_le_bytes());
    bytes.extend_from_slice(&chunk.chunk_index.to_le_bytes());
    bytes.extend_from_slice(&chunk.chunk_count.to_le_bytes());
    bytes.extend_from_slice(&(chunk.payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&chunk.payload);
    Ok(bytes)
}

pub fn decode_chunk(bytes: &[u8]) -> Result<FrameChunk, PacketError> {
    if bytes.len() < HEADER_LEN {
        return Err(PacketError::BadHeaderLen);
    }
    if bytes[..4] != MAGIC {
        return Err(PacketError::BadMagic);
    }
    if bytes[4] != VERSION {
        return Err(PacketError::BadVersion);
    }
    let flags = bytes[5];
    let header_len = u16::from_le_bytes(bytes[6..8].try_into().unwrap()) as usize;
    if header_len != HEADER_LEN {
        return Err(PacketError::BadHeaderLen);
    }
    let frame_id = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let chunk_index = u16::from_le_bytes(bytes[12..14].try_into().unwrap());
    let chunk_count = u16::from_le_bytes(bytes[14..16].try_into().unwrap());
    let payload_len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    if chunk_count == 0 || chunk_count as usize > MAX_CHUNKS {
        return Err(PacketError::BadChunkCount);
    }
    if chunk_index >= chunk_count {
        return Err(PacketError::BadChunkIndex);
    }
    if payload_len > MAX_CHUNK_PAYLOAD {
        return Err(PacketError::ChunkTooLarge);
    }
    if bytes.len() - HEADER_LEN != payload_len {
        return Err(PacketError::PayloadLenMismatch);
    }
    Ok(FrameChunk {
        frame_id,
        flags,
        chunk_index,
        chunk_count,
        payload: bytes[HEADER_LEN..].to_vec(),
    })
}

pub fn reassemble(chunks: &[FrameChunk]) -> Result<Vec<u8>, PacketError> {
    let Some(first) = chunks.first() else {
        return Err(PacketError::MissingChunks);
    };
    if chunks.len() != first.chunk_count as usize {
        return Err(PacketError::MissingChunks);
    }
    if chunks
        .iter()
        .any(|chunk| chunk.frame_id != first.frame_id || chunk.flags != first.flags)
    {
        return Err(PacketError::MixedFrames);
    }
    let mut ordered: Vec<&FrameChunk> = chunks.iter().collect();
    ordered.sort_by_key(|chunk| chunk.chunk_index);
    let mut frame = Vec::new();
    for (expected, chunk) in ordered.into_iter().enumerate() {
        if chunk.chunk_index as usize != expected {
            return Err(PacketError::BadChunkIndex);
        }
        frame.extend_from_slice(&chunk.payload);
    }
    if frame.is_empty() {
        return Err(PacketError::EmptyFrame);
    }
    if frame.len() > MAX_FRAME_BYTES {
        return Err(PacketError::FrameTooLarge);
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packetize_splits_into_bounded_chunks() {
        let frame = vec![7u8; MAX_CHUNK_PAYLOAD * 2 + 10];
        let chunks = packetize(42, 1, &frame).unwrap();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].chunk_index, 0);
        assert_eq!(chunks[0].chunk_count, 3);
        assert_eq!(chunks[0].payload.len(), MAX_CHUNK_PAYLOAD);
        assert_eq!(chunks[2].payload.len(), 10);
        assert!(chunks.iter().all(|c| c.frame_id == 42 && c.flags == 1));
    }

    #[test]
    fn encode_decode_roundtrip() {
        let chunk = FrameChunk {
            frame_id: 9,
            flags: 0b11,
            chunk_index: 2,
            chunk_count: 5,
            payload: vec![1, 2, 3, 4],
        };
        let bytes = encode_chunk(&chunk).unwrap();
        assert_eq!(&bytes[..4], b"PIT1");
        assert_eq!(bytes.len(), HEADER_LEN + 4);
        assert_eq!(decode_chunk(&bytes).unwrap(), chunk);
    }

    #[test]
    fn reassemble_restores_frame_in_any_chunk_order() {
        let frame: Vec<u8> = (0..MAX_CHUNK_PAYLOAD * 2 + 10).map(|i| i as u8).collect();
        let mut chunks = packetize(7, 0, &frame).unwrap();
        chunks.swap(0, 2);
        assert_eq!(reassemble(&chunks).unwrap(), frame);
    }

    #[test]
    fn rejects_empty_and_oversized_frames() {
        assert_eq!(packetize(1, 0, &[]), Err(PacketError::EmptyFrame));
        let too_large = vec![0u8; MAX_FRAME_BYTES + 1];
        assert_eq!(packetize(1, 0, &too_large), Err(PacketError::FrameTooLarge));
    }

    #[test]
    fn rejects_bad_magic_and_bad_payload_len() {
        let chunk = FrameChunk {
            frame_id: 1,
            flags: 0,
            chunk_index: 0,
            chunk_count: 1,
            payload: vec![9, 9],
        };
        let mut bytes = encode_chunk(&chunk).unwrap();
        bytes[0] = b'X';
        assert_eq!(decode_chunk(&bytes), Err(PacketError::BadMagic));

        let mut bytes = encode_chunk(&chunk).unwrap();
        bytes[16] = 5;
        assert_eq!(decode_chunk(&bytes), Err(PacketError::PayloadLenMismatch));
    }

    #[test]
    fn rejects_missing_chunks_and_mixed_frames() {
        let frame = vec![1u8; MAX_CHUNK_PAYLOAD * 2];
        let chunks = packetize(3, 0, &frame).unwrap();
        assert_eq!(reassemble(&chunks[..1]), Err(PacketError::MissingChunks));

        let mut mixed = chunks.clone();
        mixed[1].frame_id = 4;
        assert_eq!(reassemble(&mixed), Err(PacketError::MixedFrames));
    }
}
