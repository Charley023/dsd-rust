//! Cue sheets: the track list for a file that holds a whole side in one stream.
//!
//! A rip of a disc to one DSDIFF, DSF, or FLAC file keeps its track boundaries in a `.cue`
//! sheet beside it. The sheet names the audio file and gives each track a start time, so the
//! file opens as the tracks the sheet describes rather than as one recording.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tracing::debug;

use crate::reader::tags::TrackTags;

/// A cue sheet counts in frames of a seventy-fifth of a second, as a CD does.
const CUE_FRAME_RATE: u64 = 75;
const BITS_PER_BYTE: u64 = 8;
/// A sheet larger than this is not a track list, so stop before reading it into memory.
const MAX_SHEET_BYTES: u64 = 4 << 20;
/// Containers a sheet's `FILE` may name once the rip changed its format but not the sheet.
const AUDIO_EXTENSIONS: [&str; 3] = ["dsf", "dff", "flac"];

/// A position in a sheet, in frames of a seventy-fifth of a second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CueTime(u64);

impl CueTime {
    /// DSD bytes per channel this time sits at. Every DSD rate is a whole number of bytes
    /// per cue frame, so the boundary lands exactly where the sheet put it.
    pub const fn dsd_bytes(self, rate_hz: u32) -> u64 {
        self.0 * rate_hz as u64 / (BITS_PER_BYTE * CUE_FRAME_RATE)
    }

    pub const fn pcm_frames(self, rate: u32) -> u64 {
        self.0 * rate as u64 / CUE_FRAME_RATE
    }

    /// Parse `MM:SS:FF`, or `MM:SS` from a sheet that leaves the frames off.
    fn parse(text: &str) -> Result<Self> {
        let mut parts = text.split(':');
        let mut value = 0_u64;
        for (index, unit) in [CUE_FRAME_RATE * 60, CUE_FRAME_RATE, 1]
            .into_iter()
            .enumerate()
        {
            let Some(part) = parts.next() else {
                if index == 2 {
                    break;
                }
                bail!("{text} is not a cue sheet time of the form MM:SS:FF");
            };
            let part: u64 = part
                .trim()
                .parse()
                .with_context(|| format!("{text} is not a cue sheet time of the form MM:SS:FF"))?;
            value += part * unit;
        }
        Ok(Self(value))
    }
}

/// One track of a sheet: where in which file it starts, where it ends, and what it is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueTrack {
    pub number: u32,
    /// The audio file this track sits in, resolved next to the sheet.
    pub file: PathBuf,
    pub start: CueTime,
    /// Where the next track of the same file starts. `None` for the last track of a file,
    /// which runs to the end of it.
    pub end: Option<CueTime>,
    pub tags: TrackTags,
}

/// A parsed cue sheet, with its tracks flattened across however many files it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub path: PathBuf,
    pub tracks: Vec<CueTrack>,
}

/// Resolve links and aliases without folding distinct paths on case-sensitive volumes.
pub(crate) fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let info = path.metadata().ok()?;
    info.is_file().then(|| (info.dev(), info.ino()))
}

impl Sheet {
    pub fn read(path: &Path) -> Result<Self> {
        let size = std::fs::metadata(path)
            .with_context(|| format!("cannot open {}", path.display()))?
            .len();
        if size > MAX_SHEET_BYTES {
            bail!("{} is too large to be a cue sheet", path.display());
        }
        let bytes =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let tracks = parse(&text_of(bytes), folder_of(path))
            .with_context(|| format!("cannot parse {}", path.display()))?;
        if tracks.is_empty() {
            bail!("{} lists no audio tracks", path.display());
        }
        Ok(Self {
            path: path.to_path_buf(),
            tracks,
        })
    }

    pub fn track(&self, number: u32) -> Option<&CueTrack> {
        self.tracks.iter().find(|track| track.number == number)
    }

    /// The track numbers the sheet gives, for saying which ones it does not.
    pub fn numbering(&self) -> String {
        let mut numbers = Vec::with_capacity(self.tracks.len());
        for track in &self.tracks {
            numbers.push(track.number.to_string());
        }
        numbers.join(", ")
    }

    /// True when this sheet is the track list for `audio`.
    pub fn covers(&self, audio: &Path) -> bool {
        !self.tracks_in(audio).is_empty()
    }

    /// The tracks the sheet puts in one of the files it names. A sheet that names several
    /// still describes one album, but each file holds only its own share of it.
    pub fn tracks_in(&self, audio: &Path) -> Vec<&CueTrack> {
        let id = identity(audio);
        self.tracks
            .iter()
            .filter(|track| {
                track.file == audio || id.is_some_and(|key| identity(&track.file) == Some(key))
            })
            .collect()
    }
}

