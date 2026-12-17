//! Networking: the Audio Server stream (plugin -> standalone app over UDP, on the same machine
//! or across a LAN) and OSC output of meter values.

use crate::lock;
use crate::tap::{AudioTap, SourceShared, TransportInfo};
use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const DEFAULT_SERVER_PORT: u16 = 47811;
const MAGIC: &[u8; 4] = b"MBX1";
const FRAMES_PER_PACKET: usize = 256;
const NAME_MAX: usize = 48;

#[derive(Clone, Copy, Debug, Default)]
struct PacketHeader {
    stream_id: u32,
    sample_rate: f32,
    playing: bool,
    transport: bool,
    tempo: f32,
    beat: f64,
    has_beat: bool,
}

fn encode(h: &PacketHeader, name: &str, frames: &[[f32; 2]], out: &mut Vec<u8>) {
    out.clear();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&h.stream_id.to_le_bytes());
    out.extend_from_slice(&h.sample_rate.to_le_bytes());
    let flags = h.playing as u8 | (h.transport as u8) << 1 | (h.has_beat as u8) << 2;
    out.push(flags);
    out.extend_from_slice(&h.tempo.to_le_bytes());
    out.extend_from_slice(&h.beat.to_le_bytes());
    let name = &name.as_bytes()[..name.len().min(NAME_MAX)];
    out.push(name.len() as u8);
    out.extend_from_slice(name);
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    for f in frames {
        out.extend_from_slice(&f[0].to_le_bytes());
        out.extend_from_slice(&f[1].to_le_bytes());
    }
}

fn decode(buf: &[u8], frames: &mut Vec<[f32; 2]>) -> Option<(PacketHeader, String)> {
    let mut p = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> {
        let s = buf.get(p..p + n)?;
        p += n;
        Some(s)
    };
    if take(4)? != MAGIC {
        return None;
    }
    let u32le = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    let stream_id = u32le(take(4)?);
    let sample_rate = f32::from_bits(u32le(take(4)?));
    let flags = take(1)?[0];
    let tempo = f32::from_bits(u32le(take(4)?));
    let beat = f64::from_le_bytes(take(8)?.try_into().ok()?);
    let name_len = take(1)?[0] as usize;
    let name = String::from_utf8_lossy(take(name_len)?).into_owned();
    let n = u16::from_le_bytes(take(2)?.try_into().ok()?) as usize;
    let data = take(n * 8)?;
    frames.clear();
    for c in data.chunks_exact(8) {
        frames.push([f32::from_bits(u32le(&c[0..4])), f32::from_bits(u32le(&c[4..8]))]);
    }
    if !(sample_rate > 1000.0 && sample_rate < 1_000_000.0) {
        return None;
    }
    Some((
        PacketHeader { stream_id, sample_rate, playing: flags & 1 != 0, transport: flags & 2 != 0, tempo, beat, has_beat: flags & 4 != 0 },
        name,
    ))
}

/// Destination for an Audio Server stream.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerTarget {
    pub host: String,
    pub port: u16,
    pub name: String,
}

