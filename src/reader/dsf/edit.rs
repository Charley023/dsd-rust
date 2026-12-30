//! A writer must account for every byte. Never rebuild a tag from the
//! playback reader's deliberately incomplete, best-effort TrackTags.
use super::{DsfReader, u64_at};
use crate::reader::tags::{MAX_TAG_BYTES, frame_size, id3_picture, split_encoded};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const TEXT: &[(&str, &str)] = &[
    ("TIT2", "Title"),
    ("TPE1", "Artist"),
    ("TALB", "Album"),
    ("TPE2", "Album artist"),
    ("TCOM", "Composer"),
    ("TPE3", "Conductor"),
    ("TIT1", "Work"),
    ("MVNM", "Movement"),
    ("MVIN", "Movement number"),
    ("TPOS", "Disc"),
    ("TRCK", "Track"),
    ("TCON", "Genre"),
    ("TPUB", "Label"),
    ("TCOP", "Copyright"),
    ("TSRC", "ISRC"),
];
const CUSTOM: &[(&str, &str)] = &[
    ("ORCHESTRA", "Orchestra"),
    ("SOLOIST", "Soloist"),
    ("ARRANGER", "Arranger"),
    ("CATALOGNUMBER", "Catalogue number"),
    ("RECORDINGDATE", "Recording date"),
    ("RELEASEDATE", "Release date"),
];

fn named(name: &str) -> String {
    let normalized = name.to_ascii_uppercase().replace([' ', '_', '-'], "");
    match normalized.as_str() {
        "PERFORMER" => "Artist",
        "ENSEMBLE" => "Orchestra",
        "WORKTITLE" => "Work",
        "MOVEMENTNAME" => "Movement",
        "MOVEMENTINDEX" => "Movement number",
        "DISCNUMBER" => "Disc",
        "TRACKNUMBER" => "Track",
        "YEAR" | "DATE" => "Date",
        "CATALOGNUMBER" | "CATALOGUENUMBER" => "Catalogue number",
        _ => {
            return TEXT
                .iter()
                .chain(CUSTOM)
                .find(|(_, key)| key.to_ascii_uppercase().replace(' ', "") == normalized)
                .map_or_else(|| format!("Custom · {name}"), |(_, key)| key.to_string());
        }
    }
    .to_string()
}

fn encoded_size(n: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| ((n >> shift) & 127) as u8)
}

// Reject lossy conversions and editing just the first of several values.
fn decode(enc: u8, bytes: &[u8]) -> Result<String> {
    let value: String = match enc {
        0 => bytes.iter().map(|b| char::from(*b)).collect(),
        3 => std::str::from_utf8(bytes)?.into(),
        1 | 2 => {
            ensure!(bytes.len() % 2 == 0, "Incomplete UTF-16 text");
            let (little, data) = match (enc, bytes) {
                (1, [255, 254, tail @ ..]) => (true, tail),
                (1, [254, 255, tail @ ..]) => (false, tail),
                (2, data) => (false, data),
                (1, []) => return Ok(String::new()),
                _ => bail!("Missing UTF-16 byte order mark"),
            };
            let units = data
                .chunks_exact(2)
                .map(|b| {
                    if little {
                        u16::from_le_bytes([b[0], b[1]])
                    } else {
                        u16::from_be_bytes([b[0], b[1]])
                    }
                })
                .collect::<Vec<_>>();
            String::from_utf16(&units)?
        }
        _ => bail!("Unknown text encoding"),
    };
    Ok(value.trim_end_matches('\0').to_owned())
}

fn artist_field(key: &str) -> bool {
    matches!(key, "Artist" | "Album artist")
}

struct Frame<'a> {
    raw: &'a [u8],
    id: &'a str,
    name: Option<String>,
    key: String,
    value: String,
}

