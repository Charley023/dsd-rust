//! Private v1 desktop protocol. One UTF-8 line per request/reply, in FIFO order.
//! Tabs separate fields. Escape %, TAB, CR and LF as %25, %09, %0D and %0A.
//! Logs go to stderr. EOF and QUIT both join the worker before the helper exits.
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail, ensure};

use crate::engine::{Engine, Repeat, State, Status};
use crate::output::hal::Device;
use crate::player::{DsdMode, PlayOptions, Target};
use crate::reader::{self, TrackRef};

fn encode(field: &str) -> String {
    field
        .replace('%', "%25")
        .replace('\t', "%09")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn decode(field: &str) -> Result<String> {
    let mut parts = field.split('%');
    let mut result = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (ch, rest) = [("25", '%'), ("09", '\t'), ("0D", '\r'), ("0A", '\n')]
            .iter()
            .find_map(|(code, ch)| part.strip_prefix(code).map(|rest| (*ch, rest)))
            .context("invalid protocol escape")?;
        result.push(ch);
        result.push_str(rest);
    }
    Ok(result)
}

fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|ext| {
            ["dsf", "dff", "flac", "iso", "cue"]
                .iter()
                .any(|x| ext.eq_ignore_ascii_case(x))
        })
}

fn dsd_file(path: &Path) -> bool {
    reader::sacd::is_image(path)
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dsf"))
}

// v1 has one response per selection. Preserve valid rows in order and
// return a concrete failure when no readable recording remains.
fn skipped(error: anyhow::Error, first: &mut Option<anyhow::Error>) {
    tracing::warn!("Skipping unreadable recording: {error:#}");
    first.get_or_insert(error);
}