/// Sender thread of the Audio Server plugin. The audio thread pushes frames into the returned
/// producer (via [`AudioTap::set_net`]); this thread packs and sends them.
pub struct ServerStream {
    stop: Arc<AtomicBool>,
    pub target: Arc<Mutex<ServerTarget>>,
    pub sending: Arc<AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl ServerStream {
    pub fn start(source: Arc<SourceShared>, target: ServerTarget) -> (Self, rtrb::Producer<[f32; 2]>) {
        let (producer, mut consumer) = rtrb::RingBuffer::<[f32; 2]>::new(1 << 16);
        let stop = Arc::new(AtomicBool::new(false));
        let target = Arc::new(Mutex::new(target));
        let sending = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let (stop2, target2, sending2, error2) = (stop.clone(), target.clone(), sending.clone(), error.clone());
        let stream_id = (crate::registry::now_ms() as u32) ^ (std::process::id() << 12) ^ 0x5a5a_1234;
        let thread = std::thread::Builder::new()
            .name("graticule-server".into())
            .spawn(move || {
                let socket = match UdpSocket::bind("0.0.0.0:0") {
                    Ok(s) => s,
                    Err(e) => {
                        *lock(&error2) = Some(e.to_string());
                        return;
                    }
                };
                let mut frames = Vec::with_capacity(FRAMES_PER_PACKET);
                let mut packet = Vec::with_capacity(FRAMES_PER_PACKET * 8 + 128);
                let mut resolved: Option<(String, u16, SocketAddr)> = None;
                let mut last_send = Instant::now();
                while !stop2.load(Ordering::Relaxed) {
                    let t = Some(lock(&target2).clone());
                    let Some(t) = t else { break };
                    if resolved.as_ref().map(|r| (&r.0, r.1)) != Some((&t.host, t.port)) {
                        resolved = (t.host.as_str(), t.port)
                            .to_socket_addrs()
                            .ok()
                            .and_then(|mut a| a.find(|a| a.is_ipv4()))
                            .map(|a| (t.host.clone(), t.port, a));
                        *lock(&error2) = if resolved.is_none() { Some(format!("Cannot resolve {}", t.host)) } else { None };
                    }
                    while let Ok(f) = consumer.pop() {
                        frames.push(f);
                        if frames.len() >= FRAMES_PER_PACKET {
                            break;
                        }
                    }
                    let due = frames.len() >= FRAMES_PER_PACKET || (!frames.is_empty() && last_send.elapsed() > Duration::from_millis(4));
                    if due {
                        if let Some((_, _, addr)) = &resolved {
                            let tr = &source.transport;
                            let h = PacketHeader {
                                stream_id,
                                sample_rate: source.sample_rate(),
                                playing: tr.playing.load(Ordering::Relaxed),
                                transport: tr.available.load(Ordering::Relaxed),
                                tempo: tr.tempo() as f32,
                                beat: tr.beat_end.load(Ordering::Relaxed),
                                has_beat: tr.has_beat.load(Ordering::Relaxed),
                            };
                            encode(&h, &t.name, &frames, &mut packet);
                            let ok = socket.send_to(&packet, addr).is_ok();
                            sending2.store(ok, Ordering::Relaxed);
                        }
                        frames.clear();
                        last_send = Instant::now();
                    }
                    if consumer.slots() < FRAMES_PER_PACKET {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            })
            .ok();
        (Self { stop, target, sending, error, thread }, producer)
    }
}

impl Drop for ServerStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Clone, Debug)]
pub struct StreamInfo {
    pub id: u32,
    pub name: String,
    pub sample_rate: f32,
    pub from: SocketAddr,
    pub last_seen: Instant,
}

impl StreamInfo {
    pub fn is_live(&self) -> bool {
        self.last_seen.elapsed() < Duration::from_secs(2)
    }
}

/// Receives Audio Server streams in the standalone app and feeds the selected one into a tap.
pub struct ServerReceiver {
    stop: Arc<AtomicBool>,
    pub streams: Arc<Mutex<HashMap<u32, StreamInfo>>>,
    /// Stream to follow; 0 follows the most recently started live stream.
    pub selected: Arc<AtomicU32>,
    pub source: Arc<SourceShared>,
    pub error: Option<String>,
    thread: Option<JoinHandle<()>>,
}

impl ServerReceiver {
    pub fn start(port: u16, lan: bool) -> Self {
        let (mut tap, source) = AudioTap::new(48_000.0, 2);
        let stop = Arc::new(AtomicBool::new(false));
        let streams: Arc<Mutex<HashMap<u32, StreamInfo>>> = Arc::default();
        let selected = Arc::new(AtomicU32::new(0));
        let bind = if lan { format!("0.0.0.0:{port}") } else { format!("127.0.0.1:{port}") };
        let socket = UdpSocket::bind(&bind);
        let error = socket.as_ref().err().map(|e| format!("Cannot listen on {bind}: {e}"));
        let thread = socket.ok().and_then(|socket| {
            let _ = socket.set_read_timeout(Some(Duration::from_millis(100)));
            let (stop2, streams2, selected2) = (stop.clone(), streams.clone(), selected.clone());
            std::thread::Builder::new()
                .name("graticule-receiver".into())
                .spawn(move || {
                    let mut buf = vec![0u8; 65536];
                    let mut frames = Vec::new();
                    let mut current_sr = 0.0f32;
                    let mut current_id = 0u32;
                    while !stop2.load(Ordering::Relaxed) {
                        let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
                        let Some((h, name)) = decode(&buf[..n], &mut frames) else { continue };
                        let follow = {
                            let mut s = lock(&streams2);
                            let first_seen = !s.contains_key(&h.stream_id);
                            s.insert(
                                h.stream_id,
                                StreamInfo { id: h.stream_id, name, sample_rate: h.sample_rate, from, last_seen: Instant::now() },
                            );
                            let sel = selected2.load(Ordering::Relaxed);
                            if sel == 0 {
                                let live_current = s.get(&current_id).map(|c| c.is_live()).unwrap_or(false);
                                if first_seen || !live_current {
                                    current_id = h.stream_id;
                                }
                                current_id == h.stream_id
                            } else {
                                sel == h.stream_id
                            }
                        };
                        if !follow {
                            continue;
                        }
                        if h.sample_rate != current_sr {
                            current_sr = h.sample_rate;
                            tap.configure(h.sample_rate, 2);
                        }
                        tap.set_transport(TransportInfo {
                            available: h.transport,
                            playing: h.playing,
                            tempo: h.tempo as f64,
                            beat_pos: if h.has_beat {
                                Some(h.beat - frames.len() as f64 * h.tempo as f64 / 60.0 / h.sample_rate as f64)
                            } else {
                                None
                            },
                            time_sig: (4, 4),
                        });
                        let f = &frames;
                        tap.process(f.len(), 2, |ch, i| f[i][ch], 0, |_, _| 0.0);
                    }
                })
                .ok()
        });
        Self { stop, streams, selected, source, error, thread }
    }

