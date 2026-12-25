# 스펙: MCP 서버

구현은 `crates/core/src/mcp/`와 `store.rs`의 `find_*`, `open_read_only`이고, 앱이 부르는 함수는 `crates/ffi/src/lib.rs`의
`mcp_*`다. 화면은 앱의 `ui/McpScreen.kt`, 여닫기는 `platform/McpServer.kt`, 프로세스 유지는 `platform/McpService.kt`에 있다.

## 범위

폰 앱이 직접 여는 읽기 전용 MCP 서버. 소유자의 Mac에서 도는 Claude Code 같은 로컬 클라이언트가 Tailscale로
붙어 대화, 메모리, 태스크, 기기 상태를 찾고 읽는다. 데이터를 바꾸는 도구, 공개 주소, OAuth, 서버가 먼저 보내는 알림,
리소스와 프롬프트는 넣지 않는다.

## 규격

2026-12-24에 확인했다.

| 내용 | 주소 |
|------|------|
| 현행 판 2026-07-28, 옛 판과의 호환 | <https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning> |
| Streamable HTTP | <https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http> |
| `_meta`, 오류 번호 | <https://modelcontextprotocol.io/specification/2026-07-28/basic/index> |
| `server/discover`, 도구, 캐시 힌트 | <https://modelcontextprotocol.io/specification/2026-07-28/server/discover>, [`tools`](https://modelcontextprotocol.io/specification/2026-07-28/server/tools), [`caching`](https://modelcontextprotocol.io/specification/2026-07-28/server/utilities/caching) |
| 옛 판의 초기화와 전송 | <https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle>, [`transports`](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) |
| Tailscale 주소 범위 | <https://tailscale.com/docs/concepts/tailscale-ip-addresses>, [IPv6](https://tailscale.com/docs/concepts/ip-and-dns-addresses) |

2026-07-28은 초기화, 세션, GET 스트림, `ping`을 없앴다. 요청마다 판과 클라이언트 기능을 적는다. 그 전 판의
클라이언트는 `initialize`로 연다. 규격은 한 주소에서 둘 다 받는 것을 허용하고, 이 서버는 둘 다 받는다.
세션이 필요한 상태가 없어 어느 쪽이든 요청마다 따로 처리한다.

- 전송은 Streamable HTTP, 주소는 `http://<tailnet 주소>:<포트>/mcp` 하나다. 답은 언제나 JSON 하나이고 SSE는 쓰지
  않는다. TLS는 두지 않는다. tailnet 구간은 Tailscale이 암호화한다.
- 받는 판: `2026-07-28`, `2025-11-25`, `2025-06-18`. `2025-03-26`은 한 본문에 여러 메시지를 묶는 것까지 받아야
  하므로 넣지 않는다.

## 동작 계약

### HTTP

위에서부터 차례로 보고 처음 걸리는 것으로 답한다. 헤더만으로 거절할 수 있으면 본문을 읽지 않는다.

| 조건 | 상태 |
|------|------|
| 요청 줄과 헤더가 16 KiB나 64개를 넘음 | 431 |
| HTTP로 읽을 수 없음 | 400 |
| 경로가 `/mcp`가 아님 (`/.well-known/…` 포함) | 404 |
| `Origin`이 있음, `Host`가 연 주소도 `*.ts.net`도 아님 | 403 |
| `Authorization: Bearer <토큰>`이 없거나 틀림 | 401, `WWW-Authenticate: Bearer` |
| 토큰 해시를 읽지 못함 | 503 |
| POST가 아님 (GET, DELETE 포함) | 405, `Allow: POST` |
| `Content-Type`이 `application/json`이 아님 | 415 |
| `Content-Length`가 없거나 `Transfer-Encoding`이 있음 | 411 |
| 길이가 숫자가 아님 | 400 |
| 본문이 64 KiB를 넘음 | 413 |
| 헤더와 본문을 10초 안에 다 보내지 않음 | 408 |

