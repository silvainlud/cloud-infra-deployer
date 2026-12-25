// Le sens des liens se lit au mouvement, sans pointe de flèche (Playwright). Variables : BASE, LEVEL, THEME, CAPTURES (avec « / » final).
const { chromium } = require(process.env.PW || 'playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765', C = process.env.CAPTURES || '', level = process.env.LEVEL || 'Stacks';
let fails = 0; const chk = (n, ok, x = '') => { console.log((ok ? 'OK  ' : 'KO  ') + n + (ok ? '' : ' ' + x)); if (!ok) fails++; };
(async () => {
  const b = await chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await b.newPage({ viewport: { width: 1600, height: 1000 }, colorScheme: process.env.THEME || 'light' });
  await p.goto(BASE + '/diagramme'); await p.waitForTimeout(1800);
  if (level !== 'Stacks') { await p.getByRole('button', { name: level, exact: true }).click(); await p.waitForTimeout(2200); }
  chk('aucune pointe de flèche (marker) dans le DOM', await p.evaluate(() => !document.querySelector('marker, [marker-end], [marker-start]')));
  const n = await p.evaluate(() => document.querySelectorAll('.flow-dots').length);
  chk('points animés présents et en nombre raisonnable', n > 0 && n < 400, String(n));
  // Mouvement effectif : le décalage des tirets change entre deux instants.
  const off = () => p.evaluate(() => { const e = [...document.querySelectorAll('.flow-dots')].find((x) => getComputedStyle(x).display !== 'none'); return parseFloat(getComputedStyle(e).strokeDashoffset); });
  const o1 = await off(); await p.waitForTimeout(350); const o2 = await off();
  chk('les points avancent (dashoffset change)', o1 !== o2, `${o1} ${o2}`);
  // Fluidité
  const fps = await p.evaluate(() => new Promise((r) => { let f = 0; const t0 = performance.now(); const t = () => { f++; performance.now() - t0 < 2000 ? requestAnimationFrame(t) : r(f / 2); }; requestAnimationFrame(t); }));
  console.log('i/s ≈', fps); chk('fluidité ≥ 20 i/s', fps >= 20, String(fps));
  // Mouvement réduit : plus d'animation
  await p.emulateMedia({ reducedMotion: 'reduce' }); await p.waitForTimeout(300);
  chk('mouvement réduit : animation coupée', await p.evaluate(() => getComputedStyle(document.querySelector('.flow-dots')).animationName === 'none'));
  await p.emulateMedia({ reducedMotion: 'no-preference' });
  if (C) { await p.screenshot({ path: `${C}23-mouvement-${level}-${process.env.THEME || 'light'}-a.png` }); await p.waitForTimeout(500); await p.screenshot({ path: `${C}23-mouvement-${level}-${process.env.THEME || 'light'}-b.png` }); }
  await b.close(); console.log(fails ? 'ECHEC' : 'TOUT OK'); process.exit(fails ? 1 : 0);
})();
