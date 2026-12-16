use std::io::{Read, Seek, SeekFrom};

use anyhow::{Result, bail, ensure};

use crate::dsd::{BitOrder, DsdFormat, DsdRate};
use crate::reader::DsdSource;
use crate::reader::tags::{TrackTags, read_id3v2};

const DSD_CHUNK_LEN: usize = 28;
const FMT_CHUNK_LEN: usize = 52;
const DATA_HEADER_LEN: usize = 12;
const FORMAT_ID_RAW_DSD: u32 = 0;

/// Reader for Sony's DSF container: fixed-size per-channel blocks, one channel after another.
pub struct DsfReader<R> {
    inner: R,
    format: DsdFormat,
    bit_order: BitOrder,
    block_bytes: usize,
    audio_bytes_per_channel: u64,
    sample_count: u64,
    /// Where the audio starts, so a seek can address the blocks from it.
    data_start: u64,
    data_end: u64,
    emitted: u64,
    scratch: Vec<u8>,
    tags: TrackTags,
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("4 bytes in range"),
    )
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(
        bytes[offset..offset + 8]
            .try_into()
            .expect("8 bytes in range"),
    )
}

pub(super) fn artwork(file: &mut std::fs::File) -> Result<Option<Vec<u8>>> {
    let mut header = [0; DSD_CHUNK_LEN];
    file.read_exact(&mut header)?;
    let offset = u64_at(&header, 20);
    if offset == 0 {
        return Ok(None);
    }
    super::tags::read_id3_artwork(file, offset)
}

impl<R: Read + Seek + Send + 'static> DsfReader<R> {
    fn block_offset(&self, bytes_per_channel: u64) -> Result<u64> {
        bytes_per_channel
            .checked_mul(u64::from(self.format.channels))
            .and_then(|n| self.data_start.checked_add(n))
            .ok_or_else(|| anyhow::anyhow!("DSF block offset overflows"))
    }

    pub fn new(mut inner: R) -> Result<Self> {
        let mut header = [0_u8; DSD_CHUNK_LEN];
        inner.read_exact(&mut header)?;
        ensure!(&header[0..4] == b"DSD ", "missing DSD chunk");
        ensure!(
            u64_at(&header, 4) == DSD_CHUNK_LEN as u64,
            "bad DSD chunk size"
        );

        let mut fmt = [0_u8; FMT_CHUNK_LEN];
        inner.read_exact(&mut fmt)?;
        ensure!(&fmt[0..4] == b"fmt ", "missing fmt chunk");
        ensure!(
            u64_at(&fmt, 4) == FMT_CHUNK_LEN as u64,
            "bad fmt chunk size"
        );
        ensure!(u32_at(&fmt, 12) == 1, "unsupported DSF format version");

        let format_id = u32_at(&fmt, 16);
        ensure!(
            format_id == FORMAT_ID_RAW_DSD,
            "unsupported DSF format id {format_id}"
        );

        let channels = u32_at(&fmt, 24);
        ensure!(
            (1..=6).contains(&channels),
            "unsupported channel count {channels}"
        );

        let bit_order = match u32_at(&fmt, 32) {
            1 => BitOrder::LsbFirst,
            8 => BitOrder::MsbFirst,
            other => bail!("unsupported bits-per-sample field {other}"),
        };

        let sample_count = u64_at(&fmt, 36);
        let block_bytes = u32_at(&fmt, 44) as usize;
        ensure!(
            block_bytes > 0 && block_bytes % 2 == 0,
            "bad block size {block_bytes}"
        );

        let mut data = [0_u8; DATA_HEADER_LEN];
        inner.read_exact(&mut data)?;
        ensure!(&data[0..4] == b"data", "missing data chunk");
        let data_bytes = u64_at(&data, 4)
            .checked_sub(DATA_HEADER_LEN as u64)
            .ok_or_else(|| anyhow::anyhow!("bad DSF data chunk size"))?;
        let audio_bytes_per_channel = sample_count.div_ceil(8);
        let data_start = inner.stream_position()?;
        let mut data_end = data_start
            .checked_add(data_bytes)
            .ok_or_else(|| anyhow::anyhow!("DSF data chunk end overflows"))?
            .min(inner.seek(SeekFrom::End(0))?);
        let file_size = u64_at(&header, 12);
        let metadata_start = u64_at(&header, 20);
        for bound in [file_size, metadata_start] {
            if bound != 0 {
                data_end = data_end.min(bound);
            }
        }
        ensure!(
            audio_bytes_per_channel > 0 && data_end > data_start,
            "no audio in data chunk"
        );
        let tags = if metadata_start == 0 {
            TrackTags::default()
        } else {
            read_id3v2(&mut inner, metadata_start)?
        };
        inner.seek(SeekFrom::Start(data_start))?;

        let channels = u16::try_from(channels).expect("channel count fits u16");
        Ok(Self {
            inner,
            format: DsdFormat {
                rate: DsdRate::new(u32_at(&fmt, 28)),
                channels,
            },
            bit_order,
            block_bytes,
            audio_bytes_per_channel,
            sample_count,
            data_start,
            data_end,
            emitted: 0,
            scratch: vec![0; block_bytes * channels as usize],
            tags,
        })
    }
}