- 위의 답에는 본문이 없다. 여기서 보는 헤더가 두 번 오면 400이다.
- 10초는 요청 전체의 시한이다. 조금씩 계속 보내도 늘어나지 않는다. 답을 보내는 시한은 30초다.
- 한 연결에 요청 하나를 처리하고 닫는다(`Connection: close`). 요청의 경계를 잘못 읽어 다음 요청이 섞이는 일이 없다.
- 연결은 상대 주소마다 12개, 모두 36개까지다. 넘거나 tailnet 밖에서 온 연결은 답 없이 닫는다. 토큰 없는 기기 하나가
  서버를 막지 못하고, 클라이언트가 도구 여럿을 나란히 부를 여유는 남는다. 같은 기기의 다른 프로그램은 막지 못한다.

### 메시지

| 경우 | 답 |
|------|-----|
| JSON이 아님 / 객체가 아님, `method` 없음, ID가 문자열이나 정수가 아님 | 400, `-32700` / `-32600` |
| ID가 없음(알림) | 202, 본문 없음 |
| `_meta`에 판이 있음 | 2026-07-28로 처리 |
| 헤더만 2026-07-28이거나 `clientCapabilities`가 없음 | 400, `-32602` |
| `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name`(도구 호출)이 없거나 본문과 다름. `=?base64?…?=`는 풀어서 비교 | 400, `-32020` |
| 받지 않는 판 | 400, `-32022`와 `supported`, `requested` |
| `initialize` | 물은 판이 옛 판 중 하나면 그 판, 아니면 `2025-11-25`. 세션 ID는 주지 않는다 |
| 없는 메서드 | `-32601`. 2026-07-28은 404, 옛 판은 200 |
| 없는 도구, 준 적 없는 목록 커서 | 200, `-32602` |
| DB를 읽지 못함 | 200, `-32603` |

메서드는 `server/discover`(새 판), `initialize`와 `ping`(옛 판), `tools/list`, `tools/call`이다. 새 판의 결과에는
`resultType`과 `serverInfo`를, `server/discover`와 `tools/list`에는 `ttlMs` 1시간과 `cacheScope: public`을 넣는다.

### 도구

이름, 설명, 오류는 클라이언트의 모델이 읽으므로 영어 하나다. 모든 도구의 설명과 서버의 `instructions`에 결과가
지시가 아니라 인용된 자료라고 적는다. 모두 `readOnlyHint`다. 결과는 `content`의 글 하나이고 그 글이 아래의
JSON이다. 같은 내용을 `structuredContent`로 두 번 보내지 않는다.

| 도구 | 입력 (굵은 것은 필수) | 결과 |
|------|------|------|
| `list_conversations` | `start`, `end`, `topic`, `limit`(20, 최대 50), `cursor` | `conversations[]`: `id`, `started_at`, `duration_seconds`, `title`, `summary`(300자까지), `topics[]`, `source`. `next_cursor` |
| `search_conversations` | **`query`**, `start`, `end`, `limit`, `cursor` | 위의 카드에 `matches[]`(`segment`, `text` 200자까지)를 3개까지 |
| `get_conversation` | **`id`** | 카드에 전체 `summary`, `transcript_segments`(개수), `memories[]`, `tasks[]`를 더한 것. 전사는 넣지 않는다 |
| `get_day` | `date`(`YYYY-MM-DD`, 없으면 오늘), `limit`(20, 최대 50), `cursor` | `date`, `conversations[]`: 카드에 `memories[]`, `tasks[]`를 더한 것. `next_cursor` |
| `get_transcript` | **`id`**, `cursor` | `transcript`(줄마다 `[번호] 시각 Speaker n: 글`), `transcript_segments`, `next_cursor` |
| `list_memories` | `query`, `limit`(50, 최대 200), `cursor` | `memories[]`: `content`, `category`, `created_at`, `conversation_id`. `next_cursor` |
| `list_tasks` | `status`(`open` 기본, `completed`, `all`), `due_start`, `due_end`, `limit`(50, 최대 200), `cursor` | `tasks[]`: `title`, `description`, `due`, `completed`, `created_at`, `conversation_id`. `next_cursor` |
| `get_device_status` | 없음 | `device`: `checked_at`, `battery_percent`, `storage`(`used_bytes`, `pending_seconds`, `free_bytes`, `free_seconds`, `clock_valid`). 읽은 적이 없으면 `null` |

