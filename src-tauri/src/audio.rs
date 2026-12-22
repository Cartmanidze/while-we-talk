use std::collections::VecDeque;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::{self, Receiver, Sender}};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::io::Write;
#[cfg(windows)]
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};
#[cfg(target_os = "linux")]
#[path = "audio_linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::enumerate_devices;
#[cfg(target_os = "linux")]
use linux::capture_device;

pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioSource { Microphone, System }

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice { pub id: String, pub name: String, pub is_default: bool }

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DeviceCatalog {
    pub microphones: Vec<AudioDevice>,
    pub loopbacks: Vec<AudioDevice>,
    /// The microphone the automatic choice uses. None: the system default.
    pub preferred_microphone: Option<String>,
    /// Name of the Bluetooth headset microphone that the automatic choice passed over.
    pub skipped_microphone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// Whatever the operating system uses right now. The capture follows later changes.
    Auto,
    /// One device chosen by the user. The capture waits for it while it is away.
    Fixed(String),
}

#[derive(Debug)]
pub struct AudioSegment {
    pub source: AudioSource,
    pub samples: Vec<f32>,
    /// Contemporaneous output for echo removal. Empty for system and single-source audio.
    pub playback: Vec<f32>,
    pub sample_rate: u32,
    pub started_at: Instant,
    pub speech_end: Instant,
    pub ready_at: Instant,
    pub unreliable: bool,
    /// The early copy this phrase is, plus flat silence: the text of that copy is the text of the phrase.
    pub early: Option<u64>,
}

/// A copy of a phrase taken during the pause after it, before the pause has closed the phrase.
/// The recogniser starts on it at once: if nothing else is heard, the text is ready when the phrase closes.
#[derive(Debug)]
pub struct EarlyCopy {
    /// Unique within the process. The closed phrase carries it if nothing but flat silence came after the copy.
    pub id: u64,
    pub source: AudioSource,
    pub samples: Vec<f32>,
    pub playback: Vec<f32>,
    /// When the pause closes the phrase if nothing else is heard.
    pub closes_at: Instant,
}

/// Longest phrase handed to the recogniser. Whisper reads up to 30 s at once.
pub const MAX_FRAMES: usize = SAMPLE_RATE as usize * 20;
const PRE_FRAMES: usize = SAMPLE_RATE as usize / 5;
const VOICE_THRESHOLD: f32 = 0.003;
// In quiet speech count syllables rising above the recent level. A steady fan or
// a change of noise floor alone must not supply the 200 ms required for a phrase.
const QUIET_VOICE_THRESHOLD: f32 = 0.0003;
const QUIET_RISE: f32 = 1.45;
/// A louder syllable begins a phrase the usual way: with PRE_FRAMES of sound before it…
const USUAL_VOICE_THRESHOLD: f32 = 0.0006;
const USUAL_RISE: f32 = 1.55;
/// …even if a fainter sound had begun the phrase this long before it, or less. A breath in front of ordinary
/// speech changes what Whisper writes.
const FAINT_LEAD: Duration = Duration::from_millis(200);
const LEVEL_FRAMES: usize = SAMPLE_RATE as usize * 120 / 1000;
// Once a phrase contains a clear voice, keep its original pause and early-copy timing.
const CLEAR_VOICE: f32 = VOICE_THRESHOLD * 4.0;
// Quiet speech does not always rise: a word can fade for a second without one sharp syllable. While a phrase is
// open, a quiet sound keeps it going if it stands this many times above the background of its source…
const HOLD_FLOOR_RISE: f32 = 3.0;
/// …and is at least this part of the mean loudness of the voiced blocks of the phrase.
const HOLD_VOICE_PART: f32 = 0.33;
/// The sound that held a phrase counts as its voice only if the phrase ends this much quieter than that sound
/// was. A fan that switched on never comes down, and never becomes a phrase.
const HELD_END_PART: f32 = 0.5;
/// The background of a source is its quietest stretch of this length…
const FLOOR_CHUNK_FRAMES: usize = SAMPLE_RATE as usize / 10;
/// …among the last this many: three seconds.
const FLOOR_CHUNKS: usize = 30;
/// Mean power up to this is digital silence. A source that plays nothing tells nothing about its noise.
const DIGITAL_SILENCE_POWER: f32 = 1e-10;
/// A microphone that heard this much clear voice in one phrase…
const CONFIDENT_FRAMES: usize = SAMPLE_RATE as usize / 5;
/// …weighs quiet sounds by the usual rules this long after its last clear block: next to a clear voice they are
/// rustle, keys and what is left of an echo. The sound of the computer has many voices and keeps no such memory.
const CONFIDENT_FOR: Duration = Duration::from_secs(120);
const QUIET_BOUNDARY_THRESHOLD: f32 = 0.0001; // -80 dBFS, well below the speech gate.
/// An early copy is taken after this long without a voice, all of it flat silence…
const EARLY_SILENCE: Duration = Duration::from_millis(250);
/// …and only while the pause still has this long to run: a later copy would not be decoded in time.
const EARLY_HEAD_START: Duration = Duration::from_millis(150);
/// Longer phrases close after a pause too short for a copy.
const EARLY_MAX_FRAMES: usize = SAMPLE_RATE as usize * 5;
/// The background of a phrase is its quietest stretch of this length.
const BACKGROUND_FRAMES: usize = SAMPLE_RATE as usize / 10;
/// Loudness is averaged over this long before it is compared with the background.
const FLAT_FRAMES: usize = SAMPLE_RATE as usize / 20;
/// Sound up to this many times the background is still the background.
const FLAT_FACTOR: f32 = 1.5;
/// Sound louder than this is never silence, whatever the background. Over a background near the voice gate
/// every faint word would otherwise pass for silence.
const FLAT_CEILING: f32 = VOICE_THRESHOLD / 2.0;
/// The sound kept before a voice enters the phrase in blocks of this length.
const PRE_BLOCK_FRAMES: usize = SAMPLE_RATE as usize / 100;
static EARLY_IDS: AtomicU64 = AtomicU64::new(0);
/// A phrase that reached MAX_FRAMES is split inside this tail, at its quietest moment.
const SPLIT_SEARCH_FRAMES: usize = SAMPLE_RATE as usize * 6;
const SPLIT_WINDOW_FRAMES: usize = SAMPLE_RATE as usize / 5;

/// Silence that ends a phrase. The longer the phrase, the shorter the pause it accepts, so
/// uninterrupted speech is cut where the speaker breathes instead of in the middle of a word.
fn closing_pause(frames: usize) -> Duration {
    Duration::from_millis(match frames / SAMPLE_RATE as usize { 0..=4 => 650, 5..=9 => 400, 10..=14 => 250, _ => 180 })
}

#[derive(Clone, Copy)]
struct AudioBlock {
    frames: usize,
    level: f32,
    voiced: bool,
    /// Not a voice by itself, but it kept the phrase going.
    held: bool,
}

/// The background of a stream: its quietest 100 ms among the last three seconds that hold any signal.
#[derive(Default)]
struct Floor {
    /// Mean power of each finished chunk, the oldest first.
    chunks: VecDeque<f32>,
    /// The chunk being filled.
    energy: f32,
    frames: usize,
}
impl Floor {
    fn push(&mut self, level: f32, frames: usize) {
        self.energy += level * level * frames as f32;
        self.frames += frames;
        if self.frames < FLOOR_CHUNK_FRAMES { return; }
        self.chunks.push_back(self.energy / self.frames as f32);
        (self.energy, self.frames) = (0.0, 0);
        if self.chunks.len() > FLOOR_CHUNKS { self.chunks.pop_front(); }
    }
    /// None before the first chunk: nothing is known yet. Zero when all that came was digital silence.
    fn level(&self) -> Option<f32> {
        if self.chunks.is_empty() { return None; }
        let quietest = self.chunks.iter().copied().filter(|power| *power > DIGITAL_SILENCE_POWER).reduce(f32::min);
        Some(quietest.map_or(0.0, f32::sqrt))
    }
}

// Keep a bounded, per-capture reference. A microphone phrase can finish before the
// matching system phrase, so use packets, not transcripts or completed segments.
#[derive(Clone, Default)]
struct Playback(Option<Arc<Mutex<Vec<OutputTrack>>>>);

struct OutputTrack {
    id: u64,
    end: Instant,
    pcm: VecDeque<f32>,
}

impl Playback {
    fn shared() -> Self { Self(Some(Arc::default())) }

    fn record(&self, id: u64, started: Instant, samples: &[f32]) {
        let Some(shared) = &self.0 else { return };
        let mut tracks = shared.lock().unwrap();
        let slot = tracks.iter().position(|t| t.id == id).unwrap_or_else(|| {
            // Windows can have two outputs at once (media and calls).
            if tracks.len() == 2 {
                let old = usize::from(tracks[1].end < tracks[0].end);
                tracks.remove(old);
            }
            tracks.push(OutputTrack { id, end: started, pcm: VecDeque::new() });
            tracks.len() - 1
        });
        let track = &mut tracks[slot];
        let gap = started.saturating_duration_since(track.end);
        const LIMIT: usize = MAX_FRAMES + SAMPLE_RATE as usize;
        // Loopback can stop supplying packets during silence. Ignore poll jitter.
        if gap > Duration::from_millis(60) {
            let missing = (gap.as_secs_f64() * SAMPLE_RATE as f64).round() as usize;
            if missing >= LIMIT { track.pcm.clear(); }
            else { track.pcm.extend(std::iter::repeat_n(0.0, missing)); }
        }
        track.end = started + frames_duration(samples.len());
        track.pcm.extend(samples);
        track.pcm.drain(..track.pcm.len().saturating_sub(LIMIT));
    }

    fn reference(&self, end: Instant, frames: usize) -> Vec<f32> {
        let Some(shared) = &self.0 else { return Vec::new() };
        // Search up to 650 ms into the past and allow 100 ms of relative clock skew.
        let len = frames + 12_000;
        let until = end + Duration::from_millis(100);
        let mut best = Vec::new();
        let mut energy = 0.0;
        for track in shared.lock().unwrap().iter() {
            let padding = (until.saturating_duration_since(track.end).as_secs_f64() * SAMPLE_RATE as f64).round() as usize;
            let trim = (track.end.saturating_duration_since(until).as_secs_f64() * SAMPLE_RATE as f64).round() as usize;
            let stop = track.pcm.len().saturating_sub(trim);
            let count = stop.min(len.saturating_sub(padding));
            if count == 0 { continue; }
            let span = stop-count..stop;
            let power = track.pcm.range(span.clone()).map(|x| x*x).sum::<f32>();
            if power <= energy { continue; }
            energy = power;
            best.clear();
            best.resize(len - padding - count, 0.0);
            best.extend(track.pcm.range(span).copied());
            best.resize(len, 0.0);
        }
        best
    }
}

