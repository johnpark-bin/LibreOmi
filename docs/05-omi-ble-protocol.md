# 05 — Omi BLE protocol reference (as used by LibreOmi)

Sources: upstream `omibutfree/lib/services/ble_service.dart` (constants "extracted from
original app"), `BasedHardware/omi` `app/lib/services/devices/connectors/omi_connection.dart`,
and the React Native SDK. Items marked *observed* come from omibutfree's runtime
behaviour and should be re-verified against the firmware version you own
(shown in Device Settings → Firmware).

Since LO-30 the constants and the pure packet parsers described here live in
`lib/device/omi_gatt.dart` (unit-tested in `test/device/omi_gatt_test.dart`). The Rust core
keeps its copy in `crates/core/src/protocol.rs`.
LO-31 deleted the `lib/services/ble/ble_protocol.dart` re-export shim and put
the `OmiDevice` / `OmiStorage` interfaces of `docs/03-architecture-flutter.md` §2 in
front of the transport.

## GATT services and characteristics

| Service | UUID | Characteristic | UUID | Props | Notes |
|---------|------|----------------|------|-------|-------|
| Omi main | `19b10000-e8f2-537e-4f6c-d104768a1214` | Audio data stream | `19b10001-…` | notify | audio packets |
| | | Audio codec | `19b10002-…` | read | 1 byte codec id |
| Battery (SIG) | `180f` | Battery level | `2a19` | read, notify | 0–100 |
| Device Info (SIG) | `180a` | Model `2a24`, Firmware `2a26`, Hardware `2a27`, Manufacturer `2a29` | | read | UTF-8 strings |
| Settings | `19b10010-e8f2-537e-4f6c-d104768a1214` | LED dim ratio | `19b10011-…` | read, write | 1 byte 0–100 |
| | | Mic gain | `19b10012-…` | read, write | 1 byte 0–100 |
| Time sync | `19b10030-e8f2-537e-4f6c-d104768a1214` | Time write | `19b10031-…` | write | unix seconds, uint32 LE (ring firmware) |
| Speaker / haptic | `cab1ab95-2ea5-4f4d-bb56-874b72cfc984` | Speaker data | `cab1ab96-…` | write | 1 byte haptic level (CV1 firmware 3.0.21 [`haptic.c`](https://github.com/BasedHardware/omi/blob/Omi_CV1_v3.0.21/omi/firmware/omi/src/haptic.c): 1 = 100 ms, 2 = 300 ms, 3 = 500 ms) |
| Button | `23ba7924-0000-1000-7450-346eac492e92` | Button trigger | `23ba7925-…` | notify | 4+ bytes |
| Storage (SD card) | `30295780-4301-eabd-2904-2849adfeae43` | Storage data stream | `30295781-…` | write, notify | commands in, data out |
| | | Storage read control | `30295782-…` | read | list of int32 LE |

Scan filter: advertised name contains "omi" (case-insensitive). Filtering by service
UUID `19b10000-…` is also valid and more robust; do both.

## Audio

- Sample rate 16 kHz, mono.
- Codec id (read once after connect): `1` = PCM 8-bit? (`pcm8`, 160-byte frames),
  `20` = Opus 10 ms frames (160 samples, 80-byte payload, 100 fps),
  `21` = Opus 20 ms frames (`opusFS320`, 320 samples, 120-byte payload, 50 fps).
  Unknown ids default to `pcm8` upstream. LibreOmi's `getAudioCodec()` throws instead, and
  SD-card sync refuses to start: a recording saved under a guessed codec cannot be decoded.
  The live audio path does not read the codec at all and still assumes Opus.
- **Packet layout (notify):** `[packetIndex lo][packetIndex hi][frameIndex][payload…]`.
  Strip the first 3 bytes; the remainder is one Opus frame (or PCM).
  Omibutfree ignores packet index; LibreOmi should log gaps (`packetIndex` not
  incrementing by 1) as a BLE health metric.
- **MTU:** payload 80 B + 3 B header = 83 B notification. Android must call
  `requestMtu(512)` after connect (default 23 B truncates). iOS negotiates automatically.
- **Silence (firmware with `CONFIG_OMI_ENABLE_T5838_AAD`):** after about 10 s of silence the firmware puts
  the mic to sleep and sends no audio notifications until sound wakes it. A connected device that sends nothing is
  therefore normal in a quiet room. Source: `omi.conf` and `mic.c` upstream. Observed 2026-12-24 on Omi CV 1,
  firmware 3.0.21: MTU 498, codec `21`, first notification 132 bytes, about two minutes after subscribing.
- Deepgram accepts the raw Opus frames directly with `encoding=opus&sample_rate=16000`;
  local STT requires decoding to PCM16 first.

## Button events

Notification payload ≥ 4 bytes; first 4 bytes little-endian `uint32` state
(*observed* values, from omibutfree's handler):

| Value | Meaning (observed) | LibreOmi action |
|------:|--------------------|-----------------|
| 1 | single tap | toggle hold-to-ask (start / finish query) |
| 2 | double tap | save current conversation now |
| 3 | long-press start | ignore (newer firmware powers the device off) |
| 4 | single-tap release | ignore |
| 5 | long-press end | ignore |

Debounce: ignore events while a previous one is being processed.

## Storage (SD card) protocol — before firmware 3.0.20

Newer firmware rejects these commands. It uses the ring protocol of the next section.

Read control characteristic → byte array parsed as consecutive int32 LE:
`[totalBytes, offsetBytes, …]`. Empty array ⇒ firmware has no storage service.

Write to storage data characteristic (6 bytes):
`[command, fileNumber, offset >> 24, offset >> 16, offset >> 8, offset & 0xFF]`
(offset **big-endian**).

| command | meaning |
|--------:|---------|
| 0 | start streaming file `fileNumber` from `offset` |
| 1 | clear / acknowledge file (delete on device) |
| 3 | stop current transfer (a single byte `0x03`, **not** the 6-byte payload) |

Since LO-50 the stop command has its own encoder (`buildStorageStopCommand()` in
`lib/device/omi_gatt.dart`) and its own transport call (`OmiStorage.stopRead()`),
because it is the one command that is not the 6-byte `[command, fileNumber, offset]`
shape. A cancelled sync sends it so the firmware stops streaming into a listener that
is already gone.

Responses on the data characteristic:

- 1-byte packets: `0` ready, `3` bad file size, `4` file empty, `100` transfer complete,
  anything else = error (*observed*).
- 83-byte packets: `[hdr0][hdr1][hdr2][len][data(len)…]` — one Opus frame (*observed*).
  `len` is the 4th byte, so at most 79 payload bytes actually fit. Upstream slices
  `value.sublist(4, 4 + value[3])` unguarded and throws a `RangeError` if the firmware
  ever reports a larger `len`; `parseStoragePacket` clamps to the bytes present instead.
- 440-byte packets: repeated `[len][data(len)]` records, `len == 0` is padding (*observed*).
  Upstream stops at `offset + 1 + len >= 440`, which discards a record that would end
  exactly on the last byte of the packet. `parseStoragePacket` reproduces that condition
  verbatim so LO-30 stays a no-behaviour-change refactor; correcting it needs a device to
  verify against and is deferred.
- Any other length is dropped (`StoragePacketKind.unknown`).

`100` alone does not prove the transfer is whole. The clear command (1) is sent only when
the received bytes (80 per 83-byte packet, 440 per 440-byte packet) reach the advertised
total and no unknown packet was seen. Otherwise the partial file is kept on the phone, the
recording stays on the device, and the sync is reported as failed.

Local file format written by omibutfree (kept for compatibility):
`sdcard_audio_{codec}_16000_1_{unixStart}.bin` = repeated `[len int32 LE][opus frame]`.
`unixStart` is whole seconds since the epoch; `session/sdcard_import.dart` reads it back to
stamp the imported conversation and its segments with when the audio was *captured*.
The length prefixes are load-bearing: an Opus decoder needs whole packets, so anything that
concatenates the payloads (as `SdCardSyncService.readAudioFile` does) makes the recording
undecodable. LO-51's importer therefore parses the file itself.
Only `opus` files are transcribed today — codec id 1 is recorded below as 8-bit PCM with a
question mark and has never been verified against a device, and guessing its sample width
would yield a confident-looking transcript of noise, so `SdCardImporter` refuses it.

Timing: firmware streams at roughly real time × N; omibutfree waits `seconds + 60` for
completion and 5 s for the first packet.

## Ring storage protocol — firmware 3.0.20 and later

Verified on 2026-12-24 against an Omi CV 1 running 3.0.21 and against the 3.0.21 and 3.0.26 firmware
sources. The UUIDs are those of the storage service above. The parsers are in
`crates/core/src/protocol.rs` and the state machine is `crates/core/src/ring.rs`.

**Up to 3.0.21 the device deletes on its own.** While it sends, 3.0.21 moves its read position past what it has
handed to the BLE stack every 2 seconds, without waiting for the app. Whatever the app drops is gone,
so the app never discards a received record: a failed, cancelled or interrupted transfer still
becomes a recording.

**From 3.0.23 the device keeps records until the app sends `0x12` or `0x13`** (or the ring is full and
the oldest are overwritten). It says so in the answer to `0x10`: 41 bytes instead of 31, with a
capability byte at offset 31 whose bit 0 means "deletes only on the app's command". For these
devices the app sends `0x12` only up to the last record it received whole and wrote to disk, and reads
the rest again. A record counts as whole when the timestamp after it is readable, or when it is the last one and
the byte count fits. A request that brings no new record is retried three times, then the transfer
fails without deleting. A cancelled or failed transfer can therefore copy up to one request (1,024 records) twice.

Read control characteristic: 16 bytes, four uint32 **LE**: `[used bytes, unread records, free bytes,
clock valid]`. The 16-byte length tells the two protocols apart.

Commands, written to the data characteristic. Multi-byte values are **big-endian**.

| command | payload | meaning |
|---------|---------|---------|
| `0x10` | — | report the read and write positions |
| `0x11` | start uint64, count uint32 | stream `count` records from `start` |
| `0x12` | next uint64 | delete everything before `next` |
| `0x13` | — | delete everything |
| `0x03` | — | stop the current read |

Notifications, first byte is the type:

| type | payload | meaning |
|------|---------|---------|
| 1 | status uint8 | command accepted (0) or rejected; 6 unknown command, 9 storage not ready, 10 position out of range |
| 2 | read uint64, write uint64, … | answer to `0x10`. Capability byte at offset 31 from 3.0.23 |
| 3 | bytes | record data. Packets do not line up with record boundaries |
| 4 | status uint8, next uint64 | read finished, same status codes; `next` is the first record not sent |
| 5 | start uint64 | read begins. May be later than requested when older records are gone |

A record is 444 bytes: a timestamp as uint32 **big-endian**, then 440 bytes in the
`[len][data(len)]` layout of the 440-byte packets above. *Observed*: 5 Opus frames of 20 ms per
record, so one record is 0.1 s of audio, and 60–65 KB/s over BLE, about 14 times real time.

| timestamp | firmware | meaning |
|-----------|----------|---------|
| 1700000000 to `0x7FFFFFFF` | all | unix seconds |
| bit 31 set | 3.0.23 and later | the clock was not valid. The low 31 bits are seconds since that boot |
| 0 | unreleased `main` on 2026-12-25 | time unknown |

When the real time is unknown the app estimates it. The start of such a recording is the current time minus
0.1 s for every record still on the device, as if they had been recorded without a break until now. Inside
the recording, seconds since boot give the spacing. A gap of two minutes, or a value that goes
backwards (a reboot), starts a new recording. The silence between those recordings is not counted, so
the estimate is later than the truth when there was any. The order is kept. A record whose timestamp is 0 or
unreadable is read once more; if the value is the same it is saved 0.1 s after the previous record. More than 30
days since boot is treated as unreadable. On devices up to 3.0.21, which never write such values, an
unreadable timestamp still means a lost notification and the rest of that request is dropped.

Read from the firmware sources on 2026-12-25: `custody.h` and `storage.c` of
[3.0.23](https://github.com/BasedHardware/omi/tree/Omi_CV1_v3.0.23/omi/firmware/omi/src/lib/core),
[3.0.24](https://github.com/BasedHardware/omi/tree/Omi_CV1_v3.0.24/omi/firmware/omi/src/lib/core) and
[3.0.26](https://github.com/BasedHardware/omi/tree/Omi_CV1_v3.0.26/omi/firmware/omi/src/lib/core), and
`sd_card.c` of [3.0.21](https://github.com/BasedHardware/omi/blob/Omi_CV1_v3.0.21/omi/firmware/omi/src/sd_card.c),
[3.0.26](https://github.com/BasedHardware/omi/blob/Omi_CV1_v3.0.26/omi/firmware/omi/src/sd_card.c) and
[`main`](https://github.com/BasedHardware/omi/blob/main/omi/firmware/omi/src/sd_card.c). Not verified on a device.

There are no files. The app splits the stream into recordings where consecutive timestamps are two
minutes or more apart, and after one hour.

Up to 3.0.21 the device stores audio only while it is disconnected and only when its clock is valid. From 3.0.23
it also stores while connected if the app has not subscribed to the audio characteristic, and it stores
without a valid clock, unless it is muted
([`transport.c`](https://github.com/BasedHardware/omi/blob/Omi_CV1_v3.0.26/omi/firmware/omi/src/lib/core/transport.c)
of 3.0.23, 3.0.24 and 3.0.26). The clock is lost with power, so the app writes the current time to the time characteristic on every connection.

## Device settings

- Mic gain and LED dim are single unsigned bytes 0–100; read after connect, write on
  slider release.
- Battery: read on connect and every 60 s; also subscribe to notify if supported.

## Connection sequence (LibreOmi)

1. user-initiated: `connect(timeout 10 s, autoConnect: false, mtu: null)`, retrying
   GATT 133/257 up to 3× (1 s, 2 s). Saved device: `connect(autoConnect: true, mtu: null)`,
   which only *arms* the request — steps 2-6 then run when `connectionState` reports
   connected (`BleService._onConnectedSetup`).
2. Android: `requestMtu(512)` **before** `discoverServices()` (an unsolicited MTU update
   otherwise races discovery); refuse the session if the negotiated MTU is < 86. Then
   `requestConnectionPriority(high)` while streaming, `balanced` when idle. Both calls
   throw off Android, so they are Android-guarded.
3. `discoverServices()` **once**; cache characteristics by UUID
4. read codec, device info, battery; subscribe battery notify if present
   (as of LO-12 the reads are implemented but the battery *notify* subscription is not —
   `batteryStream` is only fed by polling callers; see LO-17)
5. subscribe button notify
6. probe storage control (presence ⇒ SD-card UI enabled)
7. subscribe audio notify only when a session starts; unsubscribe on stop
8. on disconnect: cancel every subscription, clear cache, schedule reconnect. The
   auto-connect listener is deliberately *not* cancelled — it is what observes the
   reconnection the OS performs on its own.
