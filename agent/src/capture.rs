use std::os::fd::RawFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks};
use gstreamer_video::UpstreamForceKeyUnitEvent;

use crate::video::{self, FLAG_KEYFRAME, Frame, LatestQueue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    NvH264,
    VaH264,
    X264,
}

impl Encoder {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "nvh264enc" => Ok(Self::NvH264),
            "vah264enc" => Ok(Self::VaH264),
            "x264enc" => Ok(Self::X264),
            other => Err(anyhow!("unknown encoder: {other}")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::NvH264 => "nvh264enc",
            Self::VaH264 => "vah264enc",
            Self::X264 => "x264enc",
        }
    }

    pub fn fallback(self) -> Option<Self> {
        match self {
            Self::NvH264 | Self::VaH264 => Some(Self::X264),
            Self::X264 => None,
        }
    }

    fn element(self, bitrate_kbps: u32, gop: u32) -> String {
        match self {
            Self::NvH264 => format!(
                "nvh264enc bitrate={bitrate_kbps} rc-mode=cbr gop-size={gop} bframes=0 zerolatency=true"
            ),
            Self::VaH264 => format!(
                "vah264enc bitrate={bitrate_kbps} rate-control=cbr key-int-max={gop} b-frames=0"
            ),
            Self::X264 => format!(
                "x264enc tune=zerolatency speed-preset=ultrafast bitrate={bitrate_kbps} key-int-max={gop} bframes=0"
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureSpec {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub seconds: u64,
    pub encoder: Encoder,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CaptureStats {
    pub frames: u64,
    pub payload_bytes: u64,
    pub keyframe_requests: u64,
    pub config_changes: u64,
}

pub fn fit_box(logical_width: u32, logical_height: u32) -> (u32, u32) {
    let scale = (1280.0 / logical_width.max(1) as f64)
        .min(1280.0 / logical_height.max(1) as f64)
        .min(1.0);
    let even = |value: f64| (((value * scale / 2.0).round() as u32).max(1) * 2).max(2);
    (even(logical_width as f64), even(logical_height as f64))
}

fn pipeline_description(fd: RawFd, node: u32, spec: &CaptureSpec) -> String {
    let gop = spec.fps.saturating_mul(2).max(1);
    format!(
        "pipewiresrc name=src fd={fd} path={node} ! videorate ! videoscale ! videoconvert ! \
         video/x-raw,format=NV12,width={},height={},framerate={}/1 ! {} ! \
         h264parse config-interval=-1 ! \
         appsink name=sink max-buffers=2 drop=true sync=false emit-signals=true",
        spec.width,
        spec.height,
        spec.fps,
        spec.encoder.element(spec.bitrate_kbps, gop)
    )
}

fn source_size(src: &gst::Element) -> Option<(u32, u32)> {
    let pad = src.static_pad("src")?;
    let caps = pad.current_caps()?;
    let structure = caps.structure(0)?;
    if !structure.name().starts_with("video/x-raw") {
        return None;
    }
    let width: i32 = structure.get("width").ok()?;
    let height: i32 = structure.get("height").ok()?;
    (width > 0 && height > 0).then_some((width as u32, height as u32))
}

struct AttemptStats {
    frames: u64,
    payload_bytes: u64,
    keyframe_requests: u64,
    resolution: Option<(u32, u32)>,
}

fn run_attempt(
    fd: RawFd,
    node: u32,
    spec: &CaptureSpec,
    queue: Arc<LatestQueue>,
    frame_id: Arc<Mutex<u32>>,
    duration: Option<Duration>,
) -> Result<AttemptStats> {
    let pipeline = gst::parse::launch(&pipeline_description(fd, node, spec))
        .map_err(|error| anyhow!("parse GStreamer pipeline: {error}"))?;
    let bin = pipeline
        .clone()
        .dynamic_cast::<gst::Bin>()
        .map_err(|_| anyhow!("pipeline is not a bin"))?;
    let src = bin.by_name("src").context("pipewiresrc is missing")?;
    let sink = bin
        .by_name("sink")
        .context("appsink is missing")?
        .downcast::<AppSink>()
        .map_err(|_| anyhow!("sink is not an appsink"))?;

    let stats = Arc::new(Mutex::new(AttemptStats {
        frames: 0,
        payload_bytes: 0,
        keyframe_requests: 0,
        resolution: None,
    }));
    let callback_stats = Arc::clone(&stats);
    let callback_queue = Arc::clone(&queue);
    // Weak reference: a strong pipeline clone inside the sink callback would
    // make a GObject reference cycle (pipeline -> sink -> callback -> pipeline)
    // and every capture pipeline would leak until the process exits.
    let event_pipeline = pipeline.downgrade();

    let callbacks = AppSinkCallbacks::builder()
        .new_sample(move |sink| {
            let Ok(sample) = sink.pull_sample() else {
                return Ok(gst::FlowSuccess::Ok);
            };
            let Some(buffer) = sample.buffer() else {
                return Ok(gst::FlowSuccess::Ok);
            };
            let Ok(mapped) = buffer.map_readable() else {
                return Ok(gst::FlowSuccess::Ok);
            };
            let data = mapped.as_slice();
            let mut id = frame_id.lock().unwrap_or_else(|e| e.into_inner());
            let frame = Frame {
                id: *id,
                flags: if video::is_keyframe(data) {
                    FLAG_KEYFRAME
                } else {
                    0
                },
                payload: data.to_vec(),
            };
            *id = id.wrapping_add(1);
            let outcome = callback_queue.push(frame);
            let mut current = callback_stats.lock().unwrap_or_else(|e| e.into_inner());
            current.frames += 1;
            current.payload_bytes += data.len() as u64;
            if outcome.request_keyframe {
                let event = UpstreamForceKeyUnitEvent::builder()
                    .all_headers(true)
                    .build();
                if let Some(pipeline) = event_pipeline.upgrade() {
                    if pipeline.send_event(event) {
                        current.keyframe_requests += 1;
                    }
                }
            }
            Ok(gst::FlowSuccess::Ok)
        })
        .build();
    sink.set_callbacks(callbacks);

    pipeline
        .set_state(gst::State::Playing)
        .map_err(|error| anyhow!("start pipeline: {error:?}"))?;
    let deadline = duration.map(|limit| Instant::now() + limit);
    let mut new_resolution = None;
    let stall_limit = Duration::from_secs(6);
    let mut last_frames = 0u64;
    let mut last_progress = Instant::now();
    while deadline.is_none_or(|deadline| Instant::now() < deadline) {
        std::thread::sleep(Duration::from_millis(250));
        if queue.is_closed() {
            break;
        }
        let frames = stats.lock().unwrap_or_else(|e| e.into_inner()).frames;
        if frames != last_frames {
            last_frames = frames;
            last_progress = Instant::now();
        } else if last_progress.elapsed() >= stall_limit {
            let _ = pipeline.set_state(gst::State::Null);
            bail!(
                "produced no video frames for {} s",
                stall_limit.as_secs()
            );
        }
        if let Some((width, height)) = source_size(&src) {
            let (next_width, next_height) = fit_box(width, height);
            if next_width != spec.width || next_height != spec.height {
                new_resolution = Some((next_width, next_height));
                break;
            }
        }
    }
    pipeline
        .set_state(gst::State::Null)
        .map_err(|error| anyhow!("stop pipeline: {error:?}"))?;
    // Drop the callbacks explicitly so the queue and stats Arcs are released
    // with the pipeline instead of waiting for the sink to be finalized.
    sink.set_callbacks(
        AppSinkCallbacks::builder()
            .new_sample(|_| Ok(gst::FlowSuccess::Ok))
            .build(),
    );

    let mut result = stats.lock().unwrap_or_else(|e| e.into_inner());
    result.resolution = new_resolution;
    Ok(AttemptStats {
        frames: result.frames,
        payload_bytes: result.payload_bytes,
        keyframe_requests: result.keyframe_requests,
        resolution: result.resolution,
    })
}

pub fn init() -> Result<()> {
    gst::init()?;
    Ok(())
}

pub fn capture(
    fd: RawFd,
    node: u32,
    spec: &CaptureSpec,
    queue: Arc<LatestQueue>,
    config_tx: Option<tokio::sync::mpsc::UnboundedSender<(u32, u32)>>,
) -> Result<CaptureStats> {
    gst::init()?;
    let deadline = (spec.seconds > 0).then(|| Instant::now() + Duration::from_secs(spec.seconds));
    let frame_id = Arc::new(Mutex::new(0u32));
    let mut current = *spec;
    let mut total = CaptureStats::default();

    loop {
        let remaining = match deadline {
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                Some(remaining)
            }
            None => None,
        };
        let attempt = match run_attempt(
            fd,
            node,
            &current,
            Arc::clone(&queue),
            Arc::clone(&frame_id),
            remaining,
        ) {
            Ok(attempt) => attempt,
            Err(error) => {
                let error = anyhow!("{} encoder failed: {error}", current.encoder.name());
                if let Some(fallback) = current.encoder.fallback() {
                    tracing::warn!(encoder = current.encoder.name(), %error, fallback = fallback.name(), "capture failed; falling back");
                    current.encoder = fallback;
                    continue;
                }
                return Err(error);
            }
        };
        total.frames += attempt.frames;
        total.payload_bytes += attempt.payload_bytes;
        total.keyframe_requests += attempt.keyframe_requests;
        match attempt.resolution {
            Some((width, height)) => {
                current.width = width;
                current.height = height;
                total.config_changes += 1;
                if let Some(tx) = config_tx.as_ref() {
                    let _ = tx.send((width, height));
                }
            }
            None => break,
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_common_monitors_into_1280_box() {
        assert_eq!(fit_box(1536, 864), (1280, 720));
        assert_eq!(fit_box(1920, 1080), (1280, 720));
        assert_eq!(fit_box(1920, 1200), (1280, 800));
        assert_eq!(fit_box(2560, 1440), (1280, 720));
        assert_eq!(fit_box(1080, 1920), (720, 1280));
        assert_eq!(fit_box(1024, 768), (1024, 768));
    }

    #[test]
    fn encoder_names_are_stable() {
        for name in ["nvh264enc", "vah264enc", "x264enc"] {
            assert_eq!(Encoder::parse(name).unwrap().name(), name);
        }
        assert!(Encoder::parse("bad").is_err());
    }

    #[test]
    fn encoder_pipelines_parse() {
        gst::init().unwrap();
        for encoder in [Encoder::NvH264, Encoder::VaH264, Encoder::X264] {
            let spec = CaptureSpec {
                width: 1280,
                height: 720,
                fps: 15,
                bitrate_kbps: 2500,
                seconds: 0,
                encoder,
            };
            let description = pipeline_description(0, 0, &spec);
            let result = gst::parse::launch(&description);
            if encoder == Encoder::VaH264 && !gst::ElementFactory::find("vah264enc").is_some() {
                continue;
            }
            assert!(result.is_ok(), "{} failed: {:?}", encoder.name(), result.err());
        }
    }

    #[test]
    fn hardware_encoders_fall_back_to_x264() {
        assert_eq!(Encoder::NvH264.fallback(), Some(Encoder::X264));
        assert_eq!(Encoder::VaH264.fallback(), Some(Encoder::X264));
        assert_eq!(Encoder::X264.fallback(), None);
    }
}
