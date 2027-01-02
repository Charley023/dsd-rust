use std::io::{Read, Seek, SeekFrom};

use anyhow::Result;

use crate::reader::read_available;

const ID3_HEADER_LEN: usize = 10;
/// Bound the amount of tag data read, including embedded pictures.
pub(super) const MAX_TAG_BYTES: usize = 8 << 20;

/// What a container says the recording is, as far as this player displays it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TrackTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track: Option<u32>,
    pub album_artist: Option<String>,
    pub composer: Option<String>,
    pub conductor: Option<String>,
    pub orchestra: Option<String>,
    pub soloist: Option<String>,
    pub work: Option<String>,
    pub movement: Option<String>,
    pub movement_number: Option<String>,
    pub disc: Option<String>,
    pub date: Option<String>,
    pub genre: Option<String>,
}

impl TrackTags {
    pub const EMPTY: Self = Self {
        title: None,
        artist: None,
        album: None,
        track: None,
        album_artist: None,
        composer: None,
        conductor: None,
        orchestra: None,
        soloist: None,
        work: None,
        movement: None,
        movement_number: None,
        disc: None,
        date: None,
        genre: None,
    };

    pub(super) fn fill_missing(&mut self, fallback: Self) {
        self.title = self.title.take().or(fallback.title);
        self.artist = self.artist.take().or(fallback.artist);
        self.album = self.album.take().or(fallback.album);
        self.album_artist = self.album_artist.take().or(fallback.album_artist);
        self.composer = self.composer.take().or(fallback.composer);
        self.conductor = self.conductor.take().or(fallback.conductor);
        self.orchestra = self.orchestra.take().or(fallback.orchestra);
        self.soloist = self.soloist.take().or(fallback.soloist);
        self.work = self.work.take().or(fallback.work);
        self.movement = self.movement.take().or(fallback.movement);
        self.movement_number = self.movement_number.take().or(fallback.movement_number);
        self.disc = self.disc.take().or(fallback.disc);
        self.date = self.date.take().or(fallback.date);
        self.genre = self.genre.take().or(fallback.genre);
        self.track = self.track.or(fallback.track);
    }

    pub(super) fn set_named(&mut self, key: &str, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        let key = key.to_ascii_uppercase().replace([' ', '_', '-'], "");
        let field = match key.as_str() {
            "TITLE" => &mut self.title,
            "ARTIST" | "PERFORMER" => &mut self.artist,
            "ALBUM" => &mut self.album,
            "ALBUMARTIST" => &mut self.album_artist,
            "COMPOSER" => &mut self.composer,
            "CONDUCTOR" => &mut self.conductor,
            "ORCHESTRA" | "ENSEMBLE" => &mut self.orchestra,
            "SOLOIST" => &mut self.soloist,
            "WORK" | "WORKTITLE" => &mut self.work,
            "MOVEMENT" | "MOVEMENTNAME" => &mut self.movement,
            "MOVEMENTNUMBER" | "MOVEMENTINDEX" => &mut self.movement_number,
            "DISC" | "DISCNUMBER" => &mut self.disc,
            "DATE" | "YEAR" => &mut self.date,
            "GENRE" => &mut self.genre,
            "TRACKNUMBER" => {
                self.track = value.split('/').next().and_then(|n| n.trim().parse().ok());
                return;
            }
            _ => return,
        };
        *field = Some(value.to_owned());
    }

    /// One line naming the recording, or whichever half of it the file carries.
    pub fn headline(&self) -> Option<String> {
        match (&self.artist, &self.title) {
            (Some(artist), Some(title)) => Some(format!("{artist} — {title}")),
            (None, Some(title)) => Some(title.clone()),
            (Some(artist), None) => Some(artist.clone()),
            (None, None) => None,
        }
    }

    /// A file-pane label: the track number and title, for a pane with no room for more.
    pub fn label(&self) -> Option<String> {
        let title = self.title.as_ref()?;
        match self.track {
            Some(number) => Some(format!("{number:>2}. {title}")),
            None => Some(title.clone()),
        }
    }
}