pub fn is_cue(path: &Path) -> bool {
    let Some(extension) = path.extension() else {
        return false;
    };
    extension.eq_ignore_ascii_case("cue")
}

/// Every cue sheet in a folder that parses. One that does not is not worth refusing to list
/// the folder over, so it drops out silently and its audio file lists as one recording.
pub fn sheets_in(dir: &Path) -> Vec<Sheet> {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut sheets = Vec::new();
    for entry in listing.flatten() {
        let path = entry.path();
        if !is_cue(&path) {
            continue;
        }
        match Sheet::read(&path) {
            Ok(sheet) => sheets.push(sheet),
            Err(error) => debug!("{error:#}"),
        }
    }
    sheets.sort_by(|a, b| a.path.cmp(&b.path));
    sheets
}

/// The cue sheet in an audio file's own folder that names it, if one does.
pub fn sheet_for(audio: &Path) -> Option<Sheet> {
    sheets_in(folder_of(audio))
        .into_iter()
        .find(|sheet| sheet.covers(audio))
}

fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

/// A sheet is written in whatever the ripper used. UTF-8 covers most of them, and the rest
/// are read as Latin-1, which at worst spells an accent wrong rather than failing to open.
fn text_of(bytes: Vec<u8>) -> String {
    let mut bytes = bytes;
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(..3);
    }
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => error.into_bytes().into_iter().map(char::from).collect(),
    }
}

/// What the parser has read so far about one track, before the next track says where it ends.
struct Pending {
    number: u32,
    file: PathBuf,
    /// Which `FILE` the track belongs to, so a sheet naming several does not run a track
    /// on into the start time of one in the next file.
    file_index: usize,
    index0: Option<CueTime>,
    index1: Option<CueTime>,
    tags: TrackTags,
}

impl Pending {
    /// Where the audio starts: the track proper, or the pregap for a sheet that gives no
    /// `INDEX 01`.
    fn start(&self) -> Option<CueTime> {
        self.index1.or(self.index0)
    }

    fn finish(self, end: Option<CueTime>, album: &TrackTags) -> Option<CueTrack> {
        let start = self.start()?;
        let mut tags = self.tags;
        tags.track = Some(self.number);
        tags.album = album.album.clone();
        let mut fallback = album.clone();
        fallback.album_artist = fallback.album_artist.or_else(|| fallback.artist.clone());
        tags.fill_missing(fallback);
        Some(CueTrack {
            number: self.number,
            file: self.file,
            start,
            end,
            tags,
        })
    }
}

fn parse(text: &str, dir: &Path) -> Result<Vec<CueTrack>> {
    let mut album = TrackTags::default();
    let mut pending: Vec<Pending> = Vec::new();
    let mut file = None;
    let mut file_modes = HashMap::new();
    let mut in_data_track = false;
    let mut file_index = 0;
    for line in text.lines() {
        let tokens = tokenise(line);
        let Some((command, arguments)) = tokens.split_first() else {
            continue;
        };
        match command.to_ascii_uppercase().as_str() {
            "FILE" => {
                let Some(name) = arguments.first() else {
                    bail!("a FILE line names no file");
                };
                file_index += 1;
                let named = dir.join(name.replace('\\', "/"));
                let audio = resolve(&named);
                let key = named.canonicalize().unwrap_or(named);
                let audio_key = audio.canonicalize().unwrap_or_else(|_| audio.clone());
                file = Some((key, audio_key, audio));
            }
            "TRACK" => {
                let [number, mode, ..] = arguments else {
                    bail!("a TRACK line gives no number and mode");
                };
                let (named, audio_key, path) = file
                    .as_ref()
                    .with_context(|| format!("track {number} comes before any FILE line"))?;
                in_data_track = !mode.eq_ignore_ascii_case("AUDIO");
                // Repeated FILE lines can refer to the same source. Only AUDIO
                // tracks can use a replacement rip with a different extension.
                let replacement = (!in_data_track && named != audio_key).then_some(audio_key);
                for key in std::iter::once(named).chain(replacement) {
                    if file_modes
                        .insert(key.clone(), in_data_track)
                        .is_some_and(|data| data != in_data_track)
                    {
                        bail!(
                            "ambiguous mixed-mode CUE: audio and data share {}",
                            key.display()
                        );
                    }
                }
                if !in_data_track {
                    let number = number
                        .parse()
                        .with_context(|| format!("{number} is not a track number"))?;
                    pending.push(Pending {
                        number,
                        file: path.clone(),
                        file_index,
                        index0: None,
                        index1: None,
                        tags: TrackTags::default(),
                    });
                }
            }
            _ if in_data_track => continue,
            "TITLE" => assign(&mut pending, &mut album, arguments, |tags, text| {
                tags.title = Some(text);
            }),
            "PERFORMER" => assign(&mut pending, &mut album, arguments, |tags, text| {
                tags.artist = Some(text);
            }),
            "SONGWRITER" => assign(&mut pending, &mut album, arguments, |tags, text| {
                tags.composer = Some(text);
            }),
            "REM" => {
                if let [key, value, ..] = arguments {
                    let tags = pending
                        .last_mut()
                        .map_or(&mut album, |track| &mut track.tags);
                    tags.set_named(key, value);
                }
            }
            "INDEX" => set_index(&mut pending, arguments)?,
            _ => {}
        }
    }
    // The album title names the album; a track's own TITLE is what names the track.
    album.album = album.title.take();
    Ok(link(pending, &album))
}