struct Segmenter {
    source: AudioSource,
    playback: Playback,
    track_id: u64,
    pre: VecDeque<f32>,
    pre_end: Option<Instant>,
    samples: Vec<f32>,
    // Keep each decision: after a forced split the same background cannot be reconstructed.
    blocks: Vec<AudioBlock>,
    recent_level: Option<f32>,
    clear_voice: bool,
    /// When a sound too faint for a usual beginning began the phrase. None once a usual voice came.
    faint_start: Option<Instant>,
    started: Option<Instant>,
    last_voice: Option<Instant>,
    voiced_frames: usize,
    unreliable: bool,
    /// Whether early copies are taken at all: only where the recogniser is fast enough to use them.
    early_copies: bool,
    /// Loudness of the quietest stretch of the phrase so far. None: too little sound came before the voice
    /// to tell the background from the speech.
    background: Option<f32>,
    /// Frames of flat silence at the end of the phrase.
    flat_frames: usize,
    /// The early copy that is still the whole phrase, but for flat silence after it.
    early: Option<u64>,
    /// When the last block of the phrase ended.
    heard_until: Option<Instant>,
    /// The background of this source. It outlives phrases and starts anew after a gap in the stream.
    floor: Floor,
    /// Loudness of the voiced blocks of the phrase, summed frame by frame: their mean is the voice of the phrase.
    voiced_level: f32,
    /// The blocks that only held the phrase: their frames and their loudness, summed the same way.
    held_frames: usize,
    held_level: f32,
    /// Voiced frames with no pause between them long enough to close a short phrase: the run that goes on now,
    /// where its last block ended, and the longest run of the phrase. Without the hold each run would have been
    /// a phrase of its own.
    run_frames: usize,
    run_end: Option<Instant>,
    best_run: usize,
    /// Frames of clear voice in the phrase.
    clear_frames: usize,
    /// Until when this source keeps the usual rules for quiet sounds. Only a microphone follows it.
    confident_until: Option<Instant>,
}
impl Segmenter {
    fn new(source: AudioSource) -> Self {
        static TRACK_IDS: AtomicU64 = AtomicU64::new(0);
        Self { source, pre: VecDeque::with_capacity(PRE_FRAMES), pre_end: None, samples: Vec::new(), blocks: Vec::new(),
               playback: Playback::default(), track_id: TRACK_IDS.fetch_add(1, Ordering::Relaxed),
               recent_level: None, clear_voice: false, faint_start: None,
               started: None, last_voice: None, voiced_frames: 0, unreliable: false,
               early_copies: false, background: None, flat_frames: 0, early: None, heard_until: None,
               floor: Floor::default(), voiced_level: 0.0, held_frames: 0, held_level: 0.0,
               run_frames: 0, run_end: None, best_run: 0, clear_frames: 0, confident_until: None }
    }
    fn playback_for(&self, frames: usize, end: Instant) -> Vec<f32> {
        if self.source == AudioSource::Microphone { self.playback.reference(end, frames) } else { Vec::new() }
    }
    fn push(&mut self, samples: &[f32], started: Instant) -> Result<Vec<AudioSegment>, String> {
        if samples.iter().any(|sample| !sample.is_finite()) { return Err("Аудиоустройство вернуло повреждённый звук".into()); }
        if self.source == AudioSource::System { self.playback.record(self.track_id, started, samples); }
        let mut output = Vec::new();
        let mut offset = 0;
        while offset < samples.len() {
            let now = started + frames_duration(offset);
            let end = (offset + (MAX_FRAMES - self.samples.len()).min(320)).min(samples.len());
            let block = &samples[offset..end];
            let block_end = now + frames_duration(block.len());
            let level = rms(block);
            if self.samples.is_empty() && self.pre_end.is_some_and(|end| now.saturating_duration_since(end) > Duration::from_millis(100)) {
                self.pre.clear();
                self.recent_level = None;
                self.floor = Floor::default();
            }
            // The background as it was before this block: a block is not weighed against itself.
            let floor = self.floor.level();
            self.floor.push(level, block.len());
            let recent = self.recent_level.get_or_insert(level);
            let heard = |threshold: f32, rise: f32| level >= VOICE_THRESHOLD
                || (!self.clear_voice && level >= threshold && level > rise * *recent);
            let confident = self.source == AudioSource::Microphone && self.confident_until.is_some_and(|until| now < until);
            let usual = heard(USUAL_VOICE_THRESHOLD, USUAL_RISE);
            let voiced = if confident { usual } else { heard(QUIET_VOICE_THRESHOLD, QUIET_RISE) };
            // Speech that goes on without a rise. A phrase with a clear voice ends as it always did.
            let voice = if self.voiced_frames > 0 { self.voiced_level / self.voiced_frames as f32 } else { 0.0 };
            let held = !voiced && !confident && !self.clear_voice && !self.samples.is_empty() && voice > 0.0
                && floor.is_some_and(|floor| level >= QUIET_VOICE_THRESHOLD.max(HOLD_FLOOR_RISE * floor).max(HOLD_VOICE_PART * voice));
            *recent += (level - *recent) * (block.len() as f32 / LEVEL_FRAMES as f32);
            if usual {
                if self.faint_start.take().is_some_and(|faint| now.saturating_duration_since(faint) <= FAINT_LEAD) { self.begin_anew(); }
            } else if voiced && self.samples.is_empty() {
                self.faint_start = Some(now);
            }
            self.clear_voice |= level >= CLEAR_VOICE;
            if self.samples.is_empty() && !voiced {
                self.pre.extend(block.iter().copied());
                while self.pre.len() > PRE_FRAMES { self.pre.pop_front(); }
                self.pre_end = Some(block_end);
                offset = end;
                continue;
            }
            if self.samples.is_empty() {
                self.started = Some(now - frames_duration(self.pre.len()));
                self.samples.extend(self.pre.drain(..));
                // With too little sound before the voice the background cannot be told from the speech.
                self.background = (self.samples.len() >= BACKGROUND_FRAMES).then_some(f32::INFINITY);
                // That sound enters in short blocks: the background is its quietest stretch.
                for start in (0..self.samples.len()).step_by(PRE_BLOCK_FRAMES) {
                    let end = (start + PRE_BLOCK_FRAMES).min(self.samples.len());
                    self.blocks.push(AudioBlock { frames: end - start, level: rms(&self.samples[start..end]), voiced: false, held: false });
                    self.weigh(false);
                }
                self.pre_end = None;
            }
            let take = block.len().min(MAX_FRAMES - self.samples.len());
            self.samples.extend_from_slice(&block[..take]);
            self.blocks.push(AudioBlock { frames: take, level, voiced, held });
            let ended = now + frames_duration(take);
            self.heard_until = Some(ended);
            if voiced {
                self.voiced_frames += take;
                self.voiced_level += level * take as f32;
                self.last_voice = Some(ended);
                self.extend_run(now, ended, take);
            } else if held {
                self.held_frames += take;
                self.held_level += level * take as f32;
                self.last_voice = Some(ended);
            }
            if level >= CLEAR_VOICE {
                self.clear_frames += take;
                if self.clear_frames >= CONFIDENT_FRAMES { self.confident_until = Some(ended + CONFIDENT_FOR); }
            }
            // Before the phrase may close: the block that closes it can still cancel the early copy.
            self.weigh(voiced || held);
            offset += take;
            if self.samples.len() == MAX_FRAMES {
                output.push(self.split_at_quietest(ended));
            } else if self.last_voice.is_some_and(|last| ended.saturating_duration_since(last) >= closing_pause(self.samples.len())) {
                if let Some(segment) = self.flush(ended) { output.push(segment); }
            }
        }
        Ok(output)
    }
    /// Drops the faint beginning of a phrase. Its last PRE_FRAMES become the sound before the voice that comes next.
    fn begin_anew(&mut self) {
        let kept = self.samples.len().saturating_sub(PRE_FRAMES);
        self.pre.extend(&self.samples[kept..]);
        self.samples.clear();
        self.blocks.clear();
        self.reset_counts();
    }
    /// The counts of a phrase start anew: for a new phrase, and for the remainder of a split one.
    fn reset_counts(&mut self) {
        (self.voiced_frames, self.voiced_level, self.held_frames, self.held_level, self.clear_frames) = (0, 0.0, 0, 0.0, 0);
        (self.run_frames, self.run_end, self.best_run) = (0, None, 0);
    }
    /// Takes a voiced block from `start` to `end` into the runs of the phrase. A pause that closes a short phrase
    /// ends a run.
    fn extend_run(&mut self, start: Instant, end: Instant, frames: usize) {
        if self.run_end.is_some_and(|last| start.saturating_duration_since(last) >= closing_pause(0)) { self.run_frames = 0; }
        self.run_frames += frames;
        self.run_end = Some(end);
        self.best_run = self.best_run.max(self.run_frames);
    }
    /// The frames that count towards the 200 ms a phrase needs. Without held sound: the voiced ones. With it: the
    /// voiced and the held ones once the sound has come down: the last 200 ms before `now` are no louder than
    /// HELD_END_PART of the held sound, and time without packets is silence. Held sound that never came down was
    /// no speech: the phrase is worth its longest run of voiced frames, as if nothing had held it.
    fn counted(&self, now: Instant) -> usize {
        if self.held_frames == 0 { return self.voiced_frames; }
        let window = SAMPLE_RATE as usize / 5;
        let idle = self.heard_until.map_or(0, |heard| (now.saturating_duration_since(heard).as_secs_f64() * SAMPLE_RATE as f64) as usize);
        let end = if idle >= window { 0.0 } else {
            let (frames, level) = self.tail_level(window - idle);
            if idle == 0 { level } else { (level * level * frames as f32 / (frames + idle) as f32).sqrt() }
        };
        if end <= HELD_END_PART * self.held_level / self.held_frames as f32 { self.voiced_frames + self.held_frames } else { self.best_run }
    }
    fn expire(&mut self, now: Instant) -> Option<AudioSegment> {
        let pause = closing_pause(self.samples.len());
        if self.last_voice.is_some_and(|last| now.saturating_duration_since(last) >= pause) { self.flush(now) } else { None }
    }
    /// Loudness of the shortest run of whole blocks that ends the phrase and holds at least `frames`, with the
    /// frames it holds. When all the blocks hold less, they are the run.
    fn tail_level(&self, frames: usize) -> (usize, f32) {
        let (mut held, mut energy) = (0, 0.0_f32);
        for block in self.blocks.iter().rev() {
            held += block.frames;
            energy += block.level * block.level * block.frames as f32;
            if held >= frames { break; }
        }
        (held, if held == 0 { 0.0 } else { (energy / held as f32).sqrt() })
    }
    /// Takes the block just added to `blocks` into the background of the phrase and into its run of flat
    /// silence. A block that is not flat ends the run and cancels the early copy.
    fn weigh(&mut self, voiced: bool) {
        if !self.early_copies { return; }
        if let Some(background) = self.background {
            let (held, level) = self.tail_level(BACKGROUND_FRAMES);
            if held >= BACKGROUND_FRAMES { self.background = Some(background.min(level)); }
        }
        // Flat: no louder than the background, give or take. Digital silence is flat whatever the background,
        // and sound above the ceiling is not.
        let flat = !voiced && self.background.is_some_and(|background|
            self.tail_level(FLAT_FRAMES).1 <= (FLAT_FACTOR * background).max(QUIET_BOUNDARY_THRESHOLD).min(FLAT_CEILING));
        if flat {
            self.flat_frames += self.blocks.last().map_or(0, |block| block.frames);
        } else {
            self.flat_frames = 0;
            self.early = None;
        }
    }
    /// A copy of the phrase for the recogniser to start on, once the pause after it looks like its end: a quarter
    /// second without a voice, all of it flat silence. Time without any packets counts as flat silence.
    /// The phrase carries the number of the copy when it closes, unless something is heard in between.
    fn early_copy(&mut self, now: Instant) -> Option<EarlyCopy> {
        if !self.early_copies || self.early.is_some() || self.samples.is_empty() { return None; }
        let (last_voice, heard_until) = (self.last_voice?, self.heard_until?);
        let flat = frames_duration(self.flat_frames) + now.saturating_duration_since(heard_until);
        if now.saturating_duration_since(last_voice) < EARLY_SILENCE || flat < EARLY_SILENCE { return None; }
        let closes_at = last_voice + closing_pause(self.samples.len());
        if closes_at.saturating_duration_since(now) < EARLY_HEAD_START || self.samples.len() >= EARLY_MAX_FRAMES { return None; }
        // A sound that `flush` would drop, or a phrase quieter than the voice gate, never gets to use a copy.
        if self.samples.len() < SAMPLE_RATE as usize * 2 / 5 || self.counted(now) < SAMPLE_RATE as usize / 5 { return None; }
        if rms(&self.samples) < VOICE_THRESHOLD { return None; }
        let id = EARLY_IDS.fetch_add(1, Ordering::Relaxed) + 1;
        self.early = Some(id);
        Some(EarlyCopy { id, source: self.source, samples: self.samples.clone(), closes_at,
                         playback: self.playback_for(self.samples.len(), heard_until) })
    }
    /// The speaker has not paused for MAX_FRAMES. Emit everything up to the quietest moment of
    /// the tail and keep the rest as the start of the next phrase: no sample is dropped.
    fn split_at_quietest(&mut self, ready_at: Instant) -> AudioSegment {
        let search_from = self.samples.len().saturating_sub(SPLIT_SEARCH_FRAMES);
        let (mut cut_block, mut cut_frame, mut quietest) = (self.blocks.len(), self.samples.len(), f32::INFINITY);
        let mut window_start = 0;
        for first in 0..self.blocks.len() {
            if window_start >= search_from {
                let (mut frames, mut energy, mut middle) = (0, 0.0_f32, None);
                for (index, block) in self.blocks.iter().enumerate().skip(first) {
                    if middle.is_none() && frames >= SPLIT_WINDOW_FRAMES / 2 { middle = Some((index, window_start + frames)); }
                    frames += block.frames;
                    energy += block.level * block.level * block.frames as f32;
                    if frames >= SPLIT_WINDOW_FRAMES { break; }
                }
                // Later windows win ties, so featureless audio yields the longest phrase.
                if let Some((block, frame)) = middle.filter(|_| frames >= SPLIT_WINDOW_FRAMES && energy / frames as f32 <= quietest) {
                    (cut_block, cut_frame, quietest) = (block, frame, energy / frames as f32);
                }
            }
            window_start += self.blocks[first].frames;
        }
        let started = self.started.unwrap_or(ready_at);
        let tail = self.samples.split_off(cut_frame);
        let tail_blocks = self.blocks.split_off(cut_block);
        // An idle loopback delivers no packets, so the sample count can run behind the clock.
        // The remainder is timed back from the arrival of its last sample: counted from the
        // phrase start it would look old and be closed before the speaker finishes the word.
        let tail_started = ready_at - frames_duration(tail.len());
        let head = AudioSegment { source: self.source, samples: std::mem::replace(&mut self.samples, tail), sample_rate: SAMPLE_RATE,
            playback: self.playback_for(cut_frame, tail_started), started_at: started, speech_end: tail_started,
            ready_at, unreliable: std::mem::take(&mut self.unreliable), early: None };
        self.blocks = tail_blocks;
        self.clear_voice = false;
        self.started = Some(tail_started);
        self.reset_counts();
        // The remainder starts in the middle of speech: it has no background to compare a pause with.
        self.early = None;
        self.flat_frames = 0;
        self.background = None;
        // The closing pause of a silent remainder is counted from the split.
        self.last_voice = Some(tail_started);
        let mut frames = 0;
        for index in 0..self.blocks.len() {
            let AudioBlock { frames: length, level, voiced, held } = self.blocks[index];
            let (from, to) = (tail_started + frames_duration(frames), tail_started + frames_duration(frames + length));
            frames += length;
            if level >= CLEAR_VOICE { self.clear_voice = true; self.clear_frames += length; }
            if voiced { self.voiced_frames += length; self.voiced_level += level * length as f32; self.extend_run(from, to, length); }
            if held { self.held_frames += length; self.held_level += level * length as f32; }
            if voiced || held { self.last_voice = Some(to); }
        }
        head
    }
    fn discontinuity(&mut self, now: Instant) -> Option<AudioSegment> {
        self.unreliable = true;
        let previous = self.flush(now);
        self.pre.clear();
        self.pre_end = None;
        self.recent_level = None;
        self.floor = Floor::default();
        self.unreliable = true;
        previous
    }
    fn flush(&mut self, ready_at: Instant) -> Option<AudioSegment> {
        // While the blocks are still there to tell whether the held sound has come down.
        let voiced = self.counted(ready_at);
        let samples = std::mem::take(&mut self.samples);
        self.blocks.clear();
        self.clear_voice = false;
        self.faint_start = None;
        let started = self.started.take();
        let speech_end = self.last_voice.take();
        self.reset_counts();
        let early = self.early.take();
        self.flat_frames = 0;
        self.background = None;
        let end = self.heard_until.take().unwrap_or(ready_at);
        // Packets may stop right here: what comes after a gap is then weighed anew, as after any other gap.
        if !samples.is_empty() { self.pre_end = Some(end); }
        if samples.len() >= SAMPLE_RATE as usize * 2 / 5 && voiced >= SAMPLE_RATE as usize / 5 {
            let unreliable = std::mem::take(&mut self.unreliable);
            // On speech as quiet as the voice gate the text of a copy strays from the text of the phrase.
            let early = early.filter(|_| rms(&samples) >= VOICE_THRESHOLD);
            Some(AudioSegment { source: self.source, playback: self.playback_for(samples.len(), end), samples, sample_rate: SAMPLE_RATE,
                                started_at: started.unwrap(), speech_end: speech_end.unwrap(), ready_at, unreliable, early })
        } else { None }
    }
    #[cfg(test)]
    fn buffered_frames(&self) -> usize { self.pre.len() + self.samples.len() }
}

/// Splits a recording into phrases the way a live capture does, for tests of the whole pipeline.
#[cfg(test)]
pub fn split_phrases(samples: &[f32]) -> Vec<Vec<f32>> {
    // WASAPI delivers 10 ms packets at this rate.
    let packet = SAMPLE_RATE as usize / 100;
    let (mut splitter, origin, mut phrases) = (Segmenter::new(AudioSource::System), Instant::now(), Vec::new());
    for (index, block) in samples.chunks(packet).enumerate() {
        phrases.extend(splitter.push(block, origin + frames_duration(index * packet)).unwrap().into_iter().map(|segment| segment.samples));
    }
    phrases.extend(splitter.flush(origin + frames_duration(samples.len())).map(|segment| segment.samples));
    phrases
}

