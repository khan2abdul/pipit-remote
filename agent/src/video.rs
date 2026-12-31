use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

pub const FLAG_KEYFRAME: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub id: u32,
    pub flags: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PushOutcome {
    pub dropped: bool,
    pub request_keyframe: bool,
}

struct Inner {
    frames: VecDeque<Frame>,
    closed: bool,
    dropped: u64,
}

pub struct LatestQueue {
    inner: Mutex<Inner>,
    ready: Condvar,
    capacity: usize,
}

impl LatestQueue {
    pub fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                frames: VecDeque::new(),
                closed: false,
                dropped: 0,
            }),
            ready: Condvar::new(),
            capacity: capacity.max(1),
        })
    }

    pub fn push(&self, frame: Frame) -> PushOutcome {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.frames.len() < self.capacity {
            inner.frames.push_back(frame);
            self.ready.notify_one();
            return PushOutcome::default();
        }

        let new_is_key = frame.flags & FLAG_KEYFRAME != 0;
        if let Some(index) = inner
            .frames
            .iter()
            .position(|queued| queued.flags & FLAG_KEYFRAME == 0)
        {
            inner.frames.remove(index);
            inner.frames.push_back(frame);
            inner.dropped += 1;
            self.ready.notify_one();
            return PushOutcome {
                dropped: true,
                request_keyframe: true,
            };
        }

        if new_is_key {
            inner.frames.pop_front();
            inner.frames.push_back(frame);
            inner.dropped += 1;
            self.ready.notify_one();
            return PushOutcome {
                dropped: true,
                request_keyframe: true,
            };
        }

        inner.dropped += 1;
        PushOutcome {
            dropped: true,
            request_keyframe: false,
        }
    }

    pub fn pop(&self) -> Option<Frame> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(frame) = inner.frames.pop_front() {
                return Some(frame);
            }
            if inner.closed {
                return None;
            }
            inner = self.ready.wait(inner).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn try_pop(&self) -> Option<Frame> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.frames.pop_front()
    }

    pub fn close(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.closed = true;
        self.ready.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).closed
    }

    pub fn dropped(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).dropped
    }
}

pub fn is_keyframe(data: &[u8]) -> bool {
    let mut index = 0;
    while index + 3 <= data.len() {
        let nal_offset = if data[index..].starts_with(&[0, 0, 0, 1]) {
            Some(index + 4)
        } else if data[index..].starts_with(&[0, 0, 1]) {
            Some(index + 3)
        } else {
            None
        };
        match nal_offset {
            Some(offset) if offset < data.len() => {
                let nal_type = data[offset] & 0x1f;
                if nal_type == 5 || nal_type == 7 {
                    return true;
                }
                index = offset;
            }
            Some(_) => return false,
            None => index += 1,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: u32, key: bool) -> Frame {
        Frame {
            id,
            flags: if key { FLAG_KEYFRAME } else { 0 },
            payload: vec![id as u8],
        }
    }

    #[test]
    fn drops_oldest_non_keyframe_first() {
        let queue = LatestQueue::new(2);
        assert!(!queue.push(frame(0, true)).dropped);
        assert!(!queue.push(frame(1, false)).dropped);
        let outcome = queue.push(frame(2, false));
        assert!(outcome.dropped);
        assert!(outcome.request_keyframe);
        let ids: Vec<u32> = std::iter::from_fn(|| queue.try_pop())
            .map(|f| f.id)
            .collect();
        assert_eq!(ids, vec![0, 2]);
        assert_eq!(queue.dropped(), 1);
    }

    #[test]
    fn keyframe_evicts_non_keyframe_then_keyframe() {
        let queue = LatestQueue::new(2);
        queue.push(frame(0, true));
        queue.push(frame(1, false));
        let outcome = queue.push(frame(2, true));
        assert!(outcome.dropped && outcome.request_keyframe);
        let ids: Vec<u32> = std::iter::from_fn(|| queue.try_pop())
            .map(|f| f.id)
            .collect();
        assert_eq!(ids, vec![0, 2]);

        queue.push(frame(3, true));
        queue.push(frame(4, true));
        let outcome = queue.push(frame(5, true));
        assert!(outcome.dropped && outcome.request_keyframe);
        let ids: Vec<u32> = std::iter::from_fn(|| queue.try_pop())
            .map(|f| f.id)
            .collect();
        assert_eq!(ids, vec![4, 5]);
        assert_eq!(queue.dropped(), 2);
    }

    #[test]
    fn drops_new_non_keyframe_when_queue_is_all_keyframes() {
        let queue = LatestQueue::new(2);
        queue.push(frame(0, true));
        queue.push(frame(1, true));
        let outcome = queue.push(frame(2, false));
        assert!(outcome.dropped);
        assert!(!outcome.request_keyframe);
        let ids: Vec<u32> = std::iter::from_fn(|| queue.try_pop())
            .map(|f| f.id)
            .collect();
        assert_eq!(ids, vec![0, 1]);
    }

    #[test]
    fn detects_annex_b_keyframes() {
        assert!(is_keyframe(&[0, 0, 0, 1, 0x65, 0x88]));
        assert!(is_keyframe(&[0, 0, 1, 0x67, 0x42]));
        assert!(!is_keyframe(&[0, 0, 1, 0x41, 0x9a]));
        assert!(!is_keyframe(&[1, 2, 3]));
        assert!(!is_keyframe(&[]));
    }
}
