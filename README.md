# disk_usage

Baobab(GNOME 디스크 사용량 분석기)를 Rust로 재구현한 CLI 도구입니다.

## 특징

- **빠른 스캔**: rayon 5개 스레드로 디렉터리 단위 병렬 순회
- **낮은 메모리 사용**: `--max-depth` 아래는 노드를 만들지 않고 크기만 합산
- **하드링크 감지**: `nlink > 1` 인 파일만 `(dev, inode)` 로 중복 제거
- **다양한 출력 형식**: 텍스트, 트리 구조, JSON
- **GUI**: treemap / rings 차트를 네이티브 창(CPU 렌더링)에서 (Baobab 스타일)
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
복사와 붙여넣기는 창 안에서만 되고 다른 프로그램과는 주고받지 않는다.

OpenGL 이나 GPU 를 쓰지 않고 CPU 에서 직접 그린다(창은 winit, 화면 버퍼는 softbuffer,
글꼴 읽기는 skrifa). 빌드에 시스템 개발 패키지가 필요 없고, 실행 파일은 libc 만 링크한다.
X11 과 Wayland 모두 winit 이 다룬다(X11 과 muffin 의 Wayland 에서 확인했다).

```bash
./target/release/disk_usage gui /usr
```

## 성능

메모리 목표는 CLI 20MB 이하, GUI 는 목표 밖이지만 실측으로 적는다.

22코어 시스템, 파일 캐시가 데워진 상태의 최대 RSS:

| 모드 | 대상 | 최대 RSS | 시간 |
|------|------|----------|------|
| CLI 기본 출력 | `/usr` (약 50만 파일) | 약 5.6MB | 약 0.2~0.3초 |
| CLI 기본 출력 | `/home` (약 490GiB, 하드링크 59만 개, 읽지 못한 항목 32개) | 약 16.3MB | 약 3~15초 (캐시와 시스템 부하에 따라) |
| `gui` | `/usr`, treemap 과 rings 조작 뒤 | 약 27MB | |
| `gui` | 작은 디렉터리(차트 거의 없음) | 약 15MB | |

GUI 메모리는 렌더링 방식이 좌우했다. OpenGL 경로(eframe + glow)는 Mesa 가 libLLVM 을
끌어와 빈 창이 87MB, `/usr` 조작 뒤 113MB 였다. wgpu 는 빈 창이 112MB 라 더 나빴다.
CPU 렌더링으로 바꾸고 한글 글꼴을 mmap 으로 읽어(약 27MB 절감) 20MB 대가 됐다. 스캔 트리 자체는 이 구간에서 1MB 미만만 차지한다
(1/10000 미만 노드를 버려 시험했을 때 0.4MB 차이). 스캔 스레드는 rayon 5개로 고정한다. 하드링크 집합은 마지막 링크를 만나면 항목을 지워
`/home` 의 최대 RSS 를 약 20.2MB 에서 약 16.3MB 로 낮췄다.
실행 파일은 약 3.9MB 다(egui 를 쓰던 판은 6.8MB). 줄인 방법은 DESIGN.md 에 있다.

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

MIT. 실행 파일에 넣는 글꼴은 각자의 라이선스를 따른다: Ubuntu Light(Ubuntu Font Licence 1.0),
Hack(MIT, Bitstream Vera), Noto Emoji(SIL OFL 1.1), emoji-icon-font(MIT).