/// Text before the first track names the album; text after one names that track.
fn assign(
    pending: &mut [Pending],
    album: &mut TrackTags,
    arguments: &[&str],
    set: fn(&mut TrackTags, String),
) {
    let Some(text) = arguments.first().map(|text| text.trim()) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    match pending.last_mut() {
        Some(track) => set(&mut track.tags, text.to_owned()),
        None => set(album, text.to_owned()),
    }
}

fn set_index(pending: &mut [Pending], arguments: &[&str]) -> Result<()> {
    let [number, time, ..] = arguments else {
        return Ok(());
    };
    let Some(track) = pending.last_mut() else {
        return Ok(());
    };
    let time = CueTime::parse(time)?;
    match number.parse::<u32>() {
        Ok(0) => track.index0 = Some(time),
        Ok(1) => track.index1 = Some(time),
        Ok(_) | Err(_) => {}
    }
    Ok(())
}

/// Close each track at the start of the next one in the same file. A track with no start
/// time at all describes nothing playable, so it drops out rather than playing the rest of
/// the file.
fn link(pending: Vec<Pending>, album: &TrackTags) -> Vec<CueTrack> {
    let ends: Vec<Option<CueTime>> = pending
        .iter()
        .enumerate()
        .map(|(index, track)| {
            let next = pending.get(index + 1)?;
            if next.file_index == track.file_index {
                next.start()
            } else {
                None
            }
        })
        .collect();
    let mut tracks = Vec::with_capacity(pending.len());
    for (track, end) in pending.into_iter().zip(ends) {
        if let Some(track) = track.finish(end, album) {
            tracks.push(track);
        }
    }
    tracks
}

/// Where a sheet's `FILE` actually is: beside the sheet under the name it gives, or under the
/// same stem in a container this player reads, for a rip whose sheet still names the source.
fn resolve(named: &Path) -> PathBuf {
    if named.is_file() {
        return named.to_path_buf();
    }
    for extension in AUDIO_EXTENSIONS {
        let candidate = named.with_extension(extension);
        if candidate.is_file() {
            return candidate;
        }
    }
    named.to_path_buf()
}

