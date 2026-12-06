//! A small MPEG-TS demuxer for the HD60's stream: one program, one H.264 video and one MPEG
//! audio elementary stream. Purpose-built so frames come out as soon as they are complete,
//! without the probing delay of a general-purpose demuxer.

use std::collections::HashMap;

const PACKET: usize = 188;
const SYNC: u8 = 0x47;
const PAT_PID: u16 = 0;
const STREAM_TYPE_H264: u8 = 0x1b;
const STREAM_TYPE_MPEG1_AUDIO: u8 = 0x03;
const STREAM_TYPE_MPEG2_AUDIO: u8 = 0x04;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Video,
    Audio,
}

/// One elementary-stream frame (a PES payload): an H.264 access unit or an audio frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes {
    pub kind: StreamKind,
    /// Presentation time in 90 kHz ticks.
    pub pts: Option<i64>,
    pub data: Vec<u8>,
}

#[derive(Default)]
pub struct Demuxer {
    pending: Vec<u8>,
    pmt_pid: Option<u16>,
    streams: HashMap<u16, StreamKind>,
    assembling: HashMap<u16, Vec<u8>>,
    /// Last continuity counter seen per elementary-stream PID.
    continuity: HashMap<u16, u8>,
}

impl Demuxer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds bytes in any chunking; returns every PES completed by them.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Pes> {
        self.pending.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut pos = 0;
        while pos + PACKET <= self.pending.len() {
            if self.pending[pos] != SYNC || !self.next_is_sync(pos) {
                pos += 1; // resync
                continue;
            }
            let packet: [u8; PACKET] = self.pending[pos..pos + PACKET]
                .try_into()
                .expect("188 bytes");
            self.packet(&packet, &mut out);
            pos += PACKET;
        }
        self.pending.drain(..pos);
        out
    }

    /// Emits PES still being assembled (end of stream).
    pub fn flush(&mut self) -> Vec<Pes> {
        let mut out = Vec::new();
        let mut pids: Vec<u16> = self.assembling.keys().copied().collect();
        pids.sort_unstable();
        for pid in pids {
            if let Some(buf) = self.assembling.remove(&pid) {
                out.extend(self.finish(pid, &buf));
            }
        }
        out
    }

    /// A sync byte counts only if the next packet also starts with one (or isn't here yet).
    fn next_is_sync(&self, pos: usize) -> bool {
        self.pending.get(pos + PACKET).is_none_or(|b| *b == SYNC)
    }

    fn packet(&mut self, p: &[u8; PACKET], out: &mut Vec<Pes>) {
        let pid = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
        let unit_start = p[1] & 0x40 != 0;
        let afc = (p[3] >> 4) & 0x3;
        if afc & 0x1 == 0 {
            return; // no payload
        }
        let mut start = 4;
        if afc & 0x2 != 0 {
            start += 1 + usize::from(p[4]);
        }
        let Some(payload) = p.get(start..) else {
            return;
        };
        let ends_unit = afc & 0x2 != 0 && Self::has_stuffing(p);
        if pid == PAT_PID {
            self.pat(unit_start, payload);
        } else if Some(pid) == self.pmt_pid {
            self.pmt(unit_start, payload);
        } else if self.streams.contains_key(&pid) {
            let cc = p[3] & 0x0f;
            match self.continuity.insert(pid, cc) {
                Some(last) if last == cc => return, // duplicate packet, allowed once by the spec
                Some(last) if (last + 1) & 0x0f != cc => {
                    // Packets were lost: the frame being assembled is damaged; drop it rather
                    // than hand the decoder something it can only conceal badly.
                    if self.assembling.remove(&pid).is_some() {
                        log::debug!("PID {pid:#x}: continuity break, dropped a damaged PES");
                    }
                    if !unit_start {
                        return;
                    }
                }
                _ => {}
            }
            self.pes_payload(pid, unit_start, payload, out);
            // Muxers (the HD60's and ffmpeg's) pad a PES's last packet with stuffing: the frame
            // is complete now, so release it instead of waiting for the next one to start.
            if ends_unit && let Some(buf) = self.assembling.remove(&pid) {
                out.extend(self.finish(pid, &buf));
            }
        }
    }

    /// Whether the adaptation field contains stuffing bytes (beyond PCR/OPCR/splice fields).
    /// Fields we don't size here (private data, extension) count as "not stuffing".
    fn has_stuffing(p: &[u8; PACKET]) -> bool {
        let af_len = usize::from(p[4]);
        if af_len == 0 {
            return true; // a lone length byte pads the payload by one
        }
        let flags = p[5];
        if flags & 0x03 != 0 {
            return false;
        }
        let used = 1
            + if flags & 0x10 != 0 { 6 } else { 0 }
            + if flags & 0x08 != 0 { 6 } else { 0 }
            + if flags & 0x04 != 0 { 1 } else { 0 };
        af_len > used
    }

    /// Start of the PSI section in a unit-start payload (after the pointer field).
    fn section(unit_start: bool, payload: &[u8]) -> Option<&[u8]> {
        if !unit_start {
            return None;
        }
        let ptr = usize::from(*payload.first()?);
        payload.get(1 + ptr..)
    }

    fn pat(&mut self, unit_start: bool, payload: &[u8]) {
        let Some(s) = Self::section(unit_start, payload) else {
            return;
        };
        let len = (usize::from(s.get(1).copied().unwrap_or(0) & 0x0f) << 8)
            | usize::from(*s.get(2).unwrap_or(&0));
        let end = (3 + len).saturating_sub(4).min(s.len()); // minus CRC
        let mut i = 8;
        while i + 4 <= end {
            let program = u16::from(s[i]) << 8 | u16::from(s[i + 1]);
            if program != 0 {
                self.pmt_pid = Some(u16::from(s[i + 2] & 0x1f) << 8 | u16::from(s[i + 3]));
                return;
            }
            i += 4;
        }
    }

    fn pmt(&mut self, unit_start: bool, payload: &[u8]) {
        let Some(s) = Self::section(unit_start, payload) else {
            return;
        };
        if s.len() < 12 {
            return;
        }
        let len = (usize::from(s[1] & 0x0f) << 8) | usize::from(s[2]);
        let end = (3 + len).saturating_sub(4).min(s.len());
        let info_len = (usize::from(s[10] & 0x0f) << 8) | usize::from(s[11]);
        let mut i = 12 + info_len;
        while i + 5 <= end {
            let stream_type = s[i];
            let pid = u16::from(s[i + 1] & 0x1f) << 8 | u16::from(s[i + 2]);
            let es_info = (usize::from(s[i + 3] & 0x0f) << 8) | usize::from(s[i + 4]);
            let kind = match stream_type {
                STREAM_TYPE_H264 => Some(StreamKind::Video),
                STREAM_TYPE_MPEG1_AUDIO | STREAM_TYPE_MPEG2_AUDIO => Some(StreamKind::Audio),
                _ => None,
            };
            if let Some(kind) = kind {
                self.streams.insert(pid, kind);
            }
            i += 5 + es_info;
        }
    }

    fn pes_payload(&mut self, pid: u16, unit_start: bool, payload: &[u8], out: &mut Vec<Pes>) {
        if unit_start {
            if let Some(prev) = self.assembling.remove(&pid) {
                out.extend(self.finish(pid, &prev));
            }
            self.assembling.insert(pid, payload.to_vec());
        } else if let Some(buf) = self.assembling.get_mut(&pid) {
            buf.extend_from_slice(payload);
        } else {
            return; // joined mid-PES: wait for the next unit start
        }
        // A PES with a declared length is complete as soon as it is all here (no need to wait
        // for the next one); video PES usually declare 0 = "until the next unit start".
        let buf = &self.assembling[&pid];
        if buf.len() >= 6 {
            let declared = usize::from(buf[4]) << 8 | usize::from(buf[5]);
            if declared > 0 && buf.len() >= 6 + declared {
                let buf = self.assembling.remove(&pid).expect("present");
                out.extend(self.finish(pid, &buf[..6 + declared]));
            }
        }
    }

    fn finish(&self, pid: u16, pes: &[u8]) -> Option<Pes> {
        if pes.len() < 9 || pes[..3] != [0, 0, 1] {
            return None;
        }
        let header_end = 9 + usize::from(pes[8]);
        let pts = (pes[7] & 0x80 != 0 && pes.len() >= 14).then(|| {
            let b = &pes[9..14];
            (i64::from(b[0] >> 1 & 0x07) << 30)
                | (i64::from(b[1]) << 22)
                | (i64::from(b[2] >> 1) << 15)
                | (i64::from(b[3]) << 7)
                | i64::from(b[4] >> 1)
        });
        Some(Pes {
            kind: self.streams[&pid],
            pts,
            data: pes.get(header_end..)?.to_vec(),
        })
    }
}
