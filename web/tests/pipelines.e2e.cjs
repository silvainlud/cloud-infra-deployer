// Page Pipelines : liste des pipelines existantes (sortie du tableau de bord), lancement, entrées obligatoires, lien vers l'historique filtré.
// API simulée : python3 web/tests/mock/mock.py 8765 ; variables : BASE, CAPTURES.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 1000 }, colorScheme: 'dark' })).newPage();
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  const errs = []; p.on('pageerror', (e) => errs.push(e.message));
  await p.goto(BASE + '/pipelines'); await p.waitForTimeout(1200);
  chk('entrée de navbar active', (await p.locator('nav[aria-label=Principal] a[aria-label=Pipelines]').getAttribute('class')).includes('border-primary'));
  chk('titre « Pipelines »', /^Pipelines$/.test(await p.locator('h1').first().innerText()));
  chk('3 cartes lançables + 1 à entrées obligatoires', (await p.locator('.card-title').count()) === 4);
  chk('section des pipelines à entrées obligatoires', await p.getByTestId('pipelines-a-entrees').isVisible());
  chk('pas de bouton Lancer sur une pipeline à entrées obligatoires', (await p.getByTestId('pipelines-a-entrees').getByRole('button', { name: /Lancer/ }).count()) === 0);
  await p.getByTestId('historique-coherence').click(); await p.waitForTimeout(800);
  chk('« Historique » ouvre les exécutions filtrées', /\/executions\?pipeline=coherence/.test(p.url()));
  chk('… et ne liste que cette pipeline', (await p.locator('[data-testid=ligne-execution]').evaluateAll((r) => r.length > 0 && r.every((x) => x.innerText.includes('coherence')))));
  chk('aucune exception JavaScript', errs.length === 0);
  await b.close(); process.exit(ok ? 0 : 1);
})();