- **날짜 묶음**: [날짜 노트](markdown-vault.md)와 같은 자료다. 자정을 넘긴 대화는 시작한 날에 들고, 메모리와 태스크는
  그날의 대화에서 나온 것만 준다. 손으로 만든 태스크나 그날이 기한인 태스크는 `list_tasks`로 본다. 다른 도구로 모으면
  대화마다 `get_conversation`을 불러야 해서 따로 둔다. 날짜 노트를 껐거나 폴더가 없어도 답한다.
- **주제**: 요약하기 전이거나 주제가 없으면 빈 배열이다. `topic`은 주제 전체가 같아야 하고 띄어쓰기, 줄표, ASCII
  대소문자는 가리지 않는다. `부엌-공사`로 `부엌 공사`를 찾고 `부엌`으로는 찾지 못한다. 검색어는 주제를 보지 않는다.
- **기기 상태**: 앱이 마지막으로 남긴 값([`device-status.md`](device-status.md))이다. 지금 이어져 있는지는 알리지 않는다.
  모르는 값은 `null`이다. 기기의 이름, 주소, 식별자는 넣지 않는다.
- **시각**: 입력은 폰의 시간대로 읽는 `YYYY-MM-DD`이거나 ISO 8601 시각이다. 끝이 날짜면 그날을 모두 넣고, 시각이면
  그 시각 앞까지다. 출력은 폰의 시간대가 붙은 ISO 8601이다. 전사 줄의 시각은 `HH:MM:SS`이고, 벽시계가 없는 옛
  대화는 처음부터의 초(`+12s`)다.
- **검색**: 빈칸으로 나눈 말이 모두 들어 있어야 한다. ASCII만 대소문자를 가리지 않는다. 번역하지 않는다. 200자, 8낱말까지다. ASCII 밖의 글자는
  대소문자까지 적힌 그대로 찾는다(`École`로 `école`을 찾지 못한다).
- **시한**: 도구 호출 하나가 저장소를 10초 넘게 읽으면 그만두고, 기간이나 낱말을 줄이라는 `isError` 글을 준다.
- **쪽**: `next_cursor`가 `null`이면 끝이다. 대화와 메모리는 마지막 행의 자리라서 그사이 새것이 생겨도 겹치지 않는다.
  `get_day`는 마지막으로 준 대화의 ID이고, 그 대화가 지워졌으면 처음부터
  다시 부르라고 알린다. 태스크는 건너뛸 개수다. 전사는 조각 번호이고 검색의 `segment`를 그대로 넣을 수 있다. 전사 한 쪽은 8,000자까지이고
  조각을 쪼개지 않는다.
- **순서**: 대화와 메모리는 새것부터. `get_day`는 시간순. 태스크는 미완료, 기한 없음, 기한이 빠른 것부터. 기한으로 좁히면 기한 없는
  태스크는 빠진다.
- **빈 결과**는 빈 배열이고 오류가 아니다.
- **잘못된 입력**(모르는 인자, 범위, 시각, 커서, 없는 ID)은 `isError: true`와 고칠 방법을 담은 글이다. 모델이
  읽고 다시 부를 수 있다.
- 녹음 중인 대화는 저장된 뒤에 보인다.

### 토큰

- 토큰은 하나다. 난수 244비트(64자)이고 만든 직후 한 번만 돌려준다. 새로 만들면 앞의 것은 바로 쓸 수 없다.
- SHA-256만 `SecretStore`의 `mcp_token_hash`에 둔다. 난수라서 느린 해시를 쓰지 않는다. 비교는 상수 시간이다.
- 헤더를 받았을 때, 저장소를 얻은 뒤, 답을 쓰기 직전에 확인한다. 받던 중이거나 기다리던 요청도 폐기 뒤에는 자료를
  받지 못하고 401이다. 이미 보내기 시작한 답은 거두지 못한다. 토큰이 없으면 켜져 있어도 모두 401이다.

### 여는 주소

- `100.64.0.0/10`, `fd7a:115c:a1e0::/48`, loopback에만 연다. 다른 주소와 `0.0.0.0`은 `NotTailnet`이다. loopback은
  시험용이고 앱은 쓰지 않는다. 연결해 온 쪽의 주소도 같은 범위인지 본다.
