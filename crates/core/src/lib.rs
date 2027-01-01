//! Weft(구 LibreOmi) 코어. UI와 플랫폼 API를 쓰지 않는다. 구조는 docs/03-architecture.md에 있다.

pub mod audio;
pub mod backend;
pub mod backup;
pub mod capture;
pub mod device;
pub mod diarization;
pub mod engine;
pub mod insights;
pub mod mcp;
pub mod model;
pub mod path_rule;
pub mod platform;
pub mod protocol;
pub mod recording;
pub mod replacements;
pub mod ring;
pub mod sdcard;
pub mod search;
pub mod session;
pub mod settings;
pub mod store;
pub mod timeline;
pub mod transcript_format;
pub mod vault;
