# retina 0.4.23, patched for RustNVR

A copy of [retina](https://crates.io/crates/retina) 0.4.23 (Scott Lamb, MIT
OR Apache-2.0), from crates.io, used by the root `Cargo.toml` through
`[patch.crates-io]`. Everything is unchanged except the parts marked
"RustNVR patch":

- `src/codec/h26x.rs`: `00 00 00 xx` (`xx` not `00` or `01`) and `00 00 02`
  inside a NAL are kept as body data instead of failing with "invalid
  sequence". The TP-Link Tapo C200 v2 (firmware 1.3.17) sends such
  unescaped zeros; FFmpeg, go2rtc and Frigate read the stream. Before the
  patch the session ended every few seconds.
- `src/codec/h264.rs`: the test `parse_unescaped_zeros` and the doc comment
  of `Depacketizer`.
- `src/codec/h26x.rs`, `src/codec/h264.rs`, `src/codec/h265.rs`: a single
  in-progress access unit may pin at most `MAX_ACCESS_UNIT_BYTES` (64 MiB,
  defined in `h26x.rs`) in the ring buffer. A camera that sends an access
  unit that never finalizes (an endless FU/FU-A fragmentation whose END bit
  never arrives) otherwise makes the buffer grow without bound (~5 GB in
  ~14 s) until the stall timeout, OOM-killing a small device first. When the
  bytes the access unit pins (`buf.end() - mark.pos()`) exceed the cap, it is
  dropped and the state moves to `Loss` like interior packet loss, so the next
  key frame restarts cleanly; `rustnvr-stream` counts it as a malformed/lost
  picture. Tests `access_unit_byte_cap_drops_endless_fragment` in both files.
- `src/codec/h265.rs`: a packet whose NAL header is invalid (zero
  `nuh_temporal_id_plus1`, forbidden bit set), alone or inside an
  aggregation packet, is dropped as if it had been lost (`drop_invalid_nal`,
  logged once per stream) instead of ending the session; the next access
  unit reports the loss. A source behind a bridge on port 8554 sent header
  `0x0600` every few seconds and the camera stayed offline (issue #39, 13/12);
  FFmpeg skips such a NAL too. Test `invalid_nal_header_dropped_as_loss`.
- `src/codec/h264.rs`: an SPS whose level is too low for its picture size
  (a Yi camera with yi-hack: level 3.2 for 1920x1088) is read as level 6.2
  instead of failing (h264-reader checks MaxFS since 0.9.0); the parameters
  keep the camera's level. Test `sps_with_understated_level`.
- `src/codec/h26x.rs` (`Syntax`), `src/codec/h264.rs`, `src/codec/h265.rs`
  (`InternalParameters::update`): parameter sets that differ only by stray
  bytes after their end are not new parameters, the first ones are kept. A
  Reolink Duo 2 and an RLC-840A change those bytes, and each change ended the
  segment, the live view and the RTSP clients (issue #68). Nothing is cut
  from what the camera sends. Tests `sps_trailing_bytes_change`.
- `src/client/parse.rs`, `src/client/mod.rs`, `src/client/teardown.rs`:
  log lines and error messages never show the path of an RTSP address
  (stream name, sometimes a token), only `scheme://host:port` (`origin`),
  the part after the session's base for a stream (`below`: « unknown
  stream rtsp://host …/track3 »), and SDPs or headers quoted with their
  addresses cut to the host (`hide_urls`). RustNVR's rule for its own logs;
  a Reolink doorbell's « RTP-Info contains unknown stream » showed its full
  address in the log (18/12). Test `messages_show_no_rtsp_path`.
- `src/client/testdata/`, `src/rtsp/testdata/`: unchanged, but they must
  keep their CRLF line endings (RTSP messages): `.gitattributes` marks them
  `-text`. Committed from Windows they had lost them, and 30 tests failed
  until 18/12 (restored from the crates.io package). The CR check of
  `scripts/release.sh` leaves `testdata` out.
- `src/testutil.rs`: `init_logging` does nothing (the `mylog` git
  dev-dependency is not in the crates.io package, so the tests did not
  build).

retina 0.4.23 (2026-12-28) still fails on these sequences. To drop this
copy: once a retina release keeps them, remove the `[patch.crates-io]`
entry and `exclude` in the root `Cargo.toml`, delete this directory and
update `retina` in `Cargo.lock`.

Tests: `cargo test --manifest-path crates/retina/Cargo.toml --lib` (then
delete the `crates/retina/Cargo.lock` it writes).