/// Read the ID3v2 tag at `offset`. A malformed tag is not worth refusing a playable file
/// over, so anything unparseable comes back as no tags rather than an error.
pub fn read_id3v2<R: Read + Seek>(inner: &mut R, offset: u64) -> Result<TrackTags> {
    Ok(read_id3(inner, offset, false)?.0)
}

pub(super) fn read_id3_artwork<R: Read + Seek>(
    inner: &mut R,
    offset: u64,
) -> Result<Option<Vec<u8>>> {
    Ok(read_id3(inner, offset, true)?.1)
}

fn read_id3<R: Read + Seek>(
    inner: &mut R,
    offset: u64,
    artwork: bool,
) -> Result<(TrackTags, Option<Vec<u8>>)> {
    inner.seek(SeekFrom::Start(offset))?;
    let mut header = [0_u8; ID3_HEADER_LEN];
    if read_available(inner, &mut header)? != ID3_HEADER_LEN || &header[0..3] != b"ID3" {
        return Ok((TrackTags::default(), None));
    }
    let declared = syncsafe(&header[6..10]) as usize;
    // Large covers can dominate an external-drive start. Plain v2.3/v2.4
    // frame sizes are directly seekable. Preserve the complete parser for
    // artwork, extended headers, unsynchronisation and older tags.
    if !artwork && declared >= 65536 && matches!(header[3], 3 | 4) && header[5] == 0 {
        return Ok((
            read_text_frames(inner, header[3], declared.min(MAX_TAG_BYTES))?,
            None,
        ));
    }
    let mut body = vec![0_u8; declared.min(MAX_TAG_BYTES)];
    let filled = read_available(inner, &mut body)?;
    body.truncate(filled);
    Ok(parse_id3v2(header[3], header[5], body, artwork))
}

fn read_text_frames<R: Read + Seek>(
    inner: &mut R,
    version: u8,
    mut remaining: usize,
) -> Result<TrackTags> {
    let mut tags = TrackTags::default();
    let mut frame = Vec::new();
    while remaining >= 10 {
        frame.resize(10, 0);
        if read_available(inner, &mut frame)? != 10 || frame[0] == 0 {
            break;
        }
        let size = frame_size(version, &frame[4..8]);
        remaining -= 10;
        if size > remaining {
            break;
        }
        remaining -= size;
        if &frame[..4] == b"APIC" {
            inner.seek(SeekFrom::Current(size as i64))?;
            continue;
        }
        frame.resize(10 + size, 0);
        if read_available(inner, &mut frame[10..])? != size {
            break;
        }
        collect_frames(version, 0, &frame, &mut tags, false);
    }
    Ok(tags)
}

/// Read the artist and title out of a DSDIFF edited-master information chunk.
pub fn parse_diin(body: &[u8], tags: &mut TrackTags) {
    let mut offset = 0;
    while offset + 12 <= body.len() {
        let id = &body[offset..offset + 4];
        let size = u64::from_be_bytes(body[offset + 4..offset + 12].try_into().expect("8 bytes"));
        let start = offset + 12;
        let Some(end) = start
            .checked_add(size as usize)
            .filter(|end| *end <= body.len())
        else {
            return;
        };
        // Both text sub-chunks are a 32-bit count followed by that many characters.
        if size >= 4 {
            let text = ascii_text(&body[start + 4..end]);
            match id {
                b"DIAR" => tags.artist = text,
                b"DITI" => tags.title = text,
                _ => {}
            }
        }
        offset = end + end % 2;
    }
}

