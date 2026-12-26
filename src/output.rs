//! Звуковой выход: поток cpal с микшером rodio, который замечает поломку потока.

use crate::config::log;
use rodio::cpal::traits::{DeviceTrait, StreamTrait};
use rodio::cpal::{self, FromSample, SampleFormat, SizedSample, StreamConfig, SupportedStreamConfig};
use rodio::dynamic_mixer::{self, DynamicMixer, DynamicMixerController};
use rodio::{Sink, StreamError};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

/// Сколько последних сэмплов помнит [`Tap`]: окно анализатора пятна «Моей волны»
/// (`analyser.fftSize = 32` у оригинала).
pub const TAP_LEN: usize = 32;

/// Последние сэмплы, ушедшие в звуковую карту, сведённые в моно: по ним пятно «Моей волны»
/// откликается на музыку. У оригинала анализатор стоит в конце цепочки деки, после громкости
/// и кроссфейда (`gainNode → analyser → destination`), — здесь это выход микшера. Звуковой
/// поток пишет только атомики и только пока кто-то слушает.
pub struct Tap {
    on: AtomicBool,
    ring: [AtomicU32; TAP_LEN],
    pos: AtomicUsize,
    /// Сколько раз звуковой поток писал: не растёт — звук не идёт и в кольце старые сэмплы.
    writes: AtomicU32,
    rate: AtomicU32,
    /// Нужен ли уровень для дыма, на что дым откликается и последнее значение.
    level_on: AtomicBool,
    react: AtomicU32,
    level: AtomicU32,
}

pub static TAP: Tap = Tap {
    on: AtomicBool::new(false),
    ring: [const { AtomicU32::new(0) }; TAP_LEN],
    pos: AtomicUsize::new(0),
    writes: AtomicU32::new(0),
    rate: AtomicU32::new(44_100),
    level_on: AtomicBool::new(false),
    react: AtomicU32::new(0),
    level: AtomicU32::new(0),
};

/// На что откликается дым: число из настроек.
pub const REACT: [&str; 5] = ["bass", "voice", "high", "all", "none"];

// Слушает только пятно на ПК, на Android его нет.
#[cfg_attr(target_os = "android", allow(dead_code))]
impl Tap {
    pub fn listen(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    pub fn listen_level(&self, on: bool) {
        self.level_on.store(on, Ordering::Relaxed);
        self.level.store(0, Ordering::Relaxed);
    }

    /// Номер из [`REACT`].
    pub fn set_react(&self, react: i32) {
        self.react.store(react.clamp(0, REACT.len() as i32 - 1) as u32, Ordering::Relaxed);
    }

    pub fn react(&self) -> &'static str {
        REACT[self.react.load(Ordering::Relaxed) as usize]
    }

    /// Уровень того, на что откликается дым, от 0 до 1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Счётчик записей, последние сэмплы от старых к новым и частота выхода.
    pub fn snapshot(&self) -> (u32, [f32; TAP_LEN], u32) {
        let pos = self.pos.load(Ordering::Relaxed);
        let samples = std::array::from_fn(|i| f32::from_bits(self.ring[(pos + i) % TAP_LEN].load(Ordering::Relaxed)));
        (self.writes.load(Ordering::Relaxed), samples, self.rate.load(Ordering::Relaxed))
    }
}

/// Огибающая полосы: фильтры подряд срезают лишнее, спад за 100 мс. Бас — ниже 120 Гц, голос
/// и мелодия — от 300 до 3000 Гц, верха — выше 6000 Гц.
struct Ear {
    react: u32,
    /// Доли срезов 120, 300, 3000 и 6000 Гц за один сэмпл.
    k: [f32; 4],
    fall: f32,
    s: [f32; 4],
    level: f32,
}

