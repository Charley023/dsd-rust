use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use claxon::frame::FrameReader;
use claxon::input::{BufferedReader, ReadBytes};

use crate::audio::{CARRIER_BITS, PcmFormat};
use crate::reader::PcmSource;
use crate::reader::tags::TrackTags;

const STREAMINFO_LEN: usize = 34;
const SEEK_POINT_LEN: usize = 18;
/// A seek point the encoder reserved but never filled in.
const SEEK_POINT_PLACEHOLDER: u64 = u64::MAX;
/// Bound the size of text and seek metadata loaded during playback.
const MAX_BLOCK_BYTES: u32 = 4 << 20;

const BLOCK_STREAMINFO: u8 = 0;
const BLOCK_SEEKTABLE: u8 = 3;
const BLOCK_VORBIS_COMMENT: u8 = 4;

/// Read only FLAC picture blocks, preferring the front cover.
pub(super) fn artwork(file: &mut File) -> Result<Option<Vec<u8>>> {
    file.seek(SeekFrom::Start(4))?;
    let mut picture = None;
    loop {
        let mut header = [0; 4];
        file.read_exact(&mut header)?;
        let length = u32::from_be_bytes([0, header[1], header[2], header[3]]);
        if header[0] & 0x7f == 6 && length as usize <= super::tags::MAX_TAG_BYTES {
            let mut body = vec![0; length as usize];
            file.read_exact(&mut body)?;
            if let Some((kind, bytes)) = picture_block(&body) {
                if kind == 3 {
                    return Ok(Some(bytes.to_vec()));
                }
                if picture.is_none() && kind != 1 && kind != 2 {
                    picture = Some(bytes.to_vec());
                }
            }
        } else {
            file.seek(SeekFrom::Current(i64::from(length)))?;
        }
        if header[0] & 0x80 != 0 {
            return Ok(picture);
        }
    }
}

fn picture_block(body: &[u8]) -> Option<(u32, &[u8])> {
    fn field(body: &[u8]) -> Option<(u32, &[u8])> {
        let (size, rest) = body.split_at_checked(4)?;
        Some((u32::from_be_bytes(size.try_into().ok()?), rest))
    }
    let (kind, body) = field(body)?;
    let (mime_len, body) = field(body)?;
    let (mime, body) = body.split_at_checked(mime_len as usize)?;
    if mime == b"-->" {
        return None;
    }
    let (description_len, body) = field(body)?;
    let (_, body) = body.split_at_checked(description_len as usize)?;
    let (image_len, body) = field(body.get(16..)?)?;
    Some((
        kind,
        body.get(..image_len as usize)
            .filter(|image| !image.is_empty())?,
    ))
}

/// Where a seek table says a sample number sits in the file.
#[derive(Debug, Clone, Copy)]
struct SeekPoint {
    sample: u64,
    /// Bytes from the first audio frame, which is what the seek table counts from.
    offset: u64,
}

/// Everything ahead of the audio: the stream description, the seek table, and the tags.
struct Metadata {
    format: PcmFormat,
    total_frames: u64,
    max_block_frames: usize,
    seek_points: Vec<SeekPoint>,
    tags: TrackTags,
    audio_start: u64,
}

/// Claxon checks the frame CRCs but does not expose the frame rate or
/// precision on Block. Keep the header as it passes through the decoder,
/// without a second read or a seek. The longest FLAC header is 16 bytes.
struct FrameInput<'a> {
    inner: &'a mut BufferedReader<File>,
    header: [u8; 16],
    captured: usize,
}