fn ascii_text(bytes: &[u8]) -> Option<String> {
    let mut text = String::with_capacity(bytes.len());
    for byte in bytes {
        if *byte == 0 {
            break;
        }
        text.push(char::from(*byte));
    }
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

/// ID3v2.2 uses three-character frame identifiers.
fn field_of(id: &[u8]) -> Option<&'static str> {
    Some(match id {
        b"TIT2" | b"TT2" => "TITLE",
        b"TPE1" | b"TP1" => "ARTIST",
        b"TALB" | b"TAL" => "ALBUM",
        b"TRCK" | b"TRK" => "TRACKNUMBER",
        b"TPE2" | b"TP2" => "ALBUMARTIST",
        b"TCOM" | b"TCM" => "COMPOSER",
        b"TPE3" | b"TP3" => "CONDUCTOR",
        b"TIT1" | b"TT1" | b"GRP1" => "WORK",
        b"MVNM" => "MOVEMENTNAME",
        b"MVIN" => "MOVEMENTNUMBER",
        b"TPOS" | b"TPA" => "DISCNUMBER",
        b"TDRC" | b"TYER" | b"TYE" => "DATE",
        b"TCON" | b"TCO" => "GENRE",
        _ => return None,
    })
}

fn syncsafe(bytes: &[u8]) -> u32 {
    let mut value = 0;
    for byte in bytes {
        value = value << 7 | u32::from(byte & 0x7F);
    }
    value
}

fn parse_id3v2(
    version: u8,
    flags: u8,
    body: Vec<u8>,
    artwork: bool,
) -> (TrackTags, Option<Vec<u8>>) {
    let mut tags = TrackTags::default();
    if !(2..=4).contains(&version) || (version == 2 && flags & 0x40 != 0) {
        return (tags, None);
    }
    // Unsynchronisation hides 0xFF 0x00 pairs in the tag so a decoder never mistakes one for
    // an MPEG frame sync. Undo it before the frame headers are read, or every size is wrong.
    let body = if version == 4 || flags & 0x80 == 0 {
        body
    } else {
        desynchronise(&body)
    };
    let start = if flags & 0x40 == 0 {
        0
    } else {
        extended_header_len(version, &body)
    };
    let Some(frames) = body.get(start..) else {
        return (tags, None);
    };
    let picture = collect_frames(version, flags, frames, &mut tags, artwork);
    (tags, picture)
}

fn desynchronise(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut index = 0;
    while index < body.len() {
        out.push(body[index]);
        if body[index] == 0xFF && body.get(index + 1) == Some(&0) {
            index += 1;
        }
        index += 1;
    }
    out
}

/// 2.3 sizes the extended header without counting its own size field; 2.4 counts it.
fn extended_header_len(version: u8, body: &[u8]) -> usize {
    let Some(size) = body.get(0..4) else {
        return body.len();
    };
    match version {
        4 => syncsafe(size) as usize,
        _ => u32::from_be_bytes(size.try_into().expect("4 bytes")) as usize + 4,
    }
}

fn collect_frames(
    version: u8,
    tag_flags: u8,
    body: &[u8],
    tags: &mut TrackTags,
    artwork: bool,
) -> Option<Vec<u8>> {
    let id_len = if version == 2 { 3 } else { 4 };
    let header_len = if version == 2 { 6 } else { 10 };
    let mut offset = 0;
    let mut picture = None;
    while offset + header_len <= body.len() {
        let id = &body[offset..offset + id_len];
        if id[0] == 0 {
            break;
        }
        let size = frame_size(version, &body[offset + id_len..offset + id_len * 2]);
        let start = offset + header_len;
        let Some(end) = start.checked_add(size).filter(|end| *end <= body.len()) else {
            break;
        };
        offset = end;
        let is_picture = matches!(id, b"APIC" | b"PIC");
        if is_picture && !artwork {
            continue;
        }
        let flags = if version == 2 { 0 } else { body[start - 1] };
        let Some(raw) = frame_body(version, flags, &body[start..end]) else {
            continue;
        };
        let decoded;
        let frame = if version == 4 && (flags & 2 != 0 || tag_flags & 0x80 != 0) {
            decoded = desynchronise(raw);
            decoded.as_slice()
        } else {
            raw
        };
        if is_picture {
            if let Some((kind, bytes)) = id3_picture(version, frame) {
                if kind == 3 {
                    return Some(bytes.to_vec());
                }
                if picture.is_none() && kind != 1 && kind != 2 {
                    picture = Some(bytes.to_vec());
                }
            }
        } else if !artwork {
            if let Some(field) = field_of(id) {
                if let Some(text) = decode_text(frame, field) {
                    tags.set_named(field, &text);
                }
            } else if matches!(id, b"TXXX" | b"TXX")
                && let Some((&encoding, text)) = frame.split_first()
                && let Some((name, value)) = split_encoded(encoding, text)
                && let Some(name) = decode_encoded(encoding, name, "")
                && let Some(value) = decode_encoded(encoding, value, &name)
            {
                tags.set_named(&name, &value);
            }
        }
    }
    picture
}

