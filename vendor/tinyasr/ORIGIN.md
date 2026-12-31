# vendor/tinyasr 출처

- 저장소: <https://github.com/dkaraush/tinyasr>
- 커밋: `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`
- 라이선스: `Apache-2.0` (`LICENSE` 원문 포함)
- 확인 날짜: 2026-12-31

## 벤더링 사유

- `crates.io`에 배포된 `tinyasr` `0.1.0`은 라이선스 전환 전 **GPL-3.0**이므로 사용하지 않는다.
- 원본 git 저장소에는 `models/` 바이너리가 포함돼 전체 clone이 약 1.3 GB에 달한다.
- 따라서 Apache-2.0으로 전환된 커밋 `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`에서 빌드와 라이선스 고지에 필요한 파일만 복사했다.

## 포함·제외

- 포함: `Cargo.toml`, `LICENSE`, `README.md`, `src/`
- 제외: `models/`, `web/`, `include/`, `.git/`, `benchmark.html`, `benchmark.svg`, `.gitignore`

## 수정 사항

- `Cargo.toml`: `[profile.release]`(비루트 패키지 경고)를 제거하고 `[lints.rust]`(`unsafe_code = "deny"`, `dead_code = "allow"`) 및 `[lints.clippy]`(`all = "allow"`)를 추가해 업스트림 코드 수정 없이 워크스페이스 `clippy -- -D warnings`와 공존하게 했다. (업스트림 `src/kernels.rs`·`src/par.rs`가 ARM NEON·스레드풀에서 제한적 `#[allow(unsafe_code)]`를 쓰므로 `forbid` 대신 `deny`로 맞추고, `crates/core`·`crates/ffi`·`crates/server`의 루트 `unsafe_code = "forbid"`는 그대로 유지한다.)
- `src/` 이하 코드는 원본 그대로 유지하되, `src/kernels.rs`의 `Path::Mmla`(`aarch64` `i8mm`) 블록 오프셋 계산(`(2 * p0 - r0) * stride - c0` → `row_off + (j0 - c0)`) 1곳을 수정했다. 멀티스레드 열 분할(`c0 > 0`) 시 디버그 빌드에서 정수 언더플로 패닉이 나던 업스트림 버그다.
- `crates/core`에서는 기본 feature(`std`)만 켜고 `c-api`는 사용하지 않는다.

## 갱신 절차

1. Apache-2.0 라이선스와 `#![deny(unsafe_code)]` 유지를 확인한다.
2. 대상 커밋(또는 이후 Apache-2.0 `crates.io` 정식 릴리스)의 `Cargo.toml`, `LICENSE`, `README.md`, `src/`로 교체한다.
3. 이 파일의 커밋 해시와 확인 날짜를 고치고 `./build.sh test --target core`, `./build.sh build --platform ios`로 검증한다.
