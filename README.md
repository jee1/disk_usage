# disk_usage

Baobab(GNOME 디스크 사용량 분석기)를 Rust로 재구현한 CLI 도구입니다.

## 특징

- **빠른 스캔**: rayon 5개 스레드로 디렉터리 단위 병렬 순회
- **낮은 메모리 사용**: `--max-depth` 아래는 노드를 만들지 않고 크기만 합산
- **하드링크 감지**: `nlink > 1` 인 파일만 `(dev, inode)` 로 중복 제거
- **다양한 출력 형식**: 텍스트, 트리 구조, JSON
- **GUI**: treemap / rings 차트를 네이티브 창(egui/eframe)에서 (Baobab 스타일)
- **Ctrl-C 안전**: SIGINT/SIGTERM 신호 처리 및 우아한 종료

## 빌드

```bash
cargo build --release
```

## 사용법

```bash
./target/release/disk_usage <경로> [옵션]
```

### 옵션

| 옵션 | 설명 |
|------|------|
| `--json` | JSON 출력 형식 |
| `-t, --tree` | 트리 구조 출력 |
| `--max-depth <n>` | 최대 깊이 제한 (0=무제한). 기본 출력은 1, `--tree`/`--json` 은 무제한 |
| `-n, --top <n>` | 각 디렉터리에서 큰 자식 n개만 표시 (0=전부) |
| `--apparent` | apparent(보이는) 크기 사용 |
| `-x, --one-filesystem` | 같은 파일시스템만 스캔 |
| `-h, --help` | 도우미 표시 |

### 예제

```bash
# 기본 스캔
./target/release/disk_usage /usr

# 상위 10개만 표시
./target/release/disk_usage /usr --top 10

# 트리 구조로 출력 (깊이 2까지)
./target/release/disk_usage /usr -t --max-depth 2

# JSON 출력
./target/release/disk_usage /usr --json

# aparent 크기 사용
./target/release/disk_usage /usr --apparent

# 같은 파일시스템만 스캔
./target/release/disk_usage /usr -x
```

## GUI

같은 바이너리의 `gui` 서브커맨드가 treemap / rings 차트를 네이티브 창으로 연다.
웹 서버나 브라우저는 쓰지 않는다. 창은 바로 뜨고 스캔은 백그라운드 스레드에서 돈다.

```bash
./target/release/disk_usage gui <경로> [옵션]
```

옵션은 CLI 와 같다(`--max-depth`, `-n/--top`, `--apparent`, `-x`). 이전 웹 방식의
`--port`, `--no-open` 은 없어졌다.

| 조작 | 동작 |
|------|------|
| treemap / rings 버튼 | 차트 종류 전환 |
| 블록 위로 마우스 | 경로, 크기, 파일 수, 하위 디렉터리 수 툴팁 |
| 클릭 | 그 디렉터리로 들어감 |
| 우클릭, ↑ 버튼 | 한 단계 위로 |
| 검색창 | 현재 디렉터리 아래에서 이름이 일치하는 가장 큰 항목으로 이동. 비우면 루트로 복귀 |

상단에 경로(breadcrumb)와 현재 디렉터리의 크기, 파일 수, 하위 디렉터리 수가 표시된다.
한글 이름은 fontconfig(`fc-match :lang=ko`)가 고른 글꼴로 그린다.

빌드에는 X11 개발 환경(libxkbcommon, libGL 또는 EGL)이 필요하다. Wayland 세션에서는 XWayland 로 뜬다. Wayland 직결은
빌드 옵션에서 뺐다(`Cargo.toml` 의 eframe features).

```bash
./target/release/disk_usage gui /usr
```

## 성능

20MB 이하 목표는 CLI 스캔에만 해당한다. GUI 는 목표 밖이다(주인 결정 대기).

22코어 시스템, 파일 캐시가 데워진 상태의 최대 RSS:

| 모드 | 대상 | 최대 RSS | 시간 |
|------|------|----------|------|
| CLI 기본 출력 | `/usr` (약 50만 파일) | 약 4.1MB | 약 0.15초 |
| CLI `--json` (전체 트리) | `/usr` | 약 12.6MB | 약 0.18초 |
| CLI 기본 출력 | `/home` (읽지 못한 항목 32개) | 약 19.9MB | 약 12초 |
| `gui` (스캔 끝난 뒤) | `/usr` | 약 110MB, 조작 중 약 113MB | |
| 빈 egui 창 (참고) | 없음 | 약 87MB | |

GUI 가 늘리는 양의 대부분은 egui 의 OpenGL 렌더링 경로(드라이버와 창 시스템)가 들여오는
고정 비용이다. 빈 창만으로 87MB 다. 스캔 트리가 더하는 양은 약 23MB 다.
이전 웹 방식의 서버 프로세스는 약 24MB 였지만 브라우저 메모리는 따로 들었다.
스캔 스레드는 rayon 5개로 고정한다. 바이너리는 약 0.86MB 에서 약 10.5MB 로 커졌다(egui 포함).

## 설계

DESIGN.md를 참고하세요. 주요 설계 결정사항:

- 디렉터리 하나당 재귀 한 번, 하위 디렉터리는 rayon `par_iter` 로 병렬 처리
- 하드링크는 `nlink > 1` 인 파일만 `(dev, ino)` 튜플 집합으로 dedup
- SIGINT/SIGTERM 신호 처리로 우아한 종료 (GUI 는 창을 닫는다)
- rayon 스레드 풀 5개로 제한

## 시험

```bash
cargo test
cargo clippy --all-targets
```

## 라이선스

MIT
