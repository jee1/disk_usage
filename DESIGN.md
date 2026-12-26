# disk_usage — Baobab 재구현 설계

출처: `/usr/bin/baobab` (41.0+mint1+wilma) Ghidra 심볼 덤프 `/tmp/baobab_strings.txt`,
`baobab_*` 심볼 213개. 원본은 GTK/GIO 기반이며 스캔 스레드 1개, treemap/rings 차트,
mount/volume API, D-Bus hostname 인터페이스를 가진다.

## 핵심 데이터 형태

스캔 결과는 디렉터리 노드 트리 하나다 (`scan::Node`).

```
Node {
  name: String,
  size: u64,        // 아래 모든 파일 크기 합 (apparent 또는 allocated, 옵션으로 고름)
  self_size: u64,   // 직속 파일 크기 합
  file_count: u64,  // 아래 모든 파일 수
  dir_count: u64,   // 직속 하위 디렉터리 수 (접히거나 top 으로 잘려도 실제 수)
  children: Vec<Node>, // 하위 디렉터리만, size 큰 순
}
```

- 파일은 노드가 아니다. 디렉터리의 `self_size` 와 `file_count` 에 합쳐진다.
- allocated 는 `st_blocks * 512`, apparent 는 `st_size`.
- 하드링크: `nlink > 1` 인 일반 파일만 `(dev, ino)` 집합에 넣고 두 번째부터 건너뛴다
  (`baobab_hard_link_equal`, `baobab_hard_link_hash` 에 대응).
- 심볼릭 링크는 따라가지 않는다. 링크 자체 크기만 더한다.
- `max_depth` 를 넘는 디렉터리는 노드를 만들지 않고 크기와 파일 수만 부모에 더한다.
- `top` 이 있으면 각 노드의 자식을 큰 순 N개만 남긴다. `size` 는 자르기 전 값이다.
- 읽지 못한 디렉터리나 항목은 `ScanResult::unreadable` 에 센다.
- 하드링크가 서로 다른 디렉터리에 걸려 있으면 병렬 순서에 따라 먼저 닿는 쪽에 크기가 잡힌다.
  루트 합계는 항상 같고 디렉터리별 크기는 실행마다 달라질 수 있다.
- 시그널로 중단되면 완료분만 출력하고 종료 코드 130 으로 끝난다.

## 원본 기능 → 이 구현의 대응

| Baobab | disk_usage |
| --- | --- |
| `baobab_scanner_*`, `scan_in_thread`, `cancel_and_reset` | rayon 병렬 재귀 + `AtomicBool` cancel |
| `baobab_scanner_get_total_size`, `get_total_elements` | `Node::size`, `Node::file_count` |
| `set_show_allocated_size` | `--apparent` / 기본 allocated |
| `baobab_folder_display_*`, treeview | `--tree` 텍스트 트리 출력 |
| treemap / rings chart | `gui` 서브커맨드: 네이티브 창(CPU 렌더링) (`gui.rs` 화면, `gui/` 그리기와 입력, `layout.rs` 배치 계산) |
| `baobab_location_*`, `queue_query_fs_usage`, `statfs` | 없음 (`--fs-usage` 는 구현하지 않았다) |
| `-a/--all-file-systems` | `-x/--one-filesystem` (다른 마운트 건너뛰기, 방향은 반대) |
| recent files, D-Bus, drag-drop | 없음 |

## 모듈

- `scan.rs`: 디렉터리 스캔. `Node` 트리를 만든다. 출력과 화면을 모른다.
- `output.rs`: `Node` 를 텍스트, 트리, JSON 으로 쓴다 (`io::Write` 로).
- `layout.rs`: squarified treemap 과 rings 부채꼴 배치. 화면을 모르는 순수 함수.
- `gui.rs`: 화면 구성. 스캔 스레드, 드릴다운, 검색, treemap 과 rings 그리기.
- `gui/window.rs`: 창과 입력(winit), 화면 내보내기(softbuffer). 다시 그릴 일이 있을 때만 깨어난다.
- `gui/ui.rs`: 버튼, 라벨, 입력창, 툴팁과 포커스. 직전 프레임의 위젯 자리로 마우스를 판정한다.
- `gui/edit.rs`: 입력창 편집 상태(커서, 선택, 한글 조합, 되돌리기). 창과 그리기를 모른다.
- `gui/text.rs`: 글꼴 고르기, 글자 배치, 글리프 비트맵(윤곽선과 힌팅은 skrifa).
- `gui/paint.rs`: 픽셀 버퍼에 사각형, 다각형, 선, 비트맵을 그린다.
- `build.rs`: 내장 글꼴 4개를 압축해 실행 파일에 넣는다. 쓰는 글꼴만 실행 중에 푼다.
- `main.rs`: 인자 파싱, 신호 처리, rayon 풀(5개) 생성.

## 성능 목표

- CLI: 원본 대비 시간과 최대 RSS 가 모두 작을 것. 목표 20MB 이하. `/usr` 약 4MB, `/home` 약 20MB (한계에 가깝다).
- 병렬: 디렉터리 하나는 한 작업에서 순차로 읽고, 하위 디렉터리는 rayon 으로 나눈다.
- GUI: 20MB 목표 밖(주인 확인)이지만 최대한 줄인다. `/usr` 스캔과 조작 뒤 약 27MB.
  OpenGL(eframe/glow)은 빈 창이 87MB 였고(Mesa 가 libLLVM 40MB 를 상주시킨다), wgpu 는 112MB 였다.

## 실행 파일 크기

release 약 3.9MB. egui 를 쓰던 판은 6.8MB 였다. 2026-12 에 비교한 결과다.

- egui 를 두고 글꼴 압축과 빌드 설정만 바꾸면 5.6MB 이고 최대 메모리가 약 3MB 는다.
- epaint 만 남기면 글꼴과 위젯을 빼고도 4.6MB 다.
- 창 연결(winit, softbuffer)이 약 1.6MB 로 가장 크다. Wayland 를 빼면 약 1.2MB, Wayland 제목줄
  (`wayland-csd-adwaita`)만 빼면 약 0.4MB 가 더 준다. 둘 다 기능이라 남겼다.
- `panic = "abort"` 는 약 0.26MB 를 줄이지만 스캔 스레드의 panic 이 오류 화면 대신 강제 종료가 된다.

## 출력

기본은 1단계 디렉터리 목록. `-t/--tree` 는 들여쓴 트리, `--json` 은 같은 트리를 JSON 으로.
`--max-depth 0` 은 무제한(기본 출력은 항상 1단계), `-n/--top N` 은 각 디렉터리의 큰 자식 N개.
