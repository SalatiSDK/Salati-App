//! One lazy audio worker. Loading and decoding never run on the UI thread.
use crate::services::sounds::SoundChoice;
use std::{
    error::Error,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};
use windows::{
    Devices::Enumeration::DeviceInformation,
    Foundation::TypedEventHandler,
    Media::Devices::MediaDevice,
    Media::{Core::MediaSource, Playback::MediaPlayer},
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
    core::HSTRING,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioError {
    Muted,
    PlaybackRejected,
    FileUnavailable,
    WorkerUnavailable,
    OutputUnavailable,
}
impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Muted => "Sound is muted",
            Self::PlaybackRejected => "Audio decoding or playback failed",
            Self::FileUnavailable => "The selected recording could not be loaded",
            Self::WorkerUnavailable => "Audio worker unavailable",
            Self::OutputUnavailable => "The selected audio output is unavailable",
        })
    }
}
impl Error for AudioError {}
pub type Reporter = Arc<dyn Fn(u64, Result<(), AudioError>) + Send + Sync>;
enum Command {
    Play(u64, SoundChoice, u8, Option<String>),
    Volume(u8),
    Stop,
    Ended(u64),
    Shutdown,
    #[cfg(any(debug_assertions, feature = "development-preview"))]
    Inspect(mpsc::Sender<Option<(f64, bool)>>),
    #[cfg(any(debug_assertions, feature = "development-preview"))]
    InspectOutput(mpsc::Sender<Option<String>>),
}
struct Worker {
    sender: mpsc::Sender<Command>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.sender.send(Command::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
pub struct SoundPlayer {
    muted: bool,
    volume: u8,
    output: Option<String>,
    active: Arc<AtomicU64>,
    reporter: Reporter,
    completed: Arc<dyn Fn(u64) + Send + Sync>,
    worker: Option<Worker>,
}
impl Default for SoundPlayer {
    fn default() -> Self {
        Self {
            muted: false,
            volume: 70,
            output: None,
            active: Arc::new(AtomicU64::new(0)),
            reporter: Arc::new(|_, _| {}),
            completed: Arc::new(|_| {}),
            worker: None,
        }
    }
}
impl SoundPlayer {
    pub fn is_muted(&self) -> bool {
        self.muted
    }
    pub fn active_generation(&self) -> Arc<AtomicU64> {
        self.active.clone()
    }
    pub fn set_reporter(&mut self, reporter: Reporter) {
        self.reporter = reporter;
    }
    pub fn set_completion_reporter(&mut self, reporter: Arc<dyn Fn(u64) + Send + Sync>) {
        self.completed = reporter;
    }
    pub fn set_muted(&mut self, muted: bool) {
        if muted && !self.muted {
            self.stop();
        }
        self.muted = muted;
    }
    pub fn set_volume(&mut self, volume: u8) {
        let value = volume.min(100);
        if value == self.volume {
            return;
        }
        self.volume = value;
        if let Some(worker) = &self.worker {
            let _ = worker.sender.send(Command::Volume(value));
        }
    }
    /// Route only this player; never change Windows' default device or mixer.
    pub fn set_output(&mut self, output: Option<String>) {
        if self.output != output {
            self.stop();
            self.output = output;
        }
    }
    pub fn play_preview(&mut self) -> Result<(), AudioError> {
        self.play(SoundChoice::default())
    }
    pub fn play(&mut self, sound: SoundChoice) -> Result<(), AudioError> {
        if self.muted {
            return Err(AudioError::Muted);
        }
        let generation = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        if self.worker.is_none() {
            self.worker = Some(spawn(
                self.active.clone(),
                self.reporter.clone(),
                self.completed.clone(),
            ));
        }
        self.worker
            .as_ref()
            .expect("Worker created")
            .sender
            .send(Command::Play(
                generation,
                sound,
                self.volume,
                self.output.clone(),
            ))
            .map_err(|_| AudioError::WorkerUnavailable)
    }
    pub fn stop(&mut self) {
        let generation = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(worker) = &self.worker {
            let _ = worker.sender.send(Command::Stop);
        }
        (self.completed)(generation); // Also covers mute and output changes.
    }
}
impl Drop for SoundPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}
/// Embedded recordings: decoding never depends on the install folder or CWD.
fn source(sound: SoundChoice) -> Result<MediaSource, AudioError> {
    let make = || -> windows::core::Result<MediaSource> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(sound.bytes())?;
        writer.StoreAsync()?.join()?;
        writer.DetachStream()?;
        stream.Seek(0)?;
        MediaSource::CreateFromStream(&stream, &HSTRING::from("audio/mpeg"))
    };
    make().map_err(|_| AudioError::FileUnavailable)
}
fn close(player: &mut Option<MediaPlayer>) {
    if let Some(player) = player.take() {
        let _ = player.Pause();
        let _ = player.Close();
    }
}
fn spawn(
    active: Arc<AtomicU64>,
    report: Reporter,
    completed: Arc<dyn Fn(u64) + Send + Sync>,
) -> Worker {
    let (sender, receiver) = mpsc::channel();
    let event_sender = sender.clone();
    let handle = thread::spawn(move || {
        let apartment = super::winrt::initialize();
        let mut player = None;
        while let Ok(command) = receiver.recv() {
            match command {
                Command::Play(generation, sound, volume, output) => {
                    close(&mut player);
                    if active.load(Ordering::SeqCst) != generation {
                        continue;
                    }
                    let result = (|| -> Result<Option<MediaPlayer>, AudioError> {
                        apartment
                            .as_ref()
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        let source = source(sound)?;
                        if active.load(Ordering::SeqCst) != generation {
                            return Ok(None);
                        }
                        let media = MediaPlayer::new().map_err(|_| AudioError::PlaybackRejected)?;
                        if let Some(id) = output {
                            let device = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))
                                .and_then(|op| op.join())
                                .map_err(|_| AudioError::OutputUnavailable)?;
                            if !device
                                .IsEnabled()
                                .map_err(|_| AudioError::OutputUnavailable)?
                            {
                                return Err(AudioError::OutputUnavailable);
                            }
                            media
                                .SetAudioDevice(&device)
                                .map_err(|_| AudioError::OutputUnavailable)?;
                        }
                        media
                            .SetAutoPlay(false)
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        media
                            .CommandManager()
                            .and_then(|m| m.SetIsEnabled(false))
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        media
                            .SetVolume(f64::from(volume) / 100.0)
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        let opened = report.clone();
                        let latest = active.clone();
                        media
                            .MediaOpened(&TypedEventHandler::new(move |_, _| {
                                if latest.load(Ordering::SeqCst) == generation {
                                    opened(generation, Ok(()));
                                }
                                Ok(())
                            }))
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        let events = event_sender.clone();
                        media
                            .MediaEnded(&TypedEventHandler::new(move |_, _| {
                                let _ = events.send(Command::Ended(generation));
                                Ok(())
                            }))
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        let events = event_sender.clone();
                        let failures = report.clone();
                        let latest = active.clone();
                        media
                            .MediaFailed(&TypedEventHandler::new(move |_, _| {
                                if latest.load(Ordering::SeqCst) == generation {
                                    failures(generation, Err(AudioError::PlaybackRejected));
                                }
                                let _ = events.send(Command::Ended(generation));
                                Ok(())
                            }))
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        media
                            .SetSource(&source)
                            .map_err(|_| AudioError::PlaybackRejected)?;
                        if active.load(Ordering::SeqCst) != generation {
                            let _ = media.Close();
                            return Ok(None);
                        }
                        media.Play().map_err(|_| AudioError::PlaybackRejected)?;
                        Ok(Some(media))
                    })();
                    match result {
                        Ok(media) => player = media,
                        Err(error) => {
                            if active.load(Ordering::SeqCst) == generation {
                                report(generation, Err(error));
                            }
                        }
                    }
                }
                Command::Volume(volume) => {
                    if let Some(media) = &player
                        && media.SetVolume(f64::from(volume) / 100.0).is_err()
                    {
                        close(&mut player);
                        report(
                            active.load(Ordering::SeqCst),
                            Err(AudioError::PlaybackRejected),
                        );
                    }
                }
                Command::Stop => close(&mut player),
                Command::Ended(generation) => {
                    if active.load(Ordering::SeqCst) == generation {
                        close(&mut player);
                        completed(generation);
                    }
                }
                #[cfg(any(debug_assertions, feature = "development-preview"))]
                Command::Inspect(reply) => {
                    let value = player.as_ref().and_then(|media| {
                        Some((
                            media.Volume().ok()?,
                            media.PlaybackSession().ok()?.PlaybackState().ok()?
                                == windows::Media::Playback::MediaPlaybackState::Playing,
                        ))
                    });
                    let _ = reply.send(value);
                }
                #[cfg(any(debug_assertions, feature = "development-preview"))]
                Command::InspectOutput(reply) => {
                    let value = player
                        .as_ref()
                        .and_then(|p| p.AudioDevice().ok()?.Id().ok())
                        .map(|id| id.to_string());
                    let _ = reply.send(value);
                }
                Command::Shutdown => break,
            }
        }
        close(&mut player);
    });
    Worker {
        sender,
        handle: Some(handle),
    }
}
/// Explicit silent QA: opens local files, checks real session state, then stops.
#[cfg(any(debug_assertions, feature = "development-preview"))]
pub fn verify_local_catalog() -> Result<(), Box<dyn Error>> {
    use std::time::Duration;
    let (reports, receive) = mpsc::channel();
    let mut player = SoundPlayer::default();
    player.set_reporter(Arc::new(move |generation, result| {
        let _ = reports.send((generation, result));
    }));
    player.set_volume(0);
    let inspect = |player: &SoundPlayer| -> Result<Option<(f64, bool)>, Box<dyn Error>> {
        let (send, reply) = mpsc::channel();
        player
            .worker
            .as_ref()
            .ok_or("Audio worker missing")?
            .sender
            .send(Command::Inspect(send))?;
        Ok(reply.recv_timeout(Duration::from_secs(3))?)
    };
    for sound in SoundChoice::ALL {
        player.play(sound)?;
        let (generation, result) = receive.recv_timeout(Duration::from_secs(8))?;
        result?;
        if generation != player.active.load(Ordering::SeqCst) {
            return Err("Stale audio completion".into());
        }
        let mut playing = false;
        for _ in 0..30 {
            if inspect(&player)? == Some((0.0, true)) {
                playing = true;
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        if !playing {
            return Err(format!("Silent decoded session did not play: {sound:?}").into());
        }
        player.stop();
        if inspect(&player)?.is_some() {
            return Err("Stopped session retained".into());
        }
        println!("Decoded, volume=0, playing, stopped: {sound:?}");
    }
    player.play(SoundChoice::YaserFaylakawi)?;
    player.stop();
    if inspect(&player)?.is_some() {
        return Err("Stopped request started late".into());
    }
    Ok(())
}

/// On-demand enumeration on a background thread, not on the clock or render path.
pub fn available_outputs() -> Result<Vec<(String, String)>, Box<dyn Error>> {
    super::winrt::initialize()?;
    let selector = MediaDevice::GetAudioRenderSelector()?;
    let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()?;
    let mut result = Vec::new();
    for i in 0..devices.Size()?.min(128) {
        let device = devices.GetAt(i)?;
        if device.IsEnabled()? {
            result.push((device.Id()?.to_string(), device.Name()?.to_string()));
        }
    }
    result.sort_by(|a, b| a.1.cmp(&b.1));
    result.dedup_by(|a, b| a.0 == b.0);
    Ok(result)
}

/// Identity of the device behind the system default, if there is one.
pub fn default_output() -> Option<String> {
    use windows::Media::Devices::AudioDeviceRole;
    super::winrt::initialize().ok()?;
    let id = MediaDevice::GetDefaultAudioRenderId(AudioDeviceRole::Default).ok()?;
    (!id.is_empty()).then(|| id.to_string())
}

#[cfg(any(debug_assertions, feature = "development-preview"))]
pub fn verify_output_routing() -> Result<(), Box<dyn Error>> {
    use std::time::Duration;
    let outputs = available_outputs()?;
    let (id, _) = outputs
        .first()
        .ok_or("No enabled output available for native QA")?;
    let (send, receive) = mpsc::channel();
    let mut player = SoundPlayer::default();
    player.set_volume(0);
    player.set_reporter(Arc::new(move |generation, result| {
        let _ = send.send((generation, result));
    }));
    player.set_output(Some(id.clone()));
    player.play_preview()?;
    receive.recv_timeout(Duration::from_secs(8))?.1?;
    let (send, receive_output) = mpsc::channel();
    player
        .worker
        .as_ref()
        .unwrap()
        .sender
        .send(Command::InspectOutput(send))?;
    assert_eq!(
        receive_output.recv_timeout(Duration::from_secs(3))?,
        Some(id.clone())
    );
    player.stop();
    player.set_output(Some("salati-intentionally-missing-output".into()));
    player.play_preview()?;
    assert_eq!(
        receive.recv_timeout(Duration::from_secs(8))?.1,
        Err(AudioError::OutputUnavailable)
    );
    println!(
        "Output enumeration: {} enabled; explicit route verified at volume 0; unavailable route rejected without fallback",
        outputs.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mute_volume_and_stop_do_not_create_a_decoder_when_idle() {
        let mut player = SoundPlayer::default();
        player.set_volume(150);
        assert_eq!(player.volume, 100);
        player.set_muted(true);
        assert_eq!(
            player.play(SoundChoice::YaserFaylakawi),
            Err(AudioError::Muted)
        );
        player.set_volume(0);
        player.stop();
        assert!(player.worker.is_none());
        player.set_muted(false);
        assert!(!player.is_muted());
    }
}
