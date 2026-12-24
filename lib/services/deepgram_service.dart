/// Direct Deepgram WebSocket service for speech-to-text
library;

import 'dart:async';
import 'dart:collection';
import 'package:flutter/foundation.dart';
import 'package:web_socket_channel/io.dart';
import 'package:web_socket_channel/web_socket_channel.dart';
import '../core/models.dart';
import 'ble/reconnect_backoff.dart';
import 'deepgram/deepgram_parser.dart';
import 'settings_service.dart';

/// Deepgram 소켓을 연다. 시험에서 로컬 서버로 돌리려고 바꿀 수 있게 둔다.
typedef DeepgramConnector = WebSocketChannel Function(Uri uri, String apiKey);

WebSocketChannel _openDeepgramSocket(Uri uri, String apiKey) =>
    IOWebSocketChannel.connect(
      uri,
      protocols: ['token', apiKey],
      // 망이 바뀌면 닫힘 신호 없이 끊긴 소켓이 남는다. ping 응답이 없으면 닫아 재연결한다.
      pingInterval: const Duration(seconds: 5),
      connectTimeout: const Duration(seconds: 10),
    );

class DeepgramService {
  WebSocketChannel? _channel;
  StreamSubscription? _subscription;
  bool _isConnected = false;
  bool _started = false;
  bool _stopped = false;

  Timer? _retryTimer;
  Timer? _keepAliveTimer;
  final Completer<void> _closed = Completer<void>();
  final ReconnectBackoff _backoff;

  /// 이번 끊김을 이미 알렸는지. 재시도가 실패할 때마다 알리지 않는다.
  bool _outageReported = false;

  /// 연결이 없는 동안 받은 오디오. [_maxBufferedBytes]를 넘으면 오래된 것부터 버린다.
  // ponytail: 끊김을 알아채기 전에 이미 보낸 오디오(최대 ping 두 번)는 되살리지 못한다.
  // 필요하면 최종 결과가 확인한 지점까지 보낸 오디오도 남겨 둔다.
  final Queue<Uint8List> _buffer = Queue<Uint8List>();
  final int _maxBufferedBytes;
  int _bufferedBytes = 0;

  /// Deepgram은 연결마다 시각을 0부터 센다. 재연결 뒤의 조각이 앞 조각보다 이른 시각을
  /// 갖지 않도록 끊긴 시점을 더한다.
  final Stopwatch _clock = Stopwatch();
  double _segmentOffset = 0;

  final String apiKey;
  final String language;
  final String encoding;
  final int sampleRate;
  final Function(List<TranscriptSegment>)? onTranscript;
  final Function(String)? onError;

  /// Explicit model override. When null the model is read from
  /// [SettingsService] at connect time, so the constructor stays free of
  /// side effects and a settings change takes effect on the next connect.
  final String? _modelOverride;

  DeepgramService({
    required this.apiKey,
    this.language = 'en',
    this.encoding = 'opus',
    this.sampleRate = 16000,
    this.onTranscript,
    this.onError,
    String? model,
    DeepgramConnector connector = _openDeepgramSocket,
    ReconnectBackoff? backoff,
    // PCM16으로 약 4분, Opus로 약 17분.
    int maxBufferedBytes = 8 * 1024 * 1024,
  })  : _modelOverride = model,
        _connector = connector,
        _backoff = backoff ??
            ReconnectBackoff(
              initialDelay: const Duration(seconds: 1),
              maxDelay: const Duration(seconds: 30),
            ),
        _maxBufferedBytes = maxBufferedBytes;

  final DeepgramConnector _connector;

  /// Model this service will use on its next [connect].
  String get model => _modelOverride ?? SettingsService.deepgramModel;

  bool get isConnected => _isConnected;

  /// Builds the Deepgram `/v1/listen` WebSocket URI. Extracted as a pure,
  /// testable function so query-parameter changes get unit test coverage
  /// without opening a real socket.
  @visibleForTesting
  static Uri buildListenUri({
    required String model,
    required String language,
    required int sampleRate,
    required String encoding,
  }) {
    return Uri.parse(
      'wss://api.deepgram.com/v1/listen'
      '?model=$model'
      '&language=$language'
      '&punctuate=true'
      '&diarize=true'
      '&sample_rate=$sampleRate'
      '&encoding=$encoding'
      '&channels=1'
    );
  }

  /// 연결을 시작한다. 연결이 설 때까지 기다리지 않으며, 그동안의 오디오는 버퍼에 담긴다.
  Future<void> connect() async {
    if (_started) return;
    _started = true;
    _clock.start();
    _open();
  }

