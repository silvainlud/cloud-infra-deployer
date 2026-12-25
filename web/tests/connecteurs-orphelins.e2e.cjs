// Aucun connecteur sans lien : à chaque niveau et avec chaque filtre de type masqué, tout connecteur affiché a au moins un lien dessiné. Variables : BASE, THEME, CAPTURES.
const { chromium } = require(process.env.PW || 'playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765', C = process.env.CAPTURES || '', theme = process.env.THEME || 'light';
let fails = 0; const chk = (n, ok, x = '') => { console.log((ok ? 'OK  ' : 'KO  ') + n + (ok ? '' : ' ' + x)); if (!ok) fails++; };
(async () => {
  const b = await chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await b.newPage({ viewport: { width: 1600, height: 1000 }, colorScheme: theme });
  await p.goto(BASE + '/diagramme'); await p.waitForTimeout(1800);
  const orphans = () => p.evaluate(() => {
    const ids = [...document.querySelectorAll('.react-flow__edge')].map((e) => e.getAttribute('data-id') || '');
    const chips = [...document.querySelectorAll('.react-flow__node-port')].map((n) => n.getAttribute('data-id'));
    return { chips: chips.length, orphans: chips.filter((c) => !ids.some((i) => i.includes(`${c}>`) || i.includes(`>${c}:`))) };
  });
  const check = async (label) => { const r = await orphans(); chk(`${label} : ${r.chips} connecteurs, aucun orphelin`, r.orphans.length === 0, r.orphans.slice(0, 4).join(', ')); };
  await p.getByRole('button', { name: 'Légende & filtres' }).click();
  for (const level of ['Stacks', 'Conteneurs']) {
    await p.getByRole('button', { name: level, exact: true }).click(); await p.waitForTimeout(2000);
    await check(level);
    for (const lab of ['Public (Traefik)', 'Tailnet (Headscale)', 'Réseau Docker local', 'SSO (Keycloak)']) {
      const cb = p.locator('label', { hasText: lab }).locator('input'); await cb.uncheck(); await p.waitForTimeout(1500);
      await check(`${level}, sans ${lab}`);
      await cb.check(); await p.waitForTimeout(800);
    }
    const logs = p.locator('label', { hasText: 'Logs (Dozzle)' }).locator('input'); await logs.uncheck(); await p.waitForTimeout(1500); await check(`${level}, sans logs`); await logs.check(); await p.waitForTimeout(800);
  }
  if (C) { await p.getByRole('button', { name: 'Stacks', exact: true }).click(); await p.waitForTimeout(1800); await p.screenshot({ path: `${C}24-sans-orphelins-Stacks-${theme}.png` }); }
  // SSO : type de lien dédié (violet), animé
  await p.getByRole('button', { name: 'Stacks', exact: true }).click(); await p.waitForTimeout(1500);
  const sso = await p.evaluate(() => [...document.querySelectorAll('.react-flow__edge')].filter((e) => /:sso$/.test(e.getAttribute('data-id') || '')).length);
  chk('liens de type SSO présents', sso > 0, String(sso));
  await b.close(); console.log(fails ? 'ECHEC' : 'TOUT OK'); process.exit(fails ? 1 : 0);
})();
