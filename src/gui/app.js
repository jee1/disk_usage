// treemap(squarified) + rings chart, canvas 2d, no deps.

const state = {
  root: null,
  view: "treemap", // "treemap" | "rings"
  focus: null,     // node currently drilled into
  hover: null,
};

const canvas = document.getElementById("chart");
const ctx = canvas.getContext("2d");
const tooltip = document.getElementById("tooltip");
const crumbEl = document.getElementById("crumb");
const statEl = document.getElementById("stat");
const searchEl = document.getElementById("search");

function fmtSize(n) {
  if (n >= 1024 ** 4) return (n / 1024 ** 4).toFixed(2) + " TiB";
  if (n >= 1024 ** 3) return (n / 1024 ** 3).toFixed(2) + " GiB";
  if (n >= 1024 ** 2) return (n / 1024 ** 2).toFixed(1) + " MiB";
  if (n >= 1024) return (n / 1024).toFixed(1) + " KiB";
  return n + " B";
}

function fmtCount(n) {
  return n.toLocaleString("en-US") + " files";
}

// ---------- squarified treemap ----------

// Lay out `items` (each {node, area}) into rect {x,y,w,h}, squarified.
function squarify(items, rect) {
  const out = [];
  let { x, y, w, h } = rect;
  let total = items.reduce((s, it) => s + it.area, 0);
  if (total <= 0 || w <= 0 || h <= 0) return out;
  const scale = (w * h) / total;
  items = items.map((it) => ({ node: it.node, area: it.area * scale }));

  let i = 0;
  while (i < items.length) {
    // strip along the shorter side
    const horizontal = w >= h;
    const side = horizontal ? h : w;
    // grow strip while worst aspect ratio improves
    let strip = [items[i]];
    let stripArea = items[i].area;
    const worst = (area, s) => {
      if (s <= 0 || area <= 0) return Infinity;
      const a = area / s; // strip thickness
      let r = Infinity;
      for (const it of strip) {
        const len = it.area / a;
        r = Math.min(r, Math.max(a / len, len / a));
      }
      return r;
    };
    let best = worst(stripArea, side);
    let j = i + 1;
    while (j < items.length) {
      const cand = worst(stripArea + items[j].area, side);
      if (cand <= best) {
        strip.push(items[j]);
        stripArea += items[j].area;
        best = cand;
        j++;
      } else break;
    }
    // place strip
    const thickness = stripArea / side;
    let off = 0;
    for (const it of strip) {
      const len = it.area / thickness;
      if (horizontal) {
        out.push({ node: it.node, x, y: y + off, w: thickness, h: len });
      } else {
        out.push({ node: it.node, x: x + off, y, w: len, h: thickness });
      }
      off += len;
    }
    if (horizontal) {
      x += thickness;
      w -= thickness;
    } else {
      y += thickness;
      h -= thickness;
    }
    i = j;
  }
  return out;
}

function childrenOf(node) {
  return node.children || [];
}

function drawTreemap(node) {
  const W = canvas.width, H = canvas.height;
  const kids = childrenOf(node)
    .filter((c) => c.size > 0)
    .sort((a, b) => b.size - a.size);
  const total = kids.reduce((s, c) => s + c.size, 0);
  if (!total) {
    ctx.fillStyle = "#16161a";
    ctx.fillRect(0, 0, W, H);
    return;
  }
  const rects = squarify(
    kids.map((c) => ({ node: c, area: c.size })),
    { x: 0, y: 0, w: W, h: H }
  );
  // color: stable hue from name hash
  for (const r of rects) {
    const hue = hashHue(r.node.name);
    const depthBoost = Math.min(0.25, (r.node.path.split("/").length - 2) * 0.05);
    ctx.fillStyle = `hsl(${hue} 55% ${38 + depthBoost * 40}%)`;
    ctx.fillRect(r.x, r.y, r.w, r.h);
    ctx.strokeStyle = "#16161a";
    ctx.lineWidth = 1;
    ctx.strokeRect(r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1);
    if (r.w > 46 && r.h > 18) {
      ctx.fillStyle = "#fff";
      ctx.font = "12px sans-serif";
      const label = r.node.name.length > 18 ? r.node.name.slice(0, 17) + "…" : r.node.name;
      ctx.fillText(label, r.x + 5, r.y + 15);
      if (r.h > 34) {
        ctx.fillStyle = "rgba(255,255,255,.75)";
        ctx.fillText(fmtSize(r.node.size), r.x + 5, r.y + 30);
      }
    }
    r.rect = r;
  }
  return rects;
}

