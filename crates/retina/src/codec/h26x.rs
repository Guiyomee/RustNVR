// Copyright (C) The Retina Authors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Common logic between H.264 and H.265.

use crate::buf::{BufRange, MarkBuf};
use crate::inputs::{Input as _, Split};

/// Annex B start code with the `zero_byte` prefix, as added by [`Framing::AnnexB`].
///
/// The `zero_byte` is mandatory before parameter sets (SPS, PPS, VPS) and before the first NAL
/// unit of each access unit (H.264 Annex B section B.1.2; H.265 has equivalent language).
/// We use the 4-byte form everywhere for simplicity.
pub const ANNEX_B_START_CODE: [u8; 4] = [0, 0, 0, 1];

/// RustNVR patch: maximum number of bytes a single in-progress access unit may
/// pin in the ring buffer before it is dropped.
///
/// A camera that keeps sending data for an access unit that never finalizes
/// (for instance an endless FU-A fragmentation whose END bit never arrives)
/// would otherwise make the ring buffer grow without bound until the stall
/// timeout fires; on a small device (Raspberry Pi) this can exhaust RAM first.
/// 64 MiB is far larger than any real 4K key frame yet small enough to prevent
/// exhaustion. The depacketizers treat an access unit that reaches this size
/// like interior packet loss: they discard it and resynchronize on the next
/// key frame.
pub(super) const MAX_ACCESS_UNIT_BYTES: u64 = 64 << 20;

/// How to frame H.26x NAL units in output (packet format and extra data format).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    /// AVCC/HCC style: NALs use 4-byte big-endian length prefix, extra data in `AvcDecoderConfigurationRecord` or `HevcDecoderConfigurationRecord`. Default.
    #[default]
    FourByteLength,

    /// Annex B start codes (`00 00 00 01`) for both packet data and extra data.
    AnnexB,
}

/// `h264_reader::rbsp::BitRead` impl that *notes* extra trailing data rather than failing on it.
///
/// Some (Reolink) cameras appear to have a stray extra byte at the end. Follow the lead of most
/// other RTSP implementations in tolerating this.
#[derive(Debug)]
pub(super) struct TolerantBitReader<'a, R> {
    pub(super) inner: R,
    pub(super) has_extra_trailing_data: &'a mut bool,
    /// RustNVR patch: counts the bits of syntax read, see [`Syntax`].
    pub(super) bits_read: &'a mut u64,
}

/// RustNVR patch: what the parser read of a parameter set: its RBSP up to the
/// trailing bits. Some Reolink cameras end their SPS with stray bytes that
/// change from one key frame to the next; two parameter sets with the same
/// `Syntax` configure the decoder alike.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Syntax {
    bits: u64,
    bytes: Vec<u8>,
}

impl Syntax {
    /// The first `bits` bits of `rbsp` (without NAL header).
    pub(super) fn new(rbsp: &[u8], bits: u64) -> Self {
        let len = usize::try_from(bits.div_ceil(8)).unwrap_or(usize::MAX);
        let mut bytes = rbsp[..len.min(rbsp.len())].to_vec();
        if bits % 8 != 0
            && let Some(last) = bytes.last_mut()
        {
            *last &= 0xff << (8 - bits % 8);
        }
        Self { bits, bytes }
    }
}

