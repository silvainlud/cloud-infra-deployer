// Verrou de déploiement : détenteur affiché (page Applications et exécution), bouton « Débloquer » avec confirmation (tâche tracée),
// état « interrompue » et « reprise en attente ». API simulée : python3 web/tests/mock/amock.py 8767 verrou|verrou-lecteur ; variables : BASE, CAPTURES, SCENARIO.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8767';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'verrou';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark' })).newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/applications'); await p.waitForTimeout(700);
  const card = p.getByTestId('app-api-prod');
  chk('détenteur du verrou affiché', /tient le verrou/.test(await card.getByTestId('verrou').innerText()));
  chk('lien vers la tâche détentrice', (await card.getByTestId('verrou-tache').getAttribute('href')) === '/runs/run-tient');
  chk('changement de version désactivé tant que le verrou est posé', await card.getByTestId('changer-api-prod').isDisabled());
  chk('autre application sans verrou', (await p.getByTestId('app-web-prod').getByTestId('verrou').count()) === 0);
  await p.screenshot({ path: C + 'verrou-applications.png' });
  const unlock = card.getByTestId('debloquer-api-prod');
  if (SC === 'verrou-lecteur') {
    chk('« Débloquer » désactivé pour un lecteur', await unlock.isDisabled());
    await b.close(); process.exit(ok ? 0 : 1);
  }
  chk('« Débloquer » actif pour un opérateur', await unlock.isEnabled());
  await unlock.click(); await p.waitForTimeout(300);
  const dlg = p.getByTestId('dialogue-debloquer-api-prod');
  chk('confirmation demandée avant de débloquer', /la tâche run-tient/.test(await dlg.innerText()));
  chk('aucune tâche lancée avant la confirmation', (await (await p.request.get(BASE + '/_calls')).json()).length === 0);
  await p.screenshot({ path: C + 'verrou-confirmation.png' });
  await dlg.getByTestId('confirmer-deblocage').click(); await p.waitForTimeout(600);
  const calls = await (await p.request.get(BASE + '/_calls')).json();
  chk('tâche deblocage-ressource créée', calls.length === 1 && calls[0].pipeline === 'deblocage-ressource' && calls[0].params.ressource === 'api-prod');
  chk('redirection vers l\'exécution du déblocage', new URL(p.url()).pathname === '/runs/run-20260102-000000-000');

  await p.goto(BASE + '/runs/run-tient'); await p.waitForTimeout(600);
  chk('exécution : avis « tient le verrou » et bouton', /tient le verrou de api-prod/.test(await p.getByTestId('avis-verrou').innerText()) && (await p.getByTestId('debloquer-api-prod').count()) === 1);
  await p.screenshot({ path: C + 'verrou-execution.png' });
  await p.goto(BASE + '/runs/run-reprise'); await p.waitForTimeout(600);
  chk('exécution en attente de reprise : badge et avis', (await p.getByTestId('statut-reprise').count()) === 1 && /version attendue/.test(await p.getByTestId('avis-reprise').innerText()));
  chk('pas de bouton Débloquer sur une tâche en attente de reprise', (await p.getByTestId('avis-verrou').count()) === 0);
  await p.screenshot({ path: C + 'reprise-en-attente.png' });
  await p.goto(BASE + '/runs/run-interrompue'); await p.waitForTimeout(600);
  chk('exécution interrompue : badge et cause', /Interrompue/.test(await p.locator('.badge').first().innerText()) && /manuellement par Ludwig/.test(await p.getByTestId('avis-interrompue').innerText()));
  await p.screenshot({ path: C + 'tache-interrompue.png' });
  await b.close(); process.exit(ok ? 0 : 1);
})();