/// Splits a recording the way a live capture on the graphics card does: every phrase comes with the samples of
/// the early copy it closed with, if any.
#[cfg(test)]
pub fn split_phrases_with_copies(samples: &[f32]) -> Vec<(Vec<f32>, Option<Vec<f32>>)> {
    let packet = SAMPLE_RATE as usize / 100;
    let (mut splitter, origin) = (Segmenter::new(AudioSource::System), Instant::now());
    splitter.early_copies = true;
    let (mut closed, mut copies) = (Vec::new(), Vec::new());
    for (index, block) in samples.chunks(packet).enumerate() {
        let at = origin + frames_duration(index * packet);
        closed.extend(splitter.push(block, at).unwrap());
        // The capture loop asks for a copy after every packet.
        copies.extend(splitter.early_copy(at + frames_duration(block.len())));
    }
    closed.extend(splitter.flush(origin + frames_duration(samples.len())));
    closed.into_iter().map(|phrase| {
        let copy = copies.iter().find(|copy| Some(copy.id) == phrase.early).map(|copy| copy.samples.clone());
        (phrase.samples, copy)
    }).collect()
}

fn frames_duration(frames: usize) -> Duration { Duration::from_secs_f64(frames as f64 / SAMPLE_RATE as f64) }
fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() { 0.0 } else { (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt() }
}

fn is_idle_loopback_resume(source: AudioSource, empty_for: Option<Duration>, poll_gap: Duration, buffer_duration: Duration) -> bool {
    source == AudioSource::System
        && empty_for.is_some_and(|idle| idle >= Duration::from_millis(40))
        && poll_gap <= buffer_duration
}

fn is_quiet_stream_boundary(source: AudioSource, poll_gap: Duration, buffer_duration: Duration,
    has_pending_speech: bool, previous_rms: f32, packet_rms: f32) -> bool {
    let quiet_floor = previous_rms <= QUIET_BOUNDARY_THRESHOLD && packet_rms <= QUIET_BOUNDARY_THRESHOLD;
    let known_loopback_zero = source == AudioSource::System && previous_rms < VOICE_THRESHOLD && packet_rms == 0.0;
    poll_gap <= buffer_duration && !has_pending_speech && (quiet_floor || known_loopback_zero)
}

pub(crate) fn audio_diagnostic(value: serde_json::Value) {
    if std::env::var("SOBESEDNIK_AUDIO_DIAGNOSTICS").as_deref() != Ok("1") { return; }
    let path = std::env::temp_dir().join("sobesednik-audio-diagnostics.jsonl");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{value}");
    }
}

/// Devices that play what the user hears: Windows' main output and, while a call is playing
/// there, its separate device for calls. Bluetooth headsets expose the two as different outputs.
#[cfg(windows)]
fn plan_outputs(console: Option<String>, communications: Option<String>, communications_in_use: bool) -> Vec<String> {
    let call = communications.filter(|id| communications_in_use && Some(id) != console.as_ref());
    console.into_iter().chain(call).collect()
}

#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct Microphone {
    id: String,
    /// The microphone of a Bluetooth headset.
    hands_free: bool,
    /// A real microphone, as opposed to a virtual cable or a recording of the output.
    physical: bool,
}

/// Opening the microphone of a Bluetooth headset switches the headset to its telephone mode
/// and degrades everything the user hears. The automatic choice avoids that while another
/// microphone exists; the headset can still be chosen by hand.
#[cfg(windows)]
fn choose_microphone(default: Option<&str>, microphones: &[Microphone]) -> Option<String> {
    let default = default?;
    let hands_free = microphones.iter().any(|microphone| microphone.id == default && microphone.hands_free);
    // Only a real microphone may replace the headset: a virtual cable would record silence.
    let other = microphones.iter().find(|microphone| microphone.physical && !microphone.hands_free).filter(|_| hands_free);
    Some(other.map_or(default, |microphone| microphone.id.as_str()).to_owned())
}

/// Keeps a call device attached for a few seconds after its last sound, so a short gap in
/// the call does not close and reopen the stream.
#[cfg(windows)]
#[derive(Default)]
struct Linger { until: Option<Instant> }
#[cfg(windows)]
impl Linger {
    fn update(&mut self, now: Instant, active: bool) -> bool {
        if active { self.until = Some(now + Duration::from_secs(5)); }
        self.until.is_some_and(|until| now < until)
    }
}

#[cfg(windows)]
struct ComApartment;
#[cfg(windows)]
impl ComApartment {
    fn new() -> Result<Self, String> {
        wasapi::initialize_mta().ok().map_err(|e| format!("Не удалось открыть аудиосистему: {e}"))?;
        Ok(Self)
    }
}
#[cfg(windows)]
impl Drop for ComApartment { fn drop(&mut self) { wasapi::deinitialize(); } }

/// Reads one property of an audio device as text.
#[cfg(windows)]
fn device_property(device: &wasapi::Device, format: u128, id: u32) -> Option<String> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ, StructuredStorage::{PropVariantClear, PropVariantToStringAlloc}};
    let key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(format), pid: id };
    // SAFETY: the device is used on the COM apartment that created it, and both the property
    // value and the string allocated from it are released before returning.
    unsafe {
        let store = device.as_immdevice().OpenPropertyStore(STGM_READ).ok()?;
        let mut value = store.GetValue(&key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok().map(|text| {
            let copy = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0.cast()));
            copy
        });
        let _ = PropVariantClear(&mut value);
        text
    }
}

/// An audio device as Windows lists it, with what the automatic microphone choice needs to know.
#[cfg(windows)]
struct Listed { device: AudioDevice, hands_free: bool, physical: bool }

#[cfg(windows)]
fn list_devices(enumerator: &DeviceEnumerator, direction: Direction) -> Result<Vec<Listed>, String> {
    let default = enumerator.get_default_device(direction).and_then(|d| d.get_id()).ok();
    let collection = enumerator.get_device_collection(direction).map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for index in 0..collection.get_nbr_devices().map_err(|e| e.to_string())? {
        // A device may vanish between the count and the read. Skip it and keep the rest.
        let Ok(device) = collection.get_device_at_index(index) else { continue; };
        let (Ok(id), Ok(name)) = (device.get_id(), device.get_friendlyname()) else { continue; };
        // DEVPKEY_Device_EnumeratorName: the bus behind the device. A Bluetooth microphone works
        // only through the hands-free profile ("BTHHFENUM"); software devices sit on "ROOT".
        let bus = device_property(&device, 0xa45c254e_df1c_4efd_8020_67d146a850e0, 24).unwrap_or_default();
        // PKEY_AudioEndpoint_FormFactor: 4 is a microphone, 5 a headset. A recording of the
        // output ("Stereo Mix") reports neither.
        let form = device_property(&device, 0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 0).unwrap_or_default();
        result.push(Listed {
            device: AudioDevice { is_default: default.as_ref() == Some(&id), id, name },
            hands_free: bus.eq_ignore_ascii_case("BTHHFENUM"),
            physical: !bus.is_empty() && !bus.eq_ignore_ascii_case("ROOT") && matches!(form.as_str(), "4" | "5"),
        });
    }
    Ok(result)
}

/// The microphones of this computer and the one the automatic choice uses.
#[cfg(windows)]
struct Microphones { devices: Vec<AudioDevice>, preferred: Option<String>, skipped: Option<String> }

#[cfg(windows)]
fn microphones(enumerator: &DeviceEnumerator) -> Result<Microphones, String> {
    let listed = list_devices(enumerator, Direction::Capture)?;
    let default = listed.iter().find(|listed| listed.device.is_default).map(|listed| listed.device.clone());
    let known: Vec<_> = listed.iter().map(|listed| Microphone { id: listed.device.id.clone(), hands_free: listed.hands_free, physical: listed.physical }).collect();
    let preferred = choose_microphone(default.as_ref().map(|device| device.id.as_str()), &known);
    let skipped = default.filter(|device| preferred.as_deref() != Some(device.id.as_str())).map(|device| device.name);
    Ok(Microphones { devices: listed.into_iter().map(|listed| listed.device).collect(), preferred, skipped })
}

#[cfg(windows)]
fn catalog(enumerator: &DeviceEnumerator) -> Result<DeviceCatalog, String> {
    let microphones = microphones(enumerator)?;
    let loopbacks = list_devices(enumerator, Direction::Render)?.into_iter().map(|listed| listed.device).collect();
    Ok(DeviceCatalog { microphones: microphones.devices, loopbacks, preferred_microphone: microphones.preferred, skipped_microphone: microphones.skipped })
}

#[cfg(windows)]
pub fn enumerate_devices() -> Result<DeviceCatalog, String> {
    // COM is initialized on a dedicated thread, independent of Tauri's UI apartment.
    thread::spawn(|| {
        let _com = ComApartment::new()?;
        // Named, so that it is released before COM is closed for this thread.
        let enumerator = DeviceEnumerator::new().map_err(|e| e.to_string())?;
        catalog(&enumerator)
    }).join().map_err(|_| "Поток перечисления аудиоустройств завершился с ошибкой".to_string())?
}

/// Raises `changed` whenever Windows adds, removes, enables or re-ranks an audio device.
#[cfg(windows)]
fn watch(enumerator: &DeviceEnumerator, changed: Arc<AtomicBool>) -> Result<wasapi::DeviceEventRegistration, String> {
    // The callbacks run on a Windows thread and must not call back into the enumerator: they only raise a flag.
    let mut events = wasapi::DeviceEventCallbacks::new();
    let flag = changed.clone();
    events.set_default_device_callback(move |_, _, _| flag.store(true, Ordering::Release));
    let flag = changed.clone();
    events.set_device_state_callback(move |_, _| flag.store(true, Ordering::Release));
    let flag = changed.clone();
    events.set_device_added_callback(move |_| flag.store(true, Ordering::Release));
    events.set_device_removed_callback(move |_| changed.store(true, Ordering::Release));
    enumerator.register_notification_callback(events).map_err(|e| format!("Не удалось отслеживать аудиоустройства Windows: {e}"))
}

/// Reports the device list again every time Windows changes it, until `stop` is raised.
#[cfg(windows)]
pub fn watch_devices(stop: Arc<AtomicBool>, on_change: impl Fn(DeviceCatalog) + Send + 'static) -> JoinHandle<()> {
    thread::spawn(move || {
        let Ok(_com) = ComApartment::new() else { return; };
        let Ok(enumerator) = DeviceEnumerator::new() else { return; };
        let changed = Arc::new(AtomicBool::new(false));
        let Ok(_registration) = watch(&enumerator, changed.clone()) else { return; };
        while !stop.load(Ordering::Acquire) {
            if changed.swap(false, Ordering::AcqRel) {
                // Connecting a headset raises a burst of notifications. Let it settle first.
                thread::sleep(Duration::from_millis(300));
                changed.store(false, Ordering::Release);
                if let Ok(devices) = catalog(&enumerator) { on_change(devices); }
            }
            thread::sleep(Duration::from_millis(100));
        }
    })
}

#[derive(Debug)]
pub enum AudioEvent {
    Segment(AudioSegment),
    /// A phrase the pause has not closed yet, for the recogniser to start on.
    Early(EarlyCopy),
    Level { source: AudioSource, dbfs: f32 },
    /// The devices a source listens to now. An empty list means it is waiting for one.
    #[cfg(windows)]
    Route { source: AudioSource, devices: Vec<AudioDevice>, status: String },
    Warning(String),
    Error(String),
    Stopped,
}

#[derive(Clone)]
pub struct CaptureStop(Arc<AtomicBool>);
impl CaptureStop { pub fn request_stop(&self) { self.0.store(true, Ordering::Release); } }

pub struct CaptureSession {
    pub receiver: Receiver<AudioEvent>,
    pub stop: CaptureStop,
    coordinator: Option<JoinHandle<()>>,
}
impl CaptureSession {
    pub fn request_stop(&self) { self.stop.request_stop(); }
    /// Call only after consuming Stopped or after dropping the receiver.
    pub fn join(&mut self) -> Result<(), String> {
        self.coordinator.take().map_or(Ok(()), |t| t.join().map_err(|_| "Поток захвата завершился с ошибкой".into()))
    }
}
impl Drop for CaptureSession { fn drop(&mut self) { self.stop.request_stop(); } }

fn remember_error(errors: &Mutex<Option<String>>, stop: &AtomicBool, message: String) {
    let mut error = errors.lock().unwrap_or_else(|p| p.into_inner());
    if error.is_none() { *error = Some(message); }
    stop.store(true, Ordering::Release);
}

/// `early_copies`: phrases are also handed out before their pause has closed them (`AudioEvent::Early`),
/// for a recogniser fast enough to decode them ahead.
pub fn start_capture(microphone: Option<Endpoint>, system: Option<Endpoint>, early_copies: bool) -> Result<CaptureSession, String> {
    let selected: Vec<_> = [(AudioSource::Microphone, microphone), (AudioSource::System, system)]
        .into_iter().filter_map(|(source, target)| target.map(|target| (source, target))).collect();
    if selected.is_empty() { return Err("Выбери микрофон или системный звук".into()); }
    if selected.iter().any(|(_, target)| matches!(target, Endpoint::Fixed(id) if id.is_empty() || id.len() > 4096 || id.contains('\0'))) {
        return Err("Некорректный идентификатор аудиоустройства".into());
    }
    let (tx, receiver) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let errors = Arc::new(Mutex::new(None));
    let mut workers: Vec<JoinHandle<()>> = Vec::new();
    let playback = if selected.len() == 2 { Playback::shared() } else { Playback::default() };
    for (source, target) in selected {
        let playback = playback.clone();
        let tx = tx.clone(); let ready = ready_tx.clone(); let stopping = stop.clone(); let errors = errors.clone();
        match thread::Builder::new().name(format!("capture-{source:?}")).spawn(move || {
            let result = std::panic::catch_unwind(|| capture_source(source, target, early_copies, playback, &tx, &ready, &stopping))
                .unwrap_or_else(|_| Err("Поток аудиоустройства аварийно завершился".into()));
            if let Err(error) = result {
                let _ = ready.send(Err(error.clone()));
                remember_error(&errors, &stopping, error);
            }
        }) {
            Ok(worker) => workers.push(worker),
            Err(error) => {
                stop.store(true, Ordering::Release);
                for worker in workers { let _ = worker.join(); }
                return Err(format!("Не удалось создать поток звука: {error}"));
            }
        }
    }
    drop(ready_tx);
    for _ in 0..workers.len() {
        let result = ready_rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| Err("Аудиоустройство не ответило при запуске".into()));
        if let Err(error) = result {
            stop.store(true, Ordering::Release);
            for worker in workers { let _ = worker.join(); }
            return Err(error);
        }
    }
    let worker_stop = stop.clone();
    let coordinator = thread::spawn(move || {
        for worker in workers {
            if worker.join().is_err() { remember_error(&errors, &worker_stop, "Поток аудиоустройства аварийно завершился".into()); }
        }
        if let Some(error) = errors.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = tx.send(AudioEvent::Error(error));
        }
        let _ = tx.send(AudioEvent::Stopped);
    });
    Ok(CaptureSession { receiver, stop: CaptureStop(stop), coordinator: Some(coordinator) })
}