impl<'a> Frame<'a> {
    fn parse(version: u8, raw: &'a [u8]) -> Result<Self> {
        let id = std::str::from_utf8(&raw[..4])?;
        ensure!(
            id.bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()),
            "Invalid frame identifier"
        );
        ensure!(
            raw[8..10] == [0, 0],
            "Protected or flagged {id} frame. Editing disabled."
        );
        let payload = &raw[10..];
        let mut frame = Self {
            raw,
            id,
            name: None,
            key: format!("Other · {id}"),
            value: format!("{} bytes", payload.len()),
        };
        if id == "APIC" {
            let (kind, image) =
                id3_picture(version, payload).context("Unrecognized embedded picture")?;
            if kind == 3 {
                frame.key = "Front cover".into();
            }
            frame.value = format!("{} bytes", image.len());
        } else if id.starts_with('T') || matches!(id, "MVNM" | "MVIN" | "GRP1" | "COMM") {
            let (&enc, text) = payload.split_first().context("Missing text encoding")?;
            if matches!(id, "TXXX" | "COMM") {
                let text = if id == "COMM" {
                    text.get(3..).context("Invalid comment")?
                } else {
                    text
                };
                let (description, value) =
                    split_encoded(enc, text).context("Incomplete tag description")?;
                let name = decode(enc, description)?;
                frame.key = if id == "COMM" {
                    if name.is_empty() {
                        "Comments".into()
                    } else {
                        format!("Other · Comment · {name}")
                    }
                } else {
                    named(&name)
                };
                frame.name = Some(name);
                frame.value = decode(enc, value)?;
            } else {
                frame.key = match id {
                    "TYER" | "TDRC" => "Date".into(),
                    "TDRL" => "Release date".into(),
                    "GRP1" => "Work".into(),
                    _ => TEXT
                        .iter()
                        .find(|(code, _)| id == *code)
                        .map_or_else(|| format!("Other · {id}"), |(_, key)| key.to_string()),
                };
                frame.value = decode(enc, text)?;
            }
        }
        Ok(frame)
    }
}

struct Tag<'a> {
    version: u8,
    frames: Vec<Frame<'a>>,
}
impl<'a> Tag<'a> {
    fn parse(tag: &'a [u8]) -> Result<Self> {
        if tag.is_empty() {
            return Ok(Self {
                version: 4,
                frames: Vec::new(),
            });
        }
        ensure!(
            tag.len() >= 10
                && tag.starts_with(b"ID3")
                && matches!(tag[3], 3 | 4)
                && tag[4..6] == [0, 0],
            "Only plain ID3v2.3 and v2.4 tags can be edited."
        );
        ensure!(
            tag[6..10] == encoded_size(tag.len() - 10),
            "Unexpected data after the tag or invalid ID3 size"
        );
        let mut body = &tag[10..];
        let mut frames = Vec::new();
        while !body.is_empty() && body[0] != 0 {
            ensure!(
                body.len() >= 10 && frames.len() < 4096,
                "Invalid or excessive ID3 frames"
            );
            let n = frame_size(tag[3], &body[4..8]);
            ensure!(
                n > 0 && n <= body.len() - 10 && (tag[3] != 4 || body[4..8] == encoded_size(n)),
                "Invalid ID3 frame length"
            );
            frames.push(Frame::parse(tag[3], &body[..10 + n])?);
            body = &body[10 + n..];
        }
        ensure!(body.iter().all(|b| *b == 0), "Unexpected ID3 padding");
        Ok(Self {
            version: tag[3],
            frames,
        })
    }