impl<R: h264_reader::rbsp::BitRead> h264_reader::rbsp::BitRead for TolerantBitReader<'_, R> {
    fn read_ue(&mut self, name: &'static str) -> Result<u32, h264_reader::rbsp::BitReaderError> {
        let v = self.inner.read_ue(name)?;
        *self.bits_read += ue_bits(u64::from(v));
        Ok(v)
    }

    fn read_se(&mut self, name: &'static str) -> Result<i32, h264_reader::rbsp::BitReaderError> {
        let v = self.inner.read_se(name)?;
        let magnitude = u64::from(v.unsigned_abs());
        *self.bits_read += ue_bits(if v > 0 {
            2 * magnitude - 1
        } else {
            2 * magnitude
        });
        Ok(v)
    }

    fn read_bit(&mut self, name: &'static str) -> Result<bool, h264_reader::rbsp::BitReaderError> {
        *self.bits_read += 1;
        self.inner.read_bit(name)
    }

    fn skip(
        &mut self,
        bit_count: u32,
        name: &'static str,
    ) -> Result<(), h264_reader::rbsp::BitReaderError> {
        *self.bits_read += u64::from(bit_count);
        self.inner.skip(bit_count, name)
    }

    fn read<const BITS: u32, I: h264_reader::rbsp::Integer>(
        &mut self,
        name: &'static str,
    ) -> Result<I, h264_reader::rbsp::BitReaderError> {
        *self.bits_read += u64::from(BITS);
        self.inner.read::<BITS, I>(name)
    }

    fn read_var<I: h264_reader::rbsp::Integer>(
        &mut self,
        bit_count: u32,
        name: &'static str,
    ) -> Result<I, h264_reader::rbsp::BitReaderError> {
        *self.bits_read += u64::from(bit_count);
        self.inner.read_var(bit_count, name)
    }

    fn read_to<V: h264_reader::rbsp::Primitive>(
        &mut self,
        name: &'static str,
    ) -> Result<V, h264_reader::rbsp::BitReaderError> {
        *self.bits_read += 8 * std::mem::size_of::<V>() as u64;
        self.inner.read_to(name)
    }

    fn byte_aligned(&self) -> bool {
        self.inner.byte_aligned()
    }

    fn has_more_rbsp_data(
        &mut self,
        name: &'static str,
    ) -> Result<bool, h264_reader::rbsp::BitReaderError> {
        self.inner.has_more_rbsp_data(name)
    }

    fn finish_rbsp(self) -> Result<(), h264_reader::rbsp::BitReaderError> {
        match self.inner.finish_rbsp() {
            Ok(()) => Ok(()),
            Err(h264_reader::rbsp::BitReaderError::RemainingData) => {
                *self.has_extra_trailing_data = true;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn finish_sei_payload(self) -> Result<(), h264_reader::rbsp::BitReaderError> {
        self.inner.finish_sei_payload()
    }
}

/// Length in bits of the Exp-Golomb code of `v`.
fn ue_bits(v: u64) -> u64 {
    2 * u64::from((v + 1).ilog2()) + 1
}

/// [`std::io::BufRead`] over a NAL's pieces within a [`MarkBuf`], without copying.
///
/// Wrap in [`h264_reader::rbsp::ByteReader`] to read the RBSP. The pieces
/// exclude the NAL header, so use `ByteReader::without_skip`.
#[derive(Clone)]
pub(super) struct PiecesReader<'a> {
    buf: &'a MarkBuf,
    pieces: &'a [BufRange],
    cur: &'a [u8],

    /// The second half of the current piece, if it wraps around the ring buffer.
    next: &'a [u8],
}

impl<'a> PiecesReader<'a> {
    pub(super) fn new(buf: &'a MarkBuf, pieces: &'a [BufRange]) -> Self {
        Self {
            buf,
            pieces,
            cur: &[],
            next: &[],
        }
    }
}

impl std::io::Read for PiecesReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        use std::io::BufRead as _;
        let chunk = self.fill_buf()?;
        let amt = std::cmp::min(out.len(), chunk.len());
        out[..amt].copy_from_slice(&chunk[..amt]);
        self.consume(amt);
        Ok(amt)
    }
}

impl std::io::BufRead for PiecesReader<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        // Skip empty slices; an empty return means EOF.
        while self.cur.is_empty() {
            if !self.next.is_empty() {
                self.cur = std::mem::take(&mut self.next);
            } else if let Some((piece, rest)) = self.pieces.split_first() {
                (self.cur, self.next) = self.buf.split(piece.pos, usize::from(piece.len)).slices();
                self.pieces = rest;
            } else {
                break;
            }
        }
        Ok(self.cur)
    }

    fn consume(&mut self, amt: usize) {
        self.cur = &self.cur[amt..];
    }
}

pub(crate) trait U8Array: Default + Copy + AsMut<[u8]> {
    const LEN: usize;
}

impl<const N: usize> U8Array for [u8; N]
where
    Self: Default,
{
    const LEN: usize = N;
}

/// Logic for handling NAL units and bodies.
///
/// The scanner calls methods in this order per NAL:
/// 1. [`start`](Self::start) — exactly once, with the NAL header bytes.
/// 2. [`piece`](Self::piece) — zero or more times, each with a non-empty [`BufRange`].
/// 3. [`end`](Self::end) — exactly once.
pub(crate) trait NalHandler {
    /// An array sized to hold a header: 1 byte for H.264, 2 bytes for H.265.
    type HeaderArray: U8Array;

    /// Called when a new NAL begins. `header` contains the raw header bytes.
    fn start(&mut self, header: Self::HeaderArray) -> Result<(), String>;

    /// Called with a non-empty piece of NAL body data from the ring buffer.
    fn piece(&mut self, piece: BufRange) -> Result<(), String>;

    /// Called when the current NAL ends.
    fn end(&mut self) -> Result<(), String>;
}