pub(super) fn split_encoded(encoding: u8, text: &[u8]) -> Option<(&[u8], &[u8])> {
    let width = if matches!(encoding, 1 | 2) { 2 } else { 1 };
    let end = text
        .chunks_exact(width)
        .position(|unit| unit.iter().all(|byte| *byte == 0))?
        * width;
    Some((&text[..end], &text[end + width..]))
}

pub(super) fn id3_picture(version: u8, frame: &[u8]) -> Option<(u8, &[u8])> {
    let (&encoding, rest) = frame.split_first()?;
    let (mime, rest) = if version == 2 {
        rest.split_at_checked(3)?
    } else {
        split_encoded(0, rest)?
    };
    if mime == b"-->" {
        return None;
    }
    let (&kind, description) = rest.split_first()?;
    let (_, bytes) = split_encoded(encoding, description)?;
    (!bytes.is_empty()).then_some((kind, bytes))
}

pub(super) fn frame_size(version: u8, bytes: &[u8]) -> usize {
    match version {
        2 => usize::from(bytes[0]) << 16 | usize::from(bytes[1]) << 8 | usize::from(bytes[2]),
        3 => u32::from_be_bytes(bytes.try_into().expect("4 bytes")) as usize,
        _ => syncsafe(bytes) as usize,
    }
}

/// 2.4 lets a frame be compressed, encrypted, or prefixed with its decoded length. The first
/// two are not worth carrying a decompressor for; the third is four bytes to step over.
fn frame_body(version: u8, flags: u8, body: &[u8]) -> Option<&[u8]> {
    match version {
        3 if flags & 0xC0 != 0 => None,
        3 => body.get(usize::from(flags & 0x20 != 0)..),
        4 if flags & 0x0C != 0 => None,
        4 => body.get((usize::from(flags & 0x40 != 0) + 4 * usize::from(flags & 1 != 0))..),
        _ => Some(body),
    }
}

fn decode_text(frame: &[u8], field: &str) -> Option<String> {
    let (&encoding, bytes) = frame.split_first()?;
    decode_encoded(encoding, bytes, field)
}

fn decode_encoded(encoding: u8, bytes: &[u8], field: &str) -> Option<String> {
    let text = match encoding {
        0 => bytes.iter().map(|byte| char::from(*byte)).collect(),
        1 => utf16_with_bom(bytes),
        2 => utf16(bytes, u16::from_be_bytes),
        3 => String::from_utf8_lossy(bytes).into_owned(),
        _ => return None,
    };
    if matches!(
        field
            .to_ascii_uppercase()
            .replace([' ', '_', '-'], "")
            .as_str(),
        "ARTIST" | "PERFORMER" | "ALBUMARTIST"
    ) && text.contains('\0')
    {
        let display = text
            .split('\0')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" • ");
        return (!display.is_empty()).then_some(display);
    }
    // 2.4 separates multiple values with nulls, and 2.3 pads the end with one.
    let value = text.split('\0').find(|part| !part.trim().is_empty())?;
    Some(value.trim().to_owned())
}

fn utf16_with_bom(bytes: &[u8]) -> String {
    match bytes.get(0..2) {
        Some([0xFF, 0xFE]) => utf16(&bytes[2..], u16::from_le_bytes),
        Some([0xFE, 0xFF]) => utf16(&bytes[2..], u16::from_be_bytes),
        _ => utf16(bytes, u16::from_le_bytes),
    }
}

