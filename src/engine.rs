use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::output::hal::Volume;
use crate::player::{
    DeviceInfo, DsdMode, PlayOptions, Playback, Progress, SeekPosition, Target, TrackInfo,
};
use crate::reader::TrackRef;

const POLL: Duration = Duration::from_millis(20);
/// How long the worker waits for a command when there is nothing playing to watch.
const IDLE: Duration = Duration::from_millis(100);

#[derive(Debug)]
enum Command {
    Load {
        token: Arc<AtomicBool>,
        tracks: Vec<TrackRef>,
        index: usize,
        seconds: f64,
        mode: Option<DsdMode>,
    },
    EditQueue {
        tracks: Vec<TrackRef>,
        previous: Vec<Option<usize>>,
    },
    InsertNext(Vec<TrackRef>, Sender<usize>),
    Repeat(Repeat),
    Toggle,
    PauseToggle,
    Stop(Arc<AtomicBool>),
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
    cancel: Mutex<Arc<AtomicBool>>,
    worker: Option<thread::JoinHandle<anyhow::Result<()>>>,
}

impl Engine {
    pub fn spawn(target: Target, options: PlayOptions) -> Self {
        let (commands, receiver) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let published = Arc::clone(&status);
        // The worker is built on its own thread because a live session owns either the Core
        // Audio callback context or the USB device, neither of which travels between threads.
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let worker = thread::spawn(move || {
            Worker {
                target,
                options,
                status: published,
                commands: receiver,
                session: None,
                stop,
                playlist: Vec::new(),
                index: 0,
                repeat: Repeat::Off,
                handback_error: None,
            }
            .run()
        });
        Self {
            commands,
            status,
            cancel: Mutex::new(cancel),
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
    #[cfg(test)]
    pub fn synchronized_status(&self) -> anyhow::Result<Status> {
        self.wait_status(&AtomicBool::new(false))
    }

    // A queued Stop or Quit must reach a blocked worker even while the v1
    // caller is waiting for an earlier command's acknowledgement.
    fn wait<T>(&self, reply: Receiver<T>, interrupt: &AtomicBool) -> anyhow::Result<T> {
        loop {
            if interrupt.load(Ordering::Acquire) {
                self.cancel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .store(true, Ordering::Release);
                return Ok(reply.recv()?);
            }
            match reply.recv_timeout(crate::player::PARK) {
                Ok(value) => return Ok(value),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(err) => return Err(err.into()),
            }
        }
    }

    pub fn wait_status(&self, interrupt: &AtomicBool) -> anyhow::Result<Status> {
        self.wait(self.barrier()?, interrupt)?;
        Ok(self.status())
    }

    pub fn barrier(&self) -> anyhow::Result<Receiver<()>> {
        let (tx, rx) = channel();
        self.commands
            .send(Command::Barrier(tx))
            .map_err(|_| anyhow::anyhow!("playback worker exited"))?;
        Ok(rx)
    }

    pub fn load(&self, tracks: Vec<TrackRef>, index: usize) {
        self.load_at(tracks, index, 0.0, None);
    }

    pub fn load_at(
        &self,
        tracks: Vec<TrackRef>,
        index: usize,
        seconds: f64,
        mode: Option<DsdMode>,
    ) {
        let mut token = self.cancel.lock().unwrap_or_else(|e| e.into_inner());
        token.store(true, Ordering::Release);
        *token = Arc::new(AtomicBool::new(false));
        self.send(Command::Load {
            token: Arc::clone(&token),
            tracks,
            index,
            seconds,
            mode,
        });
    }

    pub fn insert_next(
        &self,
        tracks: Vec<TrackRef>,
        interrupt: &AtomicBool,
    ) -> anyhow::Result<usize> {
        let (send, receive) = channel();
        self.commands
            .send(Command::InsertNext(tracks, send))
            .map_err(|_| anyhow::anyhow!("playback worker exited"))?;
        self.wait(receive, interrupt)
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
        let mut token = self.cancel.lock().unwrap_or_else(|e| e.into_inner());
        token.store(true, Ordering::Release);
        *token = Arc::new(AtomicBool::new(false));
        self.send(Command::Stop(Arc::clone(&token)));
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

    pub fn shutdown(&mut self) -> anyhow::Result<()> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        self.cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store(true, Ordering::Release);
        self.send(Command::Quit);
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("playback worker panicked"))?
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Err(error) = self.shutdown() {
            tracing::warn!("{error:#}");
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
    handback_error: Option<String>,
}

impl Worker {
    fn run(mut self) -> anyhow::Result<()> {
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
        let cleanup = self.finish_playback();
        crate::player::with_handback(
            self.handback_error
                .map_or(Ok(()), |message| Err(anyhow::anyhow!(message))),
            cleanup,
        )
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
            self.fail_playback(error);
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Load {
                token,
                tracks,
                index,
                seconds,
                mode,
            } => {
                // START sets policy atomically with the load. Queue replacement
                // and automatic progression keep the policy of the current run.
                if let Some(mode) = mode {
                    self.options.dsd_mode = mode;
                }
                self.stop = token;
                self.playlist = tracks;
                crate::diagnostics::handover::record(format_args!(
                    "load replacing={}",
                    self.session.is_some()
                ));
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
                let index = self
                    .session
                    .as_ref()
                    .map_or(0, |session| session.insertion_index() + 1);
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
            Command::Stop(next) => {
                if self.session.is_some() {
                    crate::diagnostics::handover::record(format_args!("stop_requested"));
                }
                self.stop_playback();
                self.stop = next;
            }
            Command::Skip(delta) => {
                let next = self.index as i32 + delta;
                if next >= 0 && (next as usize) < self.playlist.len() {
                    self.start(next as usize);
                }
            }
            Command::Seek {
                position,
                expected_index,
            } => self.seek(position, expected_index),
            Command::Volume(decibels) => self.set_volume(decibels),
            Command::Barrier(done) => {
                self.publish();
                let _ = done.send(());
            }
            Command::Quit => {}
        }
    }

    /// Move within the current track. Nothing playing has no position to move.
    fn seek(&mut self, position: SeekPosition, expected_index: Option<usize>) {
        let Some(session) = &self.session else {
            return;
        };
        if let Err(error) = session.seek(position, expected_index) {
            self.fail_playback(error);
        }
    }

    /// Move the device's volume, saying so when the device has none to move.
    fn set_volume(&mut self, decibels: f32) {
        match self.target.adjust_volume(decibels) {
            Ok(_) => self.set_error(None),
            Err(error) => self.record_failure(error),
        }
    }

    /// Play the track at `index`, replacing whatever is playing now.
    fn start(&mut self, index: usize) {
        self.start_at(index, 0.0);
    }

    fn start_at(&mut self, index: usize, seconds: f64) {
        self.handback_error = None;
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
            Err(error) if error.is::<crate::player::PlaybackCancelled>() => {}
            Err(error) => {
                self.record_failure(error.context(track.map(TrackRef::label).unwrap_or_default()))
            }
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
            // Joining the reader normally supplies a more specific error.
            let error = self
                .finish_playback()
                .err()
                .unwrap_or_else(|| anyhow::anyhow!("audio reader exited"));
            self.record_failure(error);
            return true;
        }
        let Some(reason) = self.session.as_ref().and_then(Playback::failure) else {
            return false;
        };
        self.fail_playback(anyhow::anyhow!(reason));
        true
    }

    fn finish_playback(&mut self) -> anyhow::Result<()> {
        let playback = self
            .session
            .take()
            .map_or(Ok(()), |s| s.finish(&mut self.target));
        crate::player::with_handback(playback, self.target.release_dac())
    }

    fn stop_playback(&mut self) {
        if let Err(error) = self.finish_playback() {
            self.record_failure(error);
        }
    }

    fn record_failure(&mut self, error: anyhow::Error) {
        let message = format!("{error:#}");
        if error.is::<crate::output::usb::device::HandbackFailure>()
            || error.is::<crate::output::stream::CleanupFailure>()
        {
            self.handback_error = Some(message.clone());
        }
        crate::diagnostics::report("playback", &message);
        self.set_error(Some(message));
    }

    fn fail_playback(&mut self, error: anyhow::Error) {
        if error.is::<crate::player::PlaybackCancelled>() {
            self.stop_playback();
            return;
        }
        let result = crate::player::with_handback::<()>(Err(error), self.finish_playback());
        self.record_failure(result.unwrap_err());
    }

    fn set_error(&self, error: Option<String>) {
        self.status
            .lock()
            .unwrap_or_else(|guard| guard.into_inner())
            .error = error;
    }

    fn publish(&self) {
        let mut next = Status {
            playlist_len: self.playlist.len(),
            index: self.index,
            volume: self.target.volume(),
            ..Status::default()
        };
        if let Some(session) = &self.session {
            let (segment, progress) = session.snapshot();
            let paused = session.is_paused();
            let device = session.device();
            let track = self.playlist.get(segment.index);
            if let Some(track) = track {
                crate::diagnostics::observe(
                    track,
                    segment.index,
                    &segment.info,
                    &device,
                    progress,
                    paused,
                    session.refill_sample(),
                );
            }
            next.state = if paused {
                State::Paused
            } else {
                State::Playing
            };
            next.index = segment.index;
            next.track_ref = track.cloned();
            next.track = Some(segment.info);
            next.joins = session.joins();
            next.device = Some(device);
            next.progress = progress;
        } else {
            crate::diagnostics::stopped();
        }
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|guard| guard.into_inner());
        next.error = status.error.take();
        *status = next;
    }
}

/// A successful handoff may carry a USB claim across tracks. Both finishing the old
/// session and opening its successor can fail after depositing a claim on the target.
fn transition<T, S>(
    target: &mut T,
    change: impl FnOnce(&mut T) -> anyhow::Result<S>,
    release: impl FnOnce(&mut T) -> anyhow::Result<()>,
) -> anyhow::Result<S> {
    let result = change(target);
    if result.is_err() {
        return crate::player::with_handback(result, release(target));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::transition;

    #[test]
    fn core_audio_release_failure_survives_stopped_status_and_quit() {
        use super::*;
        use crate::output::stream::lifecycle_tests::simulated_restore_failure;
        let (sender, commands) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let mut worker = Worker {
            target: crate::player::tests::offline_target(),
            options: PlayOptions {
                dsd_mode: crate::player::DsdMode::Automatic,
                exclusive: true,
                buffer_ms: None,
                buffer_frames: None,
            },
            status: status.clone(),
            commands,
            session: None,
            stop: Arc::default(),
            playlist: vec![],
            index: 0,
            repeat: Repeat::Off,
            handback_error: None,
        };
        let failure = simulated_restore_failure();
        worker.record_failure(
            crate::player::with_handback::<()>(Err(anyhow::anyhow!("playback failed")), failure)
                .unwrap_err(),
        );
        worker.handle(Command::Stop(Arc::default()));
        worker.publish();
        let snapshot = status.lock().unwrap().clone();
        assert_eq!(snapshot.state, State::Stopped);
        let message = snapshot.error.unwrap();
        assert!(
            message.contains("playback failed")
                && message.contains("device disconnected during restore")
        );
        sender.send(Command::Quit).unwrap();
        assert_eq!(format!("{:#}", worker.run().unwrap_err()), message);
    }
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
                Ok(())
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
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(held, Some("same DAC"));
    }
}
