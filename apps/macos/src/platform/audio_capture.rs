#![allow(dead_code)]
//! `cpal`(CoreAudio 백엔드) 기반 실제 macOS 마이크 실시간 캡처(DT-21, DT-23).
//! 선택 장치 또는 시스템 기본 입력 장치에서 PCM을 받아 16 kHz 모노 `i16`으로 리샘플링하고
//! `MicDsp`(Gain·리미터·AGC) 및 레벨 미터를 거쳐 워커 스레드로 엔진에 전달한다.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};

use cpal::{
    SampleFormat, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use weft_core::audio::{AudioLevel, MicDsp, MicDspConfig};

use super::audio_input::{AudioInputDevice, resample_f32_to_16k_mono};

/// `cpal`(CoreAudio)에서 직접 입력 장치를 열거해 실제 캡처 시 선택 이름과 100% 일치시킨다.
pub fn list_cpal_input_devices() -> Vec<AudioInputDevice> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()));
    let Ok(devices) = host.input_devices() else {
        return super::audio_input::list_input_devices();
    };
    let mut out = Vec::new();
    for dev in devices {
        let Ok(desc) = dev.description() else {
            continue;
        };
        let name = desc.name().to_owned();
        let (sample_rate, input_channels) = dev
            .default_input_config()
            .map(|cfg| (cfg.sample_rate(), cfg.channels()))
            .unwrap_or((16_000, 1));
        let is_default = default_name.as_deref() == Some(name.as_str());
        out.push(AudioInputDevice {
            uid: name.clone(),
            name,
            sample_rate,
            input_channels,
            is_default,
        });
    }
    out.sort_by_key(|d| (!d.is_default, d.name.to_lowercase()));
    out
}

#[derive(Debug, Clone)]
pub struct AudioChunkPacket {
    pub pcm: Vec<i16>,
    pub level: AudioLevel,
}

pub struct MicCaptureHandle {
    stream: Stream,
    paused: Arc<AtomicBool>,
    dsp: Arc<Mutex<MicDsp>>,
    pub device_name: String,
    pub sample_rate: u32,
}

impl MicCaptureHandle {
    /// 기본 입력 장치(또는 이름 일치 장치)로 실시간 캡처를 시작하고 16 kHz 모노 PCM을 `on_chunk`로 전달한다.
    pub fn start_with_sink(
        preferred_name: Option<&str>,
        gain_db: f32,
        agc_enabled: bool,
        on_chunk: impl Fn(AudioChunkPacket) + Send + 'static,
    ) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = if let Some(target) = preferred_name.filter(|s| !s.trim().is_empty()) {
            host.input_devices()
                .ok()
                .and_then(|mut iter| {
                    iter.find(|d| {
                        d.description()
                            .ok()
                            .is_some_and(|desc| desc.name() == target)
                    })
                })
                .or_else(|| host.default_input_device())
        } else {
            host.default_input_device()
        }
        .ok_or_else(|| "no macOS microphone input device available".to_owned())?;

        let device_name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| "Microphone".into());
        let supported = device
            .default_input_config()
            .map_err(|e| format!("default input config: {e}"))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let src_rate = config.sample_rate;
        let channels = config.channels;

        let paused = Arc::new(AtomicBool::new(false));
        let dsp = Arc::new(Mutex::new(MicDsp::new(MicDspConfig {
            gain_db,
            agc_enabled,
            ..MicDspConfig::default()
        })));
        let (tx, rx): (Sender<AudioChunkPacket>, Receiver<AudioChunkPacket>) = mpsc::channel();
        // 실시간 오디오 콜백과 Engine::mic_pcm 호출을 워커 스레드로 분리한다.
        std::thread::spawn(move || {
            while let Ok(pkt) = rx.recv() {
                on_chunk(pkt);
            }
        });

        let err_fn = |err| {
            log::error!("event=mic_stream_error error={err}");
        };

        let p_flag = paused.clone();
        let dsp_ref = dsp.clone();
        let tx_ref = tx;

        let stream = match sample_format {
            SampleFormat::F32 => device
                .build_input_stream(
                    config,
                    move |data: &[f32], _| {
                        if p_flag.load(Ordering::Relaxed) {
                            return;
                        }
                        let mut pcm = resample_f32_to_16k_mono(data, src_rate, channels);
                        let level = dsp_ref.lock().unwrap().process_frame(&mut pcm);
                        let _ = tx_ref.send(AudioChunkPacket { pcm, level });
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("build f32 stream: {e}"))?,
            SampleFormat::I16 => device
                .build_input_stream(
                    config,
                    move |data: &[i16], _| {
                        if p_flag.load(Ordering::Relaxed) {
                            return;
                        }
                        let f32s: Vec<f32> =
                            data.iter().map(|&s| f32::from(s) / 32_768.0).collect();
                        let mut pcm = resample_f32_to_16k_mono(&f32s, src_rate, channels);
                        let level = dsp_ref.lock().unwrap().process_frame(&mut pcm);
                        let _ = tx_ref.send(AudioChunkPacket { pcm, level });
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("build i16 stream: {e}"))?,
            other => {
                return Err(format!(
                    "unsupported sample format: {}",
                    sample_format_label(other)
                ));
            }
        };

        stream.play().map_err(|e| format!("start stream: {e}"))?;
        Ok(Self {
            stream,
            paused,
            dsp,
            device_name,
            sample_rate: src_rate,
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn set_gain_db(&self, gain_db: f32) {
        if let Ok(mut d) = self.dsp.lock() {
            d.set_gain_db(gain_db);
        }
    }

    pub fn set_agc_enabled(&self, enabled: bool) {
        if let Ok(mut d) = self.dsp.lock() {
            d.set_agc_enabled(enabled);
        }
    }

    pub fn stop(self) {
        drop(self.stream);
    }
}

fn sample_format_label(fmt: SampleFormat) -> &'static str {
    match fmt {
        SampleFormat::F32 => "f32",
        SampleFormat::F64 => "f64",
        SampleFormat::I8 => "i8",
        SampleFormat::I16 => "i16",
        SampleFormat::I24 => "i24",
        SampleFormat::I32 => "i32",
        SampleFormat::I64 => "i64",
        SampleFormat::U8 => "u8",
        SampleFormat::U16 => "u16",
        SampleFormat::U24 => "u24",
        SampleFormat::U32 => "u32",
        SampleFormat::U64 => "u64",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_format_label_uses_clean_names() {
        assert_eq!(sample_format_label(SampleFormat::F32), "f32");
        assert_eq!(sample_format_label(SampleFormat::I16), "i16");
        assert_eq!(sample_format_label(SampleFormat::F64), "f64");
        assert_eq!(sample_format_label(SampleFormat::I32), "i32");
    }
}