#[cfg(target_os = "linux")]
fn capture_source(source: AudioSource, target: Endpoint, early_copies: bool, playback: Playback, tx: &Sender<AudioEvent>, ready: &mpsc::Sender<Result<(), String>>, stop: &AtomicBool) -> Result<(), String> {
    match target {
        Endpoint::Fixed(id) => capture_device(source, &id, early_copies, playback, tx, ready, stop),
        Endpoint::Auto => Err("Выбери устройство звука в настройках".into()),
    }
}

fn emit_segment(tx: &Sender<AudioEvent>, mut segment: AudioSegment) -> Result<(), String> {
    segment.ready_at = Instant::now();
    tx.send(AudioEvent::Segment(segment)).map_err(|_| "Получатель звука закрыт".to_string())
}

/// An early copy is only a head start. If the receiver is closed nobody needs it: the send is ignored.
fn emit_early(tx: &Sender<AudioEvent>, copy: EarlyCopy) {
    let _ = tx.send(AudioEvent::Early(copy));
}

fn recover_discontinuity(tx: &Sender<AudioEvent>, splitter: &mut Segmenter, source: AudioSource,
    last_warning: &mut Option<Instant>) -> Result<(), String> {
    let now = Instant::now();
    if last_warning.is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(1)) {
        let label = match source { AudioSource::Microphone => "Микрофон", AudioSource::System => "Звук компьютера" };
        tx.send(AudioEvent::Warning(format!("{label}: возможен пропуск речи на границе фраз. Распознавание продолжается.")))
            .map_err(|_| "Получатель звука закрыт".to_string())?;
        *last_warning = Some(now);
    }
    if let Some(previous) = splitter.discontinuity(now) { emit_segment(tx, previous)?; }
    Ok(())
}

#[cfg(windows)]
enum StreamError { Device(String), Capture(String) }
#[cfg(windows)]
impl From<String> for StreamError {
    fn from(value: String) -> Self { Self::Capture(value) }
}

/// One open WASAPI stream. Each has its own phrase splitter: samples from different devices never mix.
#[cfg(windows)]
struct EndpointStream {
    id: String,
    name: String,
    source: AudioSource,
    client: wasapi::AudioClient,
    capture: wasapi::AudioCaptureClient,
    raw: Vec<u8>,
    buffer_frames: usize,
    buffer_duration: Duration,
    splitter: Segmenter,
    received_any: bool,
    last_packet: Instant,
    last_poll: Instant,
    empty_since: Option<Instant>,
    level: f32,
    previous_packet_end: Option<u64>,
    previous_rms: f32,
    last_warning: Option<Instant>,
}

#[cfg(windows)]
impl EndpointStream {
    fn open(enumerator: &DeviceEnumerator, source: AudioSource, id: &str) -> Result<Self, String> {
        let device = enumerator.get_device(id).map_err(|e| format!("Аудиоустройство недоступно: {e}"))?;
        let direction = if source == AudioSource::Microphone { Direction::Capture } else { Direction::Render };
        if device.get_direction() != direction { return Err("Источник звука не соответствует выбранному устройству".into()); }
        let mut client = device.get_iaudioclient().map_err(|e| e.to_string())?;
        let format = WaveFormat::new(32, 32, SampleType::Float, SAMPLE_RATE as usize, 1, None);
        client.initialize_client(&format, Direction::Capture, StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 2_000_000 }, None)
            .map_err(|e| format!("Не удалось открыть {source:?}: {e}"))?;
        let capture = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
        let buffer_frames = client.get_buffer_size().map_err(|e| e.to_string())? as usize;
        if buffer_frames == 0 || buffer_frames > SAMPLE_RATE as usize * 2 { return Err("Некорректный размер буфера аудиоустройства".into()); }
        client.start_stream().map_err(|e| e.to_string())?;
        let now = Instant::now();
        Ok(Self { id: id.to_owned(), name: device.get_friendlyname().unwrap_or_else(|_| "Устройство Windows".into()), source,
            client, capture, raw: vec![0u8; buffer_frames * 4], buffer_frames, buffer_duration: frames_duration(buffer_frames),
            splitter: Segmenter::new(source), received_any: false, last_packet: now, last_poll: now, empty_since: None,
            level: -120.0, previous_packet_end: None, previous_rms: 0.0, last_warning: None })
    }

    /// Reads every waiting packet. After a device error the collected speech stays in the
    /// splitter until `close` hands it over.
    fn poll(&mut self, tx: &Sender<AudioEvent>, stop: &AtomicBool) -> Result<(), StreamError> {
        use StreamError::Device;
        let polled_at = Instant::now();
        let poll_gap = polled_at.saturating_duration_since(self.last_poll);
        self.last_poll = polled_at;
        let mut read_packet = false;
        while self.capture.get_next_packet_size().map_err(|e| Device(format!("Аудиоустройство отключилось: {e}")))?.unwrap_or(0) > 0 {
            let (frames, info) = self.capture.read_from_device(&mut self.raw).map_err(|e| Device(format!("Ошибка получения звука: {e}")))?;
            if frames as usize > self.buffer_frames { return Err(Device("Аудиоустройство превысило размер буфера".into())); }
            let samples: Vec<f32> = self.raw[..frames as usize * 4].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
            let packet_rms = rms(&samples);
            let idle_boundary = is_idle_loopback_resume(self.source,
                self.empty_since.map(|empty| polled_at.saturating_duration_since(empty)), poll_gap, self.buffer_duration);
            let silent_boundary = is_quiet_stream_boundary(self.source, poll_gap, self.buffer_duration,
                !self.splitter.samples.is_empty(), self.previous_rms, packet_rms);
            if !self.received_any || info.flags.data_discontinuity {
                audio_diagnostic(serde_json::json!({"pid":std::process::id(),"source":self.source,"device":self.name,"received_any":self.received_any,
                    "discontinuity":info.flags.data_discontinuity,"silent":info.flags.silent,"timestamp_error":info.flags.timestamp_error,
                    "poll_gap_ms":poll_gap.as_secs_f64()*1000.0,"empty_duration_ms":self.empty_since.map(|empty|polled_at.saturating_duration_since(empty).as_secs_f64()*1000.0),
                    "last_packet_gap_ms":self.last_packet.elapsed().as_secs_f64()*1000.0,"buffer_duration_ms":self.buffer_duration.as_secs_f64()*1000.0,
                    "buffer_frames":self.buffer_frames,"packet_frames":frames,"packet_position":info.index,"previous_packet_end":self.previous_packet_end,
                    "packet_timestamp":info.timestamp,"rms":packet_rms,"previous_rms":self.previous_rms,"active_phrase_frames":self.splitter.samples.len(),
                    "accepted_idle_boundary":idle_boundary,"accepted_silent_boundary":silent_boundary,
                    "last_voice_gap_ms":self.splitter.last_voice.map(|voice|Instant::now().saturating_duration_since(voice).as_secs_f64()*1000.0)}));
            }
            // WASAPI permits the first packet to be marked discontinuous at stream startup.
            // Loopback resumes with a discontinuity after Windows stops producing idle packets.
            // Quiet transitions are benign; other flags require a warning and marked phrase boundaries.
            if info.flags.data_discontinuity && self.received_any && !idle_boundary && !silent_boundary {
                // A valid packet with a discontinuity flag is recoverable, unlike GetBuffer failure.
                recover_discontinuity(tx, &mut self.splitter, self.source, &mut self.last_warning)?;
            }
            read_packet = true;
            self.empty_since = None;
            self.received_any = true;
            self.previous_packet_end = Some(info.index + frames as u64);
            self.previous_rms = packet_rms;
            self.last_packet = Instant::now();
            self.level = (20.0 * packet_rms.max(0.000001).log10()).clamp(-120.0, 0.0);
            for segment in self.splitter.push(&samples, self.last_packet - frames_duration(frames as usize))? { emit_segment(tx, segment)?; }
            if stop.load(Ordering::Acquire) { break; }
        }
        if !read_packet && self.empty_since.is_none() { self.empty_since = Some(polled_at); }
        if let Some(segment) = self.splitter.expire(Instant::now()) { emit_segment(tx, segment)?; }
        if let Some(copy) = self.splitter.early_copy(Instant::now()) { emit_early(tx, copy); }
        Ok(())
    }

    fn level(&self, now: Instant) -> f32 {
        if now.saturating_duration_since(self.last_packet) > Duration::from_millis(150) { -120.0 } else { self.level }
    }

    /// Stops the stream and hands over the speech collected so far. `lost` marks a phrase
    /// that the device cut short.
    fn close(mut self, tx: &Sender<AudioEvent>, lost: bool) -> Result<(), String> {
        let _ = self.client.stop_stream();
        if lost { self.splitter.unreliable = true; }
        self.splitter.flush(Instant::now()).map_or(Ok(()), |segment| emit_segment(tx, segment))
    }
}

/// What a source should listen to right now, and what to tell the user while none of it is available.
#[cfg(windows)]
struct Plan { ids: Vec<String>, waiting: String }

#[cfg(windows)]
fn send_route(tx: &Sender<AudioEvent>, event: AudioEvent) -> Result<(), String> {
    tx.send(event).map_err(|_| "Получатель звука закрыт".to_string())
}