function hashHue(s) {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0;
  return h % 360;
}

// ---------- rings chart (sunburst-ish) ----------

function drawRings(node) {
  const W = canvas.width, H = canvas.height;
  const cx = W / 2, cy = H / 2;
  const maxR = Math.min(W, H) / 2 - 12;
  const kids = childrenOf(node)
    .filter((c) => c.size > 0)
    .sort((a, b) => b.size - a.size);
  const total = kids.reduce((s, c) => s + c.size, 0);
  if (!total) return;

  // depth levels: BFS, radius per level
  const levels = [[{ node, a0: 0, a1: Math.PI * 2, depth: 0 }]];
  let frontier = levels[0];
  const ringW = maxR / 5;
  while (frontier.length && levels.length < 6) {
    const next = [];
    for (const seg of frontier) {
      const k = childrenOf(seg.node).filter((c) => c.size > 0);
      const sum = k.reduce((s, c) => s + c.size, 0);
      if (!sum) continue;
      let a = seg.a0;
      for (const c of k) {
        const span = ((seg.a1 - seg.a0) * c.size) / sum;
        next.push({ node: c, a0: a, a1: a + span, depth: seg.depth + 1 });
        a += span;
      }
    }
    if (!next.length) break;
    levels.push(next);
    frontier = next;
  }

  for (let d = 0; d < levels.length; d++) {
    const r0 = d * ringW, r1 = Math.min(maxR, (d + 1) * ringW - 2);
    for (const seg of levels[d]) {
      const hue = hashHue(seg.node.name);
      ctx.beginPath();
      ctx.arc(cx, cy, r1, seg.a0, seg.a1);
      ctx.arc(cx, cy, r0, seg.a1, seg.a0, true);
      ctx.closePath();
      ctx.fillStyle = `hsl(${hue} 55% ${48 - d * 5}%)`;
      ctx.fill();
      ctx.strokeStyle = "#16161a";
      ctx.lineWidth = 1;
      ctx.stroke();
      // label if arc is wide enough
      const midA = (seg.a0 + seg.a1) / 2;
      const midR = (r0 + r1) / 2;
      const arcLen = (seg.a1 - seg.a0) * midR;
      if (arcLen > 40 && r1 - r0 > 14) {
        ctx.save();
        ctx.translate(cx + Math.cos(midA) * midR, cy + Math.sin(midA) * midR);
        let rot = midA;
        if (rot > Math.PI / 2 && rot < Math.PI * 1.5) rot += Math.PI;
        ctx.rotate(rot);
        ctx.fillStyle = "#fff";
        ctx.font = "11px sans-serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        const label = seg.node.name.length > 14 ? seg.node.name.slice(0, 13) + "…" : seg.node.name;
        ctx.fillText(label, 0, 0);
        ctx.restore();
      }
    }
  }
  // center hole shows focused node size
  ctx.beginPath();
  ctx.arc(cx, cy, ringW - 4, 0, Math.PI * 2);
  ctx.fillStyle = "#16161a";
  ctx.fill();
  ctx.fillStyle = "#eee";
  ctx.font = "bold 13px sans-serif";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(fmtSize(node.size), cx, cy - 7);
  ctx.font = "10px sans-serif";
  ctx.fillStyle = "#999";
  ctx.fillText(node.name, cx, cy + 9);
}

// ---------- hit testing ----------

let lastRects = [];

