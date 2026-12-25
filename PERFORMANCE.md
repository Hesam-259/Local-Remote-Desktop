# Performance measurements

**No performance claim in this repository is estimated or invented.** Every
number below was measured on the stated machine with the stated method.

## Measurement environment

- Date: 2026-12-23
- Machine: cloud sandbox, 2 vCPU, 4 GiB RAM, gVisor (Linux 4.19 kernel), no GPU
  (CPU-only), no real display server.
- OS: Ubuntu 24.04.5 LTS user space.
- Network: loopback (127.0.0.1) inside the same machine. **This is not a LAN
  measurement.**
- Backends: release build (`cargo build --release`, LTO thin, opt-level 3);
  synthetic test-pattern capture (`lrdd --synthetic WxH`), MJPEG codec; real
  screen capture, real display rendering and real input were not measured.
- Method: `lrdd` (host) and `lrd connect --auth approval --duration 5 --fps 60
  --bitrate 20000 --json` (controller) in separate processes; statistics are
  printed once per second by the controller. Values below are from the last
  three 1-second samples and the summary line of a single 5-second run.

## Results (synthetic desktop, loopback, 2 vCPU, no GPU)

| Synthetic resolution | Avg FPS (5 s) | Bitrate (last samples) | QUIC RTT | Decode time (JPEG, CPU) | Dropped frames |
|---|---|---|---|---|---|
| 1280×720 | 43.5 | 10.7 – 11.6 Mbit/s | 0.8 ms | 3.6 – 4.2 ms | 0 |
| 1920×1080 | 20.4 | 8.0 – 9.0 Mbit/s | 0.9 ms | 7.5 – 8.5 ms | 0 |

Observations:

- The 1080p run did not reach 60 FPS: the synthetic pattern is high-entropy
  noise-like content, and software JPEG encoding of 1920×1080 plus generating
  the pattern on 2 shared vCPUs is the bottleneck (the host logs under
  `LRD_VERBOSE=1` show encode time dominating). The adaptive controller did not
  reduce quality because the bitrate budget was not exceeded and no datagrams
  were dropped. Real desktop content is far more compressible and static
  frames are skipped by the frame differ, but **no 1080p60 claim can be made
  from this data**.
- Decode time on the controller is 3.6–4.2 ms at 720p and 7.5–8.5 ms at
  1080p (software zune-jpeg on this VM).
- RTT is loopback only and does not include real network, capture or display.
  It is the QUIC smoothed RTT, not end-to-end input-to-photon latency.

## What is not measured yet

- Real desktop capture time (X11 XShm / Windows GDI) on real hardware.
- End-to-end input-to-display latency (needs two machines, a camera or a
  hardware timestamp method).
- 1440p, 4K and 120 FPS runs on real hardware with hardware encoders.
- Wi-Fi vs Ethernet, jitter, packet loss, congestion adaptation under real
  impairment.
- CPU/RAM/GPU usage of the real application, startup time, idle usage.
- Long-running soak tests on real machines.

## How to reproduce

```bash
cargo build --release
./target/release/lrdd --config-dir /tmp/h --synthetic 1920x1080 --approve-all &
./target/release/lrd --config-dir /tmp/c connect 127.0.0.1 --auth approval \
    --duration 5 --fps 60 --bitrate 20000 --json
```

`LRD_VERBOSE=1` on the host prints per-second `fps`, `kbps`, quality, scale,
encode time and dropped chunk counts.

## Design points that affect performance

- Frame differ hash (FNV-1a over sampled pixels) skips identical frames.
- Adaptive loop (1 s): quality −10 (min 30) and FPS ×0.85 when > 2 % chunks
  dropped or bitrate over budget; integer 2×/4× box downscale when quality is
  already at the floor; quality and scale recover when no drops occur.
- Datagrams are sent with the non-blocking `Connection::send_datagram`, so a
  full send buffer drops the chunk instead of queueing stale video.
- Reassembler holds ≤ 8 incomplete frames and discards the oldest.
- Input is reliable and independent from the video datagram path (QUIC streams
  are not blocked by lost datagrams).


## 0.2.0 GUI observations (not a benchmark)

The GUI scenario runs on Xephyr (virtual X11, software renderer) with the
synthetic 1280x720 capture backend and loopback QUIC reported approximately
4 FPS and about 965 kbps in the controller stats line at the tour's default
throttled capture settings, with 0 dropped frames and 5 ms QUIC RTT. These
numbers come from the scenario log, not a controlled benchmark, and do not
represent physical hardware, real screen capture or a real LAN. Release
binary sizes measured on 2026-12-25 (stripped): `lrd-desktop` 26 MB, `lrd` 4.2 MB,
`lrdd` 4.0 MB; the rebuilt `.deb` is 12,092,250 bytes (about 12 MB). No
memory-growth measurement of a long GUI session was completed. The 2026-12-25
hardening changes (dependency upgrade, bounds checks, transfer serialization, docs)
did not alter the MJPEG pipeline; the numbers above are the only measurements taken
and no new benchmark was run.
