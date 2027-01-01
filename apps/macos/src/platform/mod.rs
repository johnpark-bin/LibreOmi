//! macOS 플랫폼 어댑터 경계(DA-3: `unsafe`는 이 디렉터리 내 최소 함수에만 격리).

pub mod audio_capture;
pub mod audio_import;
pub mod audio_input;
pub mod audio_player;
pub mod ble;
pub mod calendar;
pub mod diarizer;
pub mod keychain;
pub mod local_runtime;
pub mod menubar;
pub mod model_download;
pub mod offline_models;
pub mod permissions;
pub mod retention;
pub mod sherpa_runtime;
pub mod system_audio;
pub mod tinyasr_catalog;
pub mod vault;
pub mod whisper_stt;
pub mod widget_bridge;
pub mod window;
