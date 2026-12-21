//! The sound output, which is also the game's clock: the sound card asks for
//! samples every few milliseconds, and the game runs just far enough to make
//! them. So it runs at exactly the speed the sound plays.

use crate::game::Running;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use dpad_net::SAMPLE_RATE;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;

/// Opens the default sound output and starts it; it plays until the stream is
/// dropped. Finished frames go to `frames`. `lost` is set when the stream has
/// stopped for good, e.g. because headphones were plugged in.
pub fn open(
    game: Arc<Running>,
    frames: SyncSender<Vec<u8>>,
    lost: Arc<AtomicBool>,
) -> Result<Stream, String> {
    let (device, config, format) = output()?;
    game.run_alone(|gba| gba.set_sample_rate(config.sample_rate));
    // What the game made and isn't ready yet: part of a group.
    let mut made: Vec<f32> = Vec::new();
    let fill = {
        let game = Arc::clone(&game);
        move |missing: usize, ready: &mut VecDeque<f32>| {
            // In fast-forward the game runs further, its sound is squeezed
            // into the same time, and only its last frame is shown.
            let speed = game.speed();
            let missing = missing * speed;
            let frame = game.run_alone(|gba| {
                gba.run_until_samples(missing.saturating_sub(made.len() / 2));
                made.extend(gba.drain_audio());
                squeeze(&mut made, speed, ready);
                gba.take_frame_ready().then(|| gba.frame().to_vec())
            });
            if let Some(Some(frame)) = frame {
                // Dropped if the queue is full: the window is behind.
                let _ = frames.try_send(frame);
            }
        }
    };
    start(&device, &config, format, game, fill, lost)
}

/// The same for a linked game, which its own thread runs: this plays what it
/// made (`Running::heard`), at the link's own rate.
pub fn open_linked(game: Arc<Running>, lost: Arc<AtomicBool>) -> Result<Stream, String> {
    let (device, config, format) = output()?;
    let mut change = Resample::new(SAMPLE_RATE, config.sample_rate);
    let fill = {
        let game = Arc::clone(&game);
        move |missing: usize, ready: &mut VecDeque<f32>| {
            let mut heard = game.heard.lock().unwrap();
            for _ in 0..missing {
                let Some([left, right]) = change.next(&mut heard) else {
                    break;
                };
                ready.extend([left, right]);
            }
        }
    };
    start(&device, &config, format, game, fill, lost)
}

fn output() -> Result<(cpal::Device, StreamConfig, SampleFormat), String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no output device")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    Ok((device, supported.config(), supported.sample_format()))
}

fn start<F: Fill>(
    device: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    game: Arc<Running>,
    fill: F,
    lost: Arc<AtomicBool>,
) -> Result<Stream, String> {
    let build = match format {
        SampleFormat::F32 => build::<f32, F>,
        SampleFormat::I16 => build::<i16, F>,
        SampleFormat::U16 => build::<u16, F>,
        SampleFormat::I32 => build::<i32, F>,
        other => return Err(format!("sample format {other} isn't handled")),
    };
    let stream = build(device, config, game, fill, lost)?;
    stream.play().map_err(|e| e.to_string())?;
    tracing::info!(
        "Sound: {} Hz, {} channels",
        config.sample_rate,
        config.channels
    );
    Ok(stream)
}

/// Adds sound to `ready` (left and right by turns): `missing` stereo samples
/// are wanted, and a few more do no harm.
trait Fill: FnMut(usize, &mut VecDeque<f32>) + Send + 'static {}
impl<F: FnMut(usize, &mut VecDeque<f32>) + Send + 'static> Fill for F {}

