use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::output::hal::Volume;
use crate::player::{DeviceInfo, PlayOptions, Playback, Progress, SeekPosition, Target, TrackInfo};
use crate::reader::TrackRef;

const POLL: Duration = Duration::from_millis(20);
/// How long the worker waits for a command when there is nothing playing to watch.
const IDLE: Duration = Duration::from_millis(100);

#[derive(Debug)]
enum Command {
    Load {
        tracks: Vec<TrackRef>,
        index: usize,
        seconds: f64,
    },
    EditQueue {
        tracks: Vec<TrackRef>,
        previous: Vec<Option<usize>>,
    },
    InsertNext(Vec<TrackRef>, Sender<usize>),
    Repeat(Repeat),
    Toggle,
    PauseToggle,
    Stop,
    Skip(i32),
    Seek {
        position: SeekPosition,
        expected_index: Option<usize>,
    },
    Volume(f32),
    Barrier(Sender<()>),
    Quit,
}

#[derive(Debug, Clone, Copy, Default)]
pub enum Repeat {
    #[default]
    Off,
    Track,
    Queue,
}

impl Repeat {
    pub(crate) fn next(self, index: usize, len: usize) -> Option<usize> {
        match self {
            Self::Track if index < len => Some(index),
            _ if index + 1 < len => Some(index + 1),
            Self::Queue if len > 0 => Some(0),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Stopped,
    Playing,
    Paused,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Playing => "playing",
            Self::Paused => "paused",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Stopped => "■",
            Self::Playing => "▶",
            Self::Paused => "❙❙",
        }
    }
}

/// Everything the view draws, republished by the worker on every tick.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub state: State,
    pub track_ref: Option<TrackRef>,
    pub track: Option<TrackInfo>,
    pub device: Option<DeviceInfo>,
    pub progress: Progress,
    pub playlist_len: usize,
    pub index: usize,
    pub error: Option<String>,
    pub joins: u64,
    /// The device's own volume, which macOS drives whether or not anything is playing.
    pub volume: Option<Volume>,
}