function hitTest(x, y) {
  const node = state.focus || state.root;
  if (state.view === "treemap") {
    for (const r of lastRects) {
      if (x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h) return r.node;
    }
    return null;
  }
  // rings: polar
  const W = canvas.width, H = canvas.height;
  const cx = W / 2, cy = H / 2;
  const dx = x - cx, dy = y - cy;
  const dist = Math.hypot(dx, dy);
  const maxR = Math.min(W, H) / 2 - 12;
  const ringW = maxR / 5;
  if (dist > maxR) return null;
  let a = Math.atan2(dy, dx);
  if (a < 0) a += Math.PI * 2;
  // walk levels like drawRings
  const levels = [[{ node, a0: 0, a1: Math.PI * 2, depth: 0 }]];
  let frontier = levels[0];
  while (frontier.length && levels.length < 6) {
    const next = [];
    for (const seg of frontier) {
      const k = childrenOf(seg.node).filter((c) => c.size > 0);
      const sum = k.reduce((s, c) => s + c.size, 0);
      if (!sum) continue;
      let ang = seg.a0;
      for (const c of k) {
        const span = ((seg.a1 - seg.a0) * c.size) / sum;
        next.push({ node: c, a0: ang, a1: ang + span, depth: seg.depth + 1 });
        ang += span;
      }
    }
    if (!next.length) break;
    levels.push(next);
    frontier = next;
  }
  for (let d = 0; d < levels.length; d++) {
    const r0 = d * ringW, r1 = Math.min(maxR, (d + 1) * ringW - 2);
    if (dist >= r0 && dist <= r1) {
      for (const seg of levels[d]) {
        if (a >= seg.a0 && a < seg.a1) return seg.node;
      }
    }
  }
  return null;
}

// ---------- render ----------

function render() {
  const dpr = window.devicePixelRatio || 1;
  const box = canvas.parentElement.getBoundingClientRect();
  canvas.width = box.width * dpr;
  canvas.height = box.height * dpr;
  canvas.style.width = box.width + "px";
  canvas.style.height = box.height + "px";
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  // work in CSS px
  const W = box.width, H = box.height;
  const node = state.focus || state.root;
  ctx.clearRect(0, 0, W, H);
  if (state.view === "treemap") {
    lastRects = drawTreemapScaled(node, W, H) || [];
  } else {
    lastRects = [];
    drawRingsScaled(node, W, H);
  }
  // breadcrumb + stat
  const path = [];
  let n = node;
  while (n) { path.unshift(n.name); n = n.parent; }
  crumbEl.textContent = path.join(" / ");
  statEl.textContent = `${fmtSize(node.size)} · ${fmtCount(node.file_count)} · ${(node.children || []).length} dirs`;
  document.querySelectorAll("button[data-view]").forEach((b) => {
    b.classList.toggle("on", b.dataset.view === state.view);
  });
}

// wrappers that use CSS-px canvas size
function drawTreemapScaled(node, W, H) {
  const kids = childrenOf(node).filter((c) => c.size > 0).sort((a, b) => b.size - a.size);
  const total = kids.reduce((s, c) => s + c.size, 0);
  if (!total) return [];
  const rects = squarify(kids.map((c) => ({ node: c, area: c.size })), { x: 0, y: 0, w: W, h: H });
  for (const r of rects) {
    const hue = hashHue(r.node.name);
    ctx.fillStyle = `hsl(${hue} 55% 42%)`;
    ctx.fillRect(r.x, r.y, r.w, r.h);
    ctx.strokeStyle = "#16161a";
    ctx.lineWidth = 1;
    ctx.strokeRect(r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1);
    if (r.w > 46 && r.h > 18) {
      ctx.fillStyle = "#fff";
      ctx.font = "12px sans-serif";
      const label = r.node.name.length > 18 ? r.node.name.slice(0, 17) + "…" : r.node.name;
      ctx.fillText(label, r.x + 5, r.y + 15);
      if (r.h > 34) {
        ctx.fillStyle = "rgba(255,255,255,.75)";
        ctx.fillText(fmtSize(r.node.size), r.x + 5, r.y + 30);
      }
    }
  }
  return rects;
}