/// `T` is the kind of number the device wants its samples in.
fn build<T: SizedSample + FromSample<f32>, F: Fill>(
    device: &cpal::Device,
    config: &StreamConfig,
    game: Arc<Running>,
    mut fill: F,
    lost: Arc<AtomicBool>,
) -> Result<Stream, String> {
    let channels = usize::from(config.channels);
    // Left and right by turns. The game can make a few too many samples; they
    // wait here for the next call.
    let mut ready: VecDeque<f32> = VecDeque::new();
    let callback = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        let silence = T::from_sample(0.0);
        if game.paused() {
            out.fill(silence);
            return;
        }
        fill(
            (out.len() / channels).saturating_sub(ready.len() / 2),
            &mut ready,
        );
        let loudness = game.loudness();
        for slot in out.chunks_mut(channels) {
            // Nothing is ready if the game has crashed.
            let left = ready.pop_front().unwrap_or(0.0) * loudness;
            let right = ready.pop_front().unwrap_or(0.0) * loudness;
            match slot {
                [mono] => *mono = T::from_sample((left + right) / 2.0),
                [l, r, rest @ ..] => {
                    *l = T::from_sample(left);
                    *r = T::from_sample(right);
                    rest.fill(silence);
                }
                [] => {}
            }
        }
    };
    let on_error = move |e: cpal::Error| {
        tracing::warn!("Sound: {e}");
        if matches!(
            e.kind(),
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
        ) {
            lost.store(true, Ordering::Relaxed);
        }
    };
    device
        .build_output_stream(*config, callback, on_error, None)
        .map_err(|e| e.to_string())
}

/// Turns sound made at one rate into sound at another, by drawing a straight
/// line between each two samples.
struct Resample {
    /// Samples made per sample played.
    step: f64,
    /// How far along from `before` to `after`, 0 to 1.
    at: f64,
    before: [f32; 2],
    after: [f32; 2],
}

impl Resample {
    fn new(from: u32, to: u32) -> Self {
        Resample {
            step: f64::from(from) / f64::from(to),
            at: 1.0,
            before: [0.0; 2],
            after: [0.0; 2],
        }
    }

    /// The next sample to play, from those made (left and right by turns);
    /// `None` while too few are made.
    fn next(&mut self, made: &mut VecDeque<f32>) -> Option<[f32; 2]> {
        while self.at >= 1.0 {
            if made.len() < 2 {
                return None;
            }
            self.before = self.after;
            self.after = [made.pop_front()?, made.pop_front()?];
            self.at -= 1.0;
        }
        let at = self.at as f32;
        self.at += self.step;
        Some([0, 1].map(|i| self.before[i] + (self.after[i] - self.before[i]) * at))
    }
}

/// Moves the sound in `made` to `ready`, each `speed` samples averaged into
/// one, so it plays faster and higher. Averaging sounds less harsh than
/// skipping. What is left of a group stays in `made`.
fn squeeze(made: &mut Vec<f32>, speed: usize, ready: &mut VecDeque<f32>) {
    let whole = made.len() - made.len() % (2 * speed);
    for group in made[..whole].chunks(2 * speed) {
        for side in 0..2 {
            let sum: f32 = group.iter().skip(side).step_by(2).sum();
            ready.push_back(sum / speed as f32);
        }
    }
    made.drain(..whole);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_forward_averages_each_side_and_keeps_the_rest() {
        let mut ready = VecDeque::new();
        // Left 1, 3, 5; right 10, 20, 30.
        let mut made = vec![1.0, 10.0, 3.0, 20.0, 5.0, 30.0];
        squeeze(&mut made, 2, &mut ready);
        assert_eq!(ready, [2.0, 15.0]);
        assert_eq!(made, [5.0, 30.0]);
        // Back at normal speed nothing is changed or lost.
        squeeze(&mut made, 1, &mut ready);
        assert_eq!(ready, [2.0, 15.0, 5.0, 30.0]);
        assert!(made.is_empty());
    }

    #[test]
    fn resampling_draws_lines_between_samples() {
        // Left climbs by 1, right falls by 1.
        let mut made: VecDeque<f32> = (0..4).flat_map(|i| [i as f32, -i as f32]).collect();
        let mut twice = Resample::new(1, 2);
        let played: Vec<_> = std::iter::from_fn(|| twice.next(&mut made)).collect();
        // Silence, then from it to the first, then halfway between each two.
        assert_eq!(
            played,
            [
                [0.0, 0.0],
                [0.0, 0.0],
                [0.0, 0.0],
                [0.5, -0.5],
                [1.0, -1.0],
                [1.5, -1.5],
                [2.0, -2.0],
                [2.5, -2.5],
            ]
        );
        // Once more are made it goes on where it was.
        made.extend([4.0, -4.0]);
        assert_eq!(twice.next(&mut made), Some([3.0, -3.0]));
    }
}