    fn changed(&self, edits: &[&str]) -> Result<Vec<u8>> {
        ensure!(
            !edits.is_empty() && edits.len() % 2 == 0,
            "Expected tag changes"
        );
        let mut changes = BTreeMap::new();
        for pair in edits.chunks_exact(2) {
            let key = pair[0];
            ensure!(
                changes.insert(key, pair[1]).is_none()
                    && (artist_field(key) || !pair[1].contains('\0')),
                "Invalid or duplicate field"
            );
            if artist_field(key) && !pair[1].is_empty() {
                ensure!(
                    pair[1].split('\0').all(|s| !s.trim().is_empty()),
                    "Empty entry in {key}"
                );
            }
            ensure!(
                artist_field(key) || self.frames.iter().filter(|f| f.key == key).count() <= 1,
                "Multiple {key} frames. Cannot choose one safely."
            );
        }
        let mut out = vec![b'I', b'D', b'3', self.version, 0, 0, 0, 0, 0, 0];
        for frame in &self.frames {
            if let Some(value) = changes.get(frame.key.as_str()) {
                ensure!(
                    artist_field(&frame.key) || !frame.value.contains('\0'),
                    "Multiple values in {}. Editing this field is disabled.",
                    frame.key
                );
                self.append(&mut out, &frame.key, value, Some(frame))?;
            } else {
                out.extend_from_slice(frame.raw);
            }
        }
        for (key, value) in changes {
            if !self.frames.iter().any(|f| f.key == key) {
                self.append(&mut out, key, value, None)?;
            }
        }
        let len = out.len() - 10;
        ensure!(
            len <= MAX_TAG_BYTES,
            "Edited tag exceeds 8 MiB. Choose a smaller image."
        );
        if len == 0 {
            out.clear();
        } else {
            out[6..10].copy_from_slice(&encoded_size(len));
        }
        let verified = Tag::parse(&out)?;
        for pair in edits.chunks_exact(2) {
            // A single logical credit may also be mirrored in a custom frame.
            // Check every physical copy, including its original descriptor.
            let before = self.frames.iter().filter(|f| f.key == pair[0]);
            let mut after = verified.frames.iter().filter(|f| f.key == pair[0]);
            let matches = if pair[1].is_empty() {
                after.count() == 0
            } else {
                let shape = |f: &Frame<'_>| (f.id.to_string(), f.name.clone());
                let layout_ok = if before.clone().next().is_some() {
                    before.map(shape).eq(after.clone().map(shape))
                } else {
                    after.clone().count() == 1
                };
                layout_ok && after.all(|f| pair[0] == "Front cover" || f.value == pair[1])
            };
            ensure!(matches, "Could not verify the edited {} tag", pair[0]);
        }
        Ok(out)
    }

    fn append(
        &self,
        out: &mut Vec<u8>,
        key: &str,
        value: &str,
        old: Option<&Frame<'_>>,
    ) -> Result<()> {
        ensure!(!key.starts_with("Other · "), "Read-only ID3 field");
        let (id, name) = if let Some(f) = old {
            (f.id, f.name.as_deref())
        } else if let Some((id, _)) = TEXT.iter().find(|(_, k)| *k == key) {
            (*id, None)
        } else if let Some((name, _)) = CUSTOM.iter().find(|(_, k)| *k == key) {
            ("TXXX", Some(*name))
        } else {
            match key {
                "Date" => (if self.version == 3 { "TYER" } else { "TDRC" }, None),
                "Front cover" => ("APIC", None),
                "Comments" => ("COMM", Some("")),
                _ => bail!("Unknown field {key}"),
            }
        };
        if value.is_empty() {
            return Ok(());
        }
        if id == "TYER" {
            ensure!(
                value.len() == 4 && value.bytes().all(|b| b.is_ascii_digit()),
                "ID3v2.3 Date requires a four-digit year. Use Recording date or Release date for full dates."
            );
        }
        if matches!(key, "Track" | "Disc") {
            ensure!(
                value.split('/').count() <= 2
                    && value
                        .split('/')
                        .all(|n| n.trim().parse::<u32>().is_ok_and(|v| v > 0)),
                "Enter a positive number or number/total for {key}"
            );
        }
        let mut body = Vec::new();
        if id == "APIC" {
            let mut image = Vec::new();
            let file = File::open(value)?;
            ensure!(file.metadata()?.is_file(), "Select a JPEG or PNG file");
            file.take(MAX_TAG_BYTES as u64 + 1)
                .read_to_end(&mut image)?;
            ensure!(image.len() <= MAX_TAG_BYTES, "Cover exceeds 8 MiB");
            body.push(0);
            if image.starts_with(b"\xff\xd8\xff") {
                body.extend(b"image/jpeg");
            } else if image.starts_with(b"\x89PNG\r\n\x1a\n") {
                body.extend(b"image/png");
            } else {
                bail!("Choose a JPEG or PNG front cover");
            }
            body.extend([0, 3, 0]);
            body.extend(image);
        } else {
            ensure!(value.len() <= 65536, "Text exceeds 64 KiB");
            let encode = |s: &str| -> Vec<u8> {
                if self.version == 4 {
                    return s.as_bytes().to_vec();
                }
                std::iter::once(0xfeff)
                    .chain(s.encode_utf16())
                    .flat_map(u16::to_le_bytes)
                    .collect()
            };
            body.push(if self.version == 4 { 3 } else { 1 });
            if id == "COMM" {
                body.extend(old.map_or(b"eng".as_slice(), |f| &f.raw[11..14]));
            }
            if let Some(name) = name {
                body.extend(encode(name));
                body.push(0);
                if self.version == 3 {
                    body.push(0);
                }
            }
            body.extend(encode(value));
        }
        out.extend(id.as_bytes());
        out.extend(if self.version == 3 {
            (body.len() as u32).to_be_bytes()
        } else {
            encoded_size(body.len())
        });
        out.extend([0, 0]);
        out.extend(body);
        ensure!(out.len() <= MAX_TAG_BYTES + 10, "Edited tag exceeds 8 MiB");
        Ok(())
    }
}

