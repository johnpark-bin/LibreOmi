#![allow(dead_code)]
//! macOS 14.4+ Core Audio Process Tap 시스템 오디오 캡처 어댑터(DT-21, DA-4).
//! 화면 녹화 권한 없이 `NSAudioCaptureUsageDescription`만 사용한다.
//! Aggregate Device + IOProc Block을 통해 실제 시스템 출력 PCM을 스트리밍한다.

use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use block2::RcBlock;
use objc2::AnyThread;
use objc2_core_audio::{
    AudioDeviceCreateIOProcIDWithBlock, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID,
    AudioDeviceStart, AudioDeviceStop, AudioHardwareCreateAggregateDevice,
    AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice,
    AudioHardwareDestroyProcessTap, AudioObjectID, CATapDescription,
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey,
};
use objc2_core_audio_types::{AudioBufferList, AudioTimeStamp};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_foundation::{NSArray, NSString};
use weft_core::audio::{AudioLevel, MicDsp, MicDspConfig, suppress_crosstalk};

/// 캡처 소스 모드.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CaptureMode {
    #[default]
    MicOnly,
    SystemOnly,
    MicAndSystem,
    OmiBle,
}

/// 프로세스 탭 지원 여부(macOS 14.4+ 필요).
pub fn process_tap_supported() -> bool {
    let ver = super::window::macos_version();
    let mut parts = ver.split('.').filter_map(|p| p.parse::<u32>().ok());
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    major > 14 || (major == 14 && minor >= 4)
}

/// macOS 14.4+ Core Audio Process Tap 실핸들(`Drop` 시 OS 탭 자동 해제).
pub struct ProcessTapHandle {
    pub tap_id: AudioObjectID,
    pub tap_uuid: String,
}

impl ProcessTapHandle {
    /// 시스템 전체 출력 오디오 모노 탭을 생성한다(화면 녹화 권한 불필요).
    pub fn create_global_mono_tap() -> Result<Self, String> {
        if !process_tap_supported() {
            return Err("macOS 14.4+ required for Core Audio Process Tap".into());
        }
        // SAFETY: CATapDescription 생성 및 AudioHardwareCreateProcessTap 호출은
        // 공식 CoreAudio API 계약에 따르며, 반환된 tap_id는 Drop에서 해제된다.
        #[allow(unsafe_code)]
        unsafe {
            let empty = NSArray::new();
            let desc = CATapDescription::initMonoGlobalTapButExcludeProcesses(
                CATapDescription::alloc(),
                &empty,
            );
            desc.setName(&NSString::from_str("Weft System Audio Tap"));
            let tap_uuid = desc.UUID().UUIDString().to_string();
            let mut tap_id: AudioObjectID = 0;
            let status = AudioHardwareCreateProcessTap(Some(&desc), &mut tap_id);
            if status != 0 || tap_id == 0 {
                return Err(format!(
                    "AudioHardwareCreateProcessTap failed: OSStatus {status}"
                ));
            }
            Ok(Self { tap_id, tap_uuid })
        }
    }
}

impl Drop for ProcessTapHandle {
    fn drop(&mut self) {
        if self.tap_id != 0 {
            // SAFETY: create_global_mono_tap에서 성공적으로 생성한 유효 tap_id만 한 번 해제한다.
            #[allow(unsafe_code)]
            unsafe {
                let _ = AudioHardwareDestroyProcessTap(self.tap_id);
            }
            self.tap_id = 0;
        }
    }
}

/// f32 PCM 프레임을 i16으로 변환해 모노로 축약하고 단순 보간으로 16 kHz로 리샘플한다.
pub fn downsample_f32_to_16k_i16(samples: &[f32], channels: usize, src_rate: u32) -> Vec<i16> {
    if samples.is_empty() || channels == 0 || src_rate == 0 {
        return Vec::new();
    }
    let frames = samples.len() / channels;
    if frames == 0 {
        return Vec::new();
    }
    let mut mono = Vec::with_capacity(frames);
    for f in 0..frames {
        let mut sum = 0.0f32;
        for c in 0..channels {
            sum += samples[f * channels + c];
        }
        mono.push((sum / channels as f32).clamp(-1.0, 1.0));
    }
    let target = 16_000u32;
    if src_rate == target {
        return mono
            .into_iter()
            .map(|s| (s * i16::MAX as f32) as i16)
            .collect();
    }
    let ratio = src_rate as f64 / target as f64;
    let out_len = ((frames as f64) / ratio).floor().max(0.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let a = mono[idx.min(frames - 1)];
        let b = mono[(idx + 1).min(frames - 1)];
        let v = (a + (b - a) * frac).clamp(-1.0, 1.0);
        out.push((v * i16::MAX as f32) as i16);
    }
    out
}