impl FrameInput<'_> {
    fn capture(&mut self, byte: u8) {
        if self.captured < self.header.len() {
            self.header[self.captured] = byte;
            self.captured += 1;
        }
    }

    // Called only after Claxon has parsed and verified a complete frame.
    fn check_format(&self, format: PcmFormat) -> Result<()> {
        let h = &self.header;
        let bits = [0, 8, 12, 0, 16, 20, 24, 32][usize::from((h[3] >> 1) & 7)];
        ensure!(
            bits == format.bits,
            "FLAC frame precision disagrees with STREAMINFO"
        );

        // Explicit rates follow the variable-length frame/sample number
        // and optional block size. Rate code zero inherits STREAMINFO.
        let number_bytes = h[4].leading_ones().max(1) as usize;
        let block_bytes = match h[2] >> 4 {
            6 => 1,
            7 => 2,
            _ => 0,
        };
        let start = 4 + number_bytes + block_bytes;
        let extended = || u32::from(u16::from_be_bytes([h[start], h[start + 1]]));
        let rate = match h[2] & 15 {
            0 => format.rate,
            code @ 1..=11 => [
                88_200, 176_400, 192_000, 8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000,
                96_000,
            ][usize::from(code - 1)],
            12 => u32::from(h[start]) * 1000,
            13 => extended(),
            14 => extended() * 10,
            _ => bail!("reserved FLAC sample rate"),
        };
        ensure!(
            rate == format.rate,
            "FLAC frame sample rate disagrees with STREAMINFO"
        );
        Ok(())
    }
}

impl ReadBytes for FrameInput<'_> {
    fn read_u8(&mut self) -> std::io::Result<u8> {
        let byte = self.inner.read_u8()?;
        self.capture(byte);
        Ok(byte)
    }

    fn read_u8_or_eof(&mut self) -> std::io::Result<Option<u8>> {
        let byte = self.inner.read_u8_or_eof()?;
        if let Some(value) = byte {
            self.capture(value);
        }
        Ok(byte)
    }

    fn read_into(&mut self, buffer: &mut [u8]) -> std::io::Result<()> {
        self.inner.read_into(buffer)?;
        for &byte in buffer.iter().take(self.header.len() - self.captured) {
            self.capture(byte);
        }
        Ok(())
    }

    fn skip(&mut self, mut amount: u32) -> std::io::Result<()> {
        while amount > 0 && self.captured < self.header.len() {
            self.read_u8()?;
            amount -= 1;
        }
        self.inner.skip(amount)
    }
}

/// Reader for FLAC: claxon decodes the frames, and the metadata ahead of them is read here
/// because the seek table is what makes a jump cost one read instead of a whole decode.
pub struct FlacReader {
    /// Taken and rebuilt by a seek, which has to reposition the file underneath it.
    frames: Option<BufferedReader<File>>,
    format: PcmFormat,
    total_frames: u64,
    seek_points: Vec<SeekPoint>,
    tags: TrackTags,
    audio_start: u64,
    /// Claxon's scratch buffer, handed in and out of every block so decoding allocates once.
    scratch: Vec<i32>,
    /// Interleaved carrier samples decoded but not yet handed out.
    pending: Vec<i32>,
    /// Frame index the first sample of `pending` sits at, and so where the next
    /// [`FlacReader::read`] starts.
    position: u64,
    max_block_frames: usize,
}