// Walk only an explicitly selected tree. The work list keeps deep nesting off
// the call stack and lets us close each directory before opening its children.
fn folder_files(
    root: PathBuf,
    visited: &mut HashSet<PathBuf>,
    interrupt: &AtomicBool,
    failure: &mut Option<anyhow::Error>,
) -> Result<Vec<PathBuf>> {
    let mut pending = vec![root];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        crate::player::check_cancelled(interrupt)?;
        if !visited.insert(dir.clone()) {
            continue;
        }
        let entries = match dir
            .read_dir()
            .with_context(|| format!("opening {}", dir.display()))
        {
            Ok(entries) => entries,
            Err(err) => {
                skipped(err, failure);
                continue;
            }
        };
        for entry in entries {
            crate::player::check_cancelled(interrupt)?;
            let entry = match entry.with_context(|| format!("listing {}", dir.display())) {
                Ok(entry) => entry,
                Err(err) => {
                    skipped(err, failure);
                    continue;
                }
            };
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = entry.path();
            // file_type does not follow symlinks. Never descend into a linked
            // directory, including a link back to an ancestor.
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind) if kind.is_file() && supported(&path) => files.push(path),
                Ok(kind) if kind.is_symlink() && supported(&path) && path.is_file() => {
                    match path.canonicalize() {
                        Ok(target) if supported(&target) => files.push(target),
                        Ok(_) => {}
                        Err(err) => skipped(
                            anyhow::Error::new(err).context(path.display().to_string()),
                            failure,
                        ),
                    }
                }
                Ok(_) => {}
                Err(err) => skipped(
                    anyhow::Error::new(err).context(path.display().to_string()),
                    failure,
                ),
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

fn import(paths: &[&str], interrupt: &AtomicBool) -> Result<Vec<TrackRef>> {
    let mut failure = None;
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    let mut visited = HashSet::new();
    for path in paths {
        crate::player::check_cancelled(interrupt)?;
        let path = match Path::new(path)
            .canonicalize()
            .with_context(|| format!("opening {path}"))
        {
            Ok(file) => file,
            Err(err) => {
                skipped(err, &mut failure);
                continue;
            }
        };
        let folder = path.is_dir();
        let files = if folder {
            folder_files(path, &mut visited, interrupt, &mut failure)?
        } else if path.is_file() && supported(&path) {
            vec![path]
        } else {
            skipped(
                anyhow::anyhow!("unsupported audio file: {}", path.display()),
                &mut failure,
            );
            continue;
        };
        // tracks_of normally looks for companion CUEs by listing the parent
        // directory for each recording. A folder import already has that list.
        let cue_dirs: HashSet<_> = files
            .iter()
            .filter(|f| reader::cue::is_cue(f))
            .filter_map(|f| f.parent().map(Path::to_owned))
            .collect();
        for file in files {
            crate::player::check_cancelled(interrupt)?;
            if !visited.insert(file.clone()) {
                continue;
            }
            let result = if folder
                && file.parent().is_some_and(|dir| visited.contains(dir))
                && !reader::sacd::is_image(&file)
                && !file.parent().is_some_and(|dir| cue_dirs.contains(dir))
            {
                Ok(vec![TrackRef::file(file.clone())])
            } else {
                reader::tracks_of(&file)
            };
            let found = match result.with_context(|| format!("reading {}", file.display())) {
                Ok(found) => found,
                Err(err) => {
                    skipped(err, &mut failure);
                    continue;
                }
            };
            for track in found {
                crate::player::check_cancelled(interrupt)?;
                if seen.insert((track.path.clone(), track.number)) {
                    tracks.push(track);
                }
            }
        }
    }
    // A parent sheet may reference audio anywhere in a selected subtree.
    // Resolve coverage across roots before emitting any bare file. Keep
    // distinct cue windows and the original order of surviving entries.
    if tracks.iter().any(|t| reader::cue::is_cue(&t.path)) {
        let mut sheets = std::collections::HashMap::new();
        let mut covered = HashSet::new();
        let mut ranges = HashSet::new();
        let mut selected = Vec::with_capacity(tracks.len());
        for track in tracks {
            crate::player::check_cancelled(interrupt)?;
            if let Some(number) = track.number
                && reader::cue::is_cue(&track.path)
            {
                let sheet = sheets
                    .entry(track.path.clone())
                    .or_insert_with(|| reader::cue::Sheet::read(&track.path).ok());
                if let Some(entry) = sheet.as_ref().and_then(|s| s.track(number))
                    && let Some(file) = reader::cue::identity(&entry.file)
                {
                    covered.insert(file);
                    if !ranges.insert((file, entry.start, entry.end)) {
                        continue;
                    }
                }
            }
            selected.push(track);
        }
        tracks = Vec::with_capacity(selected.len());
        for track in selected {
            crate::player::check_cancelled(interrupt)?;
            if track.number.is_none()
                && reader::cue::identity(&track.path).is_some_and(|key| covered.contains(&key))
            {
                continue;
            }
            tracks.push(track);
        }
    }
    if tracks.is_empty()
        && let Some(error) = failure
    {
        return Err(error);
    }
    ensure!(
        !tracks.is_empty(),
        "No supported tracks found. Choose files or folders containing DSF, DFF, FLAC, CUE or SACD ISO recordings."
    );
    Ok(tracks)
}

fn import_source(track: &TrackRef) -> Result<Option<reader::Source>> {
    match reader::open(track) {
        Ok(mut source) => {
            // DSF extents are checked at open. A SACD frame also needs
            // decoding to distinguish a readable packet from a broken one.
            if source.container() == "SACD" {
                ensure!(source.read(&mut Vec::new())? > 0, "empty SACD track");
            }
            Ok(Some(source))
        }
        Err(err) if dsd_file(&reader::media_path(track)?) => Err(err),
        // Preserve existing metadata fallback for other containers.
        Err(_) => Ok(None),
    }
}

fn append_details(
    reply: &mut Vec<String>,
    track: &TrackRef,
    source: Option<&reader::Source>,
    importing: bool,
    detailed: bool,
) -> Result<()> {
    let tags = source
        .map(|source| source.tags().clone())
        .unwrap_or(crate::reader::tags::TrackTags::EMPTY);
    if importing {
        reply.extend([
            track
                .path
                .to_str()
                .context("file path is not UTF-8")?
                .to_owned(),
            track.number.map(|n| n.to_string()).unwrap_or_default(),
        ]);
    }
    reply.extend([
        tags.title.unwrap_or_else(|| track.label()),
        tags.artist.unwrap_or_default(),
        tags.album.unwrap_or_default(),
    ]);
    if detailed {
        reply.extend(
            [
                tags.album_artist,
                tags.composer,
                tags.conductor,
                tags.orchestra,
                tags.soloist,
                tags.work,
                tags.movement,
                tags.movement_number,
                tags.disc,
                tags.track.map(|n| n.to_string()),
                tags.date,
                tags.genre,
            ]
            .map(Option::unwrap_or_default),
        );
        reply.extend(source.map(media_fields).unwrap_or_default());
    }
    Ok(())
}

fn media_fields(source: &reader::Source) -> [String; 2] {
    use crate::audio::AudioFormat;
    let rate = match source.format() {
        AudioFormat::Dsd(dsd) => dsd.rate.hz(),
        AudioFormat::Pcm(pcm) => pcm.rate,
    };
    [source.container().into(), rate.to_string()]
}

// Use the source track's exact length, independent of USB packing or carrier padding.
fn duration_field(source: &reader::Source) -> String {
    let (samples, rate) = match source {
        reader::Source::Dsd { source, .. } => (source.sample_count(), source.format().rate.hz()),
        reader::Source::Pcm(source) => (source.total_frames(), source.format().rate),
    };
    if samples == 0 || rate == 0 {
        return String::new();
    }
    (samples as f64 / f64::from(rate)).to_string()
}

fn parse_track(path: &str, number: &str) -> Result<TrackRef> {
    Ok(TrackRef {
        path: path.into(),
        number: if number.is_empty() {
            None
        } else {
            Some(number.parse()?)
        },
    })
}

fn track_pairs(entries: &[&str]) -> Result<Vec<TrackRef>> {
    ensure!(
        !entries.is_empty() && entries.len() % 2 == 0,
        "expected track pairs"
    );
    entries
        .chunks_exact(2)
        .map(|entry| parse_track(entry[0], entry[1]))
        .collect()
}

#[derive(Default)]
struct Bridge {
    interrupt: Arc<AtomicBool>,
    tracks: Vec<TrackRef>,
    engine: Option<Engine>,
    pending: Option<std::sync::mpsc::Receiver<()>>,
    acquisition_error: Option<String>,
    uid: String,
    repeat: Repeat,
}

impl Bridge {
    fn shutdown(&mut self) -> Result<()> {
        self.pending = None;
        self.engine
            .take()
            .map_or(Ok(()), |mut engine| engine.shutdown())
    }

    // A file operation can outlive its caller. It gets no handle to the
    // live engine or queue. Only the FIFO dispatcher can commit an OPEN.
    fn dispatch(&mut self, fields: &[&str]) -> Result<Vec<String>> {
        match fields.first().copied().unwrap_or_default() {
            "OPEN" | "IMPORT" | "IMPORT_DETAIL" | "IMPORT_MEDIA" | "DETAILS" | "DETAILS_MEDIA"
            | "MEDIA_INFO" | "MEDIA_RATE" | "SOURCE" | "ARTWORK" | "DSF_TAGS" | "DSF_ARTIST"
            | "FILE_INFO" => {
                let owned = fields.iter().map(|x| x.to_string()).collect::<Vec<_>>();
                let interrupt = Arc::clone(&self.interrupt);
                let (result, tracks) = crate::player::prepare_reader(&self.interrupt, move || {
                    let mut reader = Bridge {
                        interrupt,
                        ..Bridge::default()
                    };
                    let fields = owned.iter().map(String::as_str).collect::<Vec<_>>();
                    let result = reader.request(&fields)?;
                    Ok((result, reader.tracks))
                })?;
                if fields[0] == "OPEN" {
                    self.shutdown()?;
                    self.tracks = tracks;
                }
                Ok(result)
            }
            "START" | "START_QUEUE" | "PLAY" => {
                crate::player::check_cancelled(&self.interrupt)?;
                self.request(fields)
            }
            _ => self.request(fields),
        }
    }

    fn request(&mut self, fields: &[&str]) -> Result<Vec<String>> {
        match fields {
            ["HELLO", "1"] => Ok(vec!["READY".into(), "1".into()]),
            [action @ ("DEVICES" | "OUTPUTS")] => {
                let mut reply = vec![action.to_string()];
                if *action == "OUTPUTS" {
                    let default = Device::default_output().and_then(|device| device.uid());
                    reply.push(default.unwrap_or_default());
                }
                for device in Device::all()? {
                    if let (Ok(uid), Ok(name)) = (device.uid(), device.name())
                        && !uid.is_empty()
                    {
                        reply.extend([uid, name]);
                    }
                }
                Ok(reply)
            }
            [
                action @ ("OPEN" | "IMPORT" | "IMPORT_DETAIL" | "IMPORT_MEDIA"),
                paths @ ..,
            ] if !paths.is_empty() => {
                let importing = *action != "OPEN";
                let detailed = matches!(*action, "IMPORT_DETAIL" | "IMPORT_MEDIA");
                let tracks = import(paths, &self.interrupt)?;
                let mut reply = vec![
                    match *action {
                        "IMPORT_DETAIL" => "RATE_DETAIL",
                        "IMPORT_MEDIA" => "MEDIA_DETAIL",
                        "IMPORT" => "ENTRIES",
                        _ => "TRACKS",
                    }
                    .into(),
                ];
                let mut accepted = Vec::new();
                let mut failure = None;
                for track in tracks {
                    crate::player::check_cancelled(&self.interrupt)?;
                    let source =
                        match import_source(&track).with_context(|| format!("reading {track}")) {
                            Ok(source) => source,
                            Err(err) => {
                                skipped(err, &mut failure);
                                continue;
                            }
                        };
                    append_details(&mut reply, &track, source.as_ref(), importing, detailed)?;
                    if *action == "IMPORT_MEDIA" {
                        reply.push(source.as_ref().map(duration_field).unwrap_or_default());
                    }
                    accepted.push(track);
                }
                if accepted.is_empty()
                    && let Some(error) = failure
                {
                    return Err(error);
                }
                if !importing {
                    self.shutdown()?;
                    self.tracks = accepted;
                }
                Ok(reply)
            }
            [action @ ("DETAILS" | "DETAILS_MEDIA"), entries @ ..] if entries.len() % 2 == 0 => {
                let timed = *action == "DETAILS_MEDIA";
                let mut reply = vec![if timed { "MEDIA_DETAIL" } else { "RATE_DETAIL" }.into()];
                for entry in entries.chunks_exact(2) {
                    crate::player::check_cancelled(&self.interrupt)?;
                    let track = parse_track(entry[0], entry[1])?;
                    let source =
                        reader::open(&track).with_context(|| format!("reading {track}"))?;
                    append_details(&mut reply, &track, Some(&source), true, true)?;
                    if timed {
                        reply.push(duration_field(&source));
                    }
                }
                Ok(reply)
            }
            [action @ ("MEDIA_RATE" | "MEDIA_INFO"), path, number] => {
                let track = parse_track(path, number)?;
                let source = reader::open(&track).with_context(|| format!("reading {track}"))?;
                let mut reply = vec![(*action).into()];
                reply.extend(media_fields(&source));
                if *action == "MEDIA_INFO" {
                    reply.push(duration_field(&source));
                }
                Ok(reply)
            }
            ["SOURCE", path, number] => {
                let track = parse_track(path, number)?;
                let source = reader::media_path(&track)?;
                Ok(vec![
                    "SOURCE".into(),
                    source
                        .to_str()
                        .context("file path is not UTF-8")?
                        .to_owned(),
                ])
            }
            ["FILE_INFO", path, number] => {
                let track = parse_track(path, number)?;
                let source = reader::open(&track)?;
                let bytes = reader::media_path(&track)?.metadata()?.len();
                Ok(vec![
                    "FILE_INFO".into(),
                    source.format().channels().to_string(),
                    bytes.to_string(),
                ])
            }
            ["DSF_ARTIST", path] => {
                let source = reader::open(&parse_track(path, "")?)?;
                ensure!(source.container() == "DSF", "Expected a DSF recording");
                Ok(vec![
                    "DSF_ARTIST".into(),
                    source.tags().artist.clone().unwrap_or_default(),
                ])
            }
            ["DSF_TAGS", path] => reader::dsf::edit::inspect(Path::new(path)),
            ["SAVE_DSF", path, stamp, edits @ ..] => {
                ensure!(
                    self.pending.is_none() && self.latest_status().state == State::Stopped,
                    "Stop playback before saving tags"
                );
                reader::dsf::edit::save(Path::new(path), stamp, edits, &self.interrupt)
            }
            ["ARTWORK", path, number] => {
                let track = parse_track(path, number)?;
                let source = reader::media_path(&track).unwrap_or(track.path);
                let mut encoded = String::new();
                if let Ok(Some(bytes)) = reader::embedded_artwork(&source) {
                    encoded.reserve(bytes.len() * 2);
                    for byte in bytes {
                        write!(&mut encoded, "{byte:02x}").expect("writing to String");
                    }
                }
                Ok(vec![
                    "ARTWORK".into(),
                    source.to_string_lossy().into_owned(),
                    encoded,
                ])
            }
            ["QUEUE", entries @ ..] => {
                ensure!(entries.len() % 3 == 0, "invalid queue entries");
                let mut tracks = Vec::new();
                let mut previous = Vec::new();
                let mut used = HashSet::new();
                for entry in entries.chunks_exact(3) {
                    let track = parse_track(entry[0], entry[1])?;
                    let old = if entry[2].is_empty() {
                        None
                    } else {
                        Some(entry[2].parse::<usize>()?)
                    };
                    if let Some(i) = old {
                        ensure!(
                            self.tracks.get(i) == Some(&track) && used.insert(i),
                            "invalid previous queue index"
                        );
                    }
                    tracks.push(track);
                    previous.push(old);
                }
                if let Some(engine) = &self.engine {
                    engine.edit_queue(tracks.clone(), previous);
                }
                self.tracks = tracks;
                self.snapshot()
            }
            ["START_QUEUE", uid, entries @ ..] => {
                // A separate EditQueue would stop playback when the playing
                // occurrence disappears. Load hands the existing DAC to the
                // next session and releases it on a failed transition.
                // A validated replacement supersedes the previous start barrier.
                ensure!(
                    !uid.is_empty() && self.uid == *uid,
                    "playback output changed"
                );
                let tracks = track_pairs(entries)?;
                let engine = self
                    .engine
                    .as_ref()
                    .context("no playback queue is running")?;
                engine.load(tracks.clone(), 0);
                self.pending = Some(engine.barrier()?);
                self.tracks = tracks;
                Ok(vec!["PENDING".into()])
            }
            ["NEXT", entries @ ..] => {
                let tracks = track_pairs(entries)?;
                let engine = self
                    .engine
                    .as_ref()
                    .context("no playback queue is running")?;
                let index = engine.insert_next(tracks.clone(), &self.interrupt)?;
                self.tracks.splice(index..index, tracks);
                let mut reply = vec!["INSERTED".into(), index.to_string()];
                reply.extend(self.snapshot()?);
                Ok(reply)
            }
            ["REPEAT", mode] => {
                self.repeat = match *mode {
                    "off" => Repeat::Off,
                    "track" => Repeat::Track,
                    "queue" => Repeat::Queue,
                    _ => bail!("invalid repeat mode"),
                };
                if let Some(engine) = &self.engine {
                    engine.set_repeat(self.repeat);
                }
                self.snapshot()
            }
            [action @ ("PLAY" | "START"), uid, index, offset @ ..] => {
                let dsd_mode = match offset {
                    [] | [_] => DsdMode::Automatic,
                    [_, "dop-only"] => DsdMode::DopOnly,
                    [_, "native-only"] => DsdMode::NativeOnly,
                    _ => bail!("invalid DSD transport preference"),
                };
                let seconds = offset
                    .first()
                    .map_or(Ok(0.0), |value| value.parse::<f64>())?;
                ensure!(
                    seconds.is_finite() && seconds >= 0.0,
                    "invalid start position"
                );
                let index: usize = index.parse()?;
                ensure!(index < self.tracks.len(), "track index out of range");
                self.acquisition_error = None;
                // Retain the output's release history when only the policy changes.
                if self.engine.is_none() || self.uid != *uid {
                    self.shutdown()
                        .inspect_err(|e| self.acquisition_error = Some(format!("{e:#}")))?;
                    crate::diagnostics::opening(&self.tracks[index], index, uid);
                    let target = (|| -> Result<Target> {
                        ensure!(!uid.is_empty(), "Select an output device first");
                        let target = Target::resolve(Some(uid))?;
                        ensure!(
                            target.device.uid()?.as_str() == *uid,
                            "Selected output is unavailable"
                        );
                        Ok(target)
                    })()
                    .inspect_err(|e| self.acquisition_error = Some(format!("{e:#}")))?;
                    self.engine = Some(Engine::spawn(
                        target,
                        PlayOptions {
                            dsd_mode,
                            exclusive: true,
                            buffer_ms: None,
                            buffer_frames: None,
                        },
                    ));
                    self.uid = uid.to_string();
                }
                let engine = self.engine.as_ref().unwrap();
                engine.set_repeat(self.repeat);
                crate::player::check_cancelled(&self.interrupt)?;
                engine.load_at(self.tracks.clone(), index, seconds, Some(dsd_mode));
                if *action == "START" {
                    self.pending = Some(engine.barrier()?);
                    return Ok(vec!["PENDING".into()]);
                }
                self.snapshot()
            }
            ["START_STATUS"] => {
                if let Some(done) = &self.pending {
                    match done.try_recv() {
                        Ok(()) => self.pending = None,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            return Ok(vec!["PENDING".into()]);
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                Ok(Self::status_fields(self.latest_status()))
            }
            ["PAUSE"] => {
                let engine = self.engine.as_ref().context("nothing playing")?;
                engine.pause_toggle();
                self.snapshot()
            }
            ["SEEK", seconds] => {
                let seconds: i32 = seconds.parse()?;
                self.engine
                    .as_ref()
                    .context("nothing playing")?
                    .seek(f64::from(seconds));
                self.snapshot()
            }
            ["SEEK_AT", index, seconds] => {
                let index: usize = index.parse()?;
                let seconds: f64 = seconds.parse()?;
                ensure!(
                    seconds.is_finite() && seconds >= 0.0,
                    "invalid seek position"
                );
                if let Some(engine) = &self.engine {
                    engine.seek_at(index, seconds);
                }
                self.snapshot()
            }
            ["STOP"] => {
                self.pending = None;
                if let Some(engine) = &self.engine {
                    engine.stop();
                }
                self.snapshot()
            }
            [action @ ("DIAGNOSTICS" | "STATUS_DETAIL")] => {
                // Use the same published snapshot on both sides of a track boundary.
                let status = self.latest_status();
                let mut data = if *action == "STATUS_DETAIL" {
                    Self::status_fields(status.clone())
                } else {
                    Vec::new()
                };
                data.extend(["DIAGNOSTICS".into(), "1".into()]);
                let mut field = |key: &str, value: String| {
                    data.extend([key.to_owned(), value]);
                };
                field("state", status.state.label().into());
                field("error", status.error.unwrap_or_default());
                if let (Some(track), Some(device)) = (status.track, status.device) {
                    let (rate, bits) = match track.format {
                        crate::audio::AudioFormat::Dsd(f) => (f.rate.hz(), 1),
                        crate::audio::AudioFormat::Pcm(f) => (f.rate, f.bits),
                    };
                    field("stream_id", device.stream_id.to_string());
                    field(
                        "source_encoding",
                        if track.format.dsd().is_some() {
                            "DSD"
                        } else {
                            "PCM"
                        }
                        .into(),
                    );
                    field("requested_uid", self.uid.clone());
                    field("carrier_bits", device.bits.to_string());
                    field("storage_bits", device.storage_bits.to_string());
                    field("output_channels", device.output_channels.to_string());
                    if device.buffer_frames > 0 {
                        field("buffer_frames", device.buffer_frames.to_string());
                    }
                    field("queue_frames", status.progress.queue_frames.to_string());
                    if let Some(usb) = device.usb {
                        field("usb_id", format!("{:04x}:{:04x}", usb.vendor, usb.product));
                        field(
                            "claim_ms",
                            format!("{:.1}", usb.elapsed.as_secs_f64() * 1000.0),
                        );
                        field("claim_attempts", usb.attempts.to_string());
                        field("claim_polls", usb.polls.to_string());
                        field("usb_control", usb.native.control_interface.to_string());
                        field("usb_stream", usb.native.streaming_interface.to_string());
                        field("usb_alt", usb.native.alt_setting.to_string());
                        field("usb_out", format!("0x{:02x}", usb.native.out_endpoint));
                        if let Some(ep) = usb.native.feedback_endpoint {
                            field("usb_feedback", format!("0x{ep:02x}"));
                        }
                    }
                    field("queue_index", status.index.to_string());
                    field("source_container", track.container.into());
                    field("source_hz", rate.to_string());
                    field("source_bits", bits.to_string());
                    field("channels", track.format.channels().to_string());
                    field("device", device.name);
                    field("carrier", device.carrier.into());
                    field("carrier_hz", device.pcm_rate.to_string());
                    field("encoding", device.transport.into());
                    field("exclusive", device.exclusive.to_string());
                    field("mixing_disabled", device.mixing_disabled.to_string());
                    field("queued_frames", status.progress.queued_frames.to_string());
                    field("track_frames", status.progress.frames_played.to_string());
                    field(
                        "underrun_frames",
                        status.progress.underrun_frames.to_string(),
                    );
                    field("continuous_transitions", status.joins.to_string());
                }
                Ok(data)
            }
            ["STATUS"] => Ok(Self::status_fields(self.latest_status())),
            _ => bail!("unknown request or invalid arguments"),
        }
    }

    fn latest_status(&self) -> Status {
        self.engine.as_ref().map_or_else(
            || Status {
                error: self.acquisition_error.clone(),
                ..Status::default()
            },
            Engine::status,
        )
    }

    fn snapshot(&self) -> Result<Vec<String>> {
        let status = match &self.engine {
            Some(engine) => engine.wait_status(&self.interrupt)?,
            None => self.latest_status(),
        };
        Ok(Self::status_fields(status))
    }

    fn status_fields(status: Status) -> Vec<String> {
        let active = status.state != State::Stopped;
        let track = status.track.filter(|_| active);
        let device = status.device.filter(|_| active);
        let mut warnings = Vec::new();
        if let Some(volume) = device.as_ref().and_then(|d| d.volume).filter(|v| *v < 1.0) {
            warnings.push(format!(
                "Device volume is {:.0}%. Software volume may alter the stream.",
                volume * 100.0
            ));
        }
        if status.progress.underrun_frames > 0 {
            warnings.push(format!(
                "Buffer underrun: {} carrier frames of silence during this stream.",
                status.progress.underrun_frames
            ));
        }
        vec![
            "STATUS".into(),
            status.state.label().into(),
            status.index.to_string(),
            status.progress.elapsed.to_string(),
            track.as_ref().map_or(0.0, |t| t.duration).to_string(),
            track.map(|t| t.format.to_string()).unwrap_or_default(),
            device.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
            device
                .as_ref()
                .map(|d| d.carrier.to_owned())
                .unwrap_or_default(),
            device.as_ref().map_or(0, |d| d.pcm_rate).to_string(),
            status.error.unwrap_or_default(),
            device
                .as_ref()
                .map(|d| d.transport.to_owned())
                .unwrap_or_default(),
            warnings.join(" "),
        ]
    }
}

pub fn run() -> Result<()> {
    let mut bridge = Bridge::default();
    let mut output = io::stdout().lock();
    let mut negotiated = false;
    // Read ahead only to signal cancellation. Execution, mutations and
    // replies remain single-threaded, exactly one reply per input line.
    let (send, input) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("dsd-bridge-input".into())
        .spawn(move || {
            let mut interrupt = Arc::new(AtomicBool::new(false));
            // Covers are optional. A transport operation can abandon a
            // blocked cover without cancelling a playback or import token.
            let mut cover = Arc::new(AtomicBool::new(false));
            for line in io::stdin().lock().lines() {
                let quit = matches!(line.as_deref(), Ok("QUIT"));
                let action = line
                    .as_deref()
                    .unwrap_or_default()
                    .split('\t')
                    .next()
                    .unwrap_or_default();
                let shutdown = quit || matches!(line.as_deref(), Ok("STOP")) || line.is_err();
                if shutdown
                    || matches!(
                        action,
                        "START"
                            | "START_QUEUE"
                            | "PLAY"
                            | "PAUSE"
                            | "SEEK"
                            | "SEEK_AT"
                            | "QUEUE"
                            | "NEXT"
                            | "REPEAT"
                    )
                {
                    cover.store(true, Ordering::Release);
                    cover = Arc::new(AtomicBool::new(false));
                }
                if shutdown {
                    interrupt.store(true, Ordering::Release);
                    interrupt = Arc::new(AtomicBool::new(false));
                }
                let token = if matches!(action, "ARTWORK" | "DSF_TAGS" | "DSF_ARTIST" | "FILE_INFO")
                {
                    &cover
                } else {
                    &interrupt
                };
                if send.send((line, Arc::clone(token))).is_err() || quit {
                    return;
                }
            }
            cover.store(true, Ordering::Release);
            interrupt.store(true, Ordering::Release);
        })?;
    for (line, interrupt) in input {
        bridge.interrupt = interrupt;
        let line = line?;
        if line == "QUIT" {
            if let Err(error) = bridge.shutdown() {
                crate::diagnostics::report("shutdown", &format!("{error:#}"));
                writeln!(output, "ERROR\t{}", encode(&format!("{error:#}")))?;
            } else {
                writeln!(output, "BYE")?;
            }
            return Ok(());
        }
        let response = (|| {
            let fields = line.split('\t').map(decode).collect::<Result<Vec<_>>>()?;
            let fields: Vec<_> = fields.iter().map(String::as_str).collect();
            ensure!(
                negotiated || fields == ["HELLO", "1"],
                "expected HELLO protocol version 1"
            );
            let response = bridge.dispatch(&fields)?;
            negotiated = true;
            Ok::<_, anyhow::Error>(response)
        })()
        .unwrap_or_else(|err| {
            if err.is::<crate::player::PlaybackCancelled>() {
                return vec!["ERROR".into(), err.to_string()];
            }
            let action = line.split('\t').next().unwrap_or_default();
            let mut message = format!("{err:#}");
            // A failed request must never strand an active device claim.
            if !matches!(
                action,
                "IMPORT"
                    | "IMPORT_DETAIL"
                    | "DETAILS"
                    | "MEDIA_RATE"
                    | "IMPORT_MEDIA"
                    | "DETAILS_MEDIA"
                    | "MEDIA_INFO"
                    | "SOURCE"
                    | "ARTWORK"
                    | "FILE_INFO"
                    | "DSF_TAGS"
                    | "DSF_ARTIST"
                    | "SAVE_DSF"
                    | "QUEUE"
                    | "NEXT"
            ) && let Err(handback) = bridge.shutdown()
            {
                message = format!("{message}: {handback:#}");
                bridge.acquisition_error = Some(message.clone());
                crate::diagnostics::report("shutdown", &message);
            } else if matches!(
                action,
                "START"
                    | "START_QUEUE"
                    | "PLAY"
                    | "START_STATUS"
                    | "OPEN"
                    | "STATUS"
                    | "PAUSE"
                    | "STOP"
                    | "SEEK"
                    | "SEEK_AT"
                    | "NEXT"
                    | "QUEUE"
                    | "REPEAT"
            ) {
                crate::diagnostics::report("command", &format!("{action}: {message}"));
                if bridge.engine.is_none() {
                    crate::diagnostics::stopped();
                }
            }
            vec!["ERROR".into(), message]
        });
        writeln!(
            output,
            "{}",
            response
                .iter()
                .map(|x| encode(x))
                .collect::<Vec<_>>()
                .join("\t")
        )?;
        output.flush()?;
    }
    let shutdown = bridge.shutdown();
    if std::env::var_os("DSD_PLAYER_GUI_PID").is_some() {
        crate::diagnostics::report(
            "unexpected-exit",
            "The macOS app closed its connection without sending QUIT",
        );
    }
    shutdown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_dsd_is_not_a_tagless_import_and_valid_entries_survive() {
        let dir = crate::test_dir::tempdir().unwrap();
        let good = dir.path().join("untagged.dsf");
        let bad = dir.path().join("broken.dsf");
        let iso = dir.path().join("broken.iso");
        let missing = dir.path().join("gone.dsf");
        std::fs::write(&good, reader::dsf::tests::dsf_file(1, 17, 1)).unwrap();
        std::fs::write(&bad, b"broken!").unwrap();
        std::fs::write(&iso, b"not a disc").unwrap();
        let mut bridge = Bridge::default();
        let good = good.to_str().unwrap();
        let bad = bad.to_str().unwrap();
        let iso = iso.to_str().unwrap();
        let missing = missing.to_str().unwrap();
        let valid = bridge.request(&["IMPORT_MEDIA", good]).unwrap();
        assert_eq!(valid.len(), 21);
        assert!(!valid[3].is_empty());
        assert_eq!(valid[18], "DSF");
        assert_eq!(valid[20], (17.0_f64 / 2_822_400.0).to_string());
        for action in ["IMPORT_MEDIA", "IMPORT_DETAIL", "IMPORT", "OPEN"] {
            for file in [bad, iso, missing] {
                let error = bridge.request(&[action, file]).unwrap_err();
                assert!(format!("{error:#}").contains(file));
            }
        }
        for paths in [
            vec!["IMPORT_MEDIA", bad, good, iso, good, missing],
            vec!["IMPORT_MEDIA", iso, good, bad],
            vec!["IMPORT_MEDIA", dir.path().to_str().unwrap()],
        ] {
            assert_eq!(bridge.request(&paths).unwrap(), valid);
        }
        assert_eq!(bridge.request(&["STATUS"]).unwrap().len(), 12);
        assert!(bridge.engine.is_none());
    }

    fn disc_fixture(path: &Path) {
        let mut image = vec![0; 520 * 2048];
        let toc = &mut image[510 * 2048..];
        toc[..8].copy_from_slice(b"SACDMTOC");
        toc[64..68].copy_from_slice(&520u32.to_be_bytes());
        toc[84..86].copy_from_slice(&4u16.to_be_bytes());
        image.extend(reader::sacd::toc::tests::area_toc(
            &[(524, 1, 0, 1), (525, 1, 1, 1)],
            &[],
        ));
        let frame = include_bytes!("../tests/fixtures/stereo-predictor.dst");
        for (i, len) in [2, frame.len()].into_iter().enumerate() {
            let mut sector = vec![0; 2048];
            sector[..7].copy_from_slice(&[0x25, 0x90, len as u8, 0, 0, i as u8, 4]);
            sector[7..7 + len].copy_from_slice(&frame[..len]);
            image.extend(sector);
        }
        std::fs::write(path, image).unwrap();
    }

    #[test]
    fn cancelled_valid_opens_cannot_publish_a_late_source() {
        use std::sync::mpsc::channel;
        use std::time::{Duration, Instant};
        let dir = crate::test_dir::tempdir().unwrap();
        let dsf = dir.path().join("album.dsf");
        std::fs::write(&dsf, reader::dsf::tests::dsf_file(8, 64, 1)).unwrap();
        let iso = dir.path().join("album.iso");
        disc_fixture(&iso);
        for track in [TrackRef::file(dsf), TrackRef::of_disc(iso, 2)] {
            let cancel = Arc::new(AtomicBool::new(false));
            let token = cancel.clone();
            let (started, entered) = channel();
            let (release, gate) = channel();
            let (ready, done) = channel();
            let (exited, closed) = channel::<()>();
            let owner = std::thread::spawn(move || {
                let result = crate::player::prepare_reader(&token, move || {
                    let source = reader::open(&track)?;
                    started.send(()).unwrap();
                    gate.recv_timeout(Duration::from_secs(3))?;
                    Ok((source, exited))
                });
                ready
                    .send(matches!(result,Err(ref e) if e.is::<crate::player::PlaybackCancelled>()))
                    .unwrap();
            });
            entered.recv_timeout(Duration::from_secs(2)).unwrap();
            let start = Instant::now();
            cancel.store(true, Ordering::Release);
            assert!(done.recv_timeout(Duration::from_millis(750)).unwrap());
            eprintln!("cancel before valid open returns: {:?}", start.elapsed());
            owner.join().unwrap();
            assert!(matches!(
                closed.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            ));
            release.send(()).unwrap();
            assert!(matches!(
                closed.recv_timeout(Duration::from_secs(2)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ));
        }
    }

    #[test]
    fn nested_folder_import_retains_valid_recordings_and_disc_tracks() {
        let dir = crate::test_dir::tempdir().unwrap();
        let root = dir.path().join("Music");
        let nested = root.join("作品/Disc 1/DSD");
        std::fs::create_dir_all(&nested).unwrap();
        let dsf = reader::dsf::tests::dsf_file(8, 64, 1);
        std::fs::write(root.join("01.DSF"), &dsf).unwrap();
        std::fs::write(nested.join("02.dSf"), &dsf).unwrap();
        std::fs::write(nested.join("broken.dsf"), b"bad").unwrap();
        std::fs::write(nested.join("bad.cue"), b"no tracks").unwrap();
        std::fs::write(nested.join("bad.iso"), b"bad").unwrap();
        std::fs::write(nested.join("cover.jpg"), b"").unwrap();
        disc_fixture(&nested.join("03.ISO"));
        let mut bridge = Bridge::default();
        let reply = bridge
            .request(&[
                "IMPORT_MEDIA",
                root.to_str().unwrap(),
                nested.to_str().unwrap(),
            ])
            .unwrap();
        let rows: Vec<_> = reply[1..]
            .chunks_exact(20)
            .map(|row| {
                (
                    Path::new(&row[0]).file_name().unwrap().to_str().unwrap(),
                    row[1].as_str(),
                    row[17].as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("01.DSF", "", "DSF"),
                ("02.dSf", "", "DSF"),
                ("03.ISO", "2", "SACD")
            ]
        );
        assert!(bridge.tracks.is_empty() && bridge.engine.is_none());
    }

    #[test]
    fn import_validates_the_first_sacd_frame_without_losing_other_tracks() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("disc.iso");
        disc_fixture(&path);
        let mut bridge = Bridge::default();
        let reply = bridge
            .request(&["IMPORT_MEDIA", path.to_str().unwrap()])
            .unwrap();
        assert_eq!(reply.len(), 21);
        assert_eq!(reply[2], "2");
        assert_eq!(reply[18], "SACD");
        assert!(bridge.engine.is_none());
    }

    #[test]
    fn playlist_media_reports_source_sample_rates() {
        let folder = crate::test_dir::tempdir().unwrap();
        let dsf = folder.path().join("stereo.dsf");
        let mut sample = reader::dsf::tests::dsf_file(8, 64, 1);
        std::fs::write(&dsf, &sample).unwrap();
        let dsd256 = folder.path().join("dsd256.dsf");
        sample[56..60].copy_from_slice(&11_289_600_u32.to_le_bytes());
        std::fs::write(&dsd256, sample).unwrap();
        let flac = folder.path().join("stereo.flac");
        let mut header = b"fLaC\x80\x00\x00\x22".to_vec();
        header.extend(reader::flac::tests::streaminfo(96_000, 24, 2, 96_000));
        std::fs::write(&flac, header).unwrap();

        let mut bridge = Bridge::default();
        for (file, kind, rate) in [
            (dsf, "DSF", "2822400"),
            (dsd256, "DSF", "11289600"),
            (flac, "FLAC", "96000"),
        ] {
            let path = file.to_str().unwrap();
            let reply = bridge.request(&["IMPORT_DETAIL", path]).unwrap();
            assert_eq!(reply[0], "RATE_DETAIL");
            assert_eq!(reply.len(), 20);
            assert_eq!(&reply[18..], &[kind, rate]);
            assert_eq!(
                bridge.request(&["MEDIA_RATE", path, ""]).unwrap(),
                ["MEDIA_RATE", kind, rate]
            );
            let duration = if kind == "DSF" {
                64.0 / rate.parse::<f64>().unwrap()
            } else {
                1.0
            };
            let expected = duration.to_string();
            let details = bridge.request(&["IMPORT_MEDIA", path]).unwrap();
            assert_eq!(details[0], "MEDIA_DETAIL");
            assert_eq!(details.len(), 21);
            assert_eq!(&details[18..], &[kind, rate, &expected]);
            assert_eq!(
                bridge.request(&["DETAILS_MEDIA", &details[1], ""]).unwrap(),
                details
            );
            assert_eq!(
                bridge.request(&["MEDIA_INFO", path, ""]).unwrap(),
                ["MEDIA_INFO", kind, rate, &expected]
            );
        }
    }

    #[test]
    fn playlist_durations_are_per_cue_track() {
        let folder = crate::test_dir::tempdir().unwrap();
        let cue = folder.path().join("side.cue");
        let samples = 3 * 2_822_400 / 75;
        let side = reader::dsf::tests::dsf_file(8, samples, (samples / 64) as usize);
        std::fs::write(folder.path().join("side.dsf"), side).unwrap();
        std::fs::write(&cue, "FILE \"side.dsf\" WAVE\nTRACK 01 AUDIO\n INDEX 01 00:00:00\nTRACK 02 AUDIO\n INDEX 01 00:00:01\n").unwrap();
        let mut bridge = Bridge::default();
        let path = cue.to_str().unwrap();
        let reply = bridge.request(&["IMPORT_MEDIA", path]).unwrap();
        assert_eq!(reply.len(), 41);
        assert_eq!(reply[20], (1.0_f64 / 75.0).to_string());
        assert_eq!(reply[40], (2.0_f64 / 75.0).to_string());
        assert_eq!(
            bridge.request(&["MEDIA_INFO", path, "2"]).unwrap()[3],
            reply[40]
        );
    }

    #[test]
    fn arbitrary_text_round_trips_without_splitting_frames() {
        let text = "楽章\t100%0A\r\n";
        let encoded = encode(text);
        assert!(!encoded.contains(['\t', '\r', '\n']));
        assert_eq!(decode(&encoded).unwrap(), text);
        assert!(decode("%E").is_err());
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;

    #[test]
    fn folder_walk_skips_dot_entries_and_directory_links_and_honors_cancellation() {
        let dir = crate::test_dir::tempdir().unwrap();
        let root = dir.path().join("drop");
        let album = root.join("A/Disc 2");
        let hidden = root.join(".hidden");
        let external = dir.path().join("outside");
        for path in [&album, &hidden, &external] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::write(hidden.join("music.dsf"), []).unwrap();
        std::fs::write(external.join("outside.dsf"), []).unwrap();
        std::fs::write(album.join("._side.dsf"), []).unwrap();
        std::os::unix::fs::symlink(&root, album.join("loop")).unwrap();
        std::os::unix::fs::symlink(&external, album.join("linked")).unwrap();
        let selection = [root.to_str().unwrap()];
        let cancel = AtomicBool::new(false);
        assert!(
            import(&selection, &cancel)
                .unwrap_err()
                .to_string()
                .contains("No supported tracks")
        );
        let first = album.join("a.FlAc");
        let next = album.join("z.Dff");
        std::fs::write(&next, []).unwrap();
        std::fs::write(&first, []).unwrap();
        let tracks = import(
            &[
                selection[0],
                first.to_str().unwrap(),
                album.to_str().unwrap(),
            ],
            &cancel,
        )
        .unwrap();
        assert_eq!(
            tracks,
            [
                TrackRef::file(first.canonicalize().unwrap()),
                TrackRef::file(next.canonicalize().unwrap())
            ]
        );
        cancel.store(true, Ordering::Release);
        assert!(
            import(&selection, &cancel)
                .unwrap_err()
                .is::<crate::player::PlaybackCancelled>()
        );
    }

    #[test]
    fn nested_cue_targets_only_its_own_recording_in_either_selection_order() {
        let dir = crate::test_dir::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let disc = root.join("Disc2");
        std::fs::create_dir(&disc).unwrap();
        let first = root.join("01.dsf");
        let second = disc.join("01.dsf");
        std::fs::write(&first, []).unwrap();
        std::fs::write(&second, []).unwrap();
        let cue = root.join("Disc2.cue");
        std::fs::write(
            &cue,
            "FILE \"Disc2/01.dsf\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n",
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let first_ref = TrackRef::file(first.clone());
        assert_eq!(
            import(&[first.to_str().unwrap()], &cancel).unwrap(),
            std::slice::from_ref(&first_ref)
        );
        let root = root.to_str().unwrap();
        let disc = disc.to_str().unwrap();
        for selection in [[root, disc], [disc, root]] {
            let found = import(&selection, &cancel).unwrap();
            assert_eq!(found.len(), 2);
            assert!(found.contains(&first_ref));
            assert!(found.contains(&TrackRef::of_disc(cue.clone(), 1)));
        }
    }

    #[test]
    fn folder_and_explicit_cue_list_each_track_once() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("Album/CD 1");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("side.dsf"), []).unwrap();
        let cue = path.join("side.cue");
        std::fs::write(&cue, "FILE \"side.dsf\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 01:00:00\n").unwrap();
        std::fs::write(path.join("notes.txt"), []).unwrap();
        let tracks = import(
            &[
                dir.path().to_str().unwrap(),
                path.to_str().unwrap(),
                cue.to_str().unwrap(),
            ],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            tracks.iter().map(|t| t.number).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    #[test]
    fn changing_policy_keeps_the_same_output_worker() {
        let mut bridge = Bridge {
            tracks: vec![TrackRef::file("absent-mode-test.dsf".into())],
            engine: Some(crate::player::tests::offline_engine()),
            uid: "absent".into(),
            ..Bridge::default()
        };
        assert!(
            bridge
                .request(&["START", "absent", "0", "0", "invalid"])
                .is_err()
        );
        // Re-resolving this synthetic UID would fail before the load.
        for token in [
            Some("native-only"),
            None,
            Some("dop-only"),
            Some("native-only"),
            Some("dop-only"),
            None,
        ] {
            let mut command = vec!["START", "absent", "0", "0"];
            command.extend(token);
            assert_eq!(bridge.request(&command).unwrap(), ["PENDING"]);
            bridge.request(&["STOP"]).unwrap();
        }
        bridge.shutdown().unwrap();
    }

    #[test]
    fn pending_album_can_be_replaced_without_replaying_its_reply() {
        let engine = crate::player::tests::offline_engine();
        let (sender, old) = std::sync::mpsc::channel();
        let mut bridge = Bridge {
            uid: "dac".into(),
            engine: Some(engine),
            pending: Some(old),
            ..Bridge::default()
        };
        assert_eq!(
            bridge
                .request(&["START_QUEUE", "dac", "missing-new.dsf", ""])
                .unwrap(),
            ["PENDING"]
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let status = bridge.request(&["START_STATUS"]).unwrap();
            if status[0] == "STATUS" {
                assert!(status[9].contains("missing-new.dsf"));
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(crate::player::PARK);
        }
        assert!(sender.send(()).is_err());
        bridge.shutdown().unwrap();
    }

    #[test]
    fn replacement_start_validates_output_and_queue_before_changing_tracks() {
        let mut bridge = Bridge {
            uid: "dac".into(),
            ..Bridge::default()
        };
        bridge.request(&["QUEUE", "/old.dsf", "", ""]).unwrap();
        let before = bridge.tracks.clone();
        for command in [
            &["START_QUEUE", "dac"][..],
            &["START_QUEUE", "dac", "/incomplete"],
            &["START_QUEUE", "dac", "/a.iso", "1", "/b.iso", "bad"],
            &["START_QUEUE", "other", "/a.iso", "1"],
            &["START_QUEUE", "dac", "/no-worker.dsf", ""],
        ] {
            assert!(bridge.request(command).is_err());
            assert_eq!(bridge.tracks, before);
            assert!(bridge.pending.is_none());
        }
    }

    #[test]
    fn replacement_tracks_keep_order_and_repeated_occurrences() {
        let tracks = track_pairs(&["/side.iso", "2", "/x.dsf", "", "/side.iso", "2"]).unwrap();
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0], tracks[2]);
        assert_eq!(tracks[0].number, Some(2));
        assert_eq!(tracks[1].number, None);
    }

    #[test]
    fn queue_edits_identify_each_occurrence_and_reject_stale_indices_atomically() {
        let mut bridge = Bridge::default();
        bridge
            .request(&[
                "QUEUE",
                "/side.iso",
                "1",
                "",
                "/side.iso",
                "2",
                "",
                "/side.iso",
                "1",
                "",
            ])
            .unwrap();
        bridge
            .request(&["QUEUE", "/side.iso", "1", "2", "/side.iso", "2", "1"])
            .unwrap();
        let before = bridge.tracks.clone();
        assert!(
            bridge
                .request(&["QUEUE", "/side.iso", "1", "0", "/wrong.dsf", "", "1"])
                .is_err()
        );
        assert!(
            bridge
                .request(&["QUEUE", "/side.iso", "1", "0", "/side.iso", "1", "0"])
                .is_err()
        );
        assert_eq!(bridge.tracks, before);
        assert!(
            bridge
                .request(&["IMPORT", "/missing/dsd-player-test-file"])
                .is_err()
        );
        assert_eq!(bridge.tracks, before);
        bridge.request(&["QUEUE"]).unwrap();
        assert!(bridge.tracks.is_empty());
    }
}
