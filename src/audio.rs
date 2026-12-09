//! Microphone: selected or system input device -> mono 16 kHz -> recognition thread. The stream runs only while recording.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DeviceId, ErrorKind, FromSample, SampleFormat, SizedSample};

use crate::engine::Cmd;

/// RMS of the latest audio block (f32 bits), read by the HUD meter.
pub static LEVEL: AtomicU32 = AtomicU32::new(0);

pub fn level() -> f32 {
    f32::from_bits(LEVEL.load(Ordering::Relaxed))
}

#[derive(Clone)]
pub struct Input {
    pub id: DeviceId,
    pub name: String,
}

pub fn inputs() -> Result<Vec<Input>, cpal::Error> {
    let mut inputs: Vec<_> = cpal::default_host()
        .input_devices()?
        .filter_map(|dev| Some(Input { id: dev.id().ok()?, name: dev.description().ok()?.name().to_owned() }))
        .collect();
    inputs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(inputs)
}

pub struct Mic {
    _stream: cpal::Stream,
}

impl Mic {
    pub fn start(
        selected: Option<&DeviceId>, tx: Sender<Cmd>, on_ended: impl Fn() + Clone + Send + 'static,
    ) -> Result<Mic, String> {
        let host = cpal::default_host();
        let error = |e| format!("Microphone: {e}");
        let preferred = if let Some(id) = selected {
            host.input_devices().map_err(error)?.find(|dev| dev.id().is_ok_and(|found| &found == id))
        } else {
            None
        };
        let stream = match preferred.map(|dev| configure(&dev, tx.clone(), on_ended.clone())) {
            Some(Ok(stream)) => stream,
            Some(Err(e)) if e.kind() != ErrorKind::DeviceNotAvailable => return Err(error(e)),
            // Also fall back if the chosen device disappeared before the stream could be built.
            _ => {
                let dev = host.default_input_device().ok_or("No microphone")?;
                configure(&dev, tx, on_ended).map_err(error)?
            }
        };
        stream.play().map_err(error)?;
        Ok(Mic { _stream: stream })
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        LEVEL.store(0, Ordering::Relaxed);
    }
}

fn configure(dev: &cpal::Device, tx: Sender<Cmd>, on_ended: impl Fn() + Send + 'static) -> Result<cpal::Stream, cpal::Error> {
    let cfg = dev.default_input_config()?;
    match cfg.sample_format() {
        SampleFormat::F32 => build::<f32>(dev, &cfg, tx, on_ended),
        SampleFormat::I16 => build::<i16>(dev, &cfg, tx, on_ended),
        SampleFormat::I32 => build::<i32>(dev, &cfg, tx, on_ended),
        f => Err(cpal::Error::with_message(ErrorKind::UnsupportedConfig, format!("unsupported format {f}"))),
    }
}

fn build<T>(
    dev: &cpal::Device, cfg: &cpal::SupportedStreamConfig, tx: Sender<Cmd>, on_ended: impl Fn() + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = cfg.channels() as usize;
    let mut rs = Resampler::new(cfg.sample_rate());
    let mut mono = Vec::new();
    dev.build_input_stream(
        cfg.config(),
        move |data: &[T], _| {
            mono.clear();
            mono.extend(data.chunks_exact(ch).map(|f| f.iter().map(|&s| f32::from_sample_(s)).sum::<f32>() / ch as f32));
            let rms = (mono.iter().map(|x| x * x).sum::<f32>() / mono.len().max(1) as f32).sqrt();
            LEVEL.store(rms.to_bits(), Ordering::Relaxed);
            let out = rs.process(&mono);
            if !out.is_empty() {
                let _ = tx.send(Cmd::Audio(out));
            }
        },
        move |e| {
            eprintln!("tinyvox: mic error: {e}");
            // CoreAudio stops the input stream on disconnect or invalidation. A buffer overrun does not stop it.
            if matches!(e.kind(), ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated) {
                on_ended();
            }
        },
        None,
    )
}

/// Streaming windowed-sinc resampler to 16 kHz (low-passed, so 44.1/48 kHz input does not alias).
struct Resampler {
    step: f64,
    cut: f64,
    pos: f64,
    buf: Vec<f32>,
}

const HALF: isize = 16;

impl Resampler {
    fn new(rate: u32) -> Resampler {
        let step = rate as f64 / tinyasr::SAMPLE_RATE as f64;
        Resampler { step, cut: (0.95 / step).min(1.0), pos: 0.0, buf: Vec::new() }
    }

    fn process(&mut self, x: &[f32]) -> Vec<f32> {
        if self.step == 1.0 {
            return x.to_vec();
        }
        self.buf.extend_from_slice(x);
        let mut out = Vec::with_capacity((x.len() as f64 / self.step) as usize + 1);
        while (self.pos as isize + HALF) < self.buf.len() as isize {
            let c = self.pos.floor() as isize;
            let frac = self.pos - c as f64;
            let (mut acc, mut wsum) = (0.0f64, 0.0f64);
            for k in -HALF + 1..=HALF {
                let i = c + k;
                if i < 0 {
                    continue;
                }
                let d = k as f64 - frac;
                let a = PI * d * self.cut;
                let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                let win = 0.5 + 0.5 * (PI * d / HALF as f64).cos();
                let w = sinc * win;
                acc += self.buf[i as usize] as f64 * w;
                wsum += w;
            }
            out.push((acc / wsum) as f32);
            self.pos += self.step;
        }
        let drop = (self.pos.floor() as isize - HALF).max(0) as usize;
        self.buf.drain(..drop);
        self.pos -= drop as f64;
        out
    }
}
