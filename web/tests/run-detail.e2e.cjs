// Détail d'une exécution : onglets Synthèse (cartes, bilan, liens), Flow (React Flow, sous-flux par namespace, panneau d'étape) et Logs.
// API simulée : python3 web/tests/mock/mock.py 8765 ; variables : BASE, CAPTURES (avec « / » final).
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 1000 }, colorScheme: 'dark' })).newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/runs/run-sync'); await p.waitForTimeout(1200);
  chk('synthèse par défaut', await p.getByTestId('synthese').isVisible());
  chk('bilan chiffré', await p.getByTestId('bilan').isVisible());
  chk('éléments en cartes, pas de tableau', (await p.locator('[data-testid=carte-element]').count()) === 11 && (await p.locator('table').count()) === 0);
  chk('échecs avant les avertissements', (await p.locator('[data-testid^=groupe-]').first().getAttribute('data-testid')) === 'groupe-failed');
  chk('lien vers la ressource', (await p.getByRole('link', { name: 'Ouvrir dans Databasus' }).count()) > 0);
  await p.screenshot({ path: C + 'synthese.png', fullPage: true });
  await p.getByTestId('onglet-flow').click(); await p.waitForTimeout(1000);
  chk('un nœud par étape (11)', (await p.locator('[data-testid=noeud-etape]').count()) === 11);
  await p.locator('[data-testid=noeud-etape][data-status=failed]').first().click();
  chk('panneau latéral de l\'étape', await p.getByTestId('panneau-etape').isVisible());
  await p.screenshot({ path: C + 'flow.png', fullPage: true });
  await p.getByTestId('onglet-logs').click();
  chk('logs toujours consultables', await p.getByTestId('logs').isVisible());
  await b.close(); process.exit(ok ? 0 : 1);
})();