fn utf16(bytes: &[u8], order: fn([u8; 2]) -> u16) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        units.push(order([pair[0], pair[1]]));
    }
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use crate::reader::tags::{TrackTags, parse_diin, read_id3v2};

    /// Build an ID3v2.3 frame holding ISO-8859-1 text.
    fn frame(id: &[u8; 4], text: &str) -> Vec<u8> {
        let mut body = vec![0_u8];
        body.extend_from_slice(text.as_bytes());
        let mut out = Vec::new();
        out.extend_from_slice(id);
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&body);
        out
    }

    fn tag(version: u8, flags: u8, frames: Vec<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"ID3");
        out.extend_from_slice(&[version, 0, flags]);
        let size = frames.len() as u32;
        for shift in [21, 14, 7, 0] {
            out.push(((size >> shift) & 0x7F) as u8);
        }
        out.extend_from_slice(&frames);
        out
    }

    fn read(bytes: Vec<u8>) -> TrackTags {
        read_id3v2(&mut Cursor::new(bytes), 0).expect("reads")
    }

    #[test]
    fn large_artwork_is_skipped_during_text_reads_in_both_id3_versions() {
        use std::io::{Read, Seek, SeekFrom};
        struct Measured(Cursor<Vec<u8>>, usize);
        impl Read for Measured {
            fn read(&mut self, data: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.read(data)?;
                self.1 += n;
                Ok(n)
            }
        }
        impl Seek for Measured {
            fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
                self.0.seek(pos)
            }
        }
        for version in [3, 4] {
            let mut cover = frame(
                b"APIC",
                &format!("image/png\0\x03\0{}", "z".repeat(1 << 20)),
            );
            if version == 4 {
                let n = cover.len() - 10;
                for (i, shift) in [21, 14, 7, 0].into_iter().enumerate() {
                    cover[4 + i] = ((n >> shift) & 127) as u8;
                }
            }
            let mut frames = frame(b"TPE1", "Artist");
            frames.extend(cover);
            frames.extend(frame(b"TIT2", "After the cover"));
            let mut reader = Measured(Cursor::new(tag(version, 0, frames)), 0);
            let tags = read_id3v2(&mut reader, 0).unwrap();
            assert_eq!(tags.artist.as_deref(), Some("Artist"));
            assert_eq!(tags.title.as_deref(), Some("After the cover"));
            assert!(reader.1 < 100);
            assert_eq!(
                super::read_id3_artwork(&mut reader, 0)
                    .unwrap()
                    .unwrap()
                    .len(),
                1 << 20
            );
        }
    }

    #[test]
    fn classical_id3_fields_and_front_cover_are_read_independently() {
        let mut frames = frame(b"TCOM", "J. S. Bach");
        frames.extend(frame(b"GRP1", "Partita No. 2"));
        frames.extend(frame(b"MVIN", "5/5"));
        frames.extend(frame(b"TXXX", "ORCHESTRA\0Chamber Ensemble"));
        frames.extend(frame(b"TPOS", "2/3"));
        frames.extend(frame(b"APIC", "image/png\0\x04\0back"));
        frames.extend(frame(b"APIC", "image/png\0\x03\0front"));
        let contents = tag(3, 0, frames);
        let tags = read(contents.clone());
        assert_eq!(tags.composer.as_deref(), Some("J. S. Bach"));
        assert_eq!(tags.work.as_deref(), Some("Partita No. 2"));
        assert_eq!(tags.movement_number.as_deref(), Some("5/5"));
        assert_eq!(tags.orchestra.as_deref(), Some("Chamber Ensemble"));
        assert_eq!(tags.disc.as_deref(), Some("2/3"));
        assert_eq!(
            super::read_id3_artwork(&mut Cursor::new(contents), 0)
                .unwrap()
                .as_deref(),
            Some(b"front".as_slice())
        );
    }

    #[test]
    fn text_frames_become_the_four_fields_shown() {
        let mut frames = frame(b"TIT2", "Blue in Green");
        frames.extend(frame(b"TPE1", "Miles Davis"));
        frames.extend(frame(b"TALB", "Kind of Blue"));
        frames.extend(frame(b"TRCK", "3/5"));

        let tags = read(tag(3, 0, frames));

        assert_eq!(tags.title.as_deref(), Some("Blue in Green"));
        assert_eq!(tags.artist.as_deref(), Some("Miles Davis"));
        assert_eq!(tags.album.as_deref(), Some("Kind of Blue"));
        assert_eq!(tags.track, Some(3));
        assert_eq!(
            tags.headline().as_deref(),
            Some("Miles Davis — Blue in Green")
        );
        assert_eq!(tags.label().as_deref(), Some(" 3. Blue in Green"));
    }

    #[test]
    fn a_file_with_no_tag_reads_as_no_tags() {
        let tags = read(b"not a tag at all".to_vec());

        assert_eq!(tags, TrackTags::default());
        assert_eq!(tags.headline(), None);
    }

    #[test]
    fn utf16_text_with_a_byte_order_mark_is_decoded() {
        let mut body = vec![1_u8, 0xFF, 0xFE];
        for unit in "Água".encode_utf16() {
            body.extend_from_slice(&unit.to_le_bytes());
        }
        let mut frames = Vec::new();
        frames.extend_from_slice(b"TIT2");
        frames.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(&body);

        let tags = read(tag(3, 0, frames));

        assert_eq!(tags.title.as_deref(), Some("Água"));
    }

    #[test]
    fn utf8_text_is_decoded_and_trailing_nulls_are_dropped() {
        let mut frames = Vec::new();
        let body = b"\x03Kind of Blue\0";
        frames.extend_from_slice(b"TALB");
        frames.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(body);

        let tags = read(tag(4, 0, frames));

        assert_eq!(tags.album.as_deref(), Some("Kind of Blue"));
    }

    #[test]
    fn a_version_2_2_tag_uses_its_three_character_frame_ids() {
        let mut frames = Vec::new();
        let body = b"\x00So What";
        frames.extend_from_slice(b"TT2");
        frames.extend_from_slice(&[0, 0, body.len() as u8]);
        frames.extend_from_slice(body);

        let tags = read(tag(2, 0, frames));

        assert_eq!(tags.title.as_deref(), Some("So What"));
    }

    #[test]
    fn an_unsynchronised_tag_is_restored_before_the_frames_are_read() {
        let mut frames = Vec::new();
        frames.extend_from_slice(b"TIT2");
        frames.extend_from_slice(&2_u32.to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        // A 0xFF byte of text, escaped the way an unsynchronised tag stores it.
        frames.extend_from_slice(&[0x00, 0xFF, 0x00]);

        let tags = read(tag(3, 0x80, frames));

        assert_eq!(tags.title.as_deref(), Some("\u{FF}"));
    }

    #[test]
    fn padding_after_the_last_frame_ends_the_walk() {
        let mut frames = frame(b"TIT2", "Flamenco Sketches");
        frames.extend_from_slice(&[0; 64]);

        let tags = read(tag(3, 0, frames));

        assert_eq!(tags.title.as_deref(), Some("Flamenco Sketches"));
        assert_eq!(tags.artist, None);
    }

    #[test]
    fn a_frame_running_past_the_tag_is_ignored_rather_than_panicking() {
        let mut frames = Vec::new();
        frames.extend_from_slice(b"TIT2");
        frames.extend_from_slice(&9_999_u32.to_be_bytes());
        frames.extend_from_slice(&[0, 0, 0]);

        let tags = read(tag(3, 0, frames));

        assert_eq!(tags, TrackTags::default());
    }

    #[test]
    fn diin_sub_chunks_give_the_artist_and_title() {
        let mut body = Vec::new();
        for (id, text) in [(b"DIAR", "Bill Evans"), (b"DITI", "Peace Piece")] {
            body.extend_from_slice(id);
            body.extend_from_slice(&((text.len() + 4) as u64).to_be_bytes());
            body.extend_from_slice(&(text.len() as u32).to_be_bytes());
            body.extend_from_slice(text.as_bytes());
        }
        let mut tags = TrackTags::default();

        parse_diin(&body, &mut tags);

        assert_eq!(tags.artist.as_deref(), Some("Bill Evans"));
        assert_eq!(tags.title.as_deref(), Some("Peace Piece"));
    }
}
