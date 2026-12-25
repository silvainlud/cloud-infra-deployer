import type { Rect } from "./layout";

export interface Pt { x: number; y: number }
export interface RouteRequest { id: string; a: Rect; b: Rect; sh: string; th: string; ignore: Set<string>; so?: number; to?: number; groups?: string[] }

const CELL = 10, MARGIN = 6, STUB = 14, BEND = 10, LANE = 30, SHARE = 0.3;
const DIRS: Pt[] = [{ x: 1, y: 0 }, { x: 0, y: 1 }, { x: -1, y: 0 }, { x: 0, y: -1 }];
const outward = (h: string) => (h.endsWith("r") ? 0 : h.endsWith("b") ? 1 : h.endsWith("l") ? 2 : 3);
/** Point d'attache sur un côté ; `off` le décale le long du côté pour que les liens d'un même côté ne partagent pas leur départ. */
const handlePoint = (r: Rect, h: string, off = 0): Pt => (h.endsWith("r") ? { x: r.x + r.w, y: r.y + r.h / 2 + off } : h.endsWith("l") ? { x: r.x, y: r.y + r.h / 2 + off } : h.endsWith("t") ? { x: r.x + r.w / 2 + off, y: r.y } : { x: r.x + r.w / 2 + off, y: r.y + r.h });

/** Petit tas binaire (priorité = coût estimé). */
class Heap {
  private f: number[] = []; private v: number[] = [];
  get size() { return this.f.length; }
  push(f: number, v: number) {
    let i = this.f.push(f) - 1; this.v.push(v);
    while (i > 0) { const p = (i - 1) >> 1; if (this.f[p] <= f) break; this.f[i] = this.f[p]; this.v[i] = this.v[p]; i = p; }
    this.f[i] = f; this.v[i] = v;
  }
  pop(): number {
    const top = this.v[0], lf = this.f.pop()!, lv = this.v.pop()!;
    if (this.f.length) {
      let i = 0; const n = this.f.length;
      for (;;) { let c = 2 * i + 1; if (c >= n) break; if (c + 1 < n && this.f[c + 1] < this.f[c]) c++; if (this.f[c] >= lf) break; this.f[i] = this.f[c]; this.v[i] = this.v[c]; i = c; }
      this.f[i] = lf; this.v[i] = lv;
    }
    return top;
  }
}

/**
 * Tracé orthogonal des liens qui contourne les cartes (A* sur une grille, pénalité par virage).
 * `obstacles` : boîtes à éviter ; `ignore` (par lien) : celles qui ne comptent pas pour ce lien.
 */