/// A playback worker on its own thread, so the audio path never waits on a redraw.
pub struct Engine {
    commands: Sender<Command>,
    status: Arc<Mutex<Status>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Engine {
    pub fn spawn(target: Target, options: PlayOptions) -> Self {
        let (commands, receiver) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let published = Arc::clone(&status);
        // The worker is built on its own thread because a live session owns either the Core
        // Audio callback context or the USB device, neither of which travels between threads.
        let worker = thread::spawn(move || {
            Worker {
                target,
                options,
                status: published,
                commands: receiver,
                session: None,
                stop: Arc::new(AtomicBool::new(false)),
                playlist: Vec::new(),
                index: 0,
                repeat: Repeat::Off,
            }
            .run();
        });
        Self {
            commands,
            status,
            worker: Some(worker),
        }
    }

    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Wait until all earlier transport commands have published their result.
    pub fn synchronized_status(&self) -> anyhow::Result<Status> {
        let (tx, rx) = channel();
        self.commands
            .send(Command::Barrier(tx))
            .map_err(|_| anyhow::anyhow!("playback worker exited"))?;
        rx.recv()?;
        Ok(self.status())
    }

    pub fn load(&self, tracks: Vec<TrackRef>, index: usize) {
        self.load_at(tracks, index, 0.0);
    }

    pub fn load_at(&self, tracks: Vec<TrackRef>, index: usize, seconds: f64) {
        self.send(Command::Load {
            tracks,
            index,
            seconds,
        });
    }

    pub fn insert_next(&self, tracks: Vec<TrackRef>) -> anyhow::Result<usize> {
        let (send, receive) = channel();
        self.commands
            .send(Command::InsertNext(tracks, send))
            .map_err(|_| anyhow::anyhow!("playback worker exited"))?;
        Ok(receive.recv()?)
    }

    pub fn set_repeat(&self, repeat: Repeat) {
        self.send(Command::Repeat(repeat));
    }

    /// The mapping identifies surviving occurrences even when a file appears twice.
    pub fn edit_queue(&self, tracks: Vec<TrackRef>, previous: Vec<Option<usize>>) {
        self.send(Command::EditQueue { tracks, previous });
    }

    pub fn toggle(&self) {
        self.send(Command::Toggle);
    }

    pub fn pause_toggle(&self) {
        self.send(Command::PauseToggle);
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    pub fn skip(&self, delta: i32) {
        self.send(Command::Skip(delta));
    }

    /// Move the play position by `delta` seconds within the current track.
    pub fn seek(&self, delta: f64) {
        self.send(Command::Seek {
            position: SeekPosition::Relative(delta),
            expected_index: None,
        });
    }

    /// Ignore a scrub when playback has already advanced to another track.
    pub fn seek_at(&self, index: usize, seconds: f64) {
        self.send(Command::Seek {
            position: SeekPosition::Absolute(seconds),
            expected_index: Some(index),
        });
    }

    /// Move the device's volume by `decibels`.
    pub fn volume(&self, decibels: f32) {
        self.send(Command::Volume(decibels));
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.send(Command::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Worker {
    target: Target,
    options: PlayOptions,
    status: Arc<Mutex<Status>>,
    commands: Receiver<Command>,
    session: Option<Playback>,
    stop: Arc<AtomicBool>,
    playlist: Vec<TrackRef>,
    index: usize,
    repeat: Repeat,
}

impl Worker {
    fn run(mut self) {
        loop {
            let timeout = if self.session.is_some() { POLL } else { IDLE };
            match self.commands.recv_timeout(timeout) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => {
                    self.sync_index();
                    self.handle(command);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.sync_index();
            if !self.end_if_stalled() {
                self.advance_if_complete();
            }
            self.publish();
        }
        self.stop_playback();
    }

    fn sync_index(&mut self) {
        if let Some(session) = &self.session {
            self.index = session.index();
        }
    }

    fn edit_session(&mut self, previous: &[Option<usize>]) {
        if let Some(session) = &self.session
            && let Err(error) = session.edit(&self.playlist, previous, self.repeat)
        {
            self.stop_playback();
            self.set_error(Some(format!("{error:#}")));
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Load {
                tracks,
                index,
                seconds,
            } => {
                self.playlist = tracks;
                self.start_at(index, seconds);
            }
            Command::EditQueue { tracks, previous } => {
                // Resolve against the actual playing index on the worker, as it may
                // have advanced while the user was editing the queue.
                if let Some(index) = previous.iter().position(|old| *old == Some(self.index)) {
                    self.index = index;
                } else {
                    self.stop_playback();
                    self.index = 0;
                }
                self.playlist = tracks;
                self.edit_session(&previous);
            }
            Command::InsertNext(tracks, reply) => {
                let index = if self.session.is_some() {
                    self.index + 1
                } else {
                    0
                };
                let mut previous: Vec<_> = (0..self.playlist.len()).map(Some).collect();
                previous.splice(index..index, std::iter::repeat_n(None, tracks.len()));
                self.playlist.splice(index..index, tracks);
                self.edit_session(&previous);
                let _ = reply.send(index);
            }
            Command::Repeat(repeat) => {
                self.repeat = repeat;
                self.edit_session(&(0..self.playlist.len()).map(Some).collect::<Vec<_>>());
            }
            Command::Toggle => match &self.session {
                Some(session) => session.set_paused(!session.is_paused()),
                None if !self.playlist.is_empty() => self.start(self.index),
                None => {}
            },
            Command::PauseToggle => {
                if let Some(session) = &self.session {
                    session.set_paused(!session.is_paused());
                }
            }
            Command::Stop => self.stop_playback(),
            Command::Skip(delta) => {
                let next = self.index as i32 + delta;
                if next >= 0 && (next as usize) < self.playlist.len() {
                    self.start(next as usize);
                }
            }
            Command::Seek {
                position,
                expected_index,
            } => {
                if expected_index.is_none_or(|index| index == self.index) {
                    self.seek(position);
                }
            }
            Command::Volume(decibels) => self.set_volume(decibels),
            Command::Barrier(done) => {
                self.publish();
                let _ = done.send(());
            }
            Command::Quit => {}
        }
    }

    /// Move within the current track. Nothing playing has no position to move.
    fn seek(&mut self, position: SeekPosition) {
        let Some(session) = &self.session else {
            return;
        };
        if let Err(error) = session.seek(position) {
            self.stop_playback();
            self.set_error(Some(format!("{error:#}")));
        }
    }

    /// Move the device's volume, saying so when the device has none to move.
    fn set_volume(&mut self, decibels: f32) {
        match self.target.adjust_volume(decibels) {
            Ok(_) => self.set_error(None),
            Err(error) => self.set_error(Some(format!("{error:#}"))),
        }
    }

    /// Play the track at `index`, replacing whatever is playing now.
    fn start(&mut self, index: usize) {
        self.start_at(index, 0.0);
    }

    fn start_at(&mut self, index: usize, seconds: f64) {
        let previous = self.session.take();
        let track = self.playlist.get(index);
        self.index = index;
        self.set_error(None);
        let result = transition(
            &mut self.target,
            |target| {
                if let Some(previous) = previous {
                    previous.finish(target)?;
                }
                anyhow::ensure!(track.is_some(), "no track selected");
                Playback::open_at(
                    &self.playlist,
                    index,
                    self.repeat,
                    target,
                    &self.options,
                    &self.stop,
                    seconds,
                )
            },
            Target::release_dac,
        );
        match result {
            Ok(session) => self.session = Some(session),
            Err(error) => self.set_error(Some(format!(
                "{}: {error:#}",
                track.map(TrackRef::label).unwrap_or_default()
            ))),
        }
    }

    /// Move to the next track once the current one has drained, and stop at the end.
    fn advance_if_complete(&mut self) {
        if !self.session.as_ref().is_some_and(Playback::is_complete) {
            return;
        }
        self.sync_index(); // the last buffer can complete after the previous poll
        if let Some(next) = self.repeat.next(self.index, self.playlist.len()) {
            self.start(next);
        } else {
            self.stop_playback();
        }
    }

    /// A dead engine ends playback with a reason, rather than leaving the transport saying
    /// "playing" over a counter that never moves and a DAC nothing will hand back.
    fn end_if_stalled(&mut self) -> bool {
        if self
            .session
            .as_ref()
            .is_some_and(Playback::reader_failed_and_drained)
        {
            self.set_error(Some("audio reader exited".into()));
            self.stop_playback(); // joining the reader supplies the underlying error
            return true;
        }
        let Some(reason) = self.session.as_ref().and_then(Playback::failure) else {
            return false;
        };
        self.stop_playback();
        self.set_error(Some(reason));
        true
    }

    /// End the current track, leaving a natively claimed DAC held for the next one.
    fn end_session(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        if let Err(error) = session.finish(&mut self.target) {
            self.set_error(Some(format!("{error:#}")));
        }
    }

    /// Stop playing altogether and give a natively claimed DAC back, so the rest of the
    /// system can use it again while nothing is playing.
    fn stop_playback(&mut self) {
        self.end_session();
        self.target.release_dac();
    }

    fn set_error(&self, error: Option<String>) {
        self.status
            .lock()
            .unwrap_or_else(|guard| guard.into_inner())
            .error = error;
    }

    fn publish(&self) {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|guard| guard.into_inner());
        status.playlist_len = self.playlist.len();
        status.index = self.index;
        status.volume = self.target.volume();
        let Some(session) = &self.session else {
            status.state = State::Stopped;
            status.progress = Progress::default();
            status.joins = 0;
            status.device = None;
            status.track = None;
            status.track_ref = None;
            return;
        };
        status.state = if session.is_paused() {
            State::Paused
        } else {
            State::Playing
        };
        let (segment, progress) = session.snapshot();
        status.index = segment.index;
        status.track_ref = self.playlist.get(segment.index).cloned();
        status.track = Some(segment.info);
        status.joins = session.joins();
        status.device = Some(session.device());
        status.progress = progress;
    }
}

/// A successful handoff may carry a USB claim across tracks. Both finishing the old
/// session and opening its successor can fail after depositing a claim on the target.
fn transition<T, S>(
    target: &mut T,
    change: impl FnOnce(&mut T) -> anyhow::Result<S>,
    release: impl FnOnce(&mut T),
) -> anyhow::Result<S> {
    let result = change(target);
    if result.is_err() {
        release(target);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::transition;
    #[test]
    fn repeat_policy_only_wraps_or_repeats_at_natural_completion() {
        use super::Repeat;
        assert_eq!(Repeat::Off.next(0, 2), Some(1));
        assert_eq!(Repeat::Off.next(1, 2), None);
        assert_eq!(Repeat::Track.next(0, 2), Some(0));
        assert_eq!(Repeat::Track.next(1, 2), Some(1));
        assert_eq!(Repeat::Queue.next(0, 2), Some(1));
        assert_eq!(Repeat::Queue.next(1, 2), Some(0));
        assert_eq!(Repeat::Queue.next(0, 0), None);
    }

    #[test]
    fn failed_next_track_releases_the_previous_native_claim() {
        let mut held = None;
        let result: anyhow::Result<()> = transition(
            &mut held,
            |held| {
                *held = Some("previous DAC"); // finish returned its claim to the target
                anyhow::bail!("next track could not open")
            },
            |held| {
                held.take();
            },
        );
        assert!(result.is_err());
        assert!(held.is_none());
    }

    #[test]
    fn successful_transition_can_reuse_the_claim() {
        let mut held = Some("same DAC");
        transition(
            &mut held,
            |_| Ok(()),
            |held| {
                held.take();
            },
        )
        .unwrap();
        assert_eq!(held, Some("same DAC"));
    }
}
