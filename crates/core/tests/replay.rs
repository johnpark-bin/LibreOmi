//! 같은 캡처를 재생한 결과가 Dart 파서와 같은지 본다. `golden/`은 Flutter 구현(커밋 579725c)의
//! 파서가 `test/fixtures/`의 각 줄에 대해 낸 값이다.

use std::{fs, path::Path};

use libreomi_core::{
    capture::{Channel, parse_capture},
    protocol::*,
};
use serde_json::{Value, json};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode(channel: Channel, bytes: &[u8]) -> Value {
    match channel {
        Channel::Audio => {
            let packet = parse_audio(bytes).expect("픽스처의 오디오 패킷");
            json!(["audio", [packet.index, packet.frame, hex(packet.payload)]])
        }
        Channel::Button => {
            let name = match parse_button(bytes) {
                Some(ButtonEvent::SingleTap) => "singleTap",
                Some(ButtonEvent::DoubleTap) => "doubleTap",
                other => panic!("픽스처에 없는 버튼 값: {other:?}"),
            };
            json!(["button", name])
        }
        Channel::Battery => json!(["battery", bytes[0]]),
        Channel::Storage => {
            let value = match parse_storage(bytes) {
                StoragePacket::Status(StorageStatus::Ready) => json!(["ready", 0]),
                StoragePacket::Status(StorageStatus::TransferComplete) => {
                    json!(["transferComplete", 100])
                }
                StoragePacket::Status(other) => panic!("픽스처에 없는 상태: {other:?}"),
                StoragePacket::Frame(frame) => json!([hex(frame)]),
                StoragePacket::Frames(frames) => {
                    json!(frames.into_iter().map(hex).collect::<Vec<_>>())
                }
                StoragePacket::Unknown => json!("unknown"),
            };
            json!(["storage", value])
        }
    }
}

fn read(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn matches_the_dart_parsers() {
    for name in [
        "omi_session_minimal",
        "omi_session_synthetic",
        "omi_sdcard_transfer",
    ] {
        let events = parse_capture(&read(&format!("../../test/fixtures/{name}.jsonl")));
        let golden: Vec<Value> = read(&format!("tests/golden/{name}.jsonl"))
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.len(), golden.len(), "{name}");
        for (i, (event, expected)) in events.iter().zip(&golden).enumerate() {
            assert_eq!(
                &decode(event.channel, &event.bytes),
                expected,
                "{name}:{}",
                i + 1
            );
        }
    }
}

#[test]
fn synthetic_session_has_one_gap() {
    let mut counter = GapCounter::default();
    let mut packets = 0;
    for event in parse_capture(&read("../../test/fixtures/omi_session_synthetic.jsonl")) {
        if event.channel == Channel::Audio {
            packets += 1;
            counter.note(parse_audio(&event.bytes).unwrap().index);
        }
    }
    assert_eq!((packets, counter.gaps()), (200, 1));
}