impl FlacReader {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file =
            File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        let metadata = read_metadata(&mut file)?;
        file.seek(SeekFrom::Start(metadata.audio_start))?;
        Ok(Self {
            frames: Some(BufferedReader::new(file)),
            format: metadata.format,
            total_frames: metadata.total_frames,
            seek_points: metadata.seek_points,
            tags: metadata.tags,
            audio_start: metadata.audio_start,
            scratch: Vec::new(),
            pending: Vec::new(),
            position: 0,
            max_block_frames: metadata.max_block_frames,
        })
    }

    /// Decode the next block into `pending`, or report the end of the stream.
    fn fill(&mut self) -> Result<bool> {
        let reader = self
            .frames
            .as_mut()
            .expect("the frame reader is only taken by a seek");
        let scratch = std::mem::take(&mut self.scratch);
        let mut input = FrameInput {
            inner: reader,
            header: [0; 16],
            captured: 0,
        };
        let Some(block) = FrameReader::new(&mut input).read_next_or_eof(scratch)? else {
            ensure!(
                self.position == self.total_frames,
                "unexpected FLAC end at sample {}, expected {}",
                self.position,
                self.total_frames
            );
            return Ok(false);
        };
        let channels = u32::from(self.format.channels);
        input.check_format(self.format)?;
        ensure!(
            block.channels() == channels,
            "FLAC frame channel count disagrees with STREAMINFO"
        );
        ensure!(
            block.duration() as usize <= self.max_block_frames,
            "FLAC frame exceeds STREAMINFO block size"
        );
        ensure!(
            u64::from(block.duration()) <= self.total_frames.saturating_sub(self.position),
            "FLAC frame exceeds declared sample count"
        );
        // Check the CRC-verified frame header before publishing any codes.
        // Variable frames carry their first sample. For fixed frames Claxon
        // multiplies the frame number by *this* block's duration, even for
        // a short final block. Restore the nominal stride from STREAMINFO.
        let duration = u64::from(block.duration());
        ensure!(duration > 0, "empty FLAC frame");
        let start = if input.header[1] & 1 != 0 {
            block.time()
        } else {
            (block.time() / duration) * self.max_block_frames as u64
        };
        ensure!(
            start == self.position,
            "FLAC frame starts at sample {start}, expected {}",
            self.position
        );
        let planes: Vec<&[i32]> = (0..channels)
            .map(|channel| block.channel(channel))
            .collect();
        let limit = 1_i32 << (self.format.bits - 1);
        ensure!(
            planes
                .iter()
                .all(|plane| plane.iter().all(|code| (-limit..limit).contains(code))),
            "FLAC sample exceeds declared precision"
        );
        self.pending.reserve(block.len() as usize);
        // Claxon decodes a block channel by channel; the queue wants the frames interleaved.
        for index in 0..block.duration() as usize {
            for plane in &planes {
                self.pending.push(self.format.widen(plane[index]));
            }
        }
        self.scratch = block.into_buffer();
        Ok(true)
    }

    /// Point the decoder at `offset` bytes into the file, dropping what it had decoded.
    fn restart(&mut self, offset: u64) -> Result<()> {
        let reader = self
            .frames
            .take()
            .expect("the frame reader is put back below");
        let mut file = reader.into_inner();
        let result = file.seek(SeekFrom::Start(offset));
        self.frames = Some(BufferedReader::new(file));
        self.pending.clear();
        result?;
        Ok(())
    }

    /// The latest seek point at or before `frame`, or the start of the audio when the file
    /// carries no seek table or none of its points reach back that far.
    fn landing(&self, frame: u64) -> Result<(u64, u64)> {
        let point = self
            .seek_points
            .iter()
            .rev()
            .find(|point| point.sample <= frame && point.sample < self.total_frames);
        let Some(point) = point else {
            return Ok((self.audio_start, 0));
        };
        let offset = self
            .audio_start
            .checked_add(point.offset)
            .context("FLAC seek offset overflow")?;
        Ok((offset, point.sample))
    }
}

impl PcmSource for FlacReader {
    fn container(&self) -> &'static str {
        "FLAC"
    }

    fn format(&self) -> PcmFormat {
        self.format
    }

    fn total_frames(&self) -> u64 {
        self.total_frames
    }

    fn tags(&self) -> &TrackTags {
        &self.tags
    }

    fn chunk_frames(&self) -> usize {
        self.max_block_frames
    }

    fn read(&mut self, out: &mut Vec<i32>) -> Result<usize> {
        if self.pending.is_empty() && !self.fill()? {
            return Ok(0);
        }
        let frames = self.pending.len() / self.format.channels as usize;
        out.append(&mut self.pending);
        self.position += frames as u64;
        Ok(frames)
    }

    /// Decode the block containing the target, then discard the exact prefix. Where the file carries a seek table the jump is one read; where it does not,
    /// the blocks between here and there are decoded and dropped, so only a seek backwards
    /// through a tableless file costs the whole distance.
    fn seek(&mut self, frame: u64) -> Result<u64> {
        let target = frame.min(self.total_frames);
        let (offset, sample) = self.landing(target)?;
        if sample > self.position || target < self.position {
            self.restart(offset)?;
            self.position = sample;
        }
        loop {
            if self.pending.is_empty() && !self.fill()? {
                break;
            }
            let frames = (self.pending.len() / self.format.channels as usize) as u64;
            if self.position + frames > target {
                let skip = target.saturating_sub(self.position);
                self.pending
                    .drain(..skip as usize * usize::from(self.format.channels));
                self.position += skip;
                break;
            }
            self.position += frames;
            self.pending.clear();
        }
        Ok(self.position)
    }
}