export function routeEdges(reqs: RouteRequest[], obstacles: { id: string; rect: Rect }[]): Map<string, Pt[]> {
  const out = new Map<string, Pt[]>();
  if (!reqs.length) return out;
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const { rect: r } of obstacles) { minX = Math.min(minX, r.x); minY = Math.min(minY, r.y); maxX = Math.max(maxX, r.x + r.w); maxY = Math.max(maxY, r.y + r.h); }
  const ox = minX - 160, oy = minY - 160;
  const W = Math.ceil((maxX + 160 - ox) / CELL), H = Math.ceil((maxY + 160 - oy) / CELL);
  const cover = new Uint16Array(W * H);
  const cellsOf = (r: Rect) => {
    const x0 = Math.max(0, Math.floor((r.x - MARGIN - ox) / CELL)), x1 = Math.min(W - 1, Math.floor((r.x + r.w + MARGIN - ox) / CELL));
    const y0 = Math.max(0, Math.floor((r.y - MARGIN - oy) / CELL)), y1 = Math.min(H - 1, Math.floor((r.y + r.h + MARGIN - oy) / CELL));
    return { x0, x1, y0, y1 };
  };
  const paint = (r: Rect, d: number) => { const c = cellsOf(r); for (let y = c.y0; y <= c.y1; y++) for (let x = c.x0; x <= c.x1; x++) cover[y * W + x] += d; };
  for (const o of obstacles) paint(o.rect, 1);
  // Couloirs déjà empruntés par un lien précédent (horizontal / vertical) : on évite de s'y superposer.
  const used = new Uint8Array(W * H * 2);
  // Cellules déjà empruntées par un lien du même groupe (même source ou même cible, même type) : les réutiliser fusionne les tracés.
  const gUsed = new Map<string, Uint8Array>();
  const byId = new Map(obstacles.map((o) => [o.id, o.rect]));
  const cx = (c: number) => ox + (c % W) * CELL + CELL / 2, cy = (c: number) => oy + Math.floor(c / W) * CELL + CELL / 2;
  const cellAt = (p: Pt) => Math.min(H - 1, Math.max(0, Math.floor((p.y - oy) / CELL))) * W + Math.min(W - 1, Math.max(0, Math.floor((p.x - ox) / CELL)));

  for (const q of reqs) {
    const ign = [...q.ignore].map((id) => byId.get(id)).filter(Boolean) as Rect[];
    ign.forEach((r) => paint(r, -1));
    const hs = handlePoint(q.a, q.sh, q.so ?? 0), ht = handlePoint(q.b, q.th, q.to ?? 0);
    const gl = (q.groups ?? []).map((k) => gUsed.get(k) ?? gUsed.set(k, new Uint8Array(W * H)).get(k)!);
    const ds = outward(q.sh), dt = outward(q.th);
    const s = { x: hs.x + DIRS[ds].x * STUB, y: hs.y + DIRS[ds].y * STUB }, g = { x: ht.x + DIRS[dt].x * STUB, y: ht.y + DIRS[dt].y * STUB };
    const sc = cellAt(s), gc = cellAt(g);
    const saved = [cover[sc], cover[gc]]; cover[sc] = 0; cover[gc] = 0;
    const N = W * H * 4;
    const gs = new Float32Array(N).fill(Infinity), from = new Int32Array(N).fill(-1);
    const heap = new Heap();
    const gx = gc % W, gy = Math.floor(gc / W);
    const hh = (c: number) => Math.abs((c % W) - gx) + Math.abs(Math.floor(c / W) - gy);
    const s0 = sc * 4 + ds; gs[s0] = 0; heap.push(hh(sc), s0);
    let goal = -1, guard = 0;
    while (heap.size && guard++ < 250000) {
      const st = heap.pop(), c = st >> 2, d = st & 3;
      if (c === gc) { goal = st; break; }
      const cxn = c % W, cyn = Math.floor(c / W);
      for (let nd = 0; nd < 4; nd++) {
        if (nd === ((d + 2) & 3)) continue;
        const nx = cxn + DIRS[nd].x, ny = cyn + DIRS[nd].y;
        if (nx < 0 || ny < 0 || nx >= W || ny >= H) continue;
        const nc = ny * W + nx;
        if (cover[nc] > 0 && nc !== gc) continue;
        const shared = gl.some((g) => g[nc] === 1);
        const cost = gs[st] + (shared ? SHARE : 1) + (nd === d ? 0 : BEND) + (shared ? 0 : LANE * used[nc * 2 + (nd & 1)]);
        const ns = nc * 4 + nd;
        if (cost < gs[ns]) { gs[ns] = cost; from[ns] = st; heap.push(cost + hh(nc), ns); }
      }
    }
    cover[sc] = saved[0]; cover[gc] = saved[1];
    ign.forEach((r) => paint(r, 1));
    if (goal < 0) continue;
    // Chemin de cellules → coins, puis raccord exact aux poignées en gardant des segments orthogonaux.
    const cells: Pt[] = [];
    for (let st = goal; st >= 0; st = from[st]) cells.push({ x: cx(st >> 2), y: cy(st >> 2) });
    cells.reverse();
    const corners = cells.filter((p, i) => i === 0 || i === cells.length - 1 || (cells[i - 1].x - p.x) * (p.y - cells[i + 1].y) !== (cells[i - 1].y - p.y) * (p.x - cells[i + 1].x));
    for (let i = 1; i < cells.length; i++) { const horizontal = cells[i].y === cells[i - 1].y; const c = cellAt(cells[i]); const k = c * 2 + (horizontal ? 0 : 1); if (used[k] < 200) used[k] += 1; for (const g of gl) g[c] = 1; }
    const raw: Pt[] = [hs, s, ...corners, g, ht];
    const pts: Pt[] = [raw[0]];
    for (let i = 1; i < raw.length; i++) {
      const a = pts[pts.length - 1], b = raw[i];
      if (a.x !== b.x && a.y !== b.y) {
        // Raccord minuscule (≤ une demi-cellule) : on garde la direction du segment précédent.
        const prev = pts.length > 1 ? pts[pts.length - 2] : null;
        const horizontal = prev ? prev.y === a.y : DIRS[ds].y === 0;
        pts.push(horizontal ? { x: b.x, y: a.y } : { x: a.x, y: b.y });
      }
      pts.push(b);
    }
    out.set(q.id, pts.filter((p, i) => i === 0 || p.x !== pts[i - 1].x || p.y !== pts[i - 1].y));
  }
  return out;
}

