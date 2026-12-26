//! Звук из файла: MP3, AAC и FLAC, в том числе FLAC в MP4, как его отдаёт Яндекс. Декодер rodio
//! не знает длины файла и на MP4 аварийно завершает программу, а FLAC урезает до 16 бит.

use crate::stream::Reader;
use rodio::source::SeekError;
use rodio::Source;
use std::time::Duration;
use symphonia::core::audio::{SampleBuffer, SignalSpec};
use symphonia::core::codecs::{Decoder as Codec, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::units::TimeBase;

/// Сколько битых кусков подряд пропустить, прежде чем считать файл негодным.
const BAD: usize = 50;

pub struct Decoder {
    format: Box<dyn FormatReader>,
    codec: Box<dyn Codec>,
    track: u32,
    base: TimeBase,
    spec: SignalSpec,
    total: Option<Duration>,
    /// Разрядность и частота для подписи: «24/48».
    pub detail: Option<String>,
    samples: Option<SampleBuffer<f32>>,
    at: usize,
}

impl MediaSource for Reader {
    fn is_seekable(&self) -> bool {
        self.byte_len().is_some()
    }

    fn byte_len(&self) -> Option<u64> {
        self.len()
    }
}

impl Decoder {
    pub fn new(reader: Reader) -> Result<Decoder, String> {
        Self::open(Box::new(reader)).map_err(|e| e.to_string())
    }

    pub fn open(source: Box<dyn MediaSource>) -> Result<Decoder, Error> {
        let stream = MediaSourceStream::new(source, Default::default());
        let options = FormatOptions { enable_gapless: true, ..Default::default() };
        let format = symphonia::default::get_probe().format(&Default::default(), stream, &options, &Default::default())?.format;
        let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or(Error::Unsupported("в файле нет звука"))?;
        let p = &track.codec_params;
        let codec = symphonia::default::get_codecs().make(p, &DecoderOptions::default())?;
        let rate = p.sample_rate.unwrap_or(44_100);
        let base = p.time_base.unwrap_or(TimeBase::new(1, rate));
        let mut d = Decoder {
            track: track.id,
            base,
            total: p.n_frames.map(|n| base.calc_time(n)).map(|t| Duration::from_secs_f64(t.seconds as f64 + t.frac)),
            detail: p.bits_per_sample.map(|b| format!("{b}/{}", f64::from(rate / 100) / 10.0)),
            spec: SignalSpec::new(rate, p.channels.unwrap_or_default()),
            codec,
            format,
            samples: None,
            at: 0,
        };
        // Частоту и каналы точно знает только первый разобранный кусок.
        d.fill(0)?;
        Ok(d)
    }

    /// Разобрать следующий кусок, который кончается позже метки `from`.
    fn fill(&mut self, from: u64) -> Result<(), Error> {
        let mut bad = 0;
        loop {
            let packet = self.format.next_packet()?;
            if packet.track_id() != self.track {
                continue;
            }
            match self.codec.decode(&packet) {
                Ok(audio) => {
                    // При перемотке куски до нужного места нужны только самому декодеру.
                    if packet.ts() + packet.dur() <= from || audio.frames() == 0 {
                        continue;
                    }
                    self.spec = *audio.spec();
                    // Место под сэмплы заводится один раз, если куски не растут.
                    if self.samples.as_ref().is_none_or(|s| s.capacity() < audio.capacity() * self.spec.channels.count()) {
                        self.samples = None;
                    }
                    let samples = self.samples.get_or_insert_with(|| SampleBuffer::new(audio.capacity() as u64, self.spec));
                    samples.copy_interleaved_ref(audio);
                    let skip = self.base.calc_time(from.saturating_sub(packet.ts()));
                    self.at = ((skip.seconds as f64 + skip.frac) * f64::from(self.spec.rate)).round() as usize * self.spec.channels.count();
                    return Ok(());
                }
                Err(Error::DecodeError(_)) if bad < BAD => bad += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Iterator for Decoder {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        loop {
            if let Some(x) = self.samples.as_ref().and_then(|s| s.samples().get(self.at)) {
                self.at += 1;
                return Some(*x);
            }
            self.fill(0).ok()?;
        }
    }
}

impl Source for Decoder {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.spec.channels.count() as u16
    }

    fn sample_rate(&self) -> u32 {
        self.spec.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let other = |e: Error| SeekError::Other(Box::new(e));
        // За конец не перематываем: декодер считает это ошибкой.
        let pos = self.total.map_or(pos, |t| pos.min(t.saturating_sub(Duration::from_millis(50))));
        let to = self.format.seek(SeekMode::Accurate, SeekTo::Time { time: pos.into(), track_id: Some(self.track) }).map_err(other)?;
        self.codec.reset();
        self.fill(to.required_ts).map_err(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Файлы разных форматов с одной и той же музыкой:
    /// `DEC="a.mp3 a.mp4 a.flac" cargo test every_format -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn every_format_plays_and_seeks() {
        for f in std::env::var("DEC").unwrap().split(' ') {
            let open = || Decoder::open(Box::new(std::fs::File::open(f).unwrap())).unwrap();
            let d = open();
            let (rate, channels, detail) = (d.sample_rate(), usize::from(d.channels()), d.detail.clone());
            let all: Vec<f32> = d.collect();
            let mut d = open();
            d.try_seek(Duration::from_secs(60)).unwrap();
            let after: Vec<f32> = d.take(4000 * channels).collect();
            let want = 60 * rate as usize;
            let miss = (-3000i64..3000)
                .min_by(|a, b| {
                    let e = |o: &i64| after.iter().zip(&all[(want as i64 + o) as usize * channels..]).map(|(x, y)| (x - y).abs()).sum::<f32>();
                    e(a).total_cmp(&e(b))
                })
                .unwrap();
            println!("{f}: {detail:?}, {rate} Гц, {:.2} с, перемотка промахнулась на {miss} кадров", all.len() as f64 / f64::from(rate) / channels as f64);
            assert!(miss.abs() < 100);
            // За конец — не ошибка.
            open().try_seek(Duration::from_secs(100_000)).unwrap();
        }
    }
}
