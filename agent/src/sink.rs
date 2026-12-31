use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::encoder::{self, FrameChunk};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SinkStats {
    pub frames: u64,
    pub chunks: u64,
    pub payload_bytes: u64,
}

pub fn connect(path: &Path) -> Result<UnixStream> {
    let mut last_error = None;
    for _ in 0..50 {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Err(last_error
        .map(|error| anyhow::anyhow!(error))
        .unwrap_or_else(|| anyhow::anyhow!("could not connect to {}", path.display())))
}

pub fn write_chunk(stream: &mut UnixStream, chunk: &FrameChunk) -> Result<()> {
    let bytes = encoder::encode_chunk(chunk)?;
    let len = u32::try_from(bytes.len()).context("chunk too large for wire")?;
    stream.write_all(&len.to_be_bytes())?;
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

fn read_chunk(reader: &mut impl Read) -> Result<Option<Vec<u8>>> {
    let mut len_bytes = [0u8; 4];
    match reader.read_exact(&mut len_bytes) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let len = u32::from_be_bytes(len_bytes) as usize;
    if len == 0 || len > encoder::HEADER_LEN + encoder::MAX_CHUNK_PAYLOAD {
        bail!("bad chunk length: {len}");
    }
    let mut bytes = vec![0u8; len];
    reader.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}

pub fn run_sink(socket: &Path, out: &Path, seconds: u64) -> Result<SinkStats> {
    if socket.exists() {
        std::fs::remove_file(socket)?;
    }
    let listener =
        UnixListener::bind(socket).with_context(|| format!("bind {}", socket.display()))?;
    eprintln!("sink: listening on {}", socket.display());
    listener.set_nonblocking(false)?;
    let (mut stream, _) = listener.accept().context("accept video-test")?;
    eprintln!("sink: agent connected");

    let mut file = File::create(out).with_context(|| format!("create {}", out.display()))?;
    let mut pending: Vec<FrameChunk> = Vec::new();
    let mut stats = SinkStats::default();
    let started = std::time::Instant::now();

    loop {
        if started.elapsed().as_secs() >= seconds {
            bail!("sink timed out waiting for frames");
        }
        let Some(bytes) = read_chunk(&mut stream)? else {
            break;
        };
        let chunk = encoder::decode_chunk(&bytes)?;
        let chunk_count = chunk.chunk_count as usize;
        pending.push(chunk);
        if pending.len() == chunk_count {
            let frame = encoder::reassemble(&pending)?;
            file.write_all(&frame)?;
            stats.frames += 1;
            stats.payload_bytes += frame.len() as u64;
            stats.chunks += pending.len() as u64;
            pending.clear();
        }
    }
    if !pending.is_empty() {
        bail!("connection closed with a partial frame");
    }
    file.flush()?;
    let _ = std::fs::remove_file(socket);
    Ok(stats)
}
