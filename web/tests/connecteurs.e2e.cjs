// Garde-fou des connecteurs du diagramme (Playwright) : aucun lien intérieur ne franchit le cadre d'une stack sans passer par un connecteur,
// aucun lien ne traverse une carte, aucune poignée ni flèche ne se chevauche. Variables : BASE, LEVEL (Stacks|Conteneurs), OPEN (stacks dépliées, séparées par des virgules),
// THEME (light|dark), CAPTURES (dossier, avec « / » final ; sinon pas de capture). Code de sortie 1 si une règle est violée.
const { chromium } = require(process.env.PW || 'playwright-core');
const C = process.env.CAPTURES || '';
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
(async () => {
  const b = await chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const theme = process.env.THEME || 'light', level = process.env.LEVEL || 'Stacks', open = process.env.OPEN, tag = process.env.TAG || 'apres';
  const p = await b.newPage({ viewport: { width: 1600, height: 1000 }, colorScheme: theme });
  const errs = []; p.on('pageerror', e => errs.push(e.message));
  await p.goto(BASE + '/diagramme' + (process.env.URLQ || '')); await p.waitForTimeout(2200);
  if (level !== 'Stacks') { await p.getByRole('button', { name: level, exact: true }).click(); await p.waitForTimeout(2200); }
  if (open) for (const id of open.split(',')) {
    await p.evaluate(async (id) => {
      const el = document.querySelector(`[data-id="${id}"]`); const bb = el.getBoundingClientRect(); const x = bb.x + bb.width / 2, y = bb.y + bb.height / 2;
      const fire = (t, d) => (document.elementFromPoint(x, y) || el).dispatchEvent(new MouseEvent(t, { bubbles: true, clientX: x, clientY: y, detail: d, view: window }));
      fire('mousedown', 1); fire('mouseup', 1); fire('click', 1); await new Promise(r => setTimeout(r, 40)); fire('mousedown', 2); fire('mouseup', 2); fire('click', 2);
    }, id); await p.waitForTimeout(1800);
  }
  const r = await p.evaluate(() => {
    const rect = (n) => { const m = /translate\(([-\d.]+)px,\s*([-\d.]+)px\)/.exec(n.style.transform); return { id: n.dataset.id, x: +m[1], y: +m[2], w: parseFloat(n.style.width), h: parseFloat(n.style.height) }; };
    const typ = (n) => n.className.match(/react-flow__node-(\w+)/)[1];
    const all = [...document.querySelectorAll('.react-flow__node')].map((n) => ({ ...rect(n), t: typ(n) }));
    const byId = new Map(all.map((n) => [n.id, n]));
    const chips = all.filter((n) => n.t === 'port');
    let chipOverlap = 0; for (let i = 0; i < chips.length; i++) for (let j = i + 1; j < chips.length; j++) { const a = chips[i], c = chips[j]; if (a.x < c.x + c.w - 0.5 && c.x < a.x + a.w - 0.5 && a.y < c.y + c.h - 0.5 && c.y < a.y + a.h - 0.5) chipOverlap++; }
    const byType = {}; for (const c of chips) { const k = c.id.split(':').slice(2).join(':'); byType[k] = (byType[k] || 0) + 1; }
    const cards = all.filter((n) => ['stack', 'traefik', 'host', 'external', 'container'].includes(n.t));
    const bad = [], badFrame = [], noPort = [], stackedPts = [];
    const ends = [];
    for (const g of document.querySelectorAll('.react-flow__edge')) {
      const id = g.getAttribute('data-id') || ''; const m = /^e\d+:(.+)>(.+):(public|tailnet|local)$/.exec(id); if (!m) continue;
      const [, s, t] = m; const path = g.querySelector('path.react-flow__edge-path'); if (!path) continue;
      const L = path.getTotalLength(); let hit = null;
      for (let d = 16; d < L - 16 && !hit; d += 5) { const pt = path.getPointAtLength(d); const n = cards.find((n) => n.id !== s && n.id !== t && pt.x > n.x + 2 && pt.x < n.x + n.w - 2 && pt.y > n.y + 2 && pt.y < n.y + n.h - 2); if (n) hit = n.id; }
      if (hit) bad.push(`${s} -> ${t} traverse ${hit}`);
      // Règle des connecteurs : un conteneur n'est relié qu'à un conteneur de sa stack ou au port de sa stack.
      const stackOf = (x) => x.startsWith('port:') ? x.split(':')[1] : (byId.get(x) && byId.get(x).t === 'container' ? x.split('/').slice(0, 2).join('/') : null);
      for (const [a, o] of [[s, t], [t, s]]) if (byId.get(a) && byId.get(a).t === 'container') {
        const so = stackOf(a), oo = stackOf(o);
        if (so !== oo || (o.startsWith('port:') === false && byId.get(o).t !== 'container')) noPort.push(`${a} <-> ${o}`);
        // tracé intérieur : reste dans le cadre de sa stack
        if (o.startsWith('port:')) {
          const frame = byId.get(`overlay:${so}`) || byId.get(so);
          if (frame) for (let d = 0; d < L; d += 5) { const pt = path.getPointAtLength(d); if (pt.x < frame.x - 12 || pt.x > frame.x + frame.w + 12 || pt.y < frame.y - 12 || pt.y > frame.y + frame.h + 12) { badFrame.push(`${a} -> ${o} sort du cadre`); break; } }
        }
      }
      if (g.classList.contains('active') || path.classList.contains('active')) continue;
      if (path.getAttribute('marker-end')) { const q = path.getPointAtLength(L); ends.push([id, q.x, q.y]); }
    }
    let stacked = 0; for (let i = 0; i < ends.length; i++) for (let j = i + 1; j < ends.length; j++) if (Math.hypot(ends[i][1] - ends[j][1], ends[i][2] - ends[j][2]) < 2) stacked++;
    // tronçons superposés
    const map = new Map(); let edges = 0;
    for (const g of document.querySelectorAll('.react-flow__edge')) { const path = g.querySelector('path.react-flow__edge-path'); if (!path) continue; edges++; if (g.classList.contains('active') || path.classList.contains('active')) continue; const id = g.getAttribute('data-id'); const L = path.getTotalLength(); let prev = path.getPointAtLength(0); for (let d = 4; d < L; d += 4) { const pt = path.getPointAtLength(d); if (d < 26 || d > L - 26) { prev = pt; continue; } const o = Math.abs(pt.x - prev.x) > Math.abs(pt.y - prev.y) ? 'h' : 'v'; const key = o + ':' + Math.round(pt.x / 3) + ':' + Math.round(pt.y / 3); (map.get(key) || map.set(key, new Set()).get(key)).add(id); prev = pt; } }
    let sup = 0; const supEx = new Set(); for (const [k, ids] of map.values ? map.entries() : []) if (ids.size > 1) { sup += 4; if (supEx.size < 400) supEx.add(k + ' ' + [...ids].join(' | ')); }
    const L = [...document.querySelectorAll('.react-flow__edge-textwrapper, .edge-trunk')].map((e) => e.getBoundingClientRect()).filter((r) => r.width > 0);
    const chipR = [...document.querySelectorAll('[data-port]')].map((e) => e.getBoundingClientRect()); let pillChip = 0; for (const a of L) for (const c of chipR) if (a.x < c.x + c.width && a.x + a.width > c.x && a.y < c.y + c.height && a.y + a.height > c.y) pillChip++;
    let pill = 0; for (let i = 0; i < L.length; i++) for (let j = i + 1; j < L.length; j++) { const a = L[i], c = L[j]; if (a.x < c.x + c.width && a.x + a.width > c.x && a.y < c.y + c.height && a.y + a.height > c.y) pill++; }
    return { liens: edges, chips: chips.length, chipsParType: byType, chevauchementsChips: chipOverlap, liensTraversantUneCarte: bad.length, exemplesTraversants: bad.slice(0, 5), liensIntSansConnecteur: noPort.length, exemplesSansConnecteur: noPort.slice(0, 5), liensIntHorsCadre: badFrame.length, exemplesHorsCadre: badFrame.slice(0, 5), flechesEmpilees: stacked, longueurSuperposee: sup, exemplesSup: [...supEx], pastillesChevauchees: pill, pastillesSurPoignees: pillChip };
  });
  console.log(JSON.stringify({ level, open, theme, ...r, erreurs: errs.slice(0, 3) }, null, 1));
  if (C) await p.screenshot({ path: `${C}20-${tag}-${level}${open ? '-ouvert' : ''}-${theme}.png` });
  await b.close();
  const bad = ['liensTraversantUneCarte', 'liensIntSansConnecteur', 'liensIntHorsCadre', 'chevauchementsChips', 'flechesEmpilees', 'pastillesSurPoignees'].filter((k) => r[k] > 0);
  console.log(bad.length ? 'ECHEC : ' + bad.join(', ') : 'OK : règles des connecteurs respectées');
  process.exit(bad.length ? 1 : 0);
})();