fn stamp(m: &Metadata) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    )
}

struct Source {
    file: File,
    header: [u8; 28],
    end: u64,
    tag: Vec<u8>,
    stamp: String,
}

impl Source {
    fn open(path: &Path) -> Result<Self> {
        ensure!(
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dsf")),
            "Only DSF files can be changed"
        );
        let info = path.symlink_metadata()?;
        ensure!(
            info.is_file() && info.nlink() == 1,
            "Cannot replace linked files"
        );
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        ensure!(
            stamp(&file.metadata()?) == stamp(&info),
            "Recording changed. Reopen the editor."
        );
        let reader = DsfReader::new(file.try_clone()?)?;
        file.rewind()?;
        let mut header = [0; 28];
        file.read_exact(&mut header)?;
        let size = u64_at(&header, 12);
        let pointer = u64_at(&header, 20);
        let end = reader.data_end;
        file.seek(SeekFrom::Start(reader.data_start - 8))?;
        let mut length = [0; 8];
        file.read_exact(&mut length)?;
        ensure!(
            (size == 0 || size == info.len())
                && u64::from_le_bytes(length) == end - reader.data_start + 12
                && ((pointer == 0 && end == info.len()) || (pointer == end && end < info.len())),
            "Ambiguous DSF audio or metadata boundaries. Editing disabled."
        );
        ensure!(
            info.len() - end <= MAX_TAG_BYTES as u64 + 10,
            "Tag exceeds the 8 MiB editing limit"
        );
        file.seek(SeekFrom::Start(end))?;
        let mut tag = vec![0; (info.len() - end) as usize];
        file.read_exact(&mut tag)?;
        Ok(Self {
            file,
            header,
            end,
            tag,
            stamp: stamp(&info),
        })
    }
}