/// Keeps `source` attached to the devices that `plan` names, reopening them as they come and
/// go. A missing or failing device never ends the capture: the source waits for it.
#[cfg(windows)]
fn follow(enumerator: &DeviceEnumerator, source: AudioSource, early_copies: bool, playback: Playback, mut plan: impl FnMut(Instant, bool) -> Plan,
    changed: &AtomicBool, tx: &Sender<AudioEvent>, stop: &AtomicBool) -> Result<(), String> {
    const REPLAN: Duration = Duration::from_millis(300);
    // Drivers may invalidate a stream before Windows announces its replacement.
    const RETRY: Duration = Duration::from_millis(350);
    let mut streams: Vec<EndpointStream> = Vec::new();
    let mut failed: Vec<(String, Instant)> = Vec::new();
    let mut reported: Option<(Vec<String>, String)> = None;
    let (mut replan_at, mut level_at) = (Instant::now(), Instant::now());
    let result = (|| -> Result<(), String> {
        while !stop.load(Ordering::Acquire) {
            let now = Instant::now();
            let devices_changed = changed.swap(false, Ordering::AcqRel);
            if devices_changed || now >= replan_at {
                replan_at = now + REPLAN;
                if devices_changed { failed.clear(); }
                let wanted = plan(now, devices_changed);
                let mut index = 0;
                while index < streams.len() {
                    if wanted.ids.contains(&streams[index].id) { index += 1; } else { streams.remove(index).close(tx, false)?; }
                }
                failed.retain(|(lost, until)| wanted.ids.contains(lost) && now < *until);
                for id in &wanted.ids {
                    if streams.iter().any(|stream| &stream.id == id) || failed.iter().any(|(lost, _)| lost == id) { continue; }
                    match EndpointStream::open(enumerator, source, id) {
                        Ok(mut stream) => { stream.splitter.early_copies = early_copies; stream.splitter.playback = playback.clone(); streams.push(stream); }
                        Err(reason) => {
                            audio_diagnostic(serde_json::json!({"pid":std::process::id(),"source":source,"device":id,"not_opened":reason}));
                            failed.push((id.clone(), now + RETRY));
                        }
                    }
                }
                let ids: Vec<String> = streams.iter().map(|stream| stream.id.clone()).collect();
                let status = if streams.is_empty() { wanted.waiting }
                    else { streams.iter().map(|stream| stream.name.as_str()).collect::<Vec<_>>().join(" + ") };
                if reported.as_ref().is_none_or(|(known, text)| *known != ids || *text != status) {
                    let devices = streams.iter().map(|stream| AudioDevice { id: stream.id.clone(), name: stream.name.clone(), is_default: false }).collect();
                    send_route(tx, AudioEvent::Route { source, devices, status: status.clone() })?;
                    reported = Some((ids, status));
                }
                // A device that failed is tried again as soon as its pause ends, not a whole round later.
                if let Some(until) = failed.iter().map(|(_, until)| *until).min() { replan_at = replan_at.min(until); }
            }
            let mut index = 0;
            while index < streams.len() {
                match streams[index].poll(tx, stop) {
                    Ok(()) => index += 1,
                    Err(StreamError::Capture(error)) => return Err(error),
                    Err(StreamError::Device(reason)) => {
                        let lost = streams.remove(index);
                        audio_diagnostic(serde_json::json!({"pid":std::process::id(),"source":source,"device":lost.name,"lost":reason}));
                        failed.push((lost.id.clone(), Instant::now() + RETRY));
                        lost.close(tx, true)?;
                        replan_at = Instant::now();
                    }
                }
            }
            let now = Instant::now();
            if now.saturating_duration_since(level_at) >= Duration::from_millis(100) {
                let dbfs = streams.iter().map(|stream| stream.level(now)).fold(-120.0_f32, f32::max);
                // A closed receiver is reported by the next phrase; a lost meter reading needs no error.
                let _ = tx.send(AudioEvent::Level { source, dbfs });
                level_at = now;
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    })();
    // A normal stop keeps the speech still in the buffers. After a pipeline failure nobody listens.
    for stream in streams {
        let closed = stream.close(tx, false);
        if result.is_ok() { closed?; }
    }
    result
}

#[cfg(windows)]
fn default_id(enumerator: &DeviceEnumerator, direction: Direction, role: wasapi::Role) -> Option<String> {
    enumerator.get_default_device_for_role(direction, role).and_then(|device| device.get_id()).ok()
}

/// True while another program plays sound to this device. Reading the sessions opens no stream,
/// so the check never wakes a Bluetooth headset.
#[cfg(windows)]
fn endpoint_in_use(enumerator: &DeviceEnumerator, id: &str) -> bool {
    let own = std::process::id();
    (|| -> Result<bool, wasapi::WasapiError> {
        let sessions = enumerator.get_device(id)?.get_iaudiosessionmanager()?.get_audiosessionenumerator()?;
        for index in 0..sessions.get_count()? {
            let session = sessions.get_session(index)?;
            if matches!(session.get_state(), Ok(wasapi::SessionState::Active)) && session.get_process_id().map_or(true, |pid| pid != own) {
                return Ok(true);
            }
        }
        Ok(false)
    })().unwrap_or(false)
}

#[cfg(windows)]
fn capture_source(source: AudioSource, target: Endpoint, early_copies: bool, playback: Playback, tx: &Sender<AudioEvent>, ready: &mpsc::Sender<Result<(), String>>, stop: &AtomicBool) -> Result<(), String> {
    let _com = ComApartment::new()?;
    let enumerator = DeviceEnumerator::new().map_err(|e| e.to_string())?;
    // Starts raised, so the first plan reads the current devices.
    let changed = Arc::new(AtomicBool::new(true));
    let _registration = watch(&enumerator, changed.clone())?;
    // Devices are resolved on this thread after the watcher is registered, never inside its callback.
    ready.send(Ok(())).map_err(|_| "Запуск звука отменён".to_string())?;
    match target {
        Endpoint::Fixed(id) => {
            let name = enumerator.get_device(&id).and_then(|device| device.get_friendlyname()).ok();
            let waiting = name.map_or_else(|| "Жду выбранное устройство".to_string(), |name| format!("Жду устройство «{name}»"));
            follow(&enumerator, source, early_copies, playback, |_, _| Plan { ids: vec![id.clone()], waiting: waiting.clone() }, &changed, tx, stop)
        }
        Endpoint::Auto if source == AudioSource::Microphone => {
            let mut chosen = None;
            follow(&enumerator, source, early_copies, playback, |_, devices_changed| {
                // Asked again while nothing is chosen, and kept when a reading fails: one failed
                // reading must neither leave the source waiting forever nor close a working stream.
                if devices_changed || chosen.is_none() {
                    if let Ok(found) = microphones(&enumerator) { chosen = found.preferred; }
                }
                Plan { ids: chosen.iter().cloned().collect(), waiting: "Жду микрофон".into() }
            }, &changed, tx, stop)
        }
        Endpoint::Auto => {
            let (mut console, mut communications, mut linger) = (None, None, Linger::default());
            follow(&enumerator, source, early_copies, playback, |now, devices_changed| {
                if devices_changed || console.is_none() || communications.is_none() {
                    console = default_id(&enumerator, Direction::Render, wasapi::Role::Console);
                    let call = default_id(&enumerator, Direction::Render, wasapi::Role::Communications);
                    // Sound heard on the previous device for calls says nothing about a new one.
                    if call != communications { linger = Linger::default(); }
                    communications = call;
                }
                // Programs for calls play to Windows' device for calls. With a Bluetooth headset
                // that is a second output, and its sound never reaches the main one.
                let call = communications.as_ref().filter(|id| Some(*id) != console.as_ref());
                let in_use = call.is_some_and(|id| linger.update(now, endpoint_in_use(&enumerator, id)));
                Plan { ids: plan_outputs(console.clone(), communications.clone(), in_use), waiting: "Жду устройство вывода Windows".into() }
            }, &changed, tx, stop)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_is_bounded_aligned_and_not_reused_by_a_later_capture() {
        let output = Playback::shared();
        let now = Instant::now();
        let second = SAMPLE_RATE as usize;
        output.record(7, now, &vec![0.1; second]);
        let reference = output.reference(now + Duration::from_millis(1300), second);
        assert_eq!(reference.len(), second + 12_000);
        assert_eq!(&reference[5600..5600 + second], &vec![0.1; second]);
        assert!(reference[5600 + second..].iter().all(|v| *v == 0.0));
        assert!(output.reference(now + Duration::from_secs(8), second).is_empty());
        assert!(Playback::shared().reference(now, second).is_empty());
        output.record(7, now + Duration::from_secs(8), &vec![0.2; MAX_FRAMES]);
        let held = output.0.as_ref().unwrap().lock().unwrap()[0].pcm.len();
        assert!(held <= MAX_FRAMES + second);
    }

    #[test]
    fn microphone_copies_and_final_phrases_have_the_output_even_before_its_phrase_closes() {
        let t = Instant::now();
        let mut output = Segmenter::new(AudioSource::System);
        let mut mic = Segmenter::new(AudioSource::Microphone);
        output.playback = Playback::shared();
        mic.playback = output.playback.clone();
        mic.early_copies = true;
        output.push(&vec![0.1; 16_000], t).unwrap();
        mic.push(&vec![0.0; 3200], t).unwrap();
        mic.push(&vec![0.1; 12800], t + Duration::from_millis(200)).unwrap();
        let copy = mic.early_copy(t + Duration::from_millis(260 + 1000)).unwrap();
        let final_phrase = mic.expire(t + Duration::from_millis(1700)).unwrap();
        assert_eq!(copy.playback, final_phrase.playback);
        assert_eq!(copy.playback.iter().filter(|v| **v != 0.0).count(), 16_000);
        assert!(output.flush(t + Duration::from_secs(2)).unwrap().playback.is_empty());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Opens the real default output and microphone for a moment. Nothing is played, recorded or saved."]
    fn automatic_sources_open_what_windows_uses_now() {
        let devices = enumerate_devices().unwrap();
        let output = devices.loopbacks.iter().find(|d| d.is_default).expect("requires an output device").id.clone();
        let microphone = devices.preferred_microphone.expect("requires a microphone");
        let mut session = start_capture(Some(Endpoint::Auto), Some(Endpoint::Auto), false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        let (mut heard_output, mut heard_microphone) = (false, false);
        while !(heard_output && heard_microphone) && Instant::now() < deadline {
            match session.receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(AudioEvent::Route { source: AudioSource::System, devices, .. }) => heard_output = devices.iter().any(|d| d.id == output),
                Ok(AudioEvent::Route { source: AudioSource::Microphone, devices, .. }) => heard_microphone = devices.iter().any(|d| d.id == microphone),
                Ok(AudioEvent::Stopped | AudioEvent::Error(_)) | Err(_) => break,
                _ => {}
            }
        }
        session.request_stop();
        while !matches!(session.receiver.recv_timeout(Duration::from_secs(3)).unwrap(), AudioEvent::Stopped) {}
        session.join().unwrap();
        assert!(heard_output && heard_microphone, "output {heard_output}, microphone {heard_microphone}");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Opens real loopback devices. No playback, microphone capture or system settings changes."]
    fn a_source_rebinds_as_its_devices_come_and_go() {
        let devices = enumerate_devices().unwrap().loopbacks;
        let a = devices.iter().find(|d| d.is_default).expect("requires a default output").id.clone();
        // With a single output the test still covers losing the device and getting it back.
        let b = devices.iter().find(|d| d.id != a).map(|d| d.id.clone());
        let route = Arc::new(Mutex::new(vec![a.clone()]));
        let changed = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let worker = {
            let (route, changed, stop) = (route.clone(), changed.clone(), stop.clone());
            thread::spawn(move || {
                let _com = ComApartment::new()?;
                let enumerator = DeviceEnumerator::new().map_err(|e| e.to_string())?;
                follow(&enumerator, AudioSource::System, false, Playback::default(), |_, _| Plan { ids: route.lock().unwrap().clone(), waiting: "Жду".into() }, &changed, &tx, &stop)
            })
        };
        let set = |ids: Vec<String>| { *route.lock().unwrap() = ids; changed.store(true, Ordering::Release); };
        let expect_route = |ids: &[&str], status_fragment: &str| -> Result<(), String> {
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).map_err(|e| format!("{ids:?}: {e}"))? {
                    AudioEvent::Route { devices, status, .. } if devices.iter().map(|d| d.id.as_str()).eq(ids.iter().copied()) && status.contains(status_fragment) => return Ok(()),
                    AudioEvent::Error(e) => return Err(e),
                    _ if Instant::now() >= deadline => return Err(format!("Timed out waiting for {ids:?}")),
                    _ => {}
                }
            }
        };
        let checked = (|| {
            expect_route(&[&a], "")?;
            if let Some(b) = &b {
                set(vec![b.clone()]); expect_route(&[b], "")?;
                set(vec![a.clone(), b.clone()]); expect_route(&[b, &a], "")?;
                set(vec![a.clone()]); expect_route(&[&a], "")?;
            }
            set(vec![]); expect_route(&[], "Жду")?;
            // A device that cannot be opened keeps the source waiting; the working one still opens beside it.
            set(vec!["unavailable-endpoint".into(), a.clone()]); expect_route(&[&a], "")?;
            set(vec!["unavailable-endpoint".into()]); expect_route(&[], "Жду")
        })();
        stop.store(true, Ordering::Release);
        worker.join().unwrap().unwrap();
        checked.unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Opens the real default microphone for a moment. Nothing is played, recorded or saved."]
    fn a_missing_pinned_output_waits_while_the_microphone_keeps_working() {
        let mic = enumerate_devices().unwrap().microphones.into_iter().find(|d| d.is_default).expect("requires a microphone");
        let mut session = start_capture(Some(Endpoint::Fixed(mic.id.clone())), Some(Endpoint::Fixed("unavailable-test-output".into())), false)
            .expect("a pinned device that is not connected must not fail the start");
        let deadline = Instant::now() + Duration::from_secs(4);
        let (mut mic_level, mut output_waiting, mut stopped) = (false, false, false);
        while !(mic_level && output_waiting) && Instant::now() < deadline {
            match session.receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(AudioEvent::Level { source: AudioSource::Microphone, dbfs }) => mic_level |= dbfs > -120.0,
                Ok(AudioEvent::Route { source: AudioSource::System, devices, status }) => output_waiting = devices.is_empty() && status.contains("Жду"),
                Ok(AudioEvent::Stopped | AudioEvent::Error(_)) | Err(_) => { stopped = true; break; }
                _ => {}
            }
        }
        session.request_stop();
        while !stopped && !matches!(session.receiver.recv_timeout(Duration::from_secs(3)).unwrap(), AudioEvent::Stopped) {}
        session.join().unwrap();
        assert!(mic_level && output_waiting && !stopped, "microphone {mic_level}, output waiting {output_waiting}, stopped {stopped}");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Plays three seconds of digital silence from a helper process to the default output."]
    fn another_program_playing_sound_marks_the_output_as_in_use() {
        let _com = ComApartment::new().unwrap();
        let enumerator = DeviceEnumerator::new().unwrap();
        let output = default_id(&enumerator, Direction::Render, wasapi::Role::Console).expect("requires an output device");
        if endpoint_in_use(&enumerator, &output) { eprintln!("Skipped: another program is already playing sound."); return; }
        let wav = std::env::temp_dir().join(format!("wwt-silence-{}.wav", std::process::id()));
        let frames = 3 * 8000_u32;
        let mut bytes = Vec::from(*b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(*b"WAVEfmt ");
        bytes.extend([16, 0, 0, 0, 1, 0, 1, 0]);
        bytes.extend(8000_u32.to_le_bytes());
        bytes.extend(16000_u32.to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(*b"data");
        bytes.extend((frames * 2).to_le_bytes());
        bytes.resize(bytes.len() + frames as usize * 2, 0);
        std::fs::write(&wav, bytes).unwrap();
        let mut player = std::process::Command::new("powershell").args(["-NoProfile", "-Command"])
            .arg(format!("(New-Object System.Media.SoundPlayer '{}').PlaySync()", wav.display())).spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut seen = false;
        while !seen && Instant::now() < deadline { seen = endpoint_in_use(&enumerator, &output); thread::sleep(Duration::from_millis(50)); }
        let _ = player.wait();
        let _ = std::fs::remove_file(wav);
        assert!(seen, "A sound played by another process must be visible as an active session");
    }
    #[cfg(windows)]
    #[test]
    fn automatic_output_adds_the_call_device_only_while_a_call_plays_there() {
        let (music, call) = (Some("stereo".to_string()), Some("hands-free".to_string()));
        assert_eq!(plan_outputs(music.clone(), call.clone(), false), ["stereo"]);
        assert_eq!(plan_outputs(music.clone(), call.clone(), true), ["stereo", "hands-free"]);
        // One device serves both roles: it is opened once.
        assert_eq!(plan_outputs(music.clone(), music, true), ["stereo"]);
        assert_eq!(plan_outputs(None, call.clone(), true), ["hands-free"]);
        assert!(plan_outputs(None, call, false).is_empty());
        assert!(plan_outputs(None, None, true).is_empty());
    }
    #[cfg(windows)]
    #[test]
    fn automatic_microphone_avoids_a_bluetooth_headset_while_another_microphone_exists() {
        let mic = |id: &str, hands_free| Microphone { id: id.into(), hands_free, physical: true };
        let both = [mic("headset", true), mic("laptop", false)];
        assert_eq!(choose_microphone(Some("headset"), &both), Some("laptop".into()));
        assert_eq!(choose_microphone(Some("laptop"), &both), Some("laptop".into()));
        // A headset is still better than no microphone at all.
        assert_eq!(choose_microphone(Some("headset"), &[mic("headset", true)]), Some("headset".into()));
        assert_eq!(choose_microphone(Some("usb"), &[mic("headset", true), mic("usb", false), mic("laptop", false)]), Some("usb".into()));
        assert_eq!(choose_microphone(None, &both), None);
    }
    #[cfg(windows)]
    #[test]
    fn automatic_microphone_never_swaps_a_headset_for_a_virtual_device() {
        // A virtual cable or "Stereo Mix" records no voice: the headset stays the better choice.
        let devices = [Microphone { id: "virtual-cable".into(), hands_free: false, physical: false },
                       Microphone { id: "headset".into(), hands_free: true, physical: true }];
        assert_eq!(choose_microphone(Some("headset"), &devices), Some("headset".into()));
        let with_laptop = [devices[0].clone(), devices[1].clone(), Microphone { id: "laptop".into(), hands_free: false, physical: true }];
        assert_eq!(choose_microphone(Some("headset"), &with_laptop), Some("laptop".into()));
        // A virtual device the user made the default is still respected.
        assert_eq!(choose_microphone(Some("virtual-cable"), &with_laptop), Some("virtual-cable".into()));
    }
    #[cfg(windows)]
    #[test]
    fn a_call_device_stays_attached_for_a_moment_after_the_call_goes_quiet() {
        let mut linger = Linger::default();
        let t = Instant::now();
        assert!(!linger.update(t, false));
        assert!(linger.update(t, true));
        assert!(linger.update(t + Duration::from_secs(4), false));
        assert!(!linger.update(t + Duration::from_secs(6), false));
    }
    fn feed(segmenter: &mut Segmenter, value: f32, seconds: f64, origin: Instant, output: &mut Vec<AudioSegment>) {
        for block in 0..(seconds * 50.0) as u32 {
            output.extend(segmenter.push(&vec![value; 320], origin + Duration::from_millis(block as u64 * 20)).unwrap());
        }
    }
    #[test]
    fn silence_never_produces_a_phrase_and_memory_is_bounded() {
        let mut s = Segmenter::new(AudioSource::System);
        let mut out = vec![];
        feed(&mut s, 0.0, 30.0, Instant::now(), &mut out);
        assert!(out.is_empty());
        assert!(s.buffered_frames() <= 3200);
    }
    #[test]
    fn quiet_syllables_above_the_background_reach_the_recogniser() {
        for packet in [10, 20] {
            let mut s = Segmenter::new(AudioSource::Microphone);
            s.early_copies = true;
            let (mut phrases, mut copies, mut at) = (vec![], vec![], Instant::now());
            for (level, ms) in [(0.0002, 400), (0.002, 100), (0.0002, 180), (0.0016, 100),
                                (0.0002, 180), (0.002, 100), (0.0002, 800)] {
                live(&mut s, level, ms, packet, at, &mut phrases, &mut copies);
                at += Duration::from_millis(ms);
            }
            assert_eq!(phrases.len(), 1, "{packet} ms packets");
            assert_eq!(phrases[0].samples.iter().filter(|v| **v > 0.001).count(), 4800);
            assert!(copies.is_empty());
        }
    }
    #[test]
    fn faint_syllables_reach_the_recogniser_when_they_stand_out() {
        // (background, syllable, how many of 100 ms). All are far below the voice gate; the second kind is only
        // twice as loud as its background.
        for (background, syllable, count) in [(0.0001, 0.0004, 3), (0.00025, 0.0005, 5)] {
            for packet in [10, 20] {
                let mut s = Segmenter::new(AudioSource::Microphone);
                let (mut phrases, mut copies, mut at) = (vec![], vec![], Instant::now());
                live(&mut s, background, 400, packet, at, &mut phrases, &mut copies);
                at += Duration::from_millis(400);
                for _ in 0..count {
                    live(&mut s, syllable, 100, packet, at, &mut phrases, &mut copies);
                    live(&mut s, background, 200, packet, at + Duration::from_millis(100), &mut phrases, &mut copies);
                    at += Duration::from_millis(300);
                }
                live(&mut s, background, 600, packet, at, &mut phrases, &mut copies);
                assert_eq!(phrases.len(), 1, "{syllable} over {background}, {packet} ms packets");
                assert_eq!(phrases[0].samples.iter().filter(|v| **v == syllable).count(), count * 1600);
            }
        }
    }
    #[test]
    fn faint_speech_well_before_the_voice_stays_in_the_phrase() {
        let mut s = Segmenter::new(AudioSource::System);
        let (mut phrases, mut copies, t) = (vec![], vec![], Instant::now());
        live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.0004, 100, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.0, 150, 10, t + Duration::from_millis(500), &mut phrases, &mut copies);
        live(&mut s, 0.05, 600, 10, t + Duration::from_millis(650), &mut phrases, &mut copies);
        live(&mut s, 0.0, 650, 10, t + Duration::from_millis(1250), &mut phrases, &mut copies);
        assert_eq!(phrases.len(), 1);
        // 200 ms before the faint word, not before the loud one.
        assert_eq!(phrases[0].started_at, t + Duration::from_millis(200));
    }
    #[test]
    fn a_faint_sound_right_before_the_voice_does_not_move_the_start_of_the_phrase() {
        // A breath or a rustle: heard now, but ordinary speech must reach Whisper with the beginning it always had.
        let mut s = Segmenter::new(AudioSource::System);
        let (mut phrases, mut copies, t) = (vec![], vec![], Instant::now());
        live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.0004, 100, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.05, 600, 10, t + Duration::from_millis(500), &mut phrases, &mut copies);
        live(&mut s, 0.0, 650, 10, t + Duration::from_millis(1100), &mut phrases, &mut copies);
        assert_eq!(phrases.len(), 1);
        assert_eq!((phrases[0].started_at, phrases[0].speech_end), (t + Duration::from_millis(300), t + Duration::from_millis(1100)));
        // 100 ms of silence, 100 ms of the faint sound, the voice and the pause: 1450 ms.
        let heard = &phrases[0].samples;
        assert_eq!((heard.len(), heard[1599], heard[1600], heard[3199], heard[3200]), (23_200, 0.0, 0.0004, 0.0004, 0.05));
    }
    #[test]
    fn a_faint_sound_does_not_make_a_phrase_of_a_short_noise() {
        // 120 ms is too short for a phrase. The faint 100 ms before it must not be counted in.
        let mut s = Segmenter::new(AudioSource::Microphone);
        let (mut phrases, mut copies, t) = (vec![], vec![], Instant::now());
        live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.0004, 100, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.05, 120, 10, t + Duration::from_millis(500), &mut phrases, &mut copies);
        live(&mut s, 0.0, 800, 10, t + Duration::from_millis(620), &mut phrases, &mut copies);
        assert!(phrases.is_empty() && copies.is_empty());
    }
    #[test]
    fn quiet_background_and_an_isolated_click_do_not_become_speech() {
        let mut s = Segmenter::new(AudioSource::Microphone);
        let (mut phrases, mut at) = (vec![], Instant::now());
        for (level, ms) in [(0.0, 400), (0.0015, 25_000), (0.02, 20), (0.0015, 1000)] {
            feed(&mut s, level, ms as f64 / 1000.0, at, &mut phrases);
            at += Duration::from_millis(ms);
        }
        assert!(phrases.is_empty() && s.flush(at).is_none());
    }
    #[test]
    fn a_quiet_sound_in_a_normal_pause_does_not_delay_the_phrase() {
        let mut s = Segmenter::new(AudioSource::System);
        let (mut phrases, t) = (vec![], Instant::now());
        feed(&mut s, 0.05, 1.0, t, &mut phrases);
        feed(&mut s, 0.0, 0.5, t + Duration::from_secs(1), &mut phrases);
        feed(&mut s, 0.002, 0.16, t + Duration::from_millis(1500), &mut phrases);
        assert_eq!(phrases.len(), 1);
        assert_eq!(phrases[0].speech_end, t + Duration::from_secs(1));
        assert_eq!(phrases[0].ready_at, t + Duration::from_millis(1660));
    }
    #[test]
    fn pause_splits_phrases_and_preserves_preroll() {
        let mut s = Segmenter::new(AudioSource::Microphone);
        let t = Instant::now(); let mut out = vec![];
        feed(&mut s, 0.0, 0.4, t, &mut out);
        feed(&mut s, 0.1, 0.6, t + Duration::from_millis(400), &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_secs(1), &mut out);
        feed(&mut s, 0.2, 0.6, t + Duration::from_millis(1800), &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(2400), &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].started_at, t + Duration::from_millis(200));
        assert_eq!(out[0].speech_end, t + Duration::from_secs(1));
        assert_eq!(out[0].source, AudioSource::Microphone);
    }
    #[test]
    fn idle_loopback_finishes_without_new_silence_packets() {
        let mut s = Segmenter::new(AudioSource::System);
        let t = Instant::now(); let mut out = vec![];
        feed(&mut s, 0.2, 0.6, t, &mut out);
        assert!(s.expire(t + Duration::from_millis(1240)).is_none());
        let result = s.expire(t + Duration::from_millis(1250));
        assert!(result.is_some());
        assert_eq!(result.unwrap().samples.len(), 9600);
    }
    #[test]
    fn long_speech_is_bounded_without_dropped_samples() {
        let mut s = Segmenter::new(AudioSource::System);
        let t = Instant::now(); let mut out = vec![];
        feed(&mut s, 0.1, 61.0, t, &mut out);
        if let Some(last) = s.expire(t + Duration::from_secs(62)) { out.push(last); }
        assert_eq!(out.iter().map(|s| s.samples.len()).sum::<usize>(), 61 * SAMPLE_RATE as usize);
        assert!(out.iter().all(|s| s.samples.len() <= 20 * SAMPLE_RATE as usize));
        // Whisper needs context: a forced split must not produce tiny fragments either.
        assert!(out[..out.len() - 1].iter().all(|s| s.samples.len() >= 14 * SAMPLE_RATE as usize));
    }
    #[test]
    fn long_phrase_ends_at_a_breath_pause_instead_of_a_timer() {
        let mut s = Segmenter::new(AudioSource::System);
        let t = Instant::now(); let mut out = vec![];
        feed(&mut s, 0.1, 9.0, t, &mut out);
        feed(&mut s, 0.0, 0.5, t + Duration::from_secs(9), &mut out);
        feed(&mut s, 0.1, 3.0, t + Duration::from_millis(9500), &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(12500), &mut out);
        assert_eq!(out.len(), 2);
        // 9 s of speech plus the 400 ms of silence that closes a phrase of this length.
        assert_eq!(out[0].samples.len(), 150_400);
        assert_eq!(out[0].speech_end, t + Duration::from_secs(9));
        // 100 ms of pre-roll, 3 s of speech and the pause that closes a short phrase:
        // 650 ms, reached at the 660 ms boundary of these 20 ms test blocks.
        assert_eq!(out[1].samples.len(), 60_160);
    }
    #[test]
    fn the_pause_that_ends_a_phrase_shrinks_as_the_phrase_grows() {
        // (seconds of speech, pause in ms, whether the pause must end the phrase)
        let cases = [(3.0, 500, false), (3.0, 700, true), (7.0, 360, false), (7.0, 440, true),
                     (12.0, 200, false), (12.0, 300, true), (16.0, 160, false), (16.0, 200, true)];
        for (speech, pause_ms, splits) in cases {
            let mut s = Segmenter::new(AudioSource::Microphone);
            let t = Instant::now(); let mut out = vec![];
            let pause_at = t + Duration::from_secs_f64(speech);
            feed(&mut s, 0.1, speech, t, &mut out);
            feed(&mut s, 0.0, pause_ms as f64 / 1000.0, pause_at, &mut out);
            let resumed = pause_at + Duration::from_millis(pause_ms);
            feed(&mut s, 0.1, 1.0, resumed, &mut out);
            feed(&mut s, 0.0, 0.8, resumed + Duration::from_secs(1), &mut out);
            assert_eq!(out.len(), if splits { 2 } else { 1 }, "{speech} s of speech, {pause_ms} ms pause");
        }
    }
    #[test]
    fn a_forced_split_keeps_its_remainder_when_the_stream_had_holes() {
        let mut s = Segmenter::new(AudioSource::System);
        let t = Instant::now(); let mut out = vec![];
        // Loopback delivers nothing while the far side of a call stutters: three 300 ms holes.
        feed(&mut s, 0.1, 1.0, t, &mut out);
        feed(&mut s, 0.1, 1.0, t + Duration::from_millis(1300), &mut out);
        feed(&mut s, 0.1, 1.0, t + Duration::from_millis(2600), &mut out);
        feed(&mut s, 0.1, 17.0, t + Duration::from_millis(3900), &mut out);
        assert_eq!(out.len(), 1, "20 s of samples force one split");
        // The capture loop checks for a finished phrase right after every packet.
        out.extend(s.expire(t + Duration::from_millis(20_910)));
        feed(&mut s, 0.1, 2.0, t + Duration::from_millis(20_900), &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(22_900), &mut out);
        assert_eq!(out.len(), 2, "the remainder continues as one phrase");
        // 22 s of speech and the 660 ms of silence that closes the second phrase.
        assert_eq!(out.iter().map(|s| s.samples.len()).sum::<usize>(), 22 * SAMPLE_RATE as usize + 10_560);
    }
    #[test]
    fn speech_without_pauses_is_split_at_its_quietest_moment() {
        let mut s = Segmenter::new(AudioSource::System);
        let t = Instant::now(); let mut out = vec![];
        feed(&mut s, 0.1, 17.0, t, &mut out);
        // Softer than the surrounding speech, but still far above the voice gate: not a pause.
        feed(&mut s, 0.01, 0.2, t + Duration::from_secs(17), &mut out);
        feed(&mut s, 0.1, 7.8, t + Duration::from_millis(17200), &mut out);
        if let Some(last) = s.expire(t + Duration::from_secs(27)) { out.push(last); }
        assert_eq!(out.len(), 2);
        let cut = out[0].samples.len();
        assert!((272_000..=275_200).contains(&cut), "the split landed at sample {cut}");
        assert_eq!(out.iter().map(|s| s.samples.len()).sum::<usize>(), 25 * SAMPLE_RATE as usize);
        assert_eq!(out[1].started_at, out[0].started_at + frames_duration(cut));
        assert!(!out[0].unreliable && !out[1].unreliable);
    }
    #[test]
    fn rejects_nonfinite_samples() {
        let mut s = Segmenter::new(AudioSource::System);
        assert!(s.push(&[f32::NAN], Instant::now()).is_err());
    }
    #[test]
    fn phrases_and_copies_are_never_dropped_however_many_levels_wait_before_them() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..1000 { tx.send(AudioEvent::Level { source: AudioSource::System, dbfs: -20.0 }).unwrap(); }
        let now = Instant::now();
        emit_segment(&tx, AudioSegment { source: AudioSource::System, playback: vec![], samples: vec![0.1; 6400], sample_rate: SAMPLE_RATE,
            started_at: now, speech_end: now, ready_at: now, unreliable: false, early: None }).unwrap();
        emit_early(&tx, EarlyCopy { id: 1, source: AudioSource::System, playback: vec![], samples: vec![0.1; 6400], closes_at: now });
        let events: Vec<AudioEvent> = rx.try_iter().collect();
        assert_eq!(events.len(), 1002);
        assert!(matches!(events[1000], AudioEvent::Segment(_)) && matches!(events[1001], AudioEvent::Early(_)));
    }
    #[test]
    fn loopback_resume_after_observed_idle_is_not_capture_overflow() {
        assert!(is_idle_loopback_resume(AudioSource::System, Some(Duration::from_millis(2500)), Duration::from_millis(10), Duration::from_millis(200)));
        assert!(!is_idle_loopback_resume(AudioSource::Microphone, Some(Duration::from_millis(2500)), Duration::from_millis(10), Duration::from_millis(200)));
        assert!(!is_idle_loopback_resume(AudioSource::System, None, Duration::from_millis(10), Duration::from_millis(200)));
        assert!(!is_idle_loopback_resume(AudioSource::System, Some(Duration::from_millis(2500)), Duration::from_millis(250), Duration::from_millis(200)));
    }
    #[test]
    fn zero_loopback_boundary_between_quiet_packets_is_not_lost_speech() {
        let poll = Duration::from_micros(10407); let buffer = Duration::from_millis(200);
        assert!(is_quiet_stream_boundary(AudioSource::System, poll, buffer, false, 0.00024, 0.0));
        assert!(is_quiet_stream_boundary(AudioSource::Microphone, poll, buffer, false, 0.0, 0.0));
        assert!(!is_quiet_stream_boundary(AudioSource::System, Duration::from_millis(250), buffer, false, 0.0, 0.0));
        assert!(!is_quiet_stream_boundary(AudioSource::System, poll, buffer, true, 0.0, 0.0));
        assert!(!is_quiet_stream_boundary(AudioSource::System, poll, buffer, false, 0.1, 0.0));
        assert!(!is_quiet_stream_boundary(AudioSource::System, poll, buffer, false, 0.0, 0.1));
    }
    #[test]
    fn microphone_noise_floor_transition_does_not_stop_after_a_completed_phrase() {
        let poll = Duration::from_micros(10548);
        let buffer = Duration::from_millis(200);
        assert!(is_quiet_stream_boundary(AudioSource::Microphone, poll, buffer, false, 0.00003640696, 0.000039173268));
        assert!(!is_quiet_stream_boundary(AudioSource::Microphone, poll, buffer, true, 0.00003640696, 0.000039173268));
        assert!(!is_quiet_stream_boundary(AudioSource::Microphone, Duration::from_millis(250), buffer, false, 0.00003640696, 0.000039173268));
        assert!(!is_quiet_stream_boundary(AudioSource::Microphone, poll, buffer, false, 0.00011, 0.000039173268));
        assert!(!is_quiet_stream_boundary(AudioSource::Microphone, poll, buffer, false, 0.00003640696, 0.00011));
    }
    #[test]
    fn discontinuity_marks_adjacent_phrases_but_capture_can_continue() {
        let mut s = Segmenter::new(AudioSource::Microphone);
        let t = Instant::now(); let mut out = vec![];
        feed(&mut s, 0.1, 0.6, t, &mut out);
        let previous = s.discontinuity(t + Duration::from_millis(600));
        assert!(previous.is_some());
        assert!(previous.unwrap().unreliable);
        feed(&mut s, 0.2, 0.6, t + Duration::from_secs(1), &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(1600), &mut out);
        feed(&mut s, 0.3, 0.6, t + Duration::from_secs(3), &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(3600), &mut out);
        assert_eq!(out.len(), 2);
        assert!(out[0].unreliable);
        assert!(!out[1].unreliable);
    }
    #[test]
    fn recoverable_stream_flag_produces_warning_instead_of_error() {
        let (tx, rx) = mpsc::channel();
        let mut s = Segmenter::new(AudioSource::System);
        let mut last_warning = None;
        assert!(recover_discontinuity(&tx, &mut s, AudioSource::System, &mut last_warning).is_ok());
        // The warning names the source the way the window does.
        assert!(matches!(rx.try_recv(), Ok(AudioEvent::Warning(text)) if text.starts_with("Звук компьютера:")));
        let mut out = vec![]; let t = Instant::now();
        feed(&mut s, 0.2, 0.6, t, &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(600), &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].unreliable);
    }
    #[test]
    fn warning_coalesces_but_later_phrase_still_keeps_gap_marker() {
        let (tx, rx) = mpsc::channel();
        let mut s = Segmenter::new(AudioSource::Microphone);
        let mut last_warning = None;
        recover_discontinuity(&tx, &mut s, AudioSource::Microphone, &mut last_warning).unwrap();
        recover_discontinuity(&tx, &mut s, AudioSource::Microphone, &mut last_warning).unwrap();
        assert_eq!(rx.try_iter().filter(|event|matches!(event,AudioEvent::Warning(_))).count(), 1);
        let mut out = vec![]; let t = Instant::now();
        feed(&mut s, 0.2, 0.6, t, &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(600), &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].unreliable);
    }
    #[test]
    fn tiny_noise_after_gap_does_not_consume_the_next_phrase_marker() {
        let mut s = Segmenter::new(AudioSource::System);
        let t = Instant::now(); let mut out = vec![];
        assert!(s.discontinuity(t).is_none());
        feed(&mut s, 0.2, 0.1, t, &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(100), &mut out);
        assert!(out.is_empty());
        feed(&mut s, 0.2, 0.6, t + Duration::from_secs(2), &mut out);
        feed(&mut s, 0.0, 0.8, t + Duration::from_millis(2600), &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].unreliable);
    }
    /// Feeds packets of `packet_ms` the way the Windows capture loop does: after every packet it asks for an early copy.
    fn live(s: &mut Segmenter, value: f32, ms: u64, packet_ms: u64, origin: Instant, phrases: &mut Vec<AudioSegment>, copies: &mut Vec<EarlyCopy>) {
        for packet in 0..ms / packet_ms {
            let at = origin + Duration::from_millis(packet * packet_ms);
            phrases.extend(s.push(&vec![value; packet_ms as usize * 16], at).unwrap());
            copies.extend(s.early_copy(at + Duration::from_millis(packet_ms)));
        }
    }
    /// Feeds stretches of (level, ms) in 10 ms packets from `t`. Returns the phrases and the moment after the last packet.
    fn play(s: &mut Segmenter, t: Instant, stretches: &[(f32, u64)]) -> (Vec<AudioSegment>, Instant) {
        let (mut phrases, mut copies, mut at) = (vec![], vec![], t);
        for &(level, ms) in stretches {
            live(s, level, ms, 10, at, &mut phrases, &mut copies);
            at += Duration::from_millis(ms);
        }
        (phrases, at)
    }
    /// A splitter that takes early copies, after `before_ms` of silence and a second of voice.
    fn spoken(before_ms: u64, t: Instant, phrases: &mut Vec<AudioSegment>, copies: &mut Vec<EarlyCopy>) -> Segmenter {
        let mut s = Segmenter::new(AudioSource::System);
        s.early_copies = true;
        live(&mut s, 0.0, before_ms, 10, t, phrases, copies);
        live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(before_ms), phrases, copies);
        s
    }
    #[test]
    fn an_early_copy_is_taken_once_after_a_quarter_second_of_flat_silence() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        let end = t + Duration::from_millis(1400);
        live(&mut s, 0.0, 280, 10, end, &mut phrases, &mut copies);
        assert!(copies.is_empty(), "the first 50 ms still hold the voice in their average, then 250 ms must pass");
        live(&mut s, 0.0, 370, 10, end + Duration::from_millis(280), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len()), (1, 1));
        // 200 ms before the voice, the second of voice and 290 ms of the pause.
        assert_eq!((copies[0].samples.len(), copies[0].closes_at), (23_840, end + Duration::from_millis(650)));
        assert_eq!((phrases[0].early, phrases[0].samples.len()), (Some(copies[0].id), 29_600));
        assert!(phrases[0].samples[..23_840] == copies[0].samples[..]);
    }
    #[test]
    fn steady_noise_counts_as_silence_only_when_it_is_no_louder_than_before_the_voice() {
        // (level before the voice, level of the pause, whether the pause is flat)
        for (before, pause, flat) in [(0.0005, 0.0005, true), (0.0002, 0.0005, false)] {
            let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
            let mut s = Segmenter::new(AudioSource::Microphone);
            s.early_copies = true;
            live(&mut s, before, 400, 10, t, &mut phrases, &mut copies);
            live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
            live(&mut s, pause, 650, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
            assert_eq!((phrases.len(), copies.len(), phrases[0].early.is_some()), (1, usize::from(flat), flat), "{before} then {pause}");
        }
    }
    #[test]
    fn a_voice_after_the_copy_cancels_it_and_the_next_pause_brings_a_new_one() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        live(&mut s, 0.1, 200, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
        live(&mut s, 0.0, 650, 10, t + Duration::from_millis(1900), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len()), (2, 1));
        assert_ne!(copies[0].id, copies[1].id);
        assert_eq!((phrases[0].early, copies[1].samples.len()), (Some(copies[1].id), 31_840));
        // Stopped right after the voice came back, the phrase carries no copy at all.
        let (mut phrases, mut copies) = (vec![], vec![]);
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        live(&mut s, 0.1, 200, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
        assert_eq!((copies.len(), s.flush(t + Duration::from_millis(1900)).unwrap().early), (1, None));
    }
    #[test]
    fn a_faint_sound_after_the_copy_cancels_it() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        // Three times quieter than the voice gate, ten times louder than the silence: the end of a word trailing off.
        live(&mut s, 0.001, 100, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
        live(&mut s, 0.0, 250, 10, t + Duration::from_millis(1800), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (1, 1, None));
    }
    #[test]
    fn a_copy_that_would_come_too_late_is_not_taken() {
        // The faint ending lasts 300 ms: flat silence is a quarter second old only 590 ms after the voice,
        // 60 ms before the pause closes the phrase.
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        live(&mut s, 0.001, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        live(&mut s, 0.0, 350, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
    }
    #[test]
    fn only_a_phrase_shorter_than_five_seconds_gets_a_copy() {
        // Five seconds of voice, then silence in packets: the copy would come 110 ms before the phrase closes.
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::System);
        s.early_copies = true;
        live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.1, 5000, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.0, 400, 10, t + Duration::from_millis(5400), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
        // No packets after the voice: a quarter second later the pause of a five-second phrase still has
        // exactly the 150 ms a copy needs. The length alone rules the copy out.
        for (ms, taken) in [(5000, false), (4000, true)] {
            let (mut phrases, mut copies) = (vec![], vec![]);
            let mut s = Segmenter::new(AudioSource::System);
            s.early_copies = true;
            live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
            live(&mut s, 0.1, ms, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
            assert_eq!(s.early_copy(t + Duration::from_millis(400 + ms + 250)).is_some(), taken, "{ms} ms of voice");
        }
    }
    #[test]
    fn sound_louder_than_half_the_voice_gate_is_never_silence() {
        // A noisy microphone: the background is two thirds of the voice gate, and one and a half of it is the gate
        // itself. Were that the limit, every faint word after the voice would pass for silence.
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::Microphone);
        s.early_copies = true;
        live(&mut s, 0.002, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.002, 650, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
        // A quieter room, where the pause is flat and the copy is taken. Then a sound that one and a half of the
        // background would still let through, but louder than half the gate: the copy is cancelled.
        let (mut phrases, mut copies) = (vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::Microphone);
        s.early_copies = true;
        live(&mut s, 0.0012, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.0012, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        live(&mut s, 0.0017, 350, 10, t + Duration::from_millis(1700), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (1, 1, None));
    }
    #[test]
    fn a_phrase_quieter_than_the_voice_gate_gets_no_number() {
        // (level of 300 ms of voice, copies taken). The first phrase is too quiet already when the copy is due.
        // The second is loud enough then, but not with the whole pause added.
        for (voice, taken) in [(0.0035, 0), (0.0053, 1)] {
            let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
            let mut s = Segmenter::new(AudioSource::Microphone);
            s.early_copies = true;
            live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
            live(&mut s, voice, 300, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
            live(&mut s, 0.0, 650, 10, t + Duration::from_millis(700), &mut phrases, &mut copies);
            assert_eq!((copies.len(), phrases.len(), phrases[0].early), (taken, 1, None), "voice at {voice}");
        }
    }
    #[test]
    fn a_sound_too_short_for_a_phrase_gets_no_copy() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::System);
        s.early_copies = true;
        live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.1, 100, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.0, 800, 10, t + Duration::from_millis(500), &mut phrases, &mut copies);
        assert!(copies.is_empty() && phrases.is_empty());
    }
    #[test]
    fn time_without_packets_counts_as_flat_silence() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = spoken(400, t, &mut phrases, &mut copies);
        let end = t + Duration::from_millis(1400);
        assert!(s.early_copy(end + Duration::from_millis(240)).is_none());
        let copy = s.early_copy(end + Duration::from_millis(250)).expect("a quarter second without packets");
        assert!(s.early_copy(end + Duration::from_millis(300)).is_none(), "one live copy at a time");
        assert!(s.expire(end + Duration::from_millis(640)).is_none());
        let phrase = s.expire(end + Duration::from_millis(650)).unwrap();
        assert_eq!((phrase.early, phrase.samples.len()), (Some(copy.id), 19_200));
        assert!(phrase.samples == copy.samples);
    }
    #[test]
    fn a_phrase_without_sound_before_the_voice_gets_a_copy_only_while_no_packets_arrive() {
        // The sound of the computer has just started: there is no background to compare the pause with.
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let end = t + Duration::from_secs(1);
        let mut s = spoken(0, t, &mut phrases, &mut copies);
        live(&mut s, 0.0, 650, 10, end, &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
        // No packets at all: the copy is the whole phrase, and the phrase closes as that very sound.
        let mut s = spoken(0, t, &mut phrases, &mut copies);
        let copy = s.early_copy(end + Duration::from_millis(250)).unwrap();
        assert_eq!(s.expire(end + Duration::from_millis(650)).unwrap().early, Some(copy.id));
        // One packet after the copy, even a silent one, and the phrase is no longer that sound.
        let mut s = spoken(0, t, &mut phrases, &mut copies);
        assert!(s.early_copy(end + Duration::from_millis(250)).is_some());
        assert!(s.push(&[0.0; 160], end + Duration::from_millis(300)).unwrap().is_empty());
        assert_eq!(s.expire(end + Duration::from_millis(650)).unwrap().early, None);
    }
    #[test]
    fn stopping_or_a_gap_in_the_stream_during_the_pause_keeps_the_number() {
        for gap in [false, true] {
            let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
            let mut s = spoken(400, t, &mut phrases, &mut copies);
            live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
            let now = t + Duration::from_millis(1700);
            let phrase = if gap { s.discontinuity(now) } else { s.flush(now) }.unwrap();
            assert_eq!((phrase.early, phrase.unreliable), (Some(copies[0].id), gap));
        }
    }
    #[test]
    fn without_the_graphics_card_no_copy_is_taken() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::System);
        live(&mut s, 0.0, 400, 10, t, &mut phrases, &mut copies);
        live(&mut s, 0.1, 1000, 10, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.0, 650, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        assert_eq!((copies.len(), phrases.len(), phrases[0].early), (0, 1, None));
    }
    #[test]
    fn packets_of_twenty_milliseconds_follow_the_same_rule() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::System);
        s.early_copies = true;
        live(&mut s, 0.0, 400, 20, t, &mut phrases, &mut copies);
        live(&mut s, 0.1, 1000, 20, t + Duration::from_millis(400), &mut phrases, &mut copies);
        live(&mut s, 0.0, 660, 20, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        // Three packets are the shortest run of 50 ms, thirteen flat ones the shortest of 250 ms:
        // the copy comes 300 ms after the voice.
        assert_eq!((copies.len(), copies[0].samples.len()), (1, 24_000));
        assert_eq!((phrases.len(), phrases[0].early, phrases[0].samples.len()), (1, Some(copies[0].id), 29_760));
    }
    #[test]
    fn copies_of_different_splitters_never_share_a_number() {
        // The main output and the device for calls are cut by two splitters of one source.
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        for _ in 0..2 {
            let mut s = spoken(400, t, &mut phrases, &mut copies);
            live(&mut s, 0.0, 300, 10, t + Duration::from_millis(1400), &mut phrases, &mut copies);
        }
        assert_eq!(copies.len(), 2);
        assert_ne!(copies[0].id, copies[1].id);
    }
    #[test]
    fn a_forced_split_carries_no_number() {
        let (t, mut phrases, mut copies) = (Instant::now(), vec![], vec![]);
        let mut s = Segmenter::new(AudioSource::System);
        s.early_copies = true;
        live(&mut s, 0.1, 21_000, 10, t, &mut phrases, &mut copies);
        assert_eq!((phrases.len(), phrases[0].early, copies.len()), (1, None, 0));
    }
    #[test]
    fn a_recording_is_split_with_the_copies_its_phrases_closed_with() {
        let recording: Vec<f32> = [(0.0, 4800), (0.1, 16_000), (0.0, 16_000)].iter().flat_map(|(value, frames)| vec![*value; *frames]).collect();
        let phrases = split_phrases_with_copies(&recording);
        assert_eq!(phrases.len(), 1);
        assert_eq!((phrases[0].0.len(), phrases[0].1.as_ref().map(Vec::len)), (29_600, Some(23_840)));
    }
    #[test]
    fn quiet_speech_without_sharp_syllables_stays_one_phrase() {
        // Only the first 130 ms rise above the recent level: 0.9.0 closed the phrase inside the words and dropped it.
        for packet in [10, 20] {
            let mut s = Segmenter::new(AudioSource::System);
            let (mut phrases, mut copies, t) = (vec![], vec![], Instant::now());
            let mut at = t;
            for (level, ms) in [(0.0001, 1000), (0.002, 300), (0.001, 900), (0.0001, 800)] {
                live(&mut s, level, ms, packet, at, &mut phrases, &mut copies);
                at += Duration::from_millis(ms);
            }
            assert_eq!(phrases.len(), 1, "{packet} ms packets");
            assert_eq!(phrases[0].speech_end, t + Duration::from_millis(2200));
            assert_eq!(phrases[0].samples.iter().filter(|v| **v > 0.0005).count(), 19_200);
        }
    }
    #[test]
    fn a_quiet_word_reaches_the_recogniser() {
        // 120 ms of the word rise above the recent level: too little for a phrase in 0.9.0.
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let (phrases, _) = play(&mut s, t, &[(0.0001, 1000), (0.0008, 400), (0.0001, 800)]);
        assert_eq!(phrases.len(), 1);
        assert_eq!(phrases[0].speech_end, t + Duration::from_millis(1400));
        assert_eq!(phrases[0].samples.iter().filter(|v| **v == 0.0008).count(), 6400);
    }
    #[test]
    fn a_sound_holds_the_phrase_only_from_a_third_of_its_voice() {
        // (level after the voice, when the speech of the phrase ends)
        for (after, end_ms) in [(0.001, 1500), (0.002, 3500)] {
            let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
            let (phrases, _) = play(&mut s, t, &[(0.0001, 1000), (0.004, 500), (after, 2000), (0.0001, 800)]);
            assert_eq!(phrases.len(), 1, "{after}");
            assert_eq!(phrases[0].speech_end, t + Duration::from_millis(end_ms), "{after}");
        }
    }
    #[test]
    fn in_a_noisy_room_the_sound_must_stand_three_times_above_the_noise() {
        // The same sound after the same voice, above a third of that voice. It holds the phrase when it stands
        // three levels above the room: 4.7 times is enough, 2.8 times is not.
        for (room, end_ms) in [(0.0005, 1500), (0.0003, 2500), (0.0001, 2500)] {
            let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
            let (phrases, _) = play(&mut s, t, &[(room, 1000), (0.004, 500), (0.0014, 1000), (room, 800)]);
            assert_eq!((phrases.len(), phrases[0].speech_end), (1, t + Duration::from_millis(end_ms)), "room {room}");
        }
    }
    #[test]
    fn steady_noise_that_never_comes_down_is_not_a_phrase() {
        // A fan switches on. Its sound holds the phrase until it is the background itself, but it never counts as voice.
        let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
        let (phrases, at) = play(&mut s, t, &[(0.0001, 1000), (0.0006, 3700)]);
        // Three seconds on, the fan is all the background there is: 650 ms later the phrase is closed and dropped.
        assert!(phrases.is_empty() && s.buffered_frames() <= 3200);
        let (phrases, at) = play(&mut s, at, &[(0.0006, 4300)]);
        assert!(phrases.is_empty() && s.flush(at).is_none());
    }
    #[test]
    fn rises_in_a_noise_that_never_comes_down_count_as_they_did_without_the_hold() {
        // A noise switches on and stays; three times it swells for 50 ms. The hold keeps one phrase open through
        // all of it. Far apart, the swells are no more of a phrase than they were in 0.9.0, where a pause closed
        // each one; close together they were one phrase there too.
        for (between_ms, noise_phrases) in [(850, 0), (300, 1)] {
            let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
            // A phrase of real speech first: its half second of voice must not vouch for the noise after it.
            let (phrases, at) = play(&mut s, t, &[(0.0001, 1000), (0.004, 500), (0.0001, 1000)]);
            assert_eq!(phrases.len(), 1);
            let mut stretches = vec![(0.0001, 1000)];
            for _ in 0..3 { stretches.extend([(0.0006, between_ms), (0.001, 50)]); }
            stretches.push((0.0006, 3000));
            let (mut phrases, at) = play(&mut s, at, &stretches);
            phrases.extend(s.flush(at));
            assert_eq!(phrases.len(), noise_phrases, "{between_ms} ms between the swells");
        }
    }
    #[test]
    fn a_phrase_that_the_held_sound_completes_gets_an_early_copy() {
        // 190 ms of voice are too few for a phrase. The 600 ms that held it and then stopped make it one, for a copy too.
        let mut s = Segmenter::new(AudioSource::System);
        s.early_copies = true;
        let (mut phrases, mut copies, t) = (vec![], vec![], Instant::now());
        let mut at = t;
        for (level, ms) in [(0.0001, 1000), (0.008, 190), (0.0029, 600), (0.0001, 900)] {
            live(&mut s, level, ms, 10, at, &mut phrases, &mut copies);
            at += Duration::from_millis(ms);
        }
        assert_eq!((phrases.len(), copies.len()), (1, 1));
        assert_eq!(phrases[0].early, Some(copies[0].id));
    }
    #[test]
    fn digital_silence_is_not_the_background() {
        // A recording starts after silence and brings its own noise. Were silence the background, that noise
        // (above a third of the voice) would hold the phrase.
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let (phrases, _) = play(&mut s, t, &[(0.0, 1000), (0.0013, 400), (0.0035, 500), (0.0013, 2000)]);
        assert_eq!((phrases.len(), phrases[0].speech_end), (1, t + Duration::from_millis(1900)));
    }
    #[test]
    fn after_a_clear_voice_nothing_holds_the_phrase() {
        // (a 20 ms peak of clear voice inside the word, when the speech of the phrase ends)
        for (peak, end_ms) in [(true, 1500), (false, 2500)] {
            let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
            let word = if peak { vec![(0.004, 480), (0.02, 20)] } else { vec![(0.004, 500)] };
            let stretches = [vec![(0.0001, 1000)], word, vec![(0.002, 1000), (0.0001, 800)]].concat();
            let (phrases, _) = play(&mut s, t, &stretches);
            assert_eq!((phrases.len(), phrases[0].speech_end), (1, t + Duration::from_millis(end_ms)), "peak {peak}");
        }
    }
    #[test]
    fn a_quiet_word_before_a_silence_without_packets_reaches_the_recogniser() {
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let (phrases, end) = play(&mut s, t, &[(0.0001, 1000), (0.0008, 400)]);
        assert!(phrases.is_empty() && s.expire(end + Duration::from_millis(640)).is_none());
        assert_eq!(s.expire(end + Duration::from_millis(650)).unwrap().samples.len(), 9600);
    }
    #[test]
    fn stopping_after_a_quiet_word_keeps_it_and_starts_the_count_anew() {
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let (_, at) = play(&mut s, t, &[(0.0001, 1000), (0.0008, 400), (0.0001, 300)]);
        assert!(s.flush(at).is_some());
        assert_eq!((s.voiced_frames, s.held_frames), (0, 0));
        assert_eq!((s.voiced_level, s.held_level), (0.0, 0.0));
    }
    #[test]
    fn a_forced_split_counts_the_held_sound_of_the_remainder() {
        // Quiet speech with breaths of 150 ms, too short to close a phrase, for more than 20 s.
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let mut stretches = vec![(0.0001, 1000), (0.004, 300)];
        for _ in 0..38 { stretches.extend([(0.002, 400), (0.0001, 150)]); }
        stretches.push((0.0001, 800));
        let (mut phrases, mut copies, mut at, mut checked) = (vec![], vec![], t, false);
        for (level, ms) in stretches {
            for _ in 0..ms / 10 {
                live(&mut s, level, 10, 10, at, &mut phrases, &mut copies);
                at += Duration::from_millis(10);
                if phrases.len() == 1 && !checked {
                    checked = true;
                    // The split came 250 ms into a quiet stretch: 100 ms of it rose above the breath before it,
                    // 150 ms only held the phrase. The voice at 0.004 went away with the first phrase.
                    assert_eq!((at, s.voiced_frames, s.held_frames), (t + Duration::from_millis(20_800), 1600, 2400));
                    assert_eq!((s.run_frames, s.best_run), (1600, 1600));
                    assert!((s.voiced_level / 1600.0 - 0.002).abs() < 1e-6 && (s.held_level / 2400.0 - 0.002).abs() < 1e-6);
                    // The pause of the remainder is counted from its last block, though that block only held.
                    assert_eq!(s.last_voice, Some(at));
                }
            }
        }
        assert!(checked);
        // From 200 ms before the voice to 650 ms after the last quiet stretch: no sample is dropped.
        assert_eq!((phrases.len(), phrases.iter().map(|p| p.samples.len()).sum::<usize>()), (2, 350_400));
    }
    #[test]
    fn a_forced_split_counts_the_clear_voice_of_the_remainder() {
        let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
        let (phrases, _) = play(&mut s, t, &[(0.05, 20_000)]);
        assert_eq!(phrases.len(), 1);
        // Featureless sound is split 100 ms before its end. Every frame of those 100 ms is a clear voice.
        assert_eq!((s.samples.len(), s.voiced_frames, s.clear_frames), (1600, 1600, 1600));
    }
    /// A second of the room, a quiet word and the room again, from `at`. Returns how many phrases that made.
    fn quiet_word(s: &mut Segmenter, at: Instant) -> usize {
        play(s, at, &[(0.0001, 1000), (0.0008, 400), (0.0001, 800)]).0.len()
    }
    #[test]
    fn after_a_clear_voice_the_microphone_keeps_the_usual_rules_and_the_computer_sound_does_not() {
        for (source, quiet_phrases) in [(AudioSource::Microphone, 0), (AudioSource::System, 1)] {
            let (mut s, t) = (Segmenter::new(source), Instant::now());
            let (phrases, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
            assert_eq!(phrases.len(), 1, "{source:?}");
            assert_eq!(quiet_word(&mut s, at), quiet_phrases, "{source:?}");
        }
    }
    #[test]
    fn a_microphone_that_heard_a_clear_voice_wants_louder_syllables() {
        // Three syllables at 0.0004. The sensitive rules hear them; the usual ones start at 0.0006.
        for (source, faint_phrases) in [(AudioSource::Microphone, 0), (AudioSource::System, 1)] {
            let (mut s, t) = (Segmenter::new(source), Instant::now());
            let (_, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
            let faint = [(0.0001, 400), (0.0004, 100), (0.0001, 200), (0.0004, 100), (0.0001, 200), (0.0004, 100), (0.0001, 800)];
            assert_eq!(play(&mut s, at, &faint).0.len(), faint_phrases, "{source:?}");
        }
    }
    #[test]
    fn the_microphone_is_sensitive_again_two_minutes_after_the_last_clear_voice() {
        // (seconds between the end of the loud phrase and the room before the quiet word, phrases of the quiet word)
        for (later, quiet_phrases) in [(100, 0), (125, 1)] {
            let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
            let (_, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
            assert_eq!(quiet_word(&mut s, at + Duration::from_secs(later)), quiet_phrases, "{later} s later");
        }
        // A second loud phrase starts the two minutes anew.
        let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
        let (_, at) = play(&mut s, t, &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
        let (_, at) = play(&mut s, at + Duration::from_secs(100), &[(0.0001, 1000), (0.05, 600), (0.0001, 1000)]);
        assert_eq!(quiet_word(&mut s, at + Duration::from_secs(60)), 0);
    }
    #[test]
    fn loud_clicks_do_not_switch_the_microphone_to_the_usual_rules() {
        // A fifth of a second of clear voice in one phrase does. One click is shorter, and two clicks are two phrases.
        for clicks in [1, 2] {
            let (mut s, t) = (Segmenter::new(AudioSource::Microphone), Instant::now());
            let (mut phrases, mut at) = play(&mut s, t, &[(0.0001, 1000)]);
            for _ in 0..clicks {
                let (heard, end) = play(&mut s, at, &[(0.05, 150), (0.0001, 1000)]);
                phrases.extend(heard);
                at = end;
            }
            assert!(phrases.is_empty(), "{clicks} clicks");
            assert_eq!(quiet_word(&mut s, at), 1, "{clicks} clicks");
        }
    }
    #[test]
    fn the_stream_starts_anew_after_a_gap_that_followed_a_phrase() {
        // A video is paused in the middle of loud sound: the packets stop and the pause closes the phrase. Two
        // seconds later the sound returns with a quiet word. It is weighed against the room around it, not
        // against the loud sound before the gap.
        let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
        let (mut phrases, at) = play(&mut s, t, &[(0.05, 3500)]);
        // The capture loop asks after every poll whether the pause has closed the phrase.
        for poll in 1..=200 { phrases.extend(s.expire(at + Duration::from_millis(poll * 10))); }
        assert_eq!(phrases.len(), 1);
        let (phrases, _) = play(&mut s, at + Duration::from_secs(2), &[(0.0001, 100), (0.0008, 400), (0.0, 800)]);
        assert_eq!(phrases.len(), 1);
        assert_eq!(phrases[0].speech_end, at + Duration::from_millis(2500));
    }
    #[test]
    fn the_background_is_measured_anew_after_a_gap_or_a_break_in_the_stream() {
        // Before it the source was almost silent. After it: a noisy room, a voice and a sound above a third of
        // the voice but under three levels of that room. Weighed against the old background the sound would
        // hold the phrase for a second more.
        for lost_packets in [false, true] {
            let (mut s, t) = (Segmenter::new(AudioSource::System), Instant::now());
            let (phrases, at) = play(&mut s, t, &[(0.00002, 3500)]);
            assert!(phrases.is_empty());
            // Either nothing comes for two seconds, or Windows reports that packets were lost.
            let back = if lost_packets { assert!(s.discontinuity(at).is_none()); at } else { at + Duration::from_secs(2) };
            let (phrases, _) = play(&mut s, back, &[(0.0005, 1000), (0.004, 500), (0.0014, 1000), (0.0005, 800)]);
            assert_eq!(phrases.len(), 1, "lost packets: {lost_packets}");
            assert_eq!(phrases[0].speech_end, back + Duration::from_millis(1500), "lost packets: {lost_packets}");
        }
    }
}