function drawRingsScaled(node, W, H) {
  const cx = W / 2, cy = H / 2;
  const maxR = Math.min(W, H) / 2 - 12;
  const ringW = maxR / 5;
  const levels = [[{ node, a0: 0, a1: Math.PI * 2, depth: 0 }]];
  let frontier = levels[0];
  while (frontier.length && levels.length < 6) {
    const next = [];
    for (const seg of frontier) {
      const k = childrenOf(seg.node).filter((c) => c.size > 0);
      const sum = k.reduce((s, c) => s + c.size, 0);
      if (!sum) continue;
      let a = seg.a0;
      for (const c of k) {
        const span = ((seg.a1 - seg.a0) * c.size) / sum;
        next.push({ node: c, a0: a, a1: a + span, depth: seg.depth + 1 });
        a += span;
      }
    }
    if (!next.length) break;
    levels.push(next);
    frontier = next;
  }
  for (let d = 0; d < levels.length; d++) {
    const r0 = d * ringW, r1 = Math.min(maxR, (d + 1) * ringW - 2);
    for (const seg of levels[d]) {
      const hue = hashHue(seg.node.name);
      ctx.beginPath();
      ctx.arc(cx, cy, r1, seg.a0, seg.a1);
      ctx.arc(cx, cy, r0, seg.a1, seg.a0, true);
      ctx.closePath();
      ctx.fillStyle = `hsl(${hue} 55% ${48 - d * 5}%)`;
      ctx.fill();
      ctx.strokeStyle = "#16161a";
      ctx.lineWidth = 1;
      ctx.stroke();
      const midA = (seg.a0 + seg.a1) / 2;
      const midR = (r0 + r1) / 2;
      const arcLen = (seg.a1 - seg.a0) * midR;
      if (arcLen > 40 && r1 - r0 > 14) {
        ctx.save();
        ctx.translate(cx + Math.cos(midA) * midR, cy + Math.sin(midA) * midR);
        let rot = midA;
        if (rot > Math.PI / 2 && rot < Math.PI * 1.5) rot += Math.PI;
        ctx.rotate(rot);
        ctx.fillStyle = "#fff";
        ctx.font = "11px sans-serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        const label = seg.node.name.length > 14 ? seg.node.name.slice(0, 13) + "…" : seg.node.name;
        ctx.fillText(label, 0, 0);
        ctx.restore();
      }
    }
  }
  ctx.beginPath();
  ctx.arc(cx, cy, ringW - 4, 0, Math.PI * 2);
  ctx.fillStyle = "#16161a";
  ctx.fill();
  ctx.fillStyle = "#eee";
  ctx.font = "bold 13px sans-serif";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(fmtSize(node.size), cx, cy - 7);
  ctx.font = "10px sans-serif";
  ctx.fillStyle = "#999";
  ctx.fillText(node.name, cx, cy + 9);
}

// ---------- interaction ----------

canvas.addEventListener("mousemove", (e) => {
  const rect = canvas.getBoundingClientRect();
  const x = e.clientX - rect.left, y = e.clientY - rect.top;
  const node = hitTest(x, y);
  state.hover = node;
  if (node) {
    tooltip.style.display = "block";
    tooltip.style.left = Math.min(e.clientX + 14, window.innerWidth - 260) + "px";
    tooltip.style.top = e.clientY + 14 + "px";
    tooltip.innerHTML = `<b>${node.path}</b><br>${fmtSize(node.size)} · ${fmtCount(node.file_count)} · ${(node.children || []).length} dirs`;
    canvas.style.cursor = (node.children || []).length ? "pointer" : "default";
  } else {
    tooltip.style.display = "none";
    canvas.style.cursor = "default";
  }
});

canvas.addEventListener("mouseleave", () => {
  tooltip.style.display = "none";
});

canvas.addEventListener("click", (e) => {
  const rect = canvas.getBoundingClientRect();
  const node = hitTest(e.clientX - rect.left, e.clientY - rect.top);
  if (node && (node.children || []).length) {
    state.focus = node;
    render();
  }
});

canvas.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  if (state.focus) {
    state.focus = state.focus.parent;
    render();
  }
});

document.querySelectorAll("button[data-view]").forEach((b) => {
  b.addEventListener("click", () => {
    state.view = b.dataset.view;
    render();
  });
});

document.getElementById("up").addEventListener("click", () => {
  if (state.focus) {
    state.focus = state.focus.parent;
    render();
  }
});

searchEl.addEventListener("input", () => {
  const q = searchEl.value.trim().toLowerCase();
  if (!q) {
    state.focus = null;
    render();
    return;
  }
  // jump to the largest node whose name matches (deepest among equals)
  const node = state.focus || state.root;
  let found = null;
  (function walk(n) {
    for (const c of n.children || []) {
      if (c.name.toLowerCase().includes(q) && (!found || c.size > found.size)) found = c;
      walk(c);
    }
  })(node);
  if (found) {
    state.focus = found;
    render();
  }
});

window.addEventListener("resize", render);

// ---------- boot ----------

fetch("/data.json")
  .then((r) => r.json())
  .then((data) => {
    // link parents
    (function link(n, parent) {
      n.parent = parent;
      for (const c of n.children || []) link(c, n);
    })(data, null);
    state.root = data;
    state.focus = null;
    document.title = data.name + " — disk_usage";
    render();
  })
  .catch((e) => {
    document.getElementById("stat").textContent = "failed to load scan data: " + e;
  });