pub(crate) fn inspect(path: &Path) -> Result<Vec<String>> {
    let src = Source::open(path)?;
    let tag = Tag::parse(&src.tag)?;
    let mut reply = vec!["DSF_TAGS".into(), src.stamp];
    let mut grouped = BTreeMap::<String, Vec<String>>::new();
    for frame in tag.frames {
        if artist_field(&frame.key) {
            let label = match frame.name {
                Some(name) => format!("{} · {name}", frame.id),
                None => frame.id.to_owned(),
            };
            // Keep frame boundaries distinct from the NUL-separated artist list.
            reply.extend([frame.key, frame.value, format!("credit:{label}")]);
            continue;
        }
        grouped.entry(frame.key).or_default().push(frame.value);
    }
    for (key, values) in grouped {
        let multiple = values.len() > 1 || values[0].contains('\0');
        reply.extend([
            key,
            values.join(" • ").replace('\0', " • "),
            if multiple { "locked" } else { "" }.into(),
        ]);
    }
    Ok(reply)
}

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn transfer(
    source: &mut File,
    dest: &mut File,
    len: u64,
    verify: bool,
    interrupt: &AtomicBool,
) -> Result<()> {
    let mut buf = vec![0; 1024 * 1024];
    let mut check = vec![0; buf.len()];
    source.seek(SeekFrom::Start(28))?;
    dest.seek(SeekFrom::Start(28))?;
    let mut left = len - 28;
    while left > 0 {
        crate::player::check_cancelled(interrupt)?;
        let n = left.min(buf.len() as u64) as usize;
        source.read_exact(&mut buf[..n])?;
        if verify {
            dest.read_exact(&mut check[..n])?;
            ensure!(check[..n] == buf[..n], "DSF audio verification failed");
        } else {
            dest.write_all(&buf[..n])?;
        }
        left -= n as u64;
    }
    Ok(())
}