impl Ear {
    fn new(rate: u32) -> Ear {
        let rate = rate.max(1) as f32;
        let k = [120.0, 300.0, 3_000.0, 6_000.0].map(|hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate).exp());
        Ear { react: 0, k, fall: (-10.0 / rate).exp(), s: [0.0; 4], level: 0.0 }
    }

    /// Что ниже среза `k`; `at` — ячейка звена.
    fn low(&mut self, x: f32, k: usize, at: usize) -> f32 {
        self.s[at] += self.k[k] * (x - self.s[at]);
        self.s[at]
    }

    fn hear(&mut self, x: f32) {
        // Каждый срез — два звена подряд: одно слишком пологое.
        let band = match self.react {
            0 => {
                let x = self.low(x, 0, 0);
                self.low(x, 0, 1)
            }
            1 => {
                let x = self.low(x, 2, 0);
                let x = self.low(x, 2, 1);
                let x = x - self.low(x, 1, 2);
                x - self.low(x, 1, 3)
            }
            2 => {
                let x = x - self.low(x, 3, 0);
                x - self.low(x, 3, 1)
            }
            3 => x,
            _ => 0.0,
        };
        self.level = band.abs().max(self.level * self.fall);
    }
}

/// Заполнить буфер звуковой карты из микшера. Пока отвод слушают, последние `TAP_LEN` кадров
/// буфера (среднее по каналам, как сводит в моно анализатор) уходят в [`TAP`].
fn fill<T: SizedSample + FromSample<f32>>(data: &mut [T], mixer: &mut DynamicMixer<f32>, channels: usize, ear: &mut Ear) {
    let level = TAP.level_on.load(Ordering::Relaxed);
    ear.react = TAP.react.load(Ordering::Relaxed);
    if !level && !TAP.on.load(Ordering::Relaxed) {
        data.iter_mut().for_each(|d| *d = T::from_sample(mixer.next().unwrap_or(0.0)));
        return;
    }
    let from = (data.len() / channels).saturating_sub(TAP_LEN);
    let mut pos = TAP.pos.load(Ordering::Relaxed);
    for (i, frame) in data.chunks_mut(channels).enumerate() {
        let mut sum = 0.0;
        for d in frame {
            let s = mixer.next().unwrap_or(0.0);
            sum += s;
            *d = T::from_sample(s);
        }
        let mono = sum / channels as f32;
        if level {
            ear.hear(mono);
        }
        if i >= from {
            TAP.ring[pos].store(mono.to_bits(), Ordering::Relaxed);
            pos = (pos + 1) % TAP_LEN;
        }
    }
    if level {
        TAP.level.store(ear.level.to_bits(), Ordering::Relaxed);
    }
    TAP.pos.store(pos, Ordering::Relaxed);
    TAP.writes.fetch_add(1, Ordering::Relaxed);
}

pub struct Output {
    _stream: Option<cpal::Stream>,
    mixer: Arc<DynamicMixerController<f32>>,
    sample_rate: u32,
    broken: Arc<AtomicBool>,
}

impl Output {
    /// Поток с настройками устройства по умолчанию, а если не открылся, с любыми поддерживаемыми.
    pub fn open(dev: &cpal::Device) -> Result<Output, StreamError> {
        let default = dev.default_output_config().map_err(StreamError::DefaultStreamConfigError)
            .and_then(|config| Output::open_with(dev, config));
        default.or_else(|e| {
            dev.supported_output_configs()
                .map_err(StreamError::SupportedStreamConfigsError)?
                .flat_map(fallback_formats)
                .find_map(|config| Output::open_with(dev, config).ok())
                .ok_or(e)
        })
    }

    pub fn open_with(dev: &cpal::Device, config: SupportedStreamConfig) -> Result<Output, StreamError> {
        let cfg = config.config();
        let sample_rate = cfg.sample_rate.0;
        let (mixer, out) = dynamic_mixer::mixer::<f32>(cfg.channels, sample_rate);
        let broken = Arc::new(AtomicBool::new(false));
        let stream = match config.sample_format() {
            SampleFormat::F32 => build::<f32>(dev, &cfg, out, &broken),
            SampleFormat::F64 => build::<f64>(dev, &cfg, out, &broken),
            SampleFormat::I8 => build::<i8>(dev, &cfg, out, &broken),
            SampleFormat::I16 => build::<i16>(dev, &cfg, out, &broken),
            SampleFormat::I32 => build::<i32>(dev, &cfg, out, &broken),
            SampleFormat::I64 => build::<i64>(dev, &cfg, out, &broken),
            SampleFormat::U8 => build::<u8>(dev, &cfg, out, &broken),
            SampleFormat::U16 => build::<u16>(dev, &cfg, out, &broken),
            SampleFormat::U32 => build::<u32>(dev, &cfg, out, &broken),
            SampleFormat::U64 => build::<u64>(dev, &cfg, out, &broken),
            _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        }
        .map_err(StreamError::BuildStreamError)?;
        stream.play().map_err(StreamError::PlayStreamError)?;
        TAP.rate.store(sample_rate, Ordering::Relaxed);
        Ok(Output { _stream: Some(stream), mixer, sample_rate, broken })
    }

