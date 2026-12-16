//! Process-wide registry of running instances. Every plugin instance loaded in the same host
//! process registers here and continuously writes its latest audio into a small lock-free ring,
//! so other instances can overlay its spectrum or waveform (even while its own editor is closed).

use atomic_float::AtomicF32;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Instant;

pub const PEER_LEN: usize = 1 << 15;
const PEER_MASK: usize = PEER_LEN - 1;

pub struct PeerShared {
    pub id: u64,
    pub name: Mutex<String>,
    pub color: AtomicU32,
    pub sample_rate: AtomicF32,
    ring: Box<[AtomicU64]>,
    write: AtomicUsize,
    last_active_ms: AtomicU64,
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

pub fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64
}

impl PeerShared {
    #[inline]
    pub fn push(&self, l: f32, r: f32) {
        let w = self.write.load(Ordering::Relaxed);
        let packed = (l.to_bits() as u64) | ((r.to_bits() as u64) << 32);
        self.ring[w & PEER_MASK].store(packed, Ordering::Relaxed);
        self.write.store(w.wrapping_add(1), Ordering::Release);
    }

    pub fn touch(&self) {
        self.last_active_ms.store(now_ms(), Ordering::Relaxed);
    }

    /// True if audio was processed within the last second.
    pub fn is_active(&self) -> bool {
        now_ms().saturating_sub(self.last_active_ms.load(Ordering::Relaxed)) < 1000
    }

    pub fn written(&self) -> usize {
        self.write.load(Ordering::Acquire)
    }

    /// Copies the newest `n` frames (oldest first). Frames being written concurrently may tear,
    /// which is harmless for display.
    pub fn read_latest(&self, n: usize, out: &mut Vec<[f32; 2]>) {
        let n = n.min(PEER_LEN);
        let w = self.written();
        out.clear();
        for i in 0..n {
            let idx = w.wrapping_sub(n).wrapping_add(i) & PEER_MASK;
            let v = self.ring[idx].load(Ordering::Relaxed);
            out.push([f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32)]);
        }
    }

    pub fn name(&self) -> String {
        self.name.lock().map(|n| n.clone()).unwrap_or_default()
    }

    pub fn set_name(&self, name: &str) {
        if let Ok(mut n) = self.name.lock() {
            if *n != name {
                *n = name.to_owned();
            }
        }
    }

    pub fn color(&self) -> egui::Color32 {
        let c = self.color.load(Ordering::Relaxed);
        egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
    }

    pub fn set_color(&self, c: egui::Color32) {
        self.color.store(
            ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32,
            Ordering::Relaxed,
        );
    }
}

fn registry() -> &'static Mutex<Vec<Weak<PeerShared>>> {
    static REG: OnceLock<Mutex<Vec<Weak<PeerShared>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(Vec::new()))
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Registers a new instance. The entry disappears when the returned `Arc` is dropped.
pub fn register(name: &str) -> Arc<PeerShared> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let peer = Arc::new(PeerShared {
        id,
        name: Mutex::new(if name.is_empty() { format!("Instance {id}") } else { name.to_owned() }),
        color: AtomicU32::new(0xff78c8),
        sample_rate: AtomicF32::new(48_000.0),
        ring: (0..PEER_LEN).map(|_| AtomicU64::new(0)).collect(),
        write: AtomicUsize::new(0),
        last_active_ms: AtomicU64::new(0),
    });
    if let Ok(mut reg) = registry().lock() {
        reg.retain(|w| w.strong_count() > 0);
        reg.push(Arc::downgrade(&peer));
    }
    peer
}

/// All live instances, in registration order.
pub fn peers() -> Vec<Arc<PeerShared>> {
    registry()
        .lock()
        .map(|reg| reg.iter().filter_map(|w| w.upgrade()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_share_audio() {
        let a = register("Kick");
        a.push(0.25, -0.5);
        a.push(0.5, -1.0);
        let found = peers().into_iter().find(|p| p.id == a.id).unwrap();
        let mut v = Vec::new();
        found.read_latest(2, &mut v);
        assert_eq!(v, vec![[0.25, -0.5], [0.5, -1.0]]);
        let id = a.id;
        drop(found);
        drop(a);
        assert!(peers().iter().all(|p| p.id != id));
    }
}
