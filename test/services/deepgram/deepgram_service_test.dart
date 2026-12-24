// 소켓이 끊겼을 때의 동작을 실제 로컬 WebSocket 서버로 확인한다(DF-C02).
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:libreomi/core/models.dart';
import 'package:libreomi/services/ble/reconnect_backoff.dart';
import 'package:libreomi/services/deepgram_service.dart';
import 'package:web_socket_channel/io.dart';

/// Deepgram 대신 접속을 받는 서버. 받은 오디오와 제어 메시지를 연결별로 모은다.
class _Server {
  _Server(this._http) {
    _http.listen((request) async {
      final socket = await WebSocketTransformer.upgrade(request);
      final index = sockets.length;
      sockets.add(socket);
      audio.add([]);
      control.add([]);
      socket.listen((message) {
        if (message is String) {
          final type = (jsonDecode(message) as Map)['type'] as String;
          control[index].add(type);
          if (type == 'CloseStream') {
            final tail = tailOnClose;
            if (tail != null) socket.add(results(tail));
            socket.close();
          }
        } else {
          audio[index].add((message as List<int>).single);
        }
      });
    });
  }

  static Future<_Server> start([int port = 0]) async =>
      _Server(await HttpServer.bind(InternetAddress.loopbackIPv4, port));

  final HttpServer _http;
  final sockets = <WebSocket>[];
  final audio = <List<int>>[];
  final control = <List<String>>[];
  String? tailOnClose;

  int get port => _http.port;
  Future<void> close() => _http.close(force: true);

  static String results(String text) => jsonEncode({
        'type': 'Results',
        'is_final': true,
        'channel': {
          'alternatives': [
            {
              'transcript': text,
              'words': [
                {'word': text, 'start': 0.0, 'end': 0.01, 'speaker': 0},
              ],
            },
          ],
        },
      });
}

Future<void> _until(bool Function() condition) async {
  final deadline = DateTime.now().add(const Duration(seconds: 5));
  while (!condition()) {
    if (DateTime.now().isAfter(deadline)) fail('조건이 5초 안에 충족되지 않았다');
    await Future<void>.delayed(const Duration(milliseconds: 5));
  }
}

void main() {
  late _Server server;
  late int port;
  late DeepgramService service;
  late List<TranscriptSegment> segments;
  late List<String> errors;
  late int attempts;

  DeepgramService build({int maxBufferedBytes = 1024}) => DeepgramService(
        apiKey: 'test-key',
        model: 'nova-2',
        onTranscript: segments.addAll,
        onError: errors.add,
        maxBufferedBytes: maxBufferedBytes,
        backoff: ReconnectBackoff(
          initialDelay: const Duration(milliseconds: 20),
          maxDelay: const Duration(milliseconds: 40),
        ),
        connector: (uri, apiKey) {
          attempts++;
          return IOWebSocketChannel.connect('ws://127.0.0.1:$port');
        },
      );

  void send(int byte) => service.sendAudio(Uint8List.fromList([byte]));

  setUp(() async {
    server = await _Server.start();
    port = server.port;
    segments = [];
    errors = [];
    attempts = 0;
    service = build();
  });

  tearDown(() async {
    await service.disconnect();
    await server.close();
  });

  test('소켓이 닫히면 알리고 다시 연결해 그동안의 오디오를 순서대로 보낸다', () async {
    await service.connect();
    send(1);
    await _until(() => server.audio.isNotEmpty && server.audio[0].isNotEmpty);

    await server.sockets[0].close();
    await _until(() => !service.isConnected);
    send(2);
    send(3);
    await _until(() => server.audio.length == 2 && server.audio[1].length == 2);
    send(4);
    await _until(() => server.audio[1].length == 3);

    expect(server.audio, [
      [1],
      [2, 3, 4],
    ]);
    expect(errors, hasLength(1), reason: '정상 종료도 한 번은 알린다');
  });

  test('처음부터 연결되지 않아도 연결될 때까지 재시도하고 한 번만 알린다', () async {
    await server.close();
    await service.connect();
    send(1);
    await _until(() => attempts >= 3);
    expect(errors, hasLength(1));

    server = await _Server.start(port);
    await _until(() => server.audio.isNotEmpty && server.audio[0].isNotEmpty);
    expect(server.audio[0], [1]);
  });

  test('버퍼가 상한을 넘으면 오래된 오디오부터 버린다', () async {
    service = build(maxBufferedBytes: 2);
    await server.close();
    await service.connect();
    [1, 2, 3].forEach(send);

    server = await _Server.start(port);
    await _until(() => server.audio.isNotEmpty && server.audio[0].length == 2);
    expect(server.audio[0], [2, 3]);
  });

  test('끊긴 동안 정지하면 재시도를 멈춘다', () async {
    await server.close();
    await service.connect();
    await _until(() => errors.isNotEmpty);

    await service.disconnect();
    final attemptsAtStop = attempts;
    await Future<void>.delayed(const Duration(milliseconds: 150));

    expect(attempts, attemptsAtStop);
  });

  test('정지할 때 서버가 마지막으로 보내는 결과까지 받는다', () async {
    server.tailOnClose = 'tail';
    await service.connect();
    await _until(() => service.isConnected);
    send(1);

    await service.disconnect();

    expect(server.control[0], ['CloseStream']);
    expect(segments.map((s) => s.text), ['tail']);
    expect(errors, isEmpty, reason: '정지로 닫힌 것은 오류가 아니다');
  });

  test('재연결 뒤의 조각은 앞 조각보다 이른 시각을 갖지 않는다', () async {
    await service.connect();
    await _until(() => service.isConnected && server.sockets.isNotEmpty);
    await Future<void>.delayed(const Duration(milliseconds: 50));
    server.sockets[0].add(_Server.results('one'));
    await _until(() => segments.length == 1);
    await server.sockets[0].close();
    await _until(() => server.sockets.length == 2);
    server.sockets[1].add(_Server.results('two'));
    await _until(() => segments.length == 2);

    expect(segments[1].startTime, greaterThanOrEqualTo(segments[0].endTime));
  });
}
