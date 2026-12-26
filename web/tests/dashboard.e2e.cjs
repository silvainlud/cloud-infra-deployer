// Tableau de bord : liste des tâches (GET /api/tasks = { taches }) et résistance aux réponses inattendues (erreur, mauvaise forme).
// API simulée : python3 web/tests/mock/mock.py 8765 [RUNSERR=erreur|forme] ; variables : BASE.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const MODE = process.env.RUNSERR || '';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1280, height: 900 } })).newPage();
  const errs = []; p.on('pageerror', (e) => errs.push(e.message));
  await p.goto(BASE + '/'); await p.waitForTimeout(1200);
  chk('aucune exception JavaScript', errs.length === 0);
  chk('la page ne plante pas (pas de filet d\'erreur)', (await p.getByTestId('erreur-affichage').count()) === 0);
  chk('barre de navigation toujours là', (await p.locator('nav, .navbar').count()) > 0);
  chk('pipelines affichés', (await p.locator('.card-title').count()) > 0);
  if (MODE) {
    chk('erreur explicite sur les exécutions', await p.getByTestId('erreur-executions').isVisible());
  } else {
    chk('exécutions listées', (await p.locator('tbody tr').count()) === 5);
    chk('pas d\'erreur affichée', (await p.getByTestId('erreur-executions').count()) === 0);
  }
  await b.close(); process.exit(ok ? 0 : 1);
})();
