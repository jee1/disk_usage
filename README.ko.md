# disk_usage

[English](README.md) | 한국어

어느 디렉터리가 용량을 차지하는지 보여 주는 Linux 용 디스크 사용량 분석기입니다. Rust 로 만들었고
결과를 텍스트, 트리, JSON, 차트 창으로 보여 줍니다. GNOME 의
[Baobab](https://gitlab.gnome.org/GNOME/baobab)에서 착안했으며 GNOME 과는 관계없는 프로젝트입니다.

**Treemap**: 블록이 클수록 큰 디렉터리입니다.

![예시 폴더의 treemap 화면. assets 블록에 툴팁이 떠 있다](docs/images/treemap.png)

**Rings**: 바깥 고리로 갈수록 한 단계 더 깊은 디렉터리입니다.

![같은 폴더의 rings 화면. assets/video 조각에 툴팁이 떠 있다](docs/images/rings.png)

## 특징

- 하위 디렉터리를 스레드 5개로 나눠 동시에 스캔합니다.
- 1단계 목록, 들여쓴 트리, JSON 으로 출력합니다.
- treemap 과 rings 차트를 네이티브 창으로 엽니다. 브라우저, GPU, OpenGL 이 필요 없습니다.
- 하드링크 파일은 한 번만 세고, 스캔하는 디렉터리 안의 심볼릭 링크는 따라가지 않습니다.
- 기본은 실제 할당된 디스크 블록 기준이고, `--apparent` 를 주면 파일 길이 기준입니다.
- Ctrl-C 를 누르면 그때까지 스캔한 결과를 출력합니다.
- 실행 파일 하나이고 크기는 약 3.9MB 입니다.

## 지원 환경

| 환경 | 상태 |
| --- | --- |
| Linux x86_64(glibc), 명령줄 | 확인함 |
| Linux x86_64, X11 창 | 확인함 |
| Linux x86_64, Wayland 창 | 중첩 Muffin 세션에서 창이 뜨고 그려지는 것만 확인함 |
| 일반 GNOME, KDE Wayland 세션 | 확인 못 함 |
| 터치 입력, 실제 입력기의 한글 조합 | 구현했으나 실제 기기에서 확인 못 함 |
| 다른 CPU 아키텍처, musl | 확인 못 함 |
| macOS, Windows | 지원하지 않음 |

## 설치

미리 빌드한 실행 파일은 없습니다. Git, C 링커(`gcc` 를 설치하면 함께 들어옵니다),
[Rust](https://rustup.rs)가 필요합니다. 시스템 `-dev` 패키지는 필요 없습니다.

**Rust 판:** 의존성 하나가 최소 1.92 를 요구합니다. 빌드는 1.97.1 과 1.99.1 에서 확인했습니다.

```bash
git clone https://github.com/jee1/disk_usage.git
cd disk_usage
cargo build --release --locked
./target/release/disk_usage /usr
```

`disk_usage` 를 Cargo 의 bin 디렉터리(보통 `~/.cargo/bin`)에 넣으려면 같은 폴더에서 실행합니다.

```bash
cargo install --path . --locked
```

창은 시작할 때 X11 이나 Wayland 클라이언트 라이브러리를 불러옵니다. Linux 데스크톱에는 보통 들어
있습니다. 한글 이름은 fontconfig(`fc-match`)가 고른 한글 글꼴로 그립니다.

## 사용법

```text
disk_usage <경로> [옵션]
disk_usage gui <경로> [옵션]
```

| 옵션 | 뜻 |
| --- | --- |
| `-t`, `--tree` | 들여쓴 트리로 출력 |
| `--json` | JSON 으로 출력 |
| `--max-depth <n>` | 트리, JSON, 창의 깊이 제한. `0` 은 무제한이고 기본값. 기본 목록은 항상 1단계 |
| `-n <n>`, `--top <n>` | 디렉터리마다 큰 하위 디렉터리 `n` 개만 남김. `0` 은 전부이고 기본값 |
| `--apparent` | 할당된 디스크 블록 대신 파일 길이를 합산 |
| `-x`, `--one-filesystem` | 다른 파일시스템의 디렉터리는 건너뜀 |
| `-h`, `--help` | 도움말 출력 |

`gui` 에서는 `--tree` 와 `--json` 이 효과가 없습니다. 명령줄에서 둘 다 주면 JSON 으로 출력합니다.

### 예시

목록은 하위 디렉터리를 큰 순서로 보여 줍니다. `(직속 파일)` 은 스캔한 디렉터리 바로 아래에 있는
파일입니다.

```console
$ disk_usage project --top 3
총 합계: 1.02 GiB
assets: 302.03 MiB
datasets: 274.02 MiB
build: 251.02 MiB
(직속 파일): 1.04 MiB
```

```console
$ disk_usage project --tree --max-depth 2 --top 2
project: 1.02 GiB
  assets: 302.03 MiB
    video: 240.02 MiB
    images: 31.01 MiB
  datasets: 274.02 MiB
    training: 213.01 MiB
    validation: 36.00 MiB
```

JSON 의 크기는 바이트입니다. `children` 이 비면 나오지 않습니다.

```console
$ disk_usage project --json --max-depth 1 --top 2
{
  "name": "project",
  "size": 1091702784,
  "children": [
    {
      "name": "assets",
      "size": 316698624
    },
    {
      "name": "datasets",
      "size": 287330304
    }
  ]
}
```

### 종료 코드

| 코드 | 뜻 |
| --- | --- |
| `0` | 끝까지 스캔함. 읽지 못한 항목의 수는 stderr 에 출력 |
| `1` | 인자가 잘못됐거나 경로를 스캔하지 못함 |
| `130` | Ctrl-C 나 `SIGTERM` 으로 중단됨. 스캔한 데까지만 출력. 창은 `0` 으로 끝남 |

## 창 조작

```bash
disk_usage gui /usr
```

창이 바로 뜨고 스캔은 뒤에서 돕니다. 둘째 줄에 현재 경로와 크기, 파일 수, 직속 하위 디렉터리 수가
나옵니다.

| 입력 | 동작 |
| --- | --- |
| `treemap` / `rings` 버튼 | 차트 전환 |
| 블록 위에 마우스 | 경로, 크기, 파일 수, 하위 디렉터리 수 표시 |
| 블록 클릭 | 하위 디렉터리가 있으면 그 디렉터리로 들어감 |
| 차트 우클릭, `↑` 클릭 | 한 단계 위로 |
| 검색창(`이름 검색`)에 입력 | 스캔한 전체에서 이름에 그 글자가 들어가는 가장 큰 디렉터리로 이동. 하위 디렉터리가 없으면 그 부모를 표시 |
| 검색창을 비우거나 찾는 이름이 없음 | 스캔한 디렉터리로 돌아감 |
| Ctrl `+` / Ctrl `-` / Ctrl `0` | 확대 / 축소 / 원래 배율 |

## 성능

2026-12-26 에 release 빌드로 측정했습니다. Linux 7.0, Intel Core Ultra 7 155H(22스레드), RAM 30GiB,
NVMe 디스크입니다. 다른 프로그램이 돌던 중(load average 8~13)이라 시간은 대략의 값입니다. 메모리는 최대
상주 메모리(RSS)입니다.

| 실행 | 시간 | 메모리 |
| --- | --- | --- |
| `/usr` 기본 목록(14GiB, 파일 약 57만 개), 연속 5회 | 첫 회 1.2초, 이후 0.24~0.44초 | 4.1~5.0MB |
| `/home` 기본 목록(611GiB, 하드링크 많음), 2회 | 24.5초, 12.8초 | 16.7MB, 18.6MB |
| `/usr` 창, 두 차트를 조작한 뒤 | | 26.3MB |
| 파일 33개짜리 폴더의 창 | | 14.5MB |

메모리는 표시하는 디렉터리 수와, 나머지 링크를 아직 만나지 못한 하드링크 파일 수에 따라 늘어납니다.

## 알려진 한계

- **화면과 메시지는 한국어뿐입니다.** 언어를 바꾸는 옵션이 없습니다.
- **디렉터리만 보여 줍니다.** 파일은 따로 나오지 않고 크기가 디렉터리에 합산됩니다.
- **합계가 `du` 보다 조금 작습니다.** 디렉터리 자체가 쓰는 블록은 세지 않습니다. `/usr` 에서 이 도구는
  13.8GiB, `du` 는 14.1GiB 였습니다. 소켓, 파이프, 장치 파일도 세지 않습니다.
- **여러 디렉터리에 걸친 하드링크**는 스캔이 먼저 닿은 디렉터리에 더해집니다. 그 디렉터리들의 크기는
  실행마다 달라지기도 하지만 전체 합계는 같습니다.
- **심볼릭 링크를 경로로 주면** `disk_usage link` 는 `not a directory` 로 실패합니다. `disk_usage link/` 처럼
  끝에 `/` 를 붙입니다.
- **UTF-8 이 아닌 경로를 인자로 주면** panic 으로 멈춥니다. 스캔하는 디렉터리 안에 있는 이름은 괜찮고,
  잘못된 바이트만 `�` 로 보입니다.
- **검색창의 복사와 붙여넣기**는 다른 프로그램과 이어지지 않습니다.
- **보기 전용입니다.** 창에서 다시 스캔하거나 파일을 열고 지우는 기능은 없습니다.

## 개발

```bash
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
```

데이터 구조, 모듈, 주요 선택의 이유는 [DESIGN.md](DESIGN.md)(영어)에 있습니다.

## 라이선스

[MIT](LICENSE)입니다. 실행 파일에 넣는 글꼴 4개는 각자의 라이선스를 따릅니다.
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에 고지가 있습니다.