    pub fn live_streams(&self) -> Vec<StreamInfo> {
        let mut v: Vec<StreamInfo> = lock(&self.streams).values().filter(|s| s.is_live()).cloned().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
}

impl Drop for ServerReceiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// OSC
// ---------------------------------------------------------------------------------------------

fn osc_pad(out: &mut Vec<u8>) {
    out.push(0);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// Encodes a single-float OSC message.
pub fn osc_message(address: &str, value: f32) -> Vec<u8> {
    let mut out = Vec::with_capacity(address.len() + 12);
    out.extend_from_slice(address.as_bytes());
    osc_pad(&mut out);
    out.extend_from_slice(b",f");
    osc_pad(&mut out);
    out.extend_from_slice(&value.to_be_bytes());
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct OscConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub rate_hz: f32,
    pub prefix: String,
}

/// Background thread that sends meter values over OSC. Values come straight from the tap, so
/// this keeps working while the editor is closed.
pub struct OscSender {
    stop: Arc<AtomicBool>,
    pub config: Arc<Mutex<OscConfig>>,
    pub source: Arc<Mutex<Option<Arc<SourceShared>>>>,
    pub sent: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

/// Local bind address for a sender socket that must talk to `target` (same address family).
fn osc_bind_addr(target: SocketAddr) -> SocketAddr {
    if target.is_ipv6() {
        SocketAddr::from(([0u16; 8], 0))
    } else {
        SocketAddr::from(([0u8; 4], 0))
    }
}

impl OscSender {
    pub fn start(config: OscConfig) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let config = Arc::new(Mutex::new(config));
        let source: Arc<Mutex<Option<Arc<SourceShared>>>> = Arc::default();
        let sent = Arc::new(AtomicU32::new(0));
        let (stop2, config2, source2, sent2) = (stop.clone(), config.clone(), source.clone(), sent.clone());
        let thread = std::thread::Builder::new()
            .name("graticule-osc".into())
            .spawn(move || {
                let mut socket: Option<(bool, UdpSocket)> = None;
                let mut addr: Option<(String, u16, SocketAddr)> = None;
                while !stop2.load(Ordering::Relaxed) {
                    let cfg = Some(lock(&config2).clone());
                    let Some(cfg) = cfg else { break };
                    let period = Duration::from_secs_f32(1.0 / cfg.rate_hz.clamp(1.0, 200.0));
                    if !cfg.enabled {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                    if addr.as_ref().map(|a| (&a.0, a.1)) != Some((&cfg.host, cfg.port)) {
                        addr = (cfg.host.as_str(), cfg.port)
                            .to_socket_addrs()
                            .ok()
                            .and_then(|mut a| a.next())
                            .map(|a| (cfg.host.clone(), cfg.port, a));
                    }
                    let Some((_, _, target)) = &addr else {
                        std::thread::sleep(period);
                        continue;
                    };
                    let ipv6 = target.is_ipv6();
                    if socket.as_ref().map(|(v6, _)| *v6) != Some(ipv6) {
                        socket = UdpSocket::bind(osc_bind_addr(*target)).ok().map(|s| (ipv6, s));
                    }
                    let src = lock(&source2).clone();
                    if let (Some((_, sock)), Some(src)) = (&socket, src) {
                        for (path, v) in meter_values(&src) {
                            let msg = osc_message(&format!("{}{}", cfg.prefix, path), v);
                            if sock.send_to(&msg, target).is_ok() {
                                sent2.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    std::thread::sleep(period);
                }
            })
            .ok();
        Self { stop, config, source, sent, thread }
    }
}

impl Drop for OscSender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// OSC address suffixes and current values.
pub fn meter_values(src: &SourceShared) -> Vec<(&'static str, f32)> {
    let ch = src.channels();
    let s = src.loudness.snapshot(ch);
    let fin = |v: f32| if v.is_finite() { v.max(-200.0) } else { -200.0 };
    let m = &src.meters;
    let l = |a: &atomic_float::AtomicF32| a.load(Ordering::Relaxed);
    vec![
        ("/lufs/momentary", fin(s.momentary)),
        ("/lufs/short_term", fin(s.short_term)),
        ("/lufs/integrated", fin(s.integrated)),
        ("/lufs/range", fin(s.range)),
        ("/true_peak", fin(s.true_peak)),
        ("/peak/left", l(&m.peak[0])),
        ("/peak/right", l(&m.peak[if ch > 1 { 1 } else { 0 }])),
        ("/rms/left", l(&m.rms[0])),
        ("/rms/right", l(&m.rms[if ch > 1 { 1 } else { 0 }])),
        ("/correlation", l(&m.correlation)),
        ("/playing", src.transport.playing.load(Ordering::Relaxed) as u8 as f32),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_reaches_receiver_over_udp() {
        let port = 47_900 + (std::process::id() % 60) as u16;
        let rx = ServerReceiver::start(port, false);
        assert!(rx.error.is_none(), "{:?}", rx.error);
        let (_tap, src) = AudioTap::new(44_100.0, 2);
        let target = ServerTarget { host: "127.0.0.1".into(), port, name: "Bass bus".into() };
        let (_stream, mut producer) = ServerStream::start(src, target);
        for _ in 0..8_820 {
            let _ = producer.push([0.5, -0.25]);
        }
        let start = Instant::now();
        while rx.source.blocks.load(Ordering::Relaxed) == 0 && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let streams = rx.live_streams();
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].name, "Bass bus");
        assert_eq!(streams[0].sample_rate, 44_100.0);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(rx.source.sample_rate(), 44_100.0);
        let mut frames = lock(&rx.source.frames);
        let mut n = 0;
        while let Ok(f) = frames.pop() {
            assert_eq!([f[0], f[1]], [0.5, -0.25]);
            n += 1;
        }
        assert!(n > 4_000, "only {n} frames arrived");
    }

    #[test]
    fn packet_roundtrip() {
        let h =
            PacketHeader { stream_id: 7, sample_rate: 44_100.0, playing: true, transport: true, tempo: 128.0, beat: 12.5, has_beat: true };
        let frames = vec![[0.5, -0.25], [1.0, 0.0]];
        let mut buf = Vec::new();
        encode(&h, "Bus 1", &frames, &mut buf);
        let mut out = Vec::new();
        let (h2, name) = decode(&buf, &mut out).unwrap();
        assert_eq!(name, "Bus 1");
        assert_eq!(out, frames);
        assert_eq!(h2.stream_id, 7);
        assert!(h2.playing && h2.has_beat);
        assert_eq!(h2.beat, 12.5);
    }

    #[test]
    fn osc_encoding_is_aligned() {
        let m = osc_message("/lufs/m", 1.0);
        assert_eq!(m.len() % 4, 0);
        assert_eq!(&m[m.len() - 4..], &1.0f32.to_be_bytes());
    }

    #[test]
    fn osc_sender_socket_matches_target_family() {
        let v4: SocketAddr = "127.0.0.1:9000".parse().unwrap();
        let v6: SocketAddr = "[::1]:9000".parse().unwrap();
        assert_eq!(osc_bind_addr(v4), SocketAddr::from(([0, 0, 0, 0], 0)));
        assert_eq!(osc_bind_addr(v6), SocketAddr::from(([0u16; 8], 0)));
        if let Ok(sock) = UdpSocket::bind(osc_bind_addr(v6)) {
            let rx = UdpSocket::bind("[::1]:0");
            if let Ok(rx) = rx {
                let target = rx.local_addr().unwrap();
                let msg = osc_message("/graticule/playing", 1.0);
                assert!(sock.send_to(&msg, target).is_ok());
                let mut buf = [0u8; 64];
                rx.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                assert_eq!(rx.recv_from(&mut buf).unwrap().0, msg.len());
            }
        }
    }
}
