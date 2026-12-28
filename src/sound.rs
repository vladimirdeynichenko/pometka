// Copyright (c) 2026 Vladimir Deynichenko
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Звук для записи видео в Windows: то, что играет компьютер, и микрофон (WASAPI).
//!
//! Устройство открывается, только когда его звук включён. Обе дорожки кладутся на общую
//! шкалу времени и смешиваются в одну: 48 кГц, стерео.

#![cfg(windows)]

use std::collections::VecDeque;
use std::time::Duration;

use windows::core::Result as WinResult;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub const RATE: i64 = 48_000;
/// Звук пишется с этой задержкой: к тому времени приходят данные от всех устройств.
const LAG: i64 = RATE * 15 / 100;
/// Расхождение времени, при котором звук сдвигается, а не продолжается встык.
const JUMP: i64 = RATE * 3 / 100;

type Frame = [f32; 2];

/// Звук одного источника на шкале времени (в отсчётах от начала записи).
#[derive(Default)]
struct Track {
    from: i64,
    buf: VecDeque<Frame>,
}

impl Track {
    fn end(&self) -> i64 {
        self.from + self.buf.len() as i64
    }

    fn push(&mut self, pos: Option<i64>, frames: impl ExactSizeIterator<Item = Frame>) {
        let shift = pos.map_or(0, |p| p - self.end());
        let mut skip = 0;
        if shift > JUMP {
            self.buf.extend(std::iter::repeat([0.0; 2]).take(shift as usize)); // была тишина
        } else if shift < -JUMP {
            skip = -shift as usize; // это время уже записано
        }
        self.buf.extend(frames.skip(skip));
    }

    /// Прибавить свой звук к отрезку, который начинается с `from`.
    fn mix(&mut self, from: i64, out: &mut [Frame]) {
        while self.from < from && self.buf.pop_front().is_some() {
            self.from += 1;
        }
        let to = from + out.len() as i64;
        while self.from < to {
            let Some(f) = self.buf.pop_front() else { break };
            let o = &mut out[(self.from - from) as usize];
            *o = [o[0] + f[0], o[1] + f[1]];
            self.from += 1;
        }
        if self.buf.is_empty() {
            self.from = self.from.max(to);
        }
    }
}

enum Input {
    Device { client: IAudioClient, capture: IAudioCaptureClient },
    /// Проверка без настоящих устройств: ровный тон.
    Tone(f32),
}

/// Один источник: звук компьютера или микрофон.
struct Source {
    mic: bool,
    track: Track,
    input: Option<Input>,
}

impl Source {
    /// Открыть или закрыть устройство; прочитать, что накопилось.
    fn poll(&mut self, on: bool, clock: &Clock, now: i64) -> WinResult<()> {
        if !on {
            self.input = None;
            return Ok(());
        }
        if self.input.is_none() {
            self.input = Some(open(self.mic, true)?);
        }
        let res = match self.input.as_ref() {
            Some(Input::Tone(hz)) => {
                let from = self.track.end().max(now - RATE / 10);
                let hz = *hz;
                let tone = (0..(now - from).max(0) as usize).map(move |i| [((from + i as i64) as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * 0.2; 2]);
                self.track.push(Some(from), tone);
                Ok(())
            }
            Some(Input::Device { capture, .. }) => unsafe { read(capture, &mut self.track, clock) },
            None => Ok(()),
        };
        // Наушники вынули или сменили устройство — открыть новое в следующий раз.
        if res.is_err() {
            self.input = None;
        }
        Ok(())
    }
}

unsafe fn read(capture: &IAudioCaptureClient, track: &mut Track, clock: &Clock) -> WinResult<()> {
    while capture.GetNextPacketSize()? > 0 {
        let (mut data, mut n, mut flags, mut at) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
        capture.GetBuffer(&mut data, &mut n, &mut flags, None, Some(&mut at))?;
        let pos = (flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0).then(|| clock.frame(at as i64));
        if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
            track.push(pos, (0..n as usize).map(|_| [0.0; 2]));
        } else {
            let s = std::slice::from_raw_parts(data as *const f32, n as usize * 2);
            track.push(pos, s.chunks_exact(2).map(|c| [c[0], c[1]]));
        }
        capture.ReleaseBuffer(n)?;
    }
    Ok(())
}