impl<R: Read + Seek + Send + 'static> DsdSource for DsfReader<R> {
    fn container(&self) -> &'static str {
        "DSF"
    }

    fn format(&self) -> DsdFormat {
        self.format
    }

    fn total_bytes_per_channel(&self) -> u64 {
        self.audio_bytes_per_channel
    }

    fn sample_count(&self) -> u64 {
        self.sample_count
    }

    fn chunk_bytes(&self) -> usize {
        self.block_bytes
    }

    fn tags(&self) -> &TrackTags {
        &self.tags
    }

    fn read(&mut self, planes: &mut [Box<[u8]>]) -> Result<usize> {
        let remaining = self.audio_bytes_per_channel - self.emitted;
        if remaining == 0 {
            return Ok(0);
        }

        let channels = self.format.channels as usize;
        // Each plane begins on a block boundary, even in the final group.
        // Only padding after the last channel can be absent.
        let count = remaining.min(self.block_bytes as u64) as usize;
        let needed = (channels - 1) * self.block_bytes + count;
        let offset = self.block_offset(self.emitted)?;
        ensure!(
            self.data_end.saturating_sub(offset) >= needed as u64,
            "DSF audio ended after {} complete bytes per channel",
            self.emitted
        );
        self.inner.read_exact(&mut self.scratch[..needed])?;

        for (channel, plane) in planes.iter_mut().enumerate().take(channels) {
            let start = channel * self.block_bytes;
            plane[..count].copy_from_slice(&self.scratch[start..start + count]);
            self.bit_order.normalize_to_msb_first(&mut plane[..count]);
        }
        self.emitted += count as u64;
        Ok(count)
    }

    /// DSF stores whole blocks, one channel after another, so a position is only addressable
    /// at a block boundary.
    fn seek(&mut self, bytes_per_channel: u64) -> Result<u64> {
        let block_bytes = self.block_bytes as u64;
        let block = bytes_per_channel.min(self.audio_bytes_per_channel) / block_bytes;
        let offset = self.block_offset(block * block_bytes)?;
        ensure!(offset <= self.data_end, "seek past DSF audio data");
        self.inner.seek(SeekFrom::Start(offset))?;
        self.emitted = block * block_bytes;
        Ok(self.emitted)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use crate::dsd::{DSD_SILENCE_BYTE, DsdRate};
    use crate::reader::DsdSource;
    use crate::reader::dsf::DsfReader;
    use crate::reader::tags::TrackTags;

    pub(crate) const BLOCK: usize = 8;

    /// Build a two-channel DSF whose data chunk holds `blocks` block pairs.
    pub(crate) fn dsf_file(
        bits_per_sample: u32,
        samples_per_channel: u64,
        blocks: usize,
    ) -> Vec<u8> {
        let data_bytes = BLOCK * 2 * blocks;
        let mut file = Vec::new();
        file.extend_from_slice(b"DSD ");
        file.extend_from_slice(&28_u64.to_le_bytes());
        file.extend_from_slice(&0_u64.to_le_bytes());
        file.extend_from_slice(&0_u64.to_le_bytes());

        file.extend_from_slice(b"fmt ");
        file.extend_from_slice(&52_u64.to_le_bytes());
        for field in [1_u32, 0, 2, 2, 2_822_400, bits_per_sample] {
            file.extend_from_slice(&field.to_le_bytes());
        }
        file.extend_from_slice(&samples_per_channel.to_le_bytes());
        file.extend_from_slice(&(BLOCK as u32).to_le_bytes());
        file.extend_from_slice(&0_u32.to_le_bytes());

        file.extend_from_slice(b"data");
        file.extend_from_slice(&((data_bytes + 12) as u64).to_le_bytes());
        for block in 0..blocks {
            for channel in 0..2_u8 {
                for byte in 0..BLOCK {
                    let index = (block * BLOCK + byte) as u8;
                    file.push(if index as usize >= 12 {
                        DSD_SILENCE_BYTE
                    } else {
                        index | channel << 6
                    });
                }
            }
        }
        file
    }

    /// Append an ID3v2.3 tag holding one title frame, and point the DSD chunk at it.
    pub(crate) fn dsf_file_with_tag(title: &str) -> Vec<u8> {
        let mut file = dsf_file(8, 96, 2);
        let mut frames = Vec::new();
        frames.extend_from_slice(b"TIT2");
        frames.extend_from_slice(&((title.len() + 1) as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0, 0]);
        frames.extend_from_slice(title.as_bytes());

        let start = file.len() as u64;
        file[20..28].copy_from_slice(&start.to_le_bytes());
        file.extend_from_slice(b"ID3");
        file.extend_from_slice(&[3, 0, 0]);
        for shift in [21, 14, 7, 0] {
            file.push(((frames.len() as u32 >> shift) & 0x7F) as u8);
        }
        file.extend_from_slice(&frames);
        file
    }

    fn drain(source: &mut dyn DsdSource) -> Vec<Vec<u8>> {
        let channels = source.format().channels as usize;
        let mut planes: Vec<Box<[u8]>> = vec![vec![0; source.chunk_bytes()].into(); channels];
        let mut out = vec![Vec::new(); channels];
        loop {
            let count = source.read(&mut planes).expect("read succeeds");
            if count == 0 {
                return out;
            }
            for (channel, plane) in planes.iter().enumerate() {
                out[channel].extend_from_slice(&plane[..count]);
            }
        }
    }

    #[test]
    fn header_fields_describe_the_stream() {
        let reader = DsfReader::new(Cursor::new(dsf_file(1, 96, 2))).expect("parses");

        assert_eq!(reader.format().rate, DsdRate::new(2_822_400));
        assert_eq!(reader.format().channels, 2);
        assert_eq!(reader.total_bytes_per_channel(), 12);
        assert_eq!(reader.chunk_bytes(), BLOCK);
    }

    #[test]
    fn msb_first_data_is_deinterleaved_and_padding_is_trimmed() {
        let mut reader = DsfReader::new(Cursor::new(dsf_file(8, 96, 2))).expect("parses");

        let planes = drain(&mut reader);

        assert_eq!(planes[0], (0..12_u8).collect::<Vec<_>>());
        assert_eq!(
            planes[1],
            (0..12_u8).map(|byte| byte | 0x40).collect::<Vec<_>>()
        );
    }

    #[test]
    fn lsb_first_data_is_flipped_to_msb_first() {
        let mut reader = DsfReader::new(Cursor::new(dsf_file(1, 96, 2))).expect("parses");

        let planes = drain(&mut reader);

        assert_eq!(
            planes[0],
            (0..12_u8).map(u8::reverse_bits).collect::<Vec<_>>()
        );
    }

    #[test]
    fn truncated_data_stops_at_the_last_complete_block_pair() {
        let mut file = dsf_file(8, 160, 2);
        file.truncate(file.len() - BLOCK - 3);

        let mut reader = DsfReader::new(Cursor::new(file)).unwrap();
        let mut planes = vec![vec![0; BLOCK].into_boxed_slice(); 2];
        assert_eq!(reader.read(&mut planes).unwrap(), BLOCK);
        assert_eq!(planes[0].as_ref(), &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(planes[1][0], 0x40);
        assert!(reader.read(&mut planes).is_err());
    }

    #[test]
    fn missing_right_plane_cannot_use_tags_or_trailing_bytes() {
        for boundary in ["data", "tag", "file", "eof"] {
            let mut file = dsf_file(8, 16, 1);
            file[72..76].copy_from_slice(&4u32.to_le_bytes());
            file.truncate(92);
            file.extend([0x12, 0x34, 0xab, 0xcd]);
            match boundary {
                "data" => file[84..92].copy_from_slice(&16u64.to_le_bytes()),
                "tag" => file[20..28].copy_from_slice(&96u64.to_le_bytes()),
                "file" => file[12..20].copy_from_slice(&96u64.to_le_bytes()),
                _ => {}
            }
            if boundary != "eof" {
                file.extend_from_slice(b"ID3\x03\0\0\0\0\0\0");
            }
            let mut reader = DsfReader::new(Cursor::new(file)).unwrap();
            let mut planes = vec![vec![0xee; 4].into_boxed_slice(); 2];
            assert!(reader.read(&mut planes).is_err(), "{boundary}");
            assert!(planes.iter().all(|p| p.as_ref() == [0xee; 4]));
        }
    }

    #[test]
    fn seek_to_partial_final_byte_needs_audio_but_no_padding_after_it() {
        for order in [1, 8] {
            let mut file = dsf_file(order, 77, 2);
            file.truncate(92 + 16 + BLOCK + 2);
            file[84..92].copy_from_slice(&38u64.to_le_bytes());
            let mut reader = DsfReader::new(Cursor::new(file.clone())).unwrap();
            assert_eq!(reader.sample_count(), 77);
            assert_eq!(reader.seek(9).unwrap(), 8);
            let mut planes = vec![vec![0; BLOCK].into_boxed_slice(); 2];
            assert_eq!(reader.read(&mut planes).unwrap(), 2);
            for (ch, plane) in planes.iter().enumerate() {
                let raw = [8u8, 9].map(|v| v | ((ch as u8) << 6));
                assert_eq!(
                    plane[..2],
                    if order == 1 {
                        raw.map(u8::reverse_bits)
                    } else {
                        raw
                    }
                );
            }
            assert_eq!(reader.read(&mut planes).unwrap(), 0);
            file.pop();
            let mut reader = DsfReader::new(Cursor::new(file)).unwrap();
            reader.seek(9).unwrap();
            assert!(reader.read(&mut planes).is_err());
        }
    }

    #[test]
    fn a_seek_rounds_back_to_a_block_boundary_and_reads_on_from_there() {
        let mut reader = DsfReader::new(Cursor::new(dsf_file(8, 96, 2))).expect("parses");
        let mut planes: Vec<Box<[u8]>> = vec![vec![0; BLOCK].into(); 2];

        let reached = reader.seek(BLOCK as u64 + 3).expect("seeks");

        assert_eq!(reached, BLOCK as u64);
        let count = reader.read(&mut planes).expect("reads");
        assert_eq!(count, 4);
        assert_eq!(planes[0][..4], [8, 9, 10, 11]);
    }

    #[test]
    fn a_seek_back_inside_the_first_block_starts_the_file_again() {
        let mut reader = DsfReader::new(Cursor::new(dsf_file(8, 96, 2))).expect("parses");
        let mut planes: Vec<Box<[u8]>> = vec![vec![0; BLOCK].into(); 2];
        reader.read(&mut planes).expect("reads");

        let reached = reader.seek(3).expect("seeks");

        assert_eq!(reached, 0);
        assert_eq!(reader.read(&mut planes).expect("reads"), BLOCK);
        assert_eq!(planes[0][..BLOCK], [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn a_seek_past_the_end_stops_at_the_last_block_of_audio() {
        let mut reader = DsfReader::new(Cursor::new(dsf_file(8, 96, 2))).expect("parses");

        let reached = reader.seek(u64::MAX).expect("seeks");

        assert_eq!(reached, BLOCK as u64);
    }

    #[test]
    fn a_tag_past_the_audio_is_read_without_moving_the_read_position() {
        let mut reader = DsfReader::new(Cursor::new(dsf_file_with_tag("So What"))).expect("parses");

        assert_eq!(reader.tags().title.as_deref(), Some("So What"));
        let planes = drain(&mut reader);
        assert_eq!(planes[0], (0..12_u8).collect::<Vec<_>>());
    }

    #[test]
    fn a_file_pointing_at_no_metadata_reads_as_no_tags() {
        let reader = DsfReader::new(Cursor::new(dsf_file(8, 96, 2))).expect("parses");

        assert_eq!(reader.tags(), &TrackTags::default());
    }

    #[test]
    fn a_bad_magic_is_rejected() {
        let mut file = dsf_file(8, 96, 1);
        file[0] = b'X';

        let error = DsfReader::new(Cursor::new(file))
            .map(|_| ())
            .expect_err("rejects");

        assert!(error.to_string().contains("missing DSD chunk"), "{error}");
    }
}