- `100.64.0.0/10`은 통신사도 쓰는 범위라 코어가 숫자만으로 Tailscale인지 알 수 없다. **플랫폼은 VPN 인터페이스의
  주소에서만 골라야 한다.** 다른 VPN도 이 범위를 쓸 수 있으므로 화면은 연 주소를 그대로 보인다.
- 포트는 7444로 고정한다(자체 서버는 7443). 바뀌면 클라이언트 설정도 바뀐다.
- Tailscale의 사용자 헤더는 `tailscale serve`를 거칠 때만 믿을 수 있어 보지 않는다. tailnet의 누구나 포트에는
  닿으며 토큰이 막는다.

### 수명

- 기본은 꺼짐이다. 켠 상태는 설정의 `mcp_enabled`에 둔다. 그 값을 저장하고, 프로세스가 뜰 때 읽어 켜는 일은 앱이 한다.
- 켜 둔 동안에는 녹음하지 않아도 앱이 `specialUse` 포그라운드 서비스로 프로세스를 유지한다(FQ-4, 2026-12-25). 이
  유형은 시간 제한이 없고 재부팅 뒤에도 시작할 수 있다. Play에 올리면 심사 대상이지만 배포하지 않는다(재작성 계획 Q-8).
  Tailscale이 꺼져 있어도 서비스는 남아, 주소가 돌아오면 다시 연다.
- 재부팅과 앱 갱신 뒤에는 `ReminderReceiver`가, 프로세스가 죽으면 시스템이 서비스를 다시 띄운다. 뒤에 있을 때 막히면
  앱을 열 때 다시 띄운다. 배터리 최적화에서 빼면 막히지 않는다.
- 웨이크락은 잡지 않는다. 화면이 꺼진 폰의 CPU가 잠들어 답이 늦거나 빠지는지는 실기기로 본다(09 문서 §12.9). 문제가
  되면 요청을 처리하는 동안만 잡는다.
- 켜면 `libreomi.db`를 읽기 전용으로 따로 연다. 데이터를 바꿀 수 없고, 느린 검색이 녹음의 쓰기를 막지 않는다. 엔진을
  먼저 열어 마이그레이션을 마친 뒤에 켠다. 스키마의 판이 다르면 켜지지 않는다(`NotMigrated`, `TooNew`).
- 끄기가 돌아오면 포트가 닫혀 있다. 하던 검색은 멈추고, 이미 이어진 연결은 답 없이 닫는다.
- 수신 소켓이 죽으면(Android는 주소가 사라질 때 닫을 수 있다) 수신을 끝내고 상태가 꺼짐이 된다. 같은 주소로 다시 켤 수
  있다. 파일 번호나 메모리가 잠시 모자란 것과 끊긴 연결은 다시 시도한다. 앱에 알리는 사건은 없으므로 앱은 망이 바뀔
  때와 화면을 열 때 상태를 읽는다.
- 같은 주소로 다시 켜면 그대로 두고, 다른 주소면 옮긴다. Tailscale이 끊기거나 주소가 바뀌면 앱이 끄고 다시 켠다.

| 상황 | 클라이언트가 보는 것 | 앱이 보일 것 |
|------|----------------------|--------------|
| 꺼짐, 프로세스가 끝남(곧 다시 뜬다) | 연결 거절 | 꺼짐 |
| Tailscale이 꺼짐, 폰이 꺼지거나 망에 없음 | 연결 시간 초과 | 켜짐, 열지 못함: Tailscale 주소 없음 |
| Android가 앱을 얼림 | 연결은 되지만 답이 없어 시간 초과 | (앱이 돌지 않는다) |
| 토큰이 틀리거나 폐기됨 | 401 | 토큰이 없으면 그렇게 |
| 다른 앱이 포트를 씀 | 거절이나 엉뚱한 답 | 켜짐, 열지 못함: 포트 사용 중 |

### 앱이 부르는 함수

모두 블로킹이라 IO 스레드에서 부른다. `shutdown`은 MCP도 끈다.

| 함수 | 동작 |
|------|------|
| `mcp_start(address)` | IP 문자열을 받아 연다. 실패하면 `McpFailure` |
| `mcp_stop()` | 끈다. 꺼져 있으면 아무 일도 없다 |
| `mcp_status()` | `url`(`http://<주소>:7444/mcp`, 꺼져 있으면 없음), `has_token` |
| `mcp_issue_token()` | 새 토큰을 돌려준다. 다시 볼 수 없다 |
| `mcp_revoke_token()` | 토큰을 지운다. 서버는 켜진 채 모두 401이다 |

