# 스펙: macOS 오디오 입력·DSP·시스템 오디오 탭 및 Omi BLE

[`../17-macos-desktop-plan.md`](../17-macos-desktop-plan.md) `DT-21`–`DT-22`의 기준 스펙이다.
macOS 장비 자체 녹음(`MicOnly`, `SystemOnly`, `MicAndSystem`)과 코어 DSP(`MicDsp`),
직접 Omi BLE 연결·링/SD 동기화 계약을 정한다.

## 범위

- `crates/core/src/audio.rs`: `MicDsp` (Gain `-12..+24 dB`, 소프트 리미터, 선택적 AGC, RMS/Peak/클리핑 미터), `suppress_crosstalk`
- `apps/macos/src/platform/{audio_input,audio_capture,system_audio,ble}.rs`
  - `system_audio.rs`: `ProcessTapHandle` + `ProcessTapCaptureHandle`(비공개 Aggregate Device + IOProc Block으로 f32 PCM → 16 kHz mono i16 스트리밍)
  - `ble.rs`: `WeftBleDelegate`(`CBCentralManagerDelegate`/`CBPeripheralDelegate`) + `OmiCentralManager`(스캔·연결·`OMI_SERVICE` 특성 구독·배터리/오디오 패킷 콜백)
- BLE GATT 상수·패킷 파싱·링/SD 상태 머신은 [`../05-omi-ble-protocol.md`](../05-omi-ble-protocol.md)와 `crates/core/src/{protocol,ring,sdcard,device}.rs`만 사용한다.

## 동작 계약

1. **표준 오디오 포맷**: `16 kHz / 16-bit PCM mono` (20 ms = 320 samples).
2. **캡처 모드(`AudioCaptureSource`)**:
   - `MicOnly`: 선택 마이크 단독(기본: 시스템 기본 입력 장치).
   - `SystemOnly`: macOS 14.4+ Core Audio Process Tap(`AudioHardwareCreateProcessTap` + `CATapDescription`)으로 시스템 출력 오디오 캡처. `NSAudioCaptureUsageDescription`만 요구해 화면 녹화 권한을 피한다(DA-4).
   - `MicAndSystem`: 마이크(`is_user = true`, `speaker_id = 0`)와 시스템 오디오(`is_user = false`, `speaker_id = 1..`) 이중 스트림 동시 캡처·타임스탬프 병합.
   - `OmiBle`: `objc2-core-bluetooth`로 Omi 기기 직접 연결(`maximumWriteValueLengthForType:` 기반 MTU 확인, `NSBluetoothAlwaysUsageDescription`). `weft_core::protocol::*` 상수만 사용해 `TIME_SYNC`, `AUDIO_CODEC`, `LED_DIM`(0–100%), `MIC_GAIN`(0–8), `BUTTON_TRIGGER`(1회/2회 매핑 및 기본값 복원), `STORAGE_CONTROL`/`STORAGE_DATA`(SD 카드 밀린 녹음 동기화, `state.rs` `SdBridgeEvent` 연동)를 읽고 쓰며, 미연결 시 제어 UI를 비활성 안내로 표시한다(`PF-08`).
3. **마이크 DSP (`crates/core/src/audio.rs`)**:
   - 디지털 Gain: `-12.0 dB` ~ `+24.0 dB` (클램핑 보장).
   - 소프트 리미터: 진폭 `0.85` 초과 시 `tanh` 완만 압착 + `[-1.0, 1.0]` 클램프.
   - 선택적 AGC(기본 꺼짐): 노이즈 게이트(`-52 dBFS`) 위에서만 목표 `-18 dBFS`까지 완만 증폭.
   - 크로스톡 억제: 시스템 에너지(`sys_rms > 300`) 대비 마이크 잔향이 임계 비율 미만이면 감쇠.
4. **권한 및 오류**: 권한 거부·장치 제거 시 크래시 없이 기본 장치로 전환하거나 상태 배너를 표시한다.

## 검증

- 코어 DSP·리미터·클램핑·크로스톡 억제: `crates/core/src/audio.rs` 단위 테스트 통과.
- 실기기 확인 절차: [`../09-device-verification.md`](../09-device-verification.md) §14.
