# disk_usage

Baobab(GNOME 디스크 사용량 분석기)를 Rust로 재구현한 CLI 도구입니다.

## 특징

- **빠른 스캔**: rayon 기반 병렬 파일 시스템 순회
- **낮은 메모리 사용**: 평면 스캔 방식으로 트리 구조 메모리 overhead 최소화
- **하드링크 감지**: `(dev, inode)` 기반 중복 제거
- **다양한 출력 형식**: 텍스트, 트리 구조, JSON
- **GUI**: treemap / rings 차트를 브라우저에서 (Baobab 스타일)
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
| `--max-depth <n>` | 최대 깊이 제한 (0=무제한) |
| `-n, --top <n>` | 상위 n개만 표시 |
| `--apparent` | aparent(보이는) 크기 사용 |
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

CLI와 같은 바이너리의 `gui` 서브커맨드로 treemap / rings 차트를 브라우저에 띄운다.
별도 설치물 없이 `127.0.0.1` 로컬 웹 서버를 열고 기본 브라우저로 페이지를 연다.

```bash
./target/release/disk_usage gui <경로> [옵션]
```

| 옵션 | 설명 |
|------|------|
| `--port <n>` | 대기 포트 (기본 8765) |
| `--no-open` | 브라우저 자동 실행 생략 |
| `--max-depth <n>` | 최대 깊이 제한 (0=무제한) |
| `-n, --top <n>` | 자식 중 상위 n개만 표시 |
| `--apparent` | aparent(보이는) 크기 사용 |
| `-x, --one-filesystem` | 같은 파일시스템만 스캔 |

페이지에서 블록에 마우스를 올리면 크기와 파일 수가 표시되고, 클릭하면 그 디렉터리로
들어간다. 우클릭이나 ↑ 버튼으로 위로 돌아간다. 이름 검색창은 가장 큰 일치 항목으로
이동한다.

```bash
# 예: /usr 스캔 GUI (자동으로 브라우저가 열린다)
./target/release/disk_usage gui /usr

# 예: 다른 포트, 브라우저 수동 실행
./target/release/disk_usage gui /usr --port 9000 --no-open
```

## 성능

- **메모리 사용량**: `/usr` 스캔 시 약 9MB 피크 RSS
- **속도**: `/usr` 스캔 약 0.9초 (22 코어 시스템 기준)
- **스레드 수**: rayon 5개 스레드 고정 (디스크 I/O 병목 고려)

## 설계

DESIGN.md를 참고하세요. 주요 설계 결정사항:

- 평면 스캔 후 트리 재구성으로 메모리 사용량 최소화
- 하드링크는 FNV-1a 64-bit 해시로 dedup
- SIGINT/SIGTERM 신호 처리로 우아한 종료
- rayon 스레드 풀 5개로 제한 (과도한 메모리 사용 방지)

## 라이선스

MIT