  void _open() {
    if (_stopped) return;
    final WebSocketChannel channel;
    try {
      channel = _connector(
        buildListenUri(
          model: model,
          language: language,
          sampleRate: sampleRate,
          encoding: encoding,
        ),
        apiKey,
      );
    } catch (e) {
      _handleDrop(null, e.toString());
      return;
    }
    _channel = channel;
    _subscription = channel.stream.listen(
      _handleMessage,
      onError: (Object error) => _handleDrop(channel, error.toString()),
      onDone: () => _handleDrop(
        channel,
        'Deepgram connection closed '
        '(${channel.closeCode} ${channel.closeReason ?? ''})',
      ),
    );
    channel.ready.then(
      (_) => _handleReady(channel),
      // 연결 실패는 위의 스트림 오류로도 오므로 거기서 처리한다.
      onError: (Object _) {},
    );
  }

  void _handleReady(WebSocketChannel channel) {
    if (_stopped || !identical(channel, _channel)) return;
    _isConnected = true;
    debugPrint('Connected to Deepgram (model: $model, encoding: $encoding, sampleRate: $sampleRate)');
    while (_buffer.isNotEmpty) {
      channel.sink.add(_buffer.removeFirst());
    }
    _bufferedBytes = 0;
    // 답변 중처럼 오디오를 보내지 않는 동안 서버가 10초 만에 닫지 않게 한다.
    _keepAliveTimer = Timer.periodic(
      const Duration(seconds: 5),
      (_) => channel.sink.add('{"type":"KeepAlive"}'),
    );
  }

  /// [channel]이 닫혔거나 열리지 못했다. 정지 중이 아니면 다시 연결한다.
  void _handleDrop(WebSocketChannel? channel, String reason) {
    if (channel != null && !identical(channel, _channel)) return;
    debugPrint('Deepgram WebSocket closed: $reason');
    if (_isConnected) {
      _segmentOffset = _clock.elapsedMilliseconds / 1000;
    }
    _isConnected = false;
    _keepAliveTimer?.cancel();
    _channel = null;
    _subscription?.cancel().ignore();
    _subscription = null;
    channel?.sink.close().ignore();

    if (_stopped) {
      if (!_closed.isCompleted) _closed.complete();
      return;
    }
    if (!_outageReported) {
      _outageReported = true;
      onError?.call(reason);
    }
    _retryTimer = Timer(_backoff.nextDelay(), _open);
  }

  void _handleMessage(dynamic message) {
    try {
      // Decode once, then dispatch on the message type.
      final json = decodeDeepgramMessage(message as String);
      if (json == null) return;

      switch (json['type']) {
        case 'Results':
          // 연결만 되고 바로 닫히는 서버에 빠르게 재시도하지 않도록, 결과를 받아야
          // 회복한 것으로 본다.
          _backoff.reset();
          _outageReported = false;
          final result = parseDeepgramResults(json);

          // Interim results repeat and extend the same audio window, so only
          // final results are billed. See DeepgramResult.billableMinutes.
          final minutes = result.billableMinutes;
          if (minutes > 0) {
            SettingsService.addDeepgramUsage(minutes);
          }

          if (result.segments.isNotEmpty) {
            onTranscript?.call([
              for (final s in result.segments)
                TranscriptSegment(
                  text: s.text,
                  speakerId: s.speakerId,
                  startTime: s.startTime + _segmentOffset,
                  endTime: s.endTime + _segmentOffset,
                ),
            ]);
          }
        case 'Metadata':
          // Closing message; usage is already accounted for from the final
          // results, so this is logged for diagnostics only.
          debugPrint(
              'Deepgram Metadata received (total duration: ${json['duration']})');
      }
    } catch (e) {
      debugPrint('Error parsing Deepgram message: $e');
    }
  }

  void sendAudio(Uint8List audioData) {
    if (!_started || _stopped) return;
    final channel = _channel;
    if (_isConnected && channel != null) {
      channel.sink.add(audioData);
      return;
    }
    _buffer.add(audioData);
    _bufferedBytes += audioData.length;
    while (_bufferedBytes > _maxBufferedBytes) {
      _bufferedBytes -= _buffer.removeFirst().length;
    }
  }

  /// 재시도를 멈추고 연결을 닫는다. 연결돼 있으면 서버가 남은 오디오의 최종 결과를 보내고
  /// 닫을 때까지 잠시 기다리며, 그 결과도 [onTranscript]로 전달한다.
  Future<void> disconnect() async {
    if (_stopped) return;
    _stopped = true;
    _retryTimer?.cancel();
    _keepAliveTimer?.cancel();

    final channel = _channel;
    if (channel != null && _isConnected) {
      channel.sink.add('{"type":"CloseStream"}');
      await _closed.future
          .timeout(const Duration(seconds: 5), onTimeout: () {});
    }
    _isConnected = false;
    _channel = null;
    _subscription?.cancel().ignore();
    _subscription = null;
    channel?.sink.close().ignore();
    if (_buffer.isNotEmpty) {
      debugPrint('Deepgram: $_bufferedBytes bytes of audio were never sent');
      _buffer.clear();
    }
    debugPrint('Disconnected from Deepgram');
  }
}