pub(crate) fn save(
    path: &Path,
    expected: &str,
    edits: &[&str],
    interrupt: &AtomicBool,
) -> Result<Vec<String>> {
    let mut src = Source::open(path)?;
    ensure!(
        src.stamp == expected,
        "Recording changed. Reopen the editor."
    );
    ensure!(
        !src.file.metadata()?.permissions().readonly(),
        "Recording is read-only"
    );
    let access = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        stamp(&access.metadata()?) == expected,
        "Recording changed. Reopen the editor."
    );
    let tag = Tag::parse(&src.tag)?.changed(edits)?;
    let mut header = src.header;
    header[12..20].copy_from_slice(&(src.end + tag.len() as u64).to_le_bytes());
    header[20..28].copy_from_slice(&if tag.is_empty() { 0 } else { src.end }.to_le_bytes());
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let temp = path.with_file_name(format!(
        ".rip-{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut dest = OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .read(true)
        .write(true)
        .open(&temp)?;
    let tmp = Temporary(temp);
    dest.write_all(&header)?;
    transfer(&mut src.file, &mut dest, src.end, false, interrupt)?;
    dest.write_all(&tag)?;
    // SAFETY: both descriptors are live. Copy permissions, ACLs and extended
    // attributes only. The audio and replacement tag are already in place.
    let result = unsafe {
        libc::fcopyfile(
            src.file.as_raw_fd(),
            dest.as_raw_fd(),
            std::ptr::null_mut(),
            libc::COPYFILE_METADATA,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    dest.sync_all()?;
    dest.rewind()?;
    DsfReader::new(dest.try_clone()?)?;
    dest.rewind()?;
    let mut actual = [0; 28];
    dest.read_exact(&mut actual)?;
    ensure!(
        actual == header && dest.metadata()?.len() == src.end + tag.len() as u64,
        "DSF header verification failed"
    );
    transfer(&mut src.file, &mut dest, src.end, true, interrupt)?;
    let mut verify = vec![0; tag.len()];
    dest.read_exact(&mut verify)?;
    ensure!(tag == verify, "Tag verification failed");
    let original = Source::open(path)?;
    ensure!(
        original.stamp == expected && original.tag == src.tag && original.header == src.header,
        "Recording changed during save. Reopen the editor."
    );
    ensure!(
        stamp(&tmp.0.symlink_metadata()?) == stamp(&dest.metadata()?),
        "Temporary file changed"
    );
    crate::player::check_cancelled(interrupt)?;
    fs::rename(&tmp.0, path)?;
    Ok(vec!["DSF_SAVED".into()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::DsdSource;
    use crate::reader::dsf::tests::{dsf_file, dsf_file_with_tag};

    fn change(path: &Path, edits: &[&str]) -> Result<()> {
        save(path, &inspect(path)?[1], edits, &AtomicBool::new(false)).map(drop)
    }

    #[test]
    fn tagless_multi_buffer_audio_survives_add_and_remove() -> Result<()> {
        let dir = crate::test_dir::tempdir()?;
        let path = dir.path().join("song.dsf");
        let original = dsf_file(1, 64 * 71000, 71000);
        fs::write(&path, &original)?;
        change(
            &path,
            &["Title", "楽章 • 100%", "Track", "3/12", "Arranger", "Mertz"],
        )?;
        let updated = fs::read(&path)?;
        assert_eq!(u64_at(&updated, 12), updated.len() as u64);
        assert_eq!(u64_at(&updated, 20), original.len() as u64);
        assert_eq!(&updated[28..original.len()], &original[28..]);
        let reader = DsfReader::new(File::open(&path)?)?;
        assert_eq!(reader.tags().title.as_deref(), Some("楽章 • 100%"));
        assert_eq!(reader.tags().track, Some(3));
        assert!(inspect(&path)?.contains(&"3/12".to_string()));
        change(&path, &["Title", "", "Track", "", "Arranger", ""])?;
        let cleared = fs::read(&path)?;
        assert_eq!(&cleared[20..], &original[20..]);
        Ok(())
    }

    #[test]
    fn v23_preserves_unknown_and_artwork_bytes() -> Result<()> {
        let dir = crate::test_dir::tempdir()?;
        let path = dir.path().join("song.dsf");
        let mut data = dsf_file_with_tag("Old");
        let offset = u64_at(&data, 20) as usize;
        let extra = b"PRIV\0\0\0\x05\0\0id\0\xff\x01APIC\0\0\0\x11\0\0\0image/jpeg\0\x03\0abc";
        data.extend(extra);
        let size = encoded_size(data.len() - offset - 10);
        data[offset + 6..offset + 10].copy_from_slice(&size);
        fs::write(&path, &data)?;
        change(
            &path,
            &[
                "Title",
                "組曲",
                "Comments",
                "Schön",
                "Work",
                "幻想曲",
                "Soloist",
                "Čeku",
            ],
        )?;
        let updated = fs::read(&path)?;
        assert!(updated.windows(extra.len()).any(|w| w == extra));
        assert_eq!(updated[offset + 3], 3);
        let tags = inspect(&path)?;
        for v in ["組曲", "Schön", "幻想曲", "Čeku"] {
            assert!(tags.contains(&v.into()));
        }
        let reader = DsfReader::new(File::open(&path)?)?;
        assert_eq!(reader.tags().soloist.as_deref(), Some("Čeku"));
        change(&path, &["Front cover", ""])?;
        assert!(!inspect(&path)?.contains(&"Front cover".into()));
        Ok(())
    }

    #[test]
    fn cancelled_stale_linked_or_broken_saves_leave_original_intact() -> Result<()> {
        let dir = crate::test_dir::tempdir()?;
        let path = dir.path().join("song.dsf");
        let original = dsf_file_with_tag("Music");
        fs::write(&path, &original)?;
        let edits = ["Title", "new"];
        let stamp = inspect(&path)?[1].clone();
        assert!(save(&path, &stamp, &edits, &AtomicBool::new(true)).is_err());
        assert_eq!(fs::read(&path)?, original);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        let second = dsf_file_with_tag("Different");
        fs::write(&path, &second)?;
        assert!(save(&path, &stamp, &edits, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&path)?, second);
        let link = dir.path().join("link.dsf");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(change(&link, &edits).is_err());
        let mut bad = original.clone();
        bad[20..28].copy_from_slice(&94u64.to_le_bytes());
        let mut corrupt = second.clone();
        corrupt.pop();
        for bytes in [bad, corrupt] {
            fs::write(&path, &bytes)?;
            assert!(change(&path, &edits).is_err());
            assert_eq!(fs::read(&path)?, bytes);
        }
        Ok(())
    }

    #[test]
    fn custom_and_multivalue_frames_survive_unrelated_edits() -> Result<()> {
        let mut bytes = b"ID3\x04\0\0\0\0\0\0".to_vec();
        let artist = b"TPE1\0\0\0\x04\0\0\x03a\0b";
        bytes.extend(artist);
        bytes.extend(b"TXXX\0\0\0\x09\0\0\x03Venue\0NY");
        let size = encoded_size(bytes.len() - 10);
        bytes[6..10].copy_from_slice(&size);
        let tag = Tag::parse(&bytes)?;
        let solo = tag.changed(&["Artist", "solo"])?;
        assert_eq!(Tag::parse(&solo)?.frames[0].value, "solo");
        let changed = tag.changed(&[
            "Custom · Venue",
            "東京",
            "Catalogue number",
            "ABC-123",
            "Comments",
            "新しい",
        ])?;
        assert!(changed.windows(artist.len()).any(|w| w == artist));
        let parsed = Tag::parse(&changed)?;
        assert_eq!(parsed.frames[1].value, "東京");
        assert!(parsed.changed(&["Disc", "2/0"]).is_err());
        assert!(parsed.changed(&["Track", "wrong"]).is_err());
        Ok(())
    }

    #[test]
    fn rejects_unsupported_frames_truncated_tags_and_extra_data() {
        for raw in [
            b"ID3\x02\0\0\0\0\0\0".as_slice(),
            b"ID3\x04\0\x10\0\0\0\0",
            b"ID3\x04\0\0\0\0\0\0extra",
            b"ID3\x03\0\0\0\0\0\x0bTIT2\0\0\0\x01\x20\0\0",
            b"ID3\x04\0\0\0\0\0\x0bTIT2\0\0\0\x03\0\0\x03",
        ] {
            assert!(Tag::parse(raw).is_err());
        }
    }

    #[test]
    fn artist_lists_and_mirrored_credits_round_trip() -> Result<()> {
        for version in [3, 4] {
            let empty = Tag {
                version,
                frames: vec![],
            };
            let mut bytes = empty.changed(&[
                "Artist",
                "Marco Ferraguto\0Salvatore Fortunato",
                "Album artist",
                "M. Ferraguto S. Fortunato",
            ])?;
            let old = Frame {
                raw: &[],
                id: "TXXX",
                name: Some("Album Artist".into()),
                key: "Album artist".into(),
                value: String::new(),
            };
            empty.append(&mut bytes, "Album artist", "Conflicting name", Some(&old))?;
            let size = encoded_size(bytes.len() - 10);
            bytes[6..10].copy_from_slice(&size);
            let tag = Tag::parse(&bytes)?;
            let untouched = tag.changed(&["Title", "New"])?;
            assert_eq!(&untouched[10..bytes.len()], &bytes[10..]);
            let artists = "M. Ferraguto\0Salvatore Fortunato\0東京 • Guest";
            let changed = tag.changed(&["Artist", artists, "Album artist", artists])?;
            let after = Tag::parse(&changed)?;
            assert_eq!(after.frames.len(), 3);
            assert!(after.frames.iter().all(|f| f.value == artists));
            assert_eq!(after.frames[2].name.as_deref(), Some("Album Artist"));
            let mut dsf = dsf_file(1, 96, 2);
            let start = dsf.len() as u64;
            dsf[20..28].copy_from_slice(&start.to_le_bytes());
            dsf.extend(&changed);
            let reader = DsfReader::new(std::io::Cursor::new(dsf))?;
            let label = "M. Ferraguto • Salvatore Fortunato • 東京 • Guest";
            assert_eq!(reader.tags().artist.as_deref(), Some(label));
            assert_eq!(reader.tags().album_artist.as_deref(), Some(label));
            assert!(after.changed(&["Artist", "a\0\0b"]).is_err());
            assert!(after.changed(&["Genre", "x\0y"]).is_err());
            assert!(
                after
                    .changed(&["Artist", "", "Album artist", ""])?
                    .is_empty()
            );
        }
        Ok(())
    }
}