fn open(mic: bool, start: bool) -> WinResult<Input> {
    if std::env::var_os("POMETKA_RECORD_TEST").is_some() {
        return Ok(Input::Tone(if mic { 880.0 } else { 440.0 }));
    }
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = all.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let fmt = WAVEFORMATEX {
            wFormatTag: 3, // числа с плавающей точкой
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // Windows сама приводит звук устройства к нашему формату.
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if !mic {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 10_000_000, 0, &fmt, None)?;
        let capture = client.GetService()?;
        if start {
            client.Start()?;
        }
        Ok(Input::Device { client, capture })
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        if let Input::Device { client, .. } = self {
            let _ = unsafe { client.Stop() };
        }
    }
}

/// Начало записи по часам, которыми Windows помечает звук (единицы по 100 нс).
struct Clock(i64);

impl Clock {
    fn now() -> i64 {
        let (mut t, mut f) = (0, 0);
        unsafe {
            let _ = QueryPerformanceCounter(&mut t);
            let _ = QueryPerformanceFrequency(&mut f);
        }
        (t as i128 * 10_000_000 / f.max(1) as i128) as i64
    }

    fn frame(&self, at: i64) -> i64 {
        (at - self.0) * RATE / 10_000_000
    }
}

pub struct Mixer {
    clock: Clock,
    sent: i64,
    sources: [Source; 2],
}

impl Mixer {
    /// Создаётся в момент начала записи.
    pub fn new() -> Mixer {
        let source = |mic| Source { mic, track: Track::default(), input: None };
        Mixer { clock: Clock(Clock::now()), sent: 0, sources: [source(false), source(true)] }
    }

    /// Готовый звук до текущего момента (с задержкой) или до `end`, если запись закончилась:
    /// номер первого отсчёта и 16-битные отсчёты. `failed` — источник не открылся.
    pub fn pull(&mut self, on: [bool; 2], end: Option<Duration>, mut failed: impl FnMut(usize, windows::core::Error)) -> (i64, Vec<i16>) {
        let now = self.clock.frame(Clock::now());
        for (i, s) in self.sources.iter_mut().enumerate() {
            if let Err(e) = s.poll(on[i], &self.clock, now) {
                failed(i, e);
            }
        }
        let to = end.map_or(now - LAG, |t| (t.as_secs_f64() * RATE as f64) as i64);
        let from = self.sent;
        let mut out = vec![[0.0; 2]; (to - from).max(0) as usize];
        for s in &mut self.sources {
            s.track.mix(from, &mut out);
        }
        self.sent = from + out.len() as i64;
        (from, out.iter().flatten().map(|v: &f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16).collect())
    }

    /// Сколько подождать после остановки, чтобы дошёл последний звук.
    pub fn tail() -> Duration {
        Duration::from_millis(LAG as u64 * 1000 / RATE as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ones(n: usize) -> impl ExactSizeIterator<Item = Frame> {
        (0..n).map(|_| [1.0; 2])
    }

    fn take(t: &mut Track, from: i64, n: usize) -> Vec<f32> {
        let mut out = vec![[0.0; 2]; n];
        t.mix(from, &mut out);
        out.iter().map(|f| f[0]).collect()
    }

    #[test]
    fn keeps_time() {
        let mut t = Track::default();
        // Тишина до первого звука сохраняется.
        t.push(Some(5000), ones(1000));
        let a = take(&mut t, 0, 5500);
        assert!(a[..5000].iter().all(|v| *v == 0.0) && a[5000..].iter().all(|v| *v == 1.0));
        // Дрожание отметок времени не рвёт звук.
        t.push(Some(6100), ones(500));
        assert!(take(&mut t, 5500, 1000).iter().all(|v| *v == 1.0));
        // Нет данных — тишина, опоздавшее не сдвигает остальное.
        assert!(take(&mut t, 6500, 4000).iter().all(|v| *v == 0.0));
        t.push(Some(8500), ones(3000));
        let b = take(&mut t, 10500, 2000);
        assert!(b[..1000].iter().all(|v| *v == 1.0) && b[1000..].iter().all(|v| *v == 0.0));
    }

    /// Устройства открываются в нужном формате. Запись не запускается, звук не читается.
    #[test]
    #[ignore]
    fn devices_open() {
        unsafe {
            // Не закрывается вместе с потоком: соседние тесты тоже пользуются COM.
            let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
        }
        for mic in [false, true] {
            eprintln!("mic {mic}: {:?}", open(mic, false).map(|_| "открыто"));
        }
    }
}