fn read_metadata<R: Read>(reader: &mut R) -> Result<Metadata> {
    let mut magic = [0_u8; 4];
    reader.read_exact(&mut magic)?;
    ensure!(&magic == b"fLaC", "missing fLaC marker");

    let mut stream = None;
    let mut seek_points = Vec::new();
    let mut tags = TrackTags::default();
    let mut audio_start = magic.len() as u64;
    loop {
        let mut header = [0_u8; 4];
        reader.read_exact(&mut header)?;
        let last = header[0] & 0x80 != 0;
        let kind = header[0] & 0x7F;
        let length = u32::from_be_bytes([0, header[1], header[2], header[3]]);
        audio_start += header.len() as u64 + u64::from(length);

        // Artwork and padding are read past rather than into memory.
        let known =
            kind == BLOCK_STREAMINFO || kind == BLOCK_SEEKTABLE || kind == BLOCK_VORBIS_COMMENT;
        let wanted = known && length <= MAX_BLOCK_BYTES;
        let mut body = vec![0_u8; if wanted { length as usize } else { 0 }];
        if wanted {
            reader.read_exact(&mut body)?;
        } else {
            std::io::copy(
                &mut (&mut *reader).take(u64::from(length)),
                &mut std::io::sink(),
            )?;
        }

        match kind {
            BLOCK_STREAMINFO => stream = Some(parse_streaminfo(&body)?),
            BLOCK_SEEKTABLE => seek_points = parse_seek_table(&body),
            BLOCK_VORBIS_COMMENT => tags = parse_vorbis_comment(&body),
            _ => {}
        }
        if last {
            break;
        }
    }

    let Some((format, total_frames, max_block_frames)) = stream else {
        bail!("no STREAMINFO block");
    };
    Ok(Metadata {
        format,
        total_frames,
        max_block_frames,
        seek_points,
        tags,
        audio_start,
    })
}

fn parse_streaminfo(body: &[u8]) -> Result<(PcmFormat, u64, usize)> {
    ensure!(
        body.len() >= STREAMINFO_LEN,
        "STREAMINFO is {} bytes, not {STREAMINFO_LEN}",
        body.len()
    );
    let max_block_frames = u16::from_be_bytes([body[2], body[3]]) as usize;
    let packed = u64::from_be_bytes(body[10..18].try_into().expect("8 bytes in range"));
    let rate = (packed >> 44) as u32;
    let channels = ((packed >> 41) & 0x7) as u16 + 1;
    let bits = ((packed >> 36) & 0x1F) as u32 + 1;
    let total_frames = packed & 0x0F_FFFF_FFFF;

    ensure!(rate > 0, "STREAMINFO declares a sample rate of 0");
    ensure!(
        max_block_frames > 0,
        "STREAMINFO declares a block size of 0"
    );
    ensure!(
        total_frames > 0,
        "the stream does not declare its length, which this player needs to size the transport"
    );
    ensure!(
        bits <= CARRIER_BITS,
        "{bits} bit FLAC cannot be carried without discarding {} bits per sample",
        bits - CARRIER_BITS
    );
    Ok((
        PcmFormat {
            rate,
            bits,
            channels,
        },
        total_frames,
        max_block_frames,
    ))
}

/// Seek points, dropping the placeholders an encoder leaves for points it never filled in.
fn parse_seek_table(body: &[u8]) -> Vec<SeekPoint> {
    let mut points = Vec::new();
    for entry in body.chunks_exact(SEEK_POINT_LEN) {
        let sample = u64::from_be_bytes(entry[0..8].try_into().expect("8 bytes in range"));
        if sample == SEEK_POINT_PLACEHOLDER {
            continue;
        }
        points.push(SeekPoint {
            sample,
            offset: u64::from_be_bytes(entry[8..16].try_into().expect("8 bytes in range")),
        });
    }
    points.sort_by_key(|point| point.sample);
    points
}

/// Read the fields this player displays out of a Vorbis comment. Everything in it is
/// little-endian, which is the one place FLAC departs from big-endian.
fn parse_vorbis_comment(body: &[u8]) -> TrackTags {
    let mut tags = TrackTags::default();
    let Some((_vendor, rest)) = take_field(body) else {
        return tags;
    };
    let Some((count, mut rest)) = split_u32(rest) else {
        return tags;
    };
    for _ in 0..count {
        let Some((field, remainder)) = take_field(rest) else {
            return tags;
        };
        rest = remainder;
        let Ok(text) = std::str::from_utf8(field) else {
            continue;
        };
        let Some((name, value)) = text.split_once('=') else {
            continue;
        };
        tags.set_named(name, value);
    }
    tags
}