type IoProcBlock = RcBlock<
    dyn Fn(
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
    ),
>;

/// Process Tap -> Private Aggregate Device -> IOProc Block으로 시스템 오디오를 실제 캡처한다.
pub struct ProcessTapCaptureHandle {
    tap: Option<ProcessTapHandle>,
    aggregate_id: AudioObjectID,
    io_proc_id: AudioDeviceIOProcID,
    // Drop 순서 동안 IOProc 블록이 유효하도록 유지한다.
    #[allow(dead_code)]
    _io_block: IoProcBlock,
    stopped: Arc<AtomicBool>,
    pub frames_captured: Arc<AtomicU64>,
}

impl ProcessTapCaptureHandle {
    pub fn tap_id(&self) -> AudioObjectID {
        self.tap.as_ref().map(|t| t.tap_id).unwrap_or(0)
    }

    pub fn aggregate_id(&self) -> AudioObjectID {
        self.aggregate_id
    }

    /// 시스템 오디오 모노 탭과 비공개 Aggregate Device를 생성하고 IOProc 스트리밍을 시작한다.
    /// Core Audio 기본 시스템 레이트(48 kHz)를 기준으로 16 kHz i16 PCM을 `on_pcm`으로 전달한다.
    pub fn start_global_mono<F>(on_pcm: F) -> Result<Self, String>
    where
        F: FnMut(&[i16]) + Send + 'static,
    {
        let tap = ProcessTapHandle::create_global_mono_tap()?;
        let agg_uid = format!("org.weft.app.tap.{}", tap.tap_uuid);
        let agg_id = create_private_aggregate_device(&tap.tap_uuid, &agg_uid)?;

        let stopped = Arc::new(AtomicBool::new(false));
        let frames_captured = Arc::new(AtomicU64::new(0));
        let stopped_cb = stopped.clone();
        let frames_cb = frames_captured.clone();
        let sink = Arc::new(Mutex::new(on_pcm));

        let block = RcBlock::new(
            move |_now: NonNull<AudioTimeStamp>,
                  in_input_data: NonNull<AudioBufferList>,
                  _in_input_time: NonNull<AudioTimeStamp>,
                  _out_output_data: NonNull<AudioBufferList>,
                  _in_output_time: NonNull<AudioTimeStamp>| {
                if stopped_cb.load(Ordering::Relaxed) {
                    return;
                }
                // SAFETY: CoreAudio IOProc 콜백이 제공한 유효한 AudioBufferList의
                // 첫 번째 f32 버퍼만 읽기 전용으로 복사한다.
                #[allow(unsafe_code)]
                let pcm_i16 = unsafe {
                    let abl = in_input_data.as_ref();
                    if abl.mNumberBuffers == 0 {
                        return;
                    }
                    let buf = abl.mBuffers[0];
                    if buf.mData.is_null() || buf.mDataByteSize < 4 {
                        return;
                    }
                    let channels = buf.mNumberChannels.max(1) as usize;
                    let float_count = (buf.mDataByteSize as usize) / std::mem::size_of::<f32>();
                    let slice = std::slice::from_raw_parts(buf.mData as *const f32, float_count);
                    downsample_f32_to_16k_i16(slice, channels, 48_000)
                };
                if pcm_i16.is_empty() {
                    return;
                }
                frames_cb.fetch_add(pcm_i16.len() as u64, Ordering::Relaxed);
                if let Ok(mut cb) = sink.try_lock() {
                    cb(&pcm_i16);
                }
            },
        );

        let mut io_proc_id: AudioDeviceIOProcID = None;
        // SAFETY: 유효한 aggregate_id와 살아 있는 RcBlock 포인터로 IOProc을 등록하고 시작한다.
        // Drop에서 Stop -> DestroyIOProcID -> DestroyAggregateDevice -> DestroyProcessTap 순으로 해제한다.
        #[allow(unsafe_code)]
        unsafe {
            let block_ptr = RcBlock::as_ptr(&block);
            let out_ptr = NonNull::from(&mut io_proc_id);
            let st = AudioDeviceCreateIOProcIDWithBlock(out_ptr, agg_id, None, block_ptr);
            if st != 0 {
                let _ = AudioHardwareDestroyAggregateDevice(agg_id);
                return Err(format!(
                    "AudioDeviceCreateIOProcIDWithBlock failed: OSStatus {st}"
                ));
            }
            let st = AudioDeviceStart(agg_id, io_proc_id);
            if st != 0 {
                let _ = AudioDeviceDestroyIOProcID(agg_id, io_proc_id);
                let _ = AudioHardwareDestroyAggregateDevice(agg_id);
                return Err(format!("AudioDeviceStart failed: OSStatus {st}"));
            }
        }

        Ok(Self {
            tap: Some(tap),
            aggregate_id: agg_id,
            io_proc_id,
            _io_block: block,
            stopped,
            frames_captured,
        })
    }
}

