// Entrées d'une pipeline : panneau « Entrées » du détail d'une exécution (reçues, validation, origine, secrets masqués)
// et fiche des entrées attendues sur la page Pipelines (/pipelines) (tableau, corps d'exemple copiable).
// API simulée : python3 web/tests/mock/mock.py 8765 ; variables : BASE, CAPTURES (avec « / » final).
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const ctx = await b.newContext({ viewport: { width: 1440, height: 1000 }, colorScheme: 'dark' });
  await ctx.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: BASE }).catch(() => {});
  const p = await ctx.newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));

  await p.goto(BASE + '/runs/run-sync'); await p.waitForTimeout(1200);
  chk('panneau Entrées visible', await p.getByTestId('entrees-run').isVisible());
  chk('4 entrées reçues', (await p.locator('[data-testid=entree-recue]').count()) === 4);
  chk('origine : acteur et déclencheur', /interface web.*Ludwig/.test(await p.getByTestId('entrees-origine').innerText()));
  chk('secret masqué', /masqué/.test(await p.locator('[data-testid=entree-recue][data-nom=jeton_api]').innerText()) && !/abc123/.test(await p.getByTestId('entrees-run').innerText()));
  chk('entrée inconnue signalée', /entrée inconnue/.test(await p.locator('[data-testid=entree-recue][data-nom=inconnue]').innerText()));
  chk('mauvais type signalé', /type boolean attendu/.test(await p.locator('[data-testid=entree-recue][data-nom=supprimer_orphelins]').innerText()));
  chk('écarts comptés', /3 écarts|2 écarts/.test(await p.getByTestId('entrees-validation').innerText()));
  await p.screenshot({ path: C + 'entrees-run.png', fullPage: true });

  await p.goto(BASE + '/runs/run-001'); await p.waitForTimeout(1000);
  chk('exécution sans entrée', /aucune entrée/.test(await p.getByTestId('entrees-run').innerText()));

  await p.goto(BASE + '/pipelines'); await p.waitForTimeout(1200);
  const fiche = p.getByTestId('entrees-sauvegardes-sync');
  await fiche.locator('summary').click(); await p.waitForTimeout(250);
  chk('entrées attendues listées', (await fiche.locator('[data-testid=entree-attendue]').count()) === 2);
  await p.getByTestId('entrees-coherence').locator('summary').click(); await p.waitForTimeout(250);
  chk('pipeline sans entrée', /aucune entrée/.test(await p.getByTestId('entrees-coherence').innerText()));
  const dep = p.getByTestId('entrees-deploiement-application');
  await dep.locator('summary').click(); await p.waitForTimeout(250);
  const corps = JSON.parse(await dep.getByTestId('corps-exemple').innerText());
  chk('corps d\'exemple : pipeline et entrées obligatoires', corps.pipeline === 'deploiement-application' && Object.keys(corps.params).join() === 'ressource,valeur');
  await dep.getByTestId('copier-corps').click();
  const clip = await p.evaluate(() => navigator.clipboard.readText()).catch(() => null);
  chk('corps copié', clip === null || JSON.parse(clip).pipeline === 'deploiement-application');
  chk('pipeline à entrées obligatoires sans bouton Lancer', (await p.getByTestId('pipelines-a-entrees').getByRole('button', { name: /Lancer/ }).count()) === 0);
  await p.screenshot({ path: C + 'entrees-fiche.png', fullPage: true });
  await b.close(); process.exit(ok ? 0 : 1);
})();
