import 'dart:io';
import 'dart:typed_data';

import 'package:libreomi/device/fake_omi_device.dart';

/// `omi_sdcard_transfer.jsonl`을 [totalBytes]를 끝까지 보내는 전송으로 만든 기기.
///
/// 픽스처는 3,240바이트뿐인데 동기화는 10초(80,000바이트) 이상을 요구하고, 기기가 알린 양을
/// 다 받아야 성공한다. 완료 코드 앞에 프레임이 없는 440바이트 패딩 패킷을 넣어 양만 채우므로
/// 저장되는 39프레임은 그대로다.
FakeOmiDevice completeSdCardDevice({int totalBytes = 100000}) {
  final fixture = FakeOmiDevice.fromJsonl(
    File('test/fixtures/omi_sdcard_transfer.jsonl').readAsStringSync(),
  ).events;
  final padding = CapturedEvent(
    timeMs: fixture.last.timeMs,
    channel: CaptureChannel.storage,
    bytes: Uint8List(440),
  );
  return FakeOmiDevice(
    [
      ...fixture.take(fixture.length - 1),
      for (var sent = 3240; sent < totalBytes; sent += 440) padding,
      fixture.last,
    ],
    storageList: [totalBytes, 0],
  );
}