/** Chemin SVG à angles arrondis. */
export function roundedPath(pts: Pt[], r = 8): string {
  let d = `M ${pts[0].x} ${pts[0].y}`;
  for (let i = 1; i < pts.length - 1; i++) {
    const p = pts[i], a = pts[i - 1], b = pts[i + 1];
    const l1 = Math.hypot(p.x - a.x, p.y - a.y), l2 = Math.hypot(b.x - p.x, b.y - p.y);
    const k = Math.min(r, l1 / 2, l2 / 2);
    d += ` L ${p.x + ((a.x - p.x) / l1) * k} ${p.y + ((a.y - p.y) / l1) * k} Q ${p.x} ${p.y} ${p.x + ((b.x - p.x) / l2) * k} ${p.y + ((b.y - p.y) / l2) * k}`;
  }
  const last = pts[pts.length - 1];
  return `${d} L ${last.x} ${last.y}`;
}

/** Milieu du plus long segment, et l'axe le long duquel glisser une pastille. */
export function labelAnchor(pts: Pt[]): { x: number; y: number; axis: "x" | "y" } {
  let best = 0, bi = 0;
  for (let i = 1; i < pts.length; i++) { const l = Math.abs(pts[i].x - pts[i - 1].x) + Math.abs(pts[i].y - pts[i - 1].y); if (l > best) { best = l; bi = i; } }
  const a = pts[bi - 1] ?? pts[0], b = pts[bi] ?? pts[0];
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, axis: a.y === b.y ? "x" : "y" };
}

type Seg = { a: Pt; b: Pt };

/**
 * Fusion des tracés : pour chaque lien d'un groupe (même source ou même cible), on retire les tronçons déjà dessinés
 * par un lien précédent du groupe. Renvoie, par lien, les « runs » (polylignes continues) restant à dessiner.
 */
export function dedupeRuns(order: { id: string; pts: Pt[]; groups: string[] }[]): Map<string, Pt[][]> {
  const drawn = new Map<string, Map<string, [number, number][]>>();
  const out = new Map<string, Pt[][]>();
  const subtract = (lo: number, hi: number, taken: [number, number][]): [number, number][] => {
    let rest: [number, number][] = [[lo, hi]];
    for (const [a, b] of taken) {
      rest = rest.flatMap(([x, y]) => (b <= x || a >= y ? [[x, y] as [number, number]] : [[x, Math.min(y, a)], [Math.max(x, b), y]].filter(([m, n]) => n - m > 0) as [number, number][]));
    }
    return rest.filter(([x, y]) => y - x >= 3);
  };
  for (const e of order) {
    if (!e.groups.length) { out.set(e.id, [e.pts]); continue; }
    const regs = e.groups.map((g) => drawn.get(g) ?? drawn.set(g, new Map()).get(g)!);
    const pieces: Seg[] = [];
    for (let i = 1; i < e.pts.length; i++) {
      const a = e.pts[i - 1], b = e.pts[i];
      const horiz = Math.abs(a.y - b.y) < 0.5, vert = Math.abs(a.x - b.x) < 0.5;
      if (!horiz && !vert) { pieces.push({ a, b }); continue; }
      const key = (horiz ? "h:" : "v:") + Math.round(horiz ? a.y : a.x);
      const c0 = horiz ? a.x : a.y, c1 = horiz ? b.x : b.y;
      const lo = Math.min(c0, c1), hi = Math.max(c0, c1);
      const taken = regs.flatMap((r) => r.get(key) ?? []);
      const subs = subtract(lo, hi, taken).sort((m, n) => m[0] - n[0]);
      if (c0 > c1) subs.reverse();
      for (const [x, y] of subs) {
        const f = c0 <= c1 ? [x, y] : [y, x];
        pieces.push(horiz ? { a: { x: f[0], y: a.y }, b: { x: f[1], y: a.y } } : { a: { x: a.x, y: f[0] }, b: { x: a.x, y: f[1] } });
      }
      for (const r of regs) (r.get(key) ?? r.set(key, []).get(key)!).push([lo, hi]);
    }
    // Runs triés dans l'ordre du trajet (les morceaux d'un même segment sont déjà dans l'ordre).
    const runs: Pt[][] = [];
    for (const pc of pieces) {
      const run = runs[runs.length - 1], last = run?.[run.length - 1];
      if (last && Math.abs(last.x - pc.a.x) < 0.5 && Math.abs(last.y - pc.a.y) < 0.5) run.push(pc.b);
      else runs.push([pc.a, pc.b]);
    }
    // Tout est déjà tracé par d'autres liens du faisceau : on ne garde que l'entrée dans la cible (la flèche).
    out.set(e.id, runs.length ? runs : [e.pts.slice(-2)]);
  }
  return out;
}

/** Plus long run, puis milieu de son plus long segment. */
export function labelAnchorRuns(runs: Pt[][]): { x: number; y: number; axis: "x" | "y" } {
  const len = (r: Pt[]) => r.reduce((s, p, i) => (i ? s + Math.abs(p.x - r[i - 1].x) + Math.abs(p.y - r[i - 1].y) : s), 0);
  return labelAnchor(runs.reduce((a, b) => (len(b) > len(a) ? b : a)));
}