/// Split a line into its command and arguments, keeping a quoted argument whole.
fn tokenise(line: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if bytes[index] == b'"' {
            let start = index + 1;
            let end = line[start..]
                .find('"')
                .map_or(line.len(), |offset| start + offset);
            tokens.push(&line[start..end]);
            index = (end + 1).min(line.len());
            continue;
        }
        let start = index;
        while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        tokens.push(&line[start..index]);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use crate::reader::cue::{CueTime, Sheet, is_cue, parse, sheet_for, tokenise};

    const SHEET: &str = r#"PERFORMER "Miles Davis"
TITLE "Kind of Blue"
FILE "album.dff" WAVE
  TRACK 01 AUDIO
    TITLE "So What"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Freddie Freeloader"
    PERFORMER "The Sextet"
    INDEX 00 09:20:00
    INDEX 01 09:22:37
  TRACK 03 AUDIO
    TITLE "Blue in Green"
    INDEX 01 19:00:00
"#;

    fn tracks(text: &str) -> Vec<crate::reader::cue::CueTrack> {
        parse(text, Path::new("/music")).expect("parses")
    }

    #[test]
    fn each_track_runs_from_its_own_index_to_the_next_ones() {
        let tracks = tracks(SHEET);

        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0].start, CueTime(0));
        assert_eq!(tracks[0].end, Some(CueTime(9 * 60 * 75 + 22 * 75 + 37)));
        assert_eq!(tracks[1].start, CueTime(9 * 60 * 75 + 22 * 75 + 37));
        assert_eq!(tracks[1].end, Some(CueTime(19 * 60 * 75)));
        assert_eq!(tracks[2].end, None);
        assert_eq!(tracks[0].file, Path::new("/music/album.dff"));
    }

    #[test]
    fn a_track_takes_the_albums_names_where_it_gives_none_of_its_own() {
        let tracks = tracks(SHEET);

        assert_eq!(tracks[0].tags.title.as_deref(), Some("So What"));
        assert_eq!(tracks[0].tags.artist.as_deref(), Some("Miles Davis"));
        assert_eq!(tracks[0].tags.album.as_deref(), Some("Kind of Blue"));
        assert_eq!(tracks[0].tags.track, Some(1));
        assert_eq!(tracks[1].tags.artist.as_deref(), Some("The Sextet"));
    }

    #[test]
    fn separate_data_files_do_not_change_audio_indexes_or_tags() {
        let tracks = tracks(
            r#"FILE one.flac WAVE
TRACK 01 AUDIO
TITLE Opening
INDEX 01 00:00:00
FILE data.bin BINARY
TRACK 02 MODE1/2048
TITLE Data
PERFORMER Other
REM GENRE Software
INDEX 00 00:00:01
INDEX 01 00:00:02
FILE two.flac WAVE
TRACK 03 AUDIO
INDEX 00 00:00:00
INDEX 01 00:00:03"#,
        );
        assert_eq!(tracks.len(), 2);
        assert_eq!(
            (tracks[0].number, tracks[0].start, tracks[0].end),
            (1, CueTime(0), None)
        );
        assert_eq!(tracks[0].tags.title.as_deref(), Some("Opening"));
        assert!(tracks[0].tags.artist.is_none());
        assert!(tracks[0].tags.genre.is_none());
        assert_eq!((tracks[1].number, tracks[1].start), (3, CueTime(3)));
    }

    #[test]
    fn a_track_does_not_run_on_into_the_next_file_the_sheet_names() {
        let text = "FILE \"one.dsf\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
                    FILE \"two.dsf\" WAVE\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n";

        let tracks = tracks(text);

        assert_eq!(tracks[0].end, None);
        assert_eq!(tracks[0].file, Path::new("/music/one.dsf"));
        assert_eq!(tracks[1].file, Path::new("/music/two.dsf"));
    }

    #[test]
    fn a_cue_frame_is_a_whole_number_of_dsd_bytes_and_pcm_frames() {
        let one_frame = CueTime(1);

        assert_eq!(one_frame.dsd_bytes(2_822_400), 4_704);
        assert_eq!(one_frame.dsd_bytes(11_289_600), 18_816);
        assert_eq!(one_frame.pcm_frames(44_100), 588);
        assert_eq!(one_frame.pcm_frames(192_000), 2_560);
    }

    #[test]
    fn a_time_with_no_frame_field_still_parses() {
        assert_eq!(CueTime::parse("01:30").expect("parses"), CueTime(90 * 75));
        assert_eq!(
            CueTime::parse("100:00:00").expect("parses").0,
            100 * 60 * 75
        );
        assert!(CueTime::parse("halfway").is_err());
    }

    #[test]
    fn quoted_arguments_stay_whole_and_bare_ones_split_on_spaces() {
        assert_eq!(
            tokenise("  FILE \"a long name.dff\" WAVE  "),
            ["FILE", "a long name.dff", "WAVE"]
        );
        assert_eq!(tokenise("TRACK 01 AUDIO"), ["TRACK", "01", "AUDIO"]);
        assert!(tokenise("   ").is_empty());
    }

    #[test]
    fn a_sheet_is_found_from_the_audio_file_it_names() {
        let dir = crate::test_dir::tempdir().expect("temp dir");
        fs::write(dir.path().join("album.dff"), b"audio").expect("audio");
        fs::write(dir.path().join("album.cue"), SHEET).expect("sheet");

        let sheet = sheet_for(&dir.path().join("album.dff")).expect("sheet");

        assert_eq!(sheet.path, dir.path().join("album.cue"));
        assert_eq!(sheet.track(2).expect("track").number, 2);
        assert!(sheet.track(9).is_none());
        assert!(is_cue(&sheet.path));
    }

    #[test]
    fn a_sheet_naming_a_container_that_was_converted_finds_the_file_beside_it() {
        let dir = crate::test_dir::tempdir().expect("temp dir");
        fs::write(dir.path().join("album.dsf"), b"audio").expect("audio");
        fs::write(
            dir.path().join("album.cue"),
            "FILE \"album.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n",
        )
        .expect("sheet");

        let sheet = Sheet::read(&dir.path().join("album.cue")).expect("reads");

        assert_eq!(sheet.tracks[0].file, dir.path().join("album.dsf"));
        assert!(sheet.covers(&dir.path().join("album.dsf")));
        assert_eq!(sheet.tracks_in(&dir.path().join("album.dsf")).len(), 1);
        assert!(sheet.tracks_in(&dir.path().join("other.dsf")).is_empty());
    }

    #[test]
    fn a_file_with_no_sheet_beside_it_finds_none() {
        let dir = crate::test_dir::tempdir().expect("temp dir");
        fs::write(dir.path().join("album.dff"), b"audio").expect("audio");

        assert!(sheet_for(&dir.path().join("album.dff")).is_none());
    }
}
