# pipitd

Rust desktop agent for Pipit. S2 video pipeline is complete.

## Build and test

```sh
source "$HOME/.cargo/env"
cargo test
cargo build
```

## Video spike

This asks the portal for one monitor, encodes H.264 with NVENC, splits frames
into `PIT1` chunks, and writes the raw H.264 payload to a file.

```sh
cargo run -- video-test --seconds 10 --out /tmp/pipit-video.h264
```

On first run, approve the portal dialog. The restore token is saved to
`~/.local/state/pipit/portal.token` with mode 0600 and reused next time.

Use the old Python spike token:

```sh
cargo run -- video-test --seconds 10 --out /tmp/pipit-video.h264 \
  --token-file /tmp/opencode/pipit_restore_token
```

Check the output:

```sh
ffprobe -count_frames -select_streams v:0 \
  -show_entries stream=codec_name,profile,width,height,nb_read_frames \
  /tmp/pipit-video.h264
```

## Local sink

Start the sink in one terminal:

```sh
pipitd video-sink --socket /tmp/pipit-video.sock --out /tmp/pipit-sink.h264
```

Then run the agent in another terminal:

```sh
pipitd video-test --seconds 5 --sink /tmp/pipit-video.sock
```

Slow-consumer test:

```sh
pipitd video-test --seconds 5 --slow-ms 200 --sink /tmp/pipit-video.sock
```

The agent drops old non-keyframes first, keeps the queue at 2 frames, and
requests a keyframe from the encoder.

## Current modules

- `src/encoder.rs` — `PIT1` chunk header, split, encode, decode, reassemble.
- `src/portal.rs` — combined RemoteDesktop + ScreenCast portal session.
- `src/video.rs` — latest-frame queue and H.264 keyframe detection.
- `src/capture.rs` — GStreamer pipeline, appsink callback, keyframe request,
  resolution-change loop.
- `src/sink.rs` — local Unix socket sink and chunk reassembly.
- `src/protocol.rs` — protocol messages and state machine (S3).
- `src/tls.rs` — self-signed certificate, TLS 1.3 server config, pinned client config (S3).
- `src/auth.rs` — pairing, allowlist, nonce proof, lockout (S3).
- `src/server.rs` — TLS WebSocket server, pairing, auth, video start (S3).
- `src/bin/test-client.rs` — S3 desktop test client.
- `src/main.rs` — `pipitd run`, `pipitd cert`, `pipitd video-test`, and `pipitd video-sink` CLI.

## TLS server smoke test

```sh
pipitd run --bind 127.0.0.1:9443 --state-dir /tmp/pipit-state \
  --token-file ~/.local/state/pipit/portal.token --pair-code 482913

pipitd cert show --state-dir /tmp/pipit-state
test-client --host 127.0.0.1 --port 9443 --fingerprint <hex> \
  --code 482913 --mode pair
test-client --host 127.0.0.1 --port 9443 --fingerprint <hex> \
  --mode auth --seconds 2
```

Negative flags: `--wrong-pin`, `--bad-code`, `--bad-signature`, `--replay`,
`--wrong-version`.