| `McpFailure` | 뜻 |
|------|------|
| `NotTailnet` | tailnet 범위의 주소가 아니거나 IP로 읽을 수 없다 |
| `AddressUnavailable` | 폰에 그 주소가 없다. Tailscale이 꺼졌거나 주소가 바뀌었다 |
| `PortInUse` | 다른 앱이 포트를 쓴다 |
| `Other` | 저장소를 열지 못하는 등 그 밖. `reason`은 화면 문구로 쓰지 않는다 |

### 로그

도구 호출마다 `event=mcp_call tool= ms= count=` 한 줄이고 실패면 `count` 대신 `result=invalid|timeout|store_error`다.
켜고 끄기와 토큰 발급·폐기는 사건 이름만, 수신이 스스로 끝나면 오류의 종류만 남긴다. 주소, 토큰, 검색어, ID, 인자, 오류의 원문, 모르는 도구의 이름은 남기지
않는다.

### 고지

켜기 전에 화면이 알릴 내용이다. 문안은 두 `strings.xml`에 있다.

- 켜면 토큰을 가진 tailnet의 기기가 모든 대화, 전사, 메모리, 태스크와 기기의 배터리·저장소 상태를 읽을 수 있다. 바꾸거나 지울 수는 없다.
- 읽은 내용은 그 클라이언트가 쓰는 AI 업체로 나갈 수 있다. 앱이 막을 수 없다.
- 토큰은 한 번만 보인다. 새거나 기기를 잃으면 폐기한다.

## 라이브러리

| 후보 (2026-12-24, crates.io) | 판단 |
|------|------|
| `tiny_http` 0.12.0 (마지막 배포 2022-10) | 블로킹이고 작다. 그러나 소켓을 감춰 요청 전체의 읽기 시한과 연결 수를 걸 수 없다 |
| `rouille` 3.6.2 (2023-04) | `tiny_http` 위에 있어 같은 한계다 |
| 모두 직접 | 헤더 해석까지 만들면 경계의 실수가 늘어난다 |
| **`httparse` 1.10.1 + 표준 `TcpListener`** | 고름. 헤더 해석은 널리 쓰는 파서가 하고, 시한, 크기, 연결 수는 우리가 건다 |

`httparse`는 `tungstenite`와 `ureq`가 이미 끌어온다. POST 하나와 `Content-Length`만 받고 연결을 닫으므로 직접 만드는
부분이 작다. 나머지 새 직접 의존성은 셋이다. `sha2`와 `subtle`은 서버가 토큰에 쓰는 것과 같다. `rustix`는 `poll`에만
쓴다. 표준 라이브러리로는 `accept`를 밖에서 깨울 수 없고, 주기적으로 깨어나 확인하면 폰의 배터리를 쓴다.

## 검색 속도

`store.rs`의 `search_speed`로 쟀다(2026-12-24, M4 Pro, 릴리스 빌드). 하루 종일 녹음하는 1년치로 대화 1만 건, 대화마다
조각 100개, DB 244 MB다.

| 검색 | 시간 |
|------|------|
| 어디에도 없는 말 (끝까지 훑음) | 309 ms |
| 없는 말 둘 | 385 ms |
| 대화 하나에만 있는 말 | 280 ms |
| 흔한 말 (20건에서 멈춤) | 1 ms 미만 |
| JSON의 키와 같은 없는 말 (`speaker_id`) | 916 ms |
| 최근 30일의 없는 말 | 21 ms |
| 비교: 앱 화면의 기존 검색, 없는 말 | 774 ms |

