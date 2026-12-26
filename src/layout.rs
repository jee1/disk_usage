//! 차트 배치 계산. 화면 그리기에 의존하지 않는 순수 함수.

use crate::scan::Node;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// 부채꼴 한 조각. 각도는 라디안, 0 = +x 축, 시계 방향(화면 좌표 y 아래쪽)으로 증가.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    pub a0: f32,
    pub a1: f32,
    pub ring: usize,
}

/// sizes: 큰 순 정렬이 가정된다 (정렬하지 않음). 반환은 같은 길이, 같은 순서.
/// 면적 = sizes[i] / total * rect.w * rect.h.
pub fn squarify(sizes: &[u64], rect: Rect) -> Vec<Rect> {
    let total: u64 = sizes.iter().sum();
    let zero = Rect {
        x: rect.x,
        y: rect.y,
        w: 0.0,
        h: 0.0,
    };
    if total == 0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return vec![zero; sizes.len()];
    }

    let area = |s: u64| -> f32 { s as f32 / total as f32 * rect.w * rect.h };

    let mut out = vec![zero; sizes.len()];
    let mut free = rect;
    let mut i = 0;
    // 크기 0 은 정렬상 맨 뒤에 모이고 영역을 차지하지 않는다.
    while i < sizes.len() && sizes[i] > 0 {
        let short = free.w.min(free.h);
        // strip 안 최악 종횡비는 가장 큰 면적과 가장 작은 면적에서만 결정된다.
        // 큰 순 정렬이라 처음과 마지막 항목이다. 합계를 들고 다니므로 strip 길이에 비례한다.
        let worst = |sum: f32, max: f32, min: f32| {
            let t = sum / short;
            (max / (t * t)).max(t * t / min)
        };
        let first = i;
        let mut sum = area(sizes[i]);
        let mut cur_worst = worst(sum, sum, sum);
        while i + 1 < sizes.len() && sizes[i + 1] > 0 {
            let next = area(sizes[i + 1]);
            let w2 = worst(sum + next, area(sizes[first]), next);
            if w2 > cur_worst {
                break;
            }
            sum += next;
            cur_worst = w2;
            i += 1;
        }

        let thickness = sum / short;
        let column = free.w >= free.h;
        let mut along = 0.0;
        for (idx, &size) in sizes.iter().enumerate().take(i + 1).skip(first) {
            let len = area(size) / thickness;
            out[idx] = if column {
                // 짧은 변은 높이: 왼쪽 세로 띠, 항목은 위에서 아래로.
                Rect {
                    x: free.x,
                    y: free.y + along,
                    w: thickness,
                    h: len,
                }
            } else {
                // 짧은 변은 너비: 위쪽 가로 띠, 항목은 왼쪽에서 오른쪽으로.
                Rect {
                    x: free.x + along,
                    y: free.y,
                    w: len,
                    h: thickness,
                }
            };
            along += len;
        }
        if column {
            free.x += thickness;
            free.w -= thickness;
        } else {
            free.y += thickness;
            free.h -= thickness;
        }
        i += 1;
    }
    out
}