impl Drop for ProcessTapCaptureHandle {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        // SAFETY: start_global_mono에서 성공적으로 생성한 ID들만 역순으로 한 번씩 해제한다.
        #[allow(unsafe_code)]
        unsafe {
            if self.aggregate_id != 0 {
                if self.io_proc_id.is_some() {
                    let _ = AudioDeviceStop(self.aggregate_id, self.io_proc_id);
                    let _ = AudioDeviceDestroyIOProcID(self.aggregate_id, self.io_proc_id);
                    self.io_proc_id = None;
                }
                let _ = AudioHardwareDestroyAggregateDevice(self.aggregate_id);
                self.aggregate_id = 0;
            }
        }
        let _ = self.tap.take();
    }
}

fn cstr_cf(s: &std::ffi::CStr) -> CFRetained<CFString> {
    CFString::from_str(s.to_str().unwrap_or_default())
}

fn cf_dict(pairs: &[(&CFRetained<CFString>, &CFType)]) -> CFRetained<CFDictionary> {
    let keys: Vec<*const c_void> = pairs
        .iter()
        .map(|(k, _)| CFRetained::as_ptr(k).as_ptr() as *const c_void)
        .collect();
    let vals: Vec<*const c_void> = pairs
        .iter()
        .map(|(_, v)| (*v as *const CFType) as *const c_void)
        .collect();
    // SAFETY: keys/vals는 유효한 CF 객체 포인터 배열이며 CFDictionary가 내부적으로 retain한다.
    #[allow(unsafe_code)]
    unsafe {
        CFDictionary::new(
            None,
            keys.as_ptr() as *mut *const c_void,
            vals.as_ptr() as *mut *const c_void,
            pairs.len() as isize,
            &objc2_core_foundation::kCFTypeDictionaryKeyCallBacks,
            &objc2_core_foundation::kCFTypeDictionaryValueCallBacks,
        )
        .expect("CFDictionary::new failed")
    }
}

fn create_private_aggregate_device(tap_uuid: &str, agg_uid: &str) -> Result<AudioObjectID, String> {
    let k_sub_uid = cstr_cf(kAudioSubTapUIDKey);
    let k_sub_drift = cstr_cf(kAudioSubTapDriftCompensationKey);
    let v_tap_uuid = CFString::from_str(tap_uuid);
    let v_one = CFNumber::new_i32(1);

    let sub_tap_dict = cf_dict(&[
        (&k_sub_uid, v_tap_uuid.as_ref()),
        (&k_sub_drift, v_one.as_ref()),
    ]);
    let tap_ptrs = [CFRetained::as_ptr(&sub_tap_dict).as_ptr() as *const c_void];
    // SAFETY: 단일 유효 CFDictionary 포인터로 CFArray를 생성한다.
    #[allow(unsafe_code)]
    let tap_list: CFRetained<CFArray> = unsafe {
        CFArray::new(
            None,
            tap_ptrs.as_ptr() as *mut *const c_void,
            1,
            &objc2_core_foundation::kCFTypeArrayCallBacks,
        )
        .expect("CFArray::new failed")
    };

    let k_name = cstr_cf(kAudioAggregateDeviceNameKey);
    let k_uid = cstr_cf(kAudioAggregateDeviceUIDKey);
    let k_tap_list = cstr_cf(kAudioAggregateDeviceTapListKey);
    let k_auto_start = cstr_cf(kAudioAggregateDeviceTapAutoStartKey);
    let k_private = cstr_cf(kAudioAggregateDeviceIsPrivateKey);

    let v_name = CFString::from_str("Weft System Audio Tap Device");
    let v_uid = CFString::from_str(agg_uid);

    let desc = cf_dict(&[
        (&k_name, v_name.as_ref()),
        (&k_uid, v_uid.as_ref()),
        (&k_tap_list, tap_list.as_ref()),
        (&k_auto_start, v_one.as_ref()),
        (&k_private, v_one.as_ref()),
    ]);

    let mut agg_id: AudioObjectID = 0;
    // SAFETY: desc는 CoreAudio 문서 계약에 맞는 CFDictionary 키/값 타입을 가진다.
    #[allow(unsafe_code)]
    let status = unsafe { AudioHardwareCreateAggregateDevice(&desc, NonNull::from(&mut agg_id)) };
    if status != 0 || agg_id == 0 {
        return Err(format!(
            "AudioHardwareCreateAggregateDevice failed: OSStatus {status}"
        ));
    }
    Ok(agg_id)
}