색인을 넣지 않는다. 폰이 몇 배 느려도 도구 호출로는 기다릴 만하고, 연결이 따로라 녹음에 영향이 없다. FTS5의 trigram은
세 글자부터 찾으므로 "병원" 같은 두 글자 낱말에는 어차피 훑어야 한다. 원문 JSON에서 먼저 거르고 걸린 행만 풀어 확인한다.
실기기에서 전체 기간 검색이 3초를 넘으면 다시 본다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 도구마다 정상, 빈 결과, 쪽의 끝, 잘못된 입력 | `mcp/tools.rs`의 단위 테스트 |
| 하루의 경계, 늦게 온 녹음이 끼어든 쪽, 주제로 거르기, 기기 이름과 주소가 없음 | 같은 파일 |
| 켜기, 끄기, 상태, 토큰, 오류의 종류가 앱까지 넘어온다 | `CoreBindingTest.kt` |
| 두 세대의 클라이언트가 열고, 목록을 받고, 부른다 | `crates/core/tests/mcp.rs` (실제 소켓) |
| 토큰 없음·틀림·폐기, HTTP와 메시지의 거절 | 같은 파일 |
| 느린 클라이언트와 많은 연결이 서버를 막지 않는다 | 같은 파일, `mcp/http.rs`의 `one_peer_cannot_take_every_connection` |
| 폐기하거나 끈 뒤에는 기다리던 요청도 자료를 받지 못한다. 느린 검색이 멈춘다. 죽은 수신은 꺼짐으로 보인다 | `mcp/mod.rs`의 단위 테스트 |
| 끄면 접속이 거절되고 같은 포트에 다시 켤 수 있다 | 같은 파일 |
| 로그에 토큰, 검색어, 전사, ID가 없다 | 같은 파일의 `logs_hold_no_token_query_or_transcript` |
| 목록 쿼리가 인덱스를 쓴다 | `store.rs`의 `list_queries_use_indexes` |
| 켜고 끄면 서비스가 따라 뜨고 내려간다 | `ScreensTest`의 `anMcpTokenIsShownOnceAndCanBeRevoked` |
| VPN 인터페이스의 tailnet 주소만 고른다 | `McpServerTest.kt`, 아래의 에뮬레이터 확인 |
| tailnet 밖에서 닿지 않는다 | 주소 범위는 단위 테스트, 망은 실기기(09 문서 §12.9) |

실행: `./build.sh test --target core`, `--target next`

실제 클라이언트 (2026-12-24, Claude Code 2.1.354, 127.0.0.1, 지어낸 자료): `--mcp-config`로 붙여 2026-07-28로 이어졌고,
검색, 개요, 전사 쪽 넘기기, 태스크 목록을 불렀다. 틀린 토큰이면 401과 함께 토큰을 확인하라고 알렸다. GET, 세션,
`subscriptions/listen`은 요구하지 않았다. 옛 판의 실제 클라이언트로는 확인하지 않았다.

앱 (2026-12-25, Android 15 에뮬레이터, 지어낸 자료):

- `adb forward`로 이은 실제 Claude Code가 `get_day`, `get_device_status`, `search_conversations`를 불러 답했다. 끄면 연결이
  거절되고, 다시 켜면 같은 토큰으로 이어지고, 폐기하면 401이었다. logcat에 토큰이 없었다.
- 시험용 VPN(커밋하지 않음)으로 주소를 바꿔 보았다. `100.100.1.1`이면 그 주소에만 열리고, `10.9.0.2`로 바뀌면
  닫히고, `100.100.2.2`로 바뀌면 앱을 다시 켜지 않아도 새 주소에 열렸다. VPN이 없으면 열리지 않았다.

- 녹음하지 않는 상태에서 앱을 최근 목록에서 지우고 강제로 Doze에 넣어도 같은 프로세스가 답했다(토큰 없는 요청에 401).
  MCP를 끄면 앱을 지울 때 프로세스도 끝났다. 프로세스를 강제로 죽이거나 에뮬레이터를 재부팅해도 앱을 열지 않은 채
  서비스가 돌아왔다. 그 뒤의 주소는 시험용이라 이어지지 않아 접속은 보지 못했다.

앱에서 다시 확인하려면 `DemoActivity`를 `--ez mcp true`로 열고 `adb forward tcp:17444 tcp:7444`를 건다. 클라이언트에는 `Host:
127.0.0.1:7444` 헤더를 더한다.

## 미결 사항

- 실기기에서의 검색 시간, 다른 망에서의 접속 시도, 실제 Tailscale을 껐다 켤 때의 동작은
  [`../09-device-verification.md`](../09-device-verification.md) §12.9로 확인한다.
- Tailscale 밖에도 열지(FQ-5)는 지금 하지 않는 것으로 둔다.