    /// Выход без звуковой карты: забирает звук в реальном времени, пока не поднят `dead`.
    #[cfg(test)]
    pub fn fake(dead: Arc<AtomicBool>) -> Output {
        let (mixer, mut out) = dynamic_mixer::mixer::<f32>(2, 44_100);
        let broken = Arc::new(AtomicBool::new(false));
        let alive = Arc::downgrade(&mixer);
        std::thread::spawn(move || {
            while alive.strong_count() > 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
                if !dead.load(Ordering::Relaxed) {
                    (0..882).for_each(|_| { out.next(); });
                }
            }
        });
        Output { _stream: None, mixer, sample_rate: 44_100, broken }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Новый Sink на этом выходе.
    pub fn sink(&self) -> Sink {
        let (sink, queue) = Sink::new_idle();
        self.mixer.add(queue);
        sink
    }

    /// Поток сообщил об ошибке и больше не надёжен.
    pub fn broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    mut mixer: DynamicMixer<f32>,
    broken: &Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let broken = broken.clone();
    let channels = cfg.channels.max(1) as usize;
    let mut ear = Ear::new(cfg.sample_rate.0);
    dev.build_output_stream::<T, _, _>(
        cfg,
        move |data, _| fill(data, &mut mixer, channels, &mut ear),
        // ALSA на POLLERR зовёт сюда без паузы, пока поток жив (#82): пишем только первую ошибку.
        move |e| {
            if !broken.swap(true, Ordering::Relaxed) {
                log(format!("аудиовыход: {e}"));
            }
        },
        None,
    )
}

/// Максимум, распространённые частоты и минимум, без повторов на границах.
fn fallback_formats(config: cpal::SupportedStreamConfigRange) -> impl Iterator<Item = SupportedStreamConfig> {
    let min = config.min_sample_rate();
    let max = config.max_sample_rate();
    let cd = cpal::SampleRate(44_100);
    let studio = cpal::SampleRate(48_000);
    [
        Some(max),
        (min < cd && cd < max).then_some(cd),
        (min < studio && studio < max).then_some(studio),
        (min != max).then_some(min),
    ].into_iter().flatten().map(move |rate| config.with_sample_rate(rate))
}

#[cfg(test)]
#[test]
fn output_rate_fallback_keeps_cd_rate_and_lower_bound() {
    let rates = |min, max| {
        let range = cpal::SupportedStreamConfigRange::new(2, cpal::SampleRate(min), cpal::SampleRate(max),
            cpal::SupportedBufferSize::Unknown, SampleFormat::F32);
        fallback_formats(range).map(|cfg| cfg.sample_rate().0).collect::<Vec<_>>()
    };
    assert_eq!(rates(32_000, 192_000), [192_000, 44_100, 48_000, 32_000]);
    assert_eq!(rates(44_100, 48_000), [48_000, 44_100]);
    assert_eq!(rates(48_000, 48_000), [48_000]);
}

#[cfg(test)]
#[test]
fn smoke_hears_only_its_band() {
    let level = |react: u32, hz: f32| {
        let mut ear = Ear { react, ..Ear::new(48_000) };
        (0..48_000).for_each(|i| ear.hear((i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin()));
        ear.level
    };
    // Бочка, голос, тарелки.
    let heard = [0, 1, 2, 3, 4].map(|react| [50.0, 1_000.0, 12_000.0].map(|hz| level(react, hz)));
    for (react, on) in [[true, false, false], [false, true, false], [false, false, true], [true; 3], [false; 3]].into_iter().enumerate() {
        for (i, on) in on.into_iter().enumerate() {
            let x = heard[react][i];
            assert!(if on { x > 0.2 } else { x < 0.1 }, "{} слышит {i}: {x}", REACT[react]);
        }
    }
}