/// 마이크·시스템 오디오 프레임 처리기(Gain·리미터·AGC·크로스톡 억제).
pub struct DualChannelProcessor {
    mic_dsp: MicDsp,
    crosstalk_suppression: bool,
}

impl DualChannelProcessor {
    pub fn new(gain_db: f32, agc_enabled: bool, crosstalk_suppression: bool) -> Self {
        Self {
            mic_dsp: MicDsp::new(MicDspConfig {
                gain_db,
                agc_enabled,
                ..MicDspConfig::default()
            }),
            crosstalk_suppression,
        }
    }

    pub fn set_gain_db(&mut self, gain_db: f32) {
        self.mic_dsp.set_gain_db(gain_db);
    }

    pub fn set_agc_enabled(&mut self, enabled: bool) {
        self.mic_dsp.set_agc_enabled(enabled);
    }

    pub fn process_mic(&mut self, mic: &mut [i16], system_ref: Option<&[i16]>) -> AudioLevel {
        if self.crosstalk_suppression
            && let Some(sys) = system_ref
        {
            suppress_crosstalk(mic, sys, 0.15);
        }
        self.mic_dsp.process_frame(mic)
    }
}

/// 이중 채널(`MicAndSystem`) 캡처에서 시스템 오디오 참조 버퍼를 최대 1초(16,000샘플)로 제한해
/// 마이크 크로스톡 억제 및 혼합을 수행한다.
pub struct DualChannelMixer {
    processor: DualChannelProcessor,
    sys_buf: std::collections::VecDeque<i16>,
    max_samples: usize,
}

impl DualChannelMixer {
    pub fn new(gain_db: f32) -> Self {
        Self {
            processor: DualChannelProcessor::new(gain_db, false, true),
            sys_buf: std::collections::VecDeque::with_capacity(16_000),
            max_samples: 16_000,
        }
    }

    pub fn push_system(&mut self, pcm: &[i16]) {
        for &s in pcm {
            if self.sys_buf.len() >= self.max_samples {
                self.sys_buf.pop_front();
            }
            self.sys_buf.push_back(s);
        }
    }

    /// 마이크 프레임을 크로스톡 억제·DSP 처리 후 대기 중인 시스템 오디오와 소프트 혼합한다.
    pub fn mix_mic_frame(&mut self, mic: &mut [i16]) -> AudioLevel {
        let take = mic.len().min(self.sys_buf.len());
        if take == 0 {
            return self.processor.process_mic(mic, None);
        }
        let sys: Vec<i16> = self.sys_buf.drain(..take).collect();
        let level = self.processor.process_mic(mic, Some(&sys));
        for (m, &s) in mic.iter_mut().zip(sys.iter()) {
            let mixed = (*m as i32 + s as i32).clamp(i16::MIN as i32, i16::MAX as i32);
            *m = mixed as i16;
        }
        level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_channel_processor_applies_gain_and_crosstalk_suppression() {
        let mut proc = DualChannelProcessor::new(12.0, false, true);
        let mut mic = [100i16; 320];
        let sys = [4_000i16; 320];
        let level = proc.process_mic(&mut mic, Some(&sys));
        assert!(level.rms_dbfs < -20.0);
        assert!(mic[0].abs() < 100);
    }

    #[test]
    fn dual_channel_mixer_bounds_buffer_and_mixes_with_suppression() {
        let mut mixer = DualChannelMixer::new(0.0);
        mixer.push_system(&vec![2_000i16; 20_000]);
        assert!(mixer.sys_buf.len() <= 16_000);
        let mut mic = [50i16; 320];
        let level = mixer.mix_mic_frame(&mut mic);
        assert!(level.rms_dbfs.is_finite());
        // 시스템 오디오가 혼합되어 출력 진폭이 시스템 신호와 비슷하게 유지된다.
        assert!(mic[0] >= 1_900 && mic[0] <= 2_100);
    }

    #[test]
    fn downsamples_stereo_48k_f32_to_mono_16k_i16() {
        // 48 kHz stereo 480 frames (10ms) -> 16 kHz mono 160 samples
        let mut stereo = Vec::with_capacity(480 * 2);
        for _ in 0..480 {
            stereo.push(0.5f32);
            stereo.push(0.5f32);
        }
        let out = downsample_f32_to_16k_i16(&stereo, 2, 48_000);
        assert_eq!(out.len(), 160);
        assert!((out[0] - 16_383).abs() <= 2);
    }
}
