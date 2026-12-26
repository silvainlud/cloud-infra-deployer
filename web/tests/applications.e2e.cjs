// Page Applications : liste, droits, changement de version (dialogue, contrôle du motif, tâche créée puis redirection vers l'exécution).
// API simulée : python3 web/tests/mock/amock.py 8766 [operateur|lecteur|inactif|refus] ; variables : BASE, CAPTURES, SCENARIO.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8766';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'operateur';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 800 }, colorScheme: 'dark' })).newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/applications'); await p.waitForTimeout(700);
  chk('entrée « Applications » dans la navigation', (await p.getByRole('navigation', { name: 'Principal' }).getByRole('link', { name: 'Applications' }).count()) === 1);
  if (SC === 'inactif') {
    chk('message sans ressources.yaml', (await p.getByTestId('applications-inactives').count()) === 1);
    chk('raison affichée', /ressources\.yaml est absent/.test(await p.getByTestId('applications-inactives').innerText()));
    await p.screenshot({ path: C + 'applications-inactif.png' }); await b.close(); process.exit(ok ? 0 : 1);
  }
  chk('deux applications', (await p.locator('[data-testid^="app-"]').count()) === 2);
  chk('version actuelle lue', (await p.getByTestId('app-api-prod').getByTestId('valeur-courante').innerText()) === '1.4.1');
  chk('lecture Coolify en échec signalée', /HTTP 401/.test(await p.getByTestId('app-web-prod').innerText()));
  chk('lien vers l\'exécution précédente', (await p.getByTestId('app-api-prod').getByRole('link', { name: 'exécution' }).getAttribute('href')) === '/runs/run-20260101-000001-000');
  chk('état Coolify repris du diagramme', (await p.getByTestId('app-api-prod').getByTestId('etat').getAttribute('data-state')) === 'running');
  chk('lien vers la stack du diagramme', (await p.getByTestId('app-api-prod').getByTestId('lien-diagramme').getAttribute('href')) === '/diagramme?focus=project%2Fapi');
  chk('application sans stack reliée : pas de lien diagramme', (await p.getByTestId('app-web-prod').getByTestId('lien-diagramme').count()) === 0);
  const btn = p.getByTestId('changer-api-prod');
  if (SC === 'lecteur') {
    chk('bouton désactivé pour un lecteur', await btn.isDisabled());
    await p.screenshot({ path: C + 'applications-lecteur.png' }); await b.close(); process.exit(ok ? 0 : 1);
  }
  chk('bouton actif pour un opérateur', await btn.isEnabled());
  await btn.click(); await p.waitForTimeout(300);
  const dlg = p.getByTestId('dialogue-api-prod');
  const input = dlg.getByTestId('nouvelle-valeur'), go = dlg.getByTestId('confirmer-deploiement');
  chk('déploiement impossible sans valeur', await go.isDisabled());
  await input.fill('latest');
  chk('valeur hors motif refusée avant l\'envoi', (await go.isDisabled()) && (await input.getAttribute('aria-invalid')) === 'true');
  await input.fill('1.5.0');
  chk('valeur conforme acceptée', await go.isEnabled());
  await p.screenshot({ path: C + 'applications-dialogue-' + SC + '.png' });
  await go.click(); await p.waitForTimeout(600);
  if (SC === 'refus') {
    chk('refus du serveur affiché dans le dialogue', /ne respecte pas le motif/.test(await dlg.getByTestId('erreur-deploiement').innerText()));
    await p.screenshot({ path: C + 'applications-refus.png' });
  } else {
    const calls = await (await p.request.get(BASE + '/_calls')).json();
    chk('tâche créée via POST /api/tasks', calls.length === 1 && calls[0].pipeline === 'deploiement-application' && calls[0].params.ressource === 'api-prod' && calls[0].params.valeur === '1.5.0');
    chk('redirection vers l\'exécution', new URL(p.url()).pathname === '/runs/run-20260102-000000-000');
  }
  await b.close(); process.exit(ok ? 0 : 1);
})();
