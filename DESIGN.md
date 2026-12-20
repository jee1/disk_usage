# disk_usage — Baobab 재구현 설계

출처: `/usr/bin/baobab` (41.0+mint1+wilma) Ghidra 심볼 덤프 `/tmp/baobab_strings.txt`,
`baobab_*` 심볼 213개. 원본은 GTK/GIO 기반이며 스캔 스레드 1개, treemap/rings 차트,
mount/volume API, D-Bus hostname 인터페이스를 가진다.

## 핵심 데이터 형태

스캔의 단위 값은 `(apparent_size, allocated_size, depth, path)` 이다.
트리 노드는 아래 하나만 가진다.

```
Node {
  name: Box<str>,
  apparent: u64,      // stat 의 st_size 합
  allocated: u64,     // st_blocks * 512 합 (디스크가 실제로 쓰는 양)
  children: Vec<Node>,
  depth: u16,
}
```

- 파일은 리프 노드 1개. 디렉터리는 자식 합.
- 하드링크는 `(dev, ino)` 로dedup 한다 (`baobab_hard_link_equal`, `baobab_hard_link_hash` 에 대응).
  한 `(dev, ino)` 는 트리에서 한 번만 크기에 더한다.
- 심볼릭 링크는 따라가지 않는다. 링크 자체 크기만 apparent 에 더한다.
- `max_depth` 가 넘으면 그 아래는 세지 않고 노드 하나로 접는다.

## 원본 기능 → 이 구현의 대응

| Baobab | disk_usage |
| --- | --- |
| `baobab_scanner_*`, `scan_in_thread`, `cancel_and_reset` | rayon 병렬 walk + `AtomicBool` cancel |
| `baobab_scanner_get_total_size`, `get_total_elements` | `Scan::total_apparent`, `total_allocated`, `files` |
| `set_show_allocated_size` | `--apparent` / 기본 allocated |
| `baobab_folder_display_*`, treeview | `--tree` 텍스트 트리 출력 |
| treemap / rings chart | `gui` 서브커맨드 — 로컬 웹 서버 + 브라우저 canvas 차트 |
| `baobab_location_*`, `queue_query_fs_usage`, `statfs` | `--fs-usage` 로 `statfs` 값 출력 |
| `-a/--all-file-systems` | `--all-file-systems` (다른 마운트 건너뛰기) |
| recent files, D-Bus, drag-drop | 없음 |

## 성능 목표

- 원본 대비 시간과 최대 RSS 가 모두 작을 것.
- 병렬 walk: 디렉터리 단위로 rayon 작업 분할. 파일 stat 은 작업 내부에서 순차.
- 메모리: 노드는 재귀적으로 만들어 즉시 합친 뒤 버린다. 경로 문자열은 보관하지 않는다.

## 출력

기본은 사람이 읽는 트리. `--json` 은 같은 트리를 JSON 으로. `--top N` 은 큰 순서대로 N개.