fn split_u32(body: &[u8]) -> Option<(u32, &[u8])> {
    let (head, rest) = body.split_at_checked(4)?;
    Some((
        u32::from_le_bytes(head.try_into().expect("4 bytes in range")),
        rest,
    ))
}

/// One length-prefixed field, and whatever follows it.
fn take_field(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = split_u32(body)?;
    rest.split_at_checked(length as usize)
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::reader::flac::{parse_streaminfo, parse_vorbis_comment};
    use crate::reader::tags::TrackTags;

    use crate::reader::PcmSource;

    pub(crate) fn crc(bytes: &[u8], polynomial: u16) -> u16 {
        let mut value = 0u16;
        for &byte in bytes {
            value ^= u16::from(byte) << 8;
            for _ in 0..8 {
                value = (value << 1) ^ if value & 0x8000 != 0 { polynomial } else { 0 };
            }
        }
        value
    }

    // Build a CRC-valid 16-bit left/side frame with constant subframes. A
    // valid 17-bit side value can still reconstruct an invalid right channel.
    fn left_side(rate: u32, code: u8, extra: &[u8], side: i32) -> Vec<u8> {
        let mut file = b"fLaC\x80\0\0\x22".to_vec();
        file.extend(streaminfo(rate, 16, 2, 16));
        let mut frame = vec![0xff, 0xf8, 0x60 | code, 0x88, 0, 15];
        frame.extend_from_slice(extra);
        frame.push((crc(&frame, 0x0700) >> 8) as u8);
        frame.extend([0, 0x80, 0, 0]);
        frame.extend_from_slice(&(side << 7).to_be_bytes()[1..]);
        frame.extend(crc(&frame, 0x8005).to_be_bytes());
        file.extend(frame);
        file
    }

    #[test]
    fn inherited_and_explicit_rates_preserve_signed_extrema() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("rate.flac");
        for (code, extra) in [
            (0, &[][..]),
            (10, &[]),
            (12, &[48]),
            (13, &[0xbb, 0x80]),
            (14, &[0x12, 0xc0]),
        ] {
            std::fs::write(&path, left_side(48_000, code, extra, -65535)).unwrap();
            let mut out = Vec::new();
            let mut reader = super::FlacReader::open(&path).unwrap();
            assert_eq!(reader.read(&mut out).unwrap(), 16);
            assert_eq!(out, [-8388608, 8388352].repeat(16));
            if code != 0 {
                std::fs::write(&path, left_side(44_100, code, extra, -65535)).unwrap();
                let mut reader = super::FlacReader::open(&path).unwrap();
                assert!(reader.read(&mut out).is_err());
                assert_eq!(out.len(), 32);
            }
        }
    }

    #[test]
    fn reconstructed_codes_outside_source_precision_are_rejected() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("side.flac");
        std::fs::write(&path, left_side(44_100, 9, &[], 1)).unwrap();
        let mut reader = super::FlacReader::open(&path).unwrap();
        let mut out = Vec::new();
        assert!(reader.read(&mut out).is_err());
        assert!(out.is_empty());
    }

    #[test]
    fn contradictory_streaminfo_never_publishes_a_block() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("bad.flac");
        for (rate, bits, channels, frames, max_block) in [
            (44_100, 16, 1, 64, 64u16),
            (44_100, 16, 3, 64, 64),
            (44_100, 8, 2, 64, 64),
            (44_100, 24, 2, 64, 64),
            (96_000, 16, 2, 64, 64),
            (44_100, 16, 2, 32, 64),
            (44_100, 16, 2, 64, 32),
        ] {
            let mut file = *include_bytes!("../../tests/fixtures/stereo-ramp.flac");
            file[18..26].copy_from_slice(&streaminfo(rate, bits, channels, frames)[10..18]);
            file[10..12].copy_from_slice(&max_block.to_be_bytes());
            std::fs::write(&path, file).unwrap();
            let mut reader = super::FlacReader::open(&path).unwrap();
            let mut out = vec![123];
            assert!(
                reader.read(&mut out).is_err(),
                "{rate} Hz, {bits} bits, {channels} ch, {frames} frames, max {max_block}"
            );
            assert_eq!(out, [123]);
        }
    }

    #[test]
    fn overlong_final_frame_leaves_the_valid_prefix_intact() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("short.flac");
        let mut file = *include_bytes!("../../tests/fixtures/stereo-ramp-seek.flac");
        file[25] = 80;
        std::fs::write(&path, file).unwrap();
        let mut reader = super::FlacReader::open(&path).unwrap();
        let mut out = Vec::new();
        assert_eq!(reader.read(&mut out).unwrap(), 64);
        let prefix = out.clone();
        assert!(reader.read(&mut out).is_err());
        assert_eq!(out, prefix);
    }

    #[test]
    fn picture_block_rejects_truncated_payloads_and_linked_images() {
        fn picture(mime: &[u8]) -> Vec<u8> {
            let mut body = 3_u32.to_be_bytes().to_vec();
            body.extend((mime.len() as u32).to_be_bytes());
            body.extend(mime);
            body.extend([0; 20]); // description length and dimensions
            body.extend(3_u32.to_be_bytes());
            body.extend([1, 2, 3]);
            body
        }
        let body = picture(b"image/png");
        assert_eq!(super::picture_block(&body), Some((3, [1, 2, 3].as_slice())));
        assert!(super::picture_block(&body[..body.len() - 1]).is_none());
        assert!(super::picture_block(&picture(b"-->")).is_none());
    }

    /// A STREAMINFO body describing one stream, with no MD5.
    pub(crate) fn streaminfo(rate: u32, bits: u32, channels: u16, frames: u64) -> Vec<u8> {
        let mut body = vec![0_u8; 34];
        body[0..2].copy_from_slice(&4096_u16.to_be_bytes());
        body[2..4].copy_from_slice(&4096_u16.to_be_bytes());
        let packed = (u64::from(rate) << 44)
            | (u64::from(channels - 1) << 41)
            | (u64::from(bits - 1) << 36)
            | frames;
        body[10..18].copy_from_slice(&packed.to_be_bytes());
        body
    }

    /// A Vorbis comment body carrying `fields`, as FLAC lays one out.
    fn vorbis_comment(fields: &[&str]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&(fields.len() as u32).to_le_bytes());
        for field in fields {
            body.extend_from_slice(&(field.len() as u32).to_le_bytes());
            body.extend_from_slice(field.as_bytes());
        }
        body
    }

    #[test]
    fn streaminfo_yields_the_rate_width_and_channel_count() {
        let (format, frames, block) =
            parse_streaminfo(&streaminfo(96_000, 24, 2, 18_026_240)).expect("parses");

        assert_eq!(format.rate, 96_000);
        assert_eq!(format.bits, 24);
        assert_eq!(format.channels, 2);
        assert_eq!(frames, 18_026_240);
        assert_eq!(block, 4096);
    }

    #[test]
    fn a_stream_of_unknown_length_is_refused_with_a_reason() {
        let error = parse_streaminfo(&streaminfo(44_100, 16, 2, 0)).expect_err("refused");

        assert!(error.to_string().contains("does not declare its length"));
    }

    #[test]
    fn a_width_past_the_carrier_is_refused_rather_than_truncated() {
        let error = parse_streaminfo(&streaminfo(44_100, 32, 2, 100)).expect_err("refused");

        assert!(error.to_string().contains("32 bit FLAC"), "{error}");
    }

    #[test]
    fn the_tags_this_player_shows_are_read_whatever_case_they_are_written_in() {
        let body = vorbis_comment(&[
            "ALBUM=Sob Rock",
            "artist=John Mayer",
            "TITLE=Last Train Home",
            "TRACKNUMBER=1/10",
            "REPLAYGAIN_TRACK_GAIN=-3.4 dB",
        ]);

        let tags = parse_vorbis_comment(&body);

        assert_eq!(tags.title.as_deref(), Some("Last Train Home"));
        assert_eq!(tags.artist.as_deref(), Some("John Mayer"));
        assert_eq!(tags.album.as_deref(), Some("Sob Rock"));
        assert_eq!(tags.track, Some(1));
    }

    #[test]
    fn an_empty_or_truncated_comment_leaves_the_file_untagged_rather_than_failing() {
        assert_eq!(parse_vorbis_comment(&[]), TrackTags::default());
        assert_eq!(
            parse_vorbis_comment(&[0, 0, 0, 0, 9, 9]),
            TrackTags::default()
        );
    }
}