/// Push-through scanner for H.26x Annex B-separated NAL units within a `MarkBuf`.
///
/// Neither H.264 nor H.265 packetizations are supposed to contain Annex B separators.
/// Some H.264 cameras send them anyway, and we accept them in "single", aggregated,
/// and fragmented payloads. This may become necessary for H.265 as well.
///
/// Also ignores trailing zero bytes in NAL bodies.
///
/// Parameterized by the NAL header array type.
#[derive(Debug)]
pub(super) enum AnnexBScanner<A: U8Array> {
    /// Between NAL bodies (or before the first one).
    ///
    /// `cur` contains `bytes_read` bytes of the NAL header: it may be 0, 1, or
    /// (in the case of H.265) 2. Note the `AnnexBScanner` is created with a full
    /// header when starting a fragmentation unit.
    Pre {
        cur: A,
        bytes_read: u8,
    },

    Mid(Mid),
}

impl<A: U8Array> Default for AnnexBScanner<A> {
    fn default() -> Self {
        Self::Pre {
            cur: A::default(),
            bytes_read: 0,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Mid {
    seen_three_zeros: bool,
    deferred: Option<Deferred>,

    // RustNVR patch: while `seen_three_zeros`, how many zeros have been seen
    // and the position of one of them, so they can be put back as NAL body
    // data if no `01` follows.
    zero_run: u16,
    zero_pos: u64,
}

/// Data from a prior `scan` which has been deferred because it's not yet known if its
/// (1 or 2) ending zeros are part of an Annex B separator. Either:
#[derive(Debug)]
struct Deferred {
    // `start_pos` is the beginning of a chunk of `body_len` known non-separator bytes followed by a zero.
    start_pos: u64,
    body_len: u16,

    // An optional second zero, which may or may not immediately follow the first.
    second_zero_pos: Option<u64>,
}

impl Deferred {
    #[cold]
    fn flush(self, including_zeros: bool, handler: &mut impl NalHandler) -> Result<(), String> {
        if !including_zeros {
            if self.body_len > 0 {
                handler.piece(BufRange {
                    pos: self.start_pos,
                    len: self.body_len,
                })?;
            }
            return Ok(());
        }
        if self.second_zero_pos == Some(self.start_pos + u64::from(self.body_len) + 1) {
            return handler.piece(BufRange {
                pos: self.start_pos,
                len: self.body_len + 2,
            });
        }
        handler.piece(BufRange {
            pos: self.start_pos,
            len: self.body_len + 1,
        })?;
        if let Some(pos) = self.second_zero_pos {
            handler.piece(BufRange { pos, len: 1 })?;
        }
        Ok(())
    }
}

impl<A: U8Array> AnnexBScanner<A> {
    /// Scans the bytes represented within `data`, which start at buffer position `pos`.
    /// `end` means the enclosing payload is ending (in other words, this is not
    /// a start or middle of a fragmentation unit). Sends pieces on to
    /// `handler`.
    pub(super) fn scan<H: NalHandler<HeaderArray = A>>(
        &mut self,
        mut pos: u64,
        mut data: Split,
        end: bool,
        handler: &mut H,
    ) -> Result<(), String> {
        debug_assert!(data.len() <= usize::from(u16::MAX));

        // Loop over all NALs in the buffer.
        'nal: loop {
            let mid = match self {
                AnnexBScanner::Pre { cur, bytes_read } => {
                    let header_len = A::LEN;
                    while usize::from(*bytes_read) < header_len {
                        if let Some(next) = data.peek_byte() {
                            cur.as_mut()[*bytes_read as usize] = next;
                            data.advance(1);
                            pos += 1;
                            *bytes_read += 1;
                        } else if end && *bytes_read > 0 {
                            return Err("incomplete NAL header at end of payload".into());
                        } else {
                            return Ok(());
                        }
                    }
                    handler.start(*cur)?;
                    *self = AnnexBScanner::Mid(Default::default());
                    match self {
                        AnnexBScanner::Mid(mid) => mid,
                        _ => unreachable!(),
                    }
                }
                AnnexBScanner::Mid(mid) => mid,
            };

            let mut cur_pos = pos;
            let mut cur = data;

            // Process (part of) the NAL body; `data`, `pos`, and `mid.deferred` are consistent.
            'body_byte: while let Some(next_byte) = cur.peek_byte() {
                if mid.seen_three_zeros {
                    match next_byte {
                        0 => {
                            // Additional zero padding before 01.
                            mid.zero_run = mid.zero_run.saturating_add(1);
                            cur.advance(1);
                            cur_pos += 1;
                            continue 'body_byte;
                        }
                        1 => {
                            // 00 00 00+ 01 — start code complete.
                            mid.seen_three_zeros = false;
                            handler.end()?;
                            cur.advance(1);
                            cur_pos += 1;
                            data = cur;
                            pos = cur_pos;
                            *self = Self::default();
                            continue 'nal;
                        }
                        _ => {
                            // RustNVR patch: `00 00 00 xx` is not a start
                            // code. Some cameras (TP-Link Tapo C200 v2) send
                            // such unescaped zeros inside a NAL; like FFmpeg,
                            // keep them as body data rather than failing the
                            // whole session. Every zero byte is the same, so
                            // the one at `zero_pos` stands for all of them.
                            mid.seen_three_zeros = false;
                            for _ in 0..std::mem::take(&mut mid.zero_run) {
                                handler.piece(BufRange {
                                    pos: mid.zero_pos,
                                    len: 1,
                                })?;
                            }
                            data = cur;
                            pos = cur_pos;
                        }
                    }
                }

                if let Some(mut deferred) = mid.deferred.take() {
                    match next_byte {
                        0 if deferred.second_zero_pos.is_none() => {
                            // This might not be immediately after the previous
                            // zero in the buffer, but it is logically after it
                            // in the resulting NAL body.
                            deferred.second_zero_pos = Some(cur_pos);
                            mid.deferred = Some(deferred);
                            cur.advance(1);
                            cur_pos += 1;
                            continue 'body_byte;
                        }
                        0 => {
                            deferred.flush(false, handler)?;
                            mid.seen_three_zeros = true;
                            mid.zero_run = 3;
                            mid.zero_pos = cur_pos;
                            cur.advance(1);
                            cur_pos += 1;
                            data = cur;
                            pos = cur_pos;
                            continue 'body_byte;
                        }
                        1 if deferred.second_zero_pos.is_some() => {
                            deferred.flush(false, handler)?;
                            handler.end()?;
                            cur.advance(1);
                            pos = cur_pos + 1;
                            data = cur;
                            *self = Self::default();
                            continue 'nal;
                        }
                        // RustNVR patch: `00 00 02` (forbidden, like
                        // `00 00 00 xx` above) is kept as body data too.
                        _ => {
                            if deferred.start_pos == pos {
                                // take deferred, do nothing; the zeros are part of the contiguous region.
                            } else if deferred.second_zero_pos.is_some_and(|p| p == pos) {
                                deferred.second_zero_pos.take();
                                deferred.flush(true, handler)?;
                            } else {
                                // Deferred is from a prior region; flush it
                                // including its zeros (confirmed non-separator).
                                deferred.flush(true, handler)?;
                            }
                        }
                    }
                }
                debug_assert!(mid.deferred.is_none());
                match cur.find_byte(0) {
                    Some(j) => {
                        debug_assert!(mid.deferred.is_none());
                        mid.deferred = Some(Deferred {
                            start_pos: pos,
                            body_len: (cur_pos + crate::to_u64(j) - pos) as u16,
                            second_zero_pos: None,
                        });
                        cur.advance(j + 1);
                        cur_pos += crate::to_u64(j + 1);
                    }
                    None => {
                        let len = data.len();
                        if !data.is_empty() {
                            handler.piece(BufRange {
                                pos,
                                len: len as u16,
                            })?;
                        }
                        break 'body_byte;
                    }
                }
            }

            if end {
                if let Some(deferred) = mid.deferred.take() {
                    deferred.flush(false, handler)?;
                }
                handler.end()?;
                *self = Self::default();
            }
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    /// Tests [`PiecesReader`] with a piece that wraps around the ring buffer
    /// and an `emulation_prevention_three_byte` split across pieces.
    #[test]
    fn pieces_reader_wrap() {
        let mut buf = MarkBuf::new(8);
        assert_eq!(buf.capacity(), 8);
        buf.extend(b"junkjk");
        buf.advance_unparsed(6);
        buf.extend(b"\x01\x00\x00\x03\x01\x02\x03\x04"); // reclaims; occupies [6, 14).
        buf.advance_unparsed(14);
        assert_eq!(
            buf.split(6, 3).slices(),
            (&b"\x01\x00"[..], &b"\x00"[..]),
            "first piece should wrap"
        );
        let pieces = [BufRange { pos: 6, len: 3 }, BufRange { pos: 9, len: 5 }];
        let mut rbsp = Vec::new();
        h264_reader::rbsp::ByteReader::without_skip(PiecesReader::new(&buf, &pieces))
            .read_to_end(&mut rbsp)
            .unwrap();
        assert_eq!(rbsp, b"\x01\x00\x00\x01\x02\x03\x04");
    }
}
