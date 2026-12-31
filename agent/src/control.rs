use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

pub fn default_socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("PIPIT_CONTROL_SOCKET") {
        return PathBuf::from(path);
    }
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(runtime).join("pipit/agent.sock");
    }
    let uid = std::fs::metadata("/proc/self")
        .map(|meta| meta.uid())
        .unwrap_or(0);
    PathBuf::from(format!("/tmp/pipit-{uid}")).join("agent.sock")
}

pub async fn send(request: &Value) -> Result<Value> {
    let path = default_socket_path();
    let stream = UnixStream::connect(&path)
        .await
        .with_context(|| format!("connect to {}", path.display()))?;
    let (reader, mut writer) = stream.into_split();
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    let mut reader = BufReader::new(reader);
    let mut reply = String::new();
    reader.read_line(&mut reply).await?;
    if reply.trim().is_empty() {
        bail!("agent closed the control connection");
    }
    Ok(serde_json::from_str(reply.trim())?)
}


pub fn pair_uri(host: &str, port: u16, code: &str, fingerprint_prefix: &str) -> String {
    let mut encoded_host = String::new();
    for byte in host.trim().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'~') {
            encoded_host.push(byte as char);
        } else {
            encoded_host.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("pipit://pair?host={encoded_host}&port={port}&code={code}&fp={fingerprint_prefix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_uri_contains_scan_fields() {
        assert_eq!(
            pair_uri("192.0.2.10", 8443, "482913", "7BBD-A0F6-3C6F-38D2"),
            "pipit://pair?host=192.0.2.10&port=8443&code=482913&fp=7BBD-A0F6-3C6F-38D2"
        );
    }

    #[test]
    fn pair_uri_escapes_ipv6_and_spaces() {
        assert_eq!(
            pair_uri(" fd00::1 ", 9443, "123456", "AAAAAAAAAAAAAAAA"),
            "pipit://pair?host=fd00%3A%3A1&port=9443&code=123456&fp=AAAAAAAAAAAAAAAA"
        );
    }
}