/// BFS 로 부채꼴 배치를 만든다. 각 자식의 각도는 부모 `size` 대비 비율이라, 직속 파일이나
/// `top` 으로 잘린 형제가 차지하는 몫은 빈 틈으로 남는다. root 자체는 내지 않고, ring 0 = root 의 직계 자식.
/// 반환은 (Arc, 노드 참조) 쌍이며 BFS 순서와 같다.
pub fn ring_layout<'a>(root: &'a Node, max_rings: usize) -> Vec<(Arc, &'a Node)> {
    let mut out = Vec::new();
    let mut queue: Vec<(Arc, &'a Node)> = Vec::new();

    let total = root.size;
    if total == 0 {
        return out;
    }
    let mut a0 = 0.0;
    for child in &root.children {
        if child.size == 0 {
            continue;
        }
        let span = child.size as f32 / total as f32 * std::f32::consts::TAU;
        let arc = Arc {
            a0,
            a1: a0 + span,
            ring: 0,
        };
        out.push((arc, child));
        queue.push((arc, child));
        a0 += span;
    }

    // BFS: ring r < max_rings 인 노드만 자식으로 내려간다.
    let mut head = 0;
    while head < queue.len() {
        let (parent_arc, parent) = queue[head];
        head += 1;
        if parent_arc.ring + 1 >= max_rings {
            continue;
        }
        let ctotal = parent.size;
        if ctotal == 0 {
            continue;
        }
        let mut a0 = parent_arc.a0;
        let ring = parent_arc.ring + 1;
        for child in &parent.children {
            if child.size == 0 {
                continue;
            }
            let span = child.size as f32 / ctotal as f32 * (parent_arc.a1 - parent_arc.a0);
            let arc = Arc {
                a0,
                a1: a0 + span,
                ring,
            };
            out.push((arc, child));
            queue.push((arc, child));
            a0 += span;
        }
    }
    out
}

/// angle 은 [0, 2π) 라고 가정.
pub fn arc_hit(arc: &Arc, angle: f32) -> bool {
    arc.a0 <= angle && angle < arc.a1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(name: &str, size: u64, children: Vec<Node>) -> Node {
        Node {
            name: name.to_string(),
            size,
            self_size: size,
            file_count: 1,
            dir_count: 0,
            children,
        }
    }

    fn overlap(a: Rect, b: Rect) -> f32 {
        let w = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x)).max(0.0);
        let h = ((a.y + a.h).min(b.y + b.h) - a.y.max(b.y)).max(0.0);
        w * h
    }

    #[test]
    fn squarify_basic() {
        let sizes = [6u64, 6, 4, 3, 2, 2, 1];
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 60.0,
        };
        let out = squarify(&sizes, rect);
        assert_eq!(out.len(), 7);

        let total_area: f32 = out.iter().map(|r| r.w * r.h).sum();
        assert!(
            (total_area - 6000.0).abs() < 1.0,
            "area sum = {}",
            total_area
        );

        for (i, r) in out.iter().enumerate() {
            let expect = sizes[i] as f32 / 24.0 * 6000.0;
            let got = r.w * r.h;
            assert!(
                (got - expect).abs() < 1.0,
                "item {}: area {} != {}",
                i,
                got,
                expect
            );
            assert!(r.x >= -1e-3 && r.y >= -1e-3, "item {} out of bounds", i);
            assert!(
                r.x + r.w <= rect.w + 1e-3 && r.y + r.h <= rect.h + 1e-3,
                "item {} out of bounds",
                i
            );
        }
        for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                assert!(
                    overlap(out[i], out[j]) < 1e-2,
                    "items {} and {} overlap",
                    i,
                    j
                );
            }
        }
    }

    #[test]
    fn squarify_empty_and_zero() {
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        };
        assert!(squarify(&[], rect).is_empty());

        let out = squarify(&[0, 0, 0], rect);
        assert_eq!(out.len(), 3);
        for r in &out {
            assert_eq!(
                *r,
                Rect {
                    x: rect.x,
                    y: rect.y,
                    w: 0.0,
                    h: 0.0,
                }
            );
        }
    }

    #[test]
    fn squarify_single() {
        let rect = Rect {
            x: 3.0,
            y: 5.0,
            w: 20.0,
            h: 8.0,
        };
        let out = squarify(&[42], rect);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0],
            Rect {
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h
            }
        );
    }

    #[test]
    fn ring_layout_basic() {
        // root { a(300){ a1(100), a2(200) }, b(100) }
        let root = n(
            "root",
            400,
            vec![
                n("a", 300, vec![n("a1", 100, vec![]), n("a2", 200, vec![])]),
                n("b", 100, vec![]),
            ],
        );

        let out = ring_layout(&root, 2);
        assert_eq!(out.len(), 4);

        // ring 0: a, b. a 의 각도 폭 = 2π * 300/400 = 4.712...
        assert_eq!(out[0].0.ring, 0);
        assert_eq!(out[0].1.name, "a");
        assert!((out[0].0.a0 - 0.0).abs() < 1e-4);
        assert!((out[0].0.a1 - 4.712389).abs() < 1e-3);
        assert_eq!(out[1].0.ring, 0);
        assert_eq!(out[1].1.name, "b");
        assert!((out[1].0.a0 - out[0].0.a1).abs() < 1e-4);
        assert!((out[1].0.a1 - std::f32::consts::TAU).abs() < 1e-3);

        // ring 1: a1, a2. a 의 범위를 1:2 로 나눔. a2 가 a1 뒤에 온다.
        assert_eq!(out[2].0.ring, 1);
        assert_eq!(out[2].1.name, "a1");
        assert!((out[2].0.a0 - out[0].0.a0).abs() < 1e-4);
        assert!((out[2].0.a1 - out[0].0.a0 - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
        assert_eq!(out[3].0.ring, 1);
        assert_eq!(out[3].1.name, "a2");
        assert!((out[3].0.a0 - out[2].0.a1).abs() < 1e-4);
        assert!((out[3].0.a1 - out[0].0.a1).abs() < 1e-3);

        // max_rings = 1 이면 ring 1 없음.
        let out1 = ring_layout(&root, 1);
        assert_eq!(out1.len(), 2);
        assert!(out1.iter().all(|(a, _)| a.ring == 0));
    }

    #[test]
    fn ring_layout_leaves_gap_for_own_files() {
        // a 는 직속 파일 200 + 하위 a1 100, 합 300. a1 은 a 호의 1/3 만 차지한다.
        let root = n("root", 300, vec![n("a", 300, vec![n("a1", 100, vec![])])]);
        let out = ring_layout(&root, 2);
        let a = out[0].0;
        let a1 = out[1].0;
        assert!(((a1.a1 - a1.a0) - (a.a1 - a.a0) / 3.0).abs() < 1e-4);
    }

    #[test]
    fn arc_hit_boundaries() {
        let arc = Arc {
            a0: 1.0,
            a1: 2.0,
            ring: 0,
        };
        assert!(arc_hit(&arc, 1.0)); // a0 포함
        assert!(!arc_hit(&arc, 2.0)); // a1 미포함
        assert!(arc_hit(&arc, 1.5));
        assert!(!arc_hit(&arc, 0.5));
        assert!(!arc_hit(&arc, 2.5));
    }
}
