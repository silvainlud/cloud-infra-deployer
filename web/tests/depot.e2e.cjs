// Fraîcheur du clone cloud-infra : puce (SHA, âge), bandeau « données périmées », bouton « Synchroniser maintenant » (opérateur).
// API simulée : python3 web/tests/mock/dmock.py 8765 [frais|perime|sans-synchro|viewer] ; variables : BASE, CAPTURES, SCENARIO.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'frais';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 700 }, colorScheme: 'dark' })).newPage();
  // la page d'exécution n'est pas simulée par ce mock : ses erreurs ne comptent pas.
  p.on('pageerror', (e) => { if (/\/runs\//.test(p.url())) return; console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/'); await p.waitForTimeout(900);
  chk('SHA court affiché', (await p.getByTestId('depot-sha').innerText()) === 'e54139c');
  chk('âge lisible', /il y a (4|3) min|il y a 3 h/.test(await p.getByTestId('depot-age').innerText()));
  chk('bandeau périmé : ' + (SC === 'perime' ? 'présent' : 'absent'), (await p.getByTestId('depot-perime').count()) === (SC === 'perime' ? 1 : 0));
  if (SC === 'perime') chk('bandeau fondé sur la synchronisation', /dernière synchronisation/.test(await p.getByTestId('depot-perime').innerText()));
  else chk('âge de synchro malgré un commit vieux de 3 jours', !(await p.getByTestId('depot-perime').count()));
  const btn = p.getByTestId('depot-sync');
  if (SC === 'sans-synchro' || SC === 'viewer') {
    chk('bouton désactivé', await btn.isDisabled());
    const tip = await btn.locator('xpath=..').getAttribute('data-tip');
    chk('explication en info-bulle', SC === 'viewer' ? /opérateur/.test(tip) : /DEPLOYER_REPO_GIT_URL/.test(tip));
  } else {
    chk('bouton actif', await btn.isEnabled());
    await btn.click(); await p.waitForTimeout(500);
    chk('demande envoyée (POST avec en-tête)', (await (await p.request.get(BASE + '/_calls')).json()).n === 1);
    chk('redirigé vers l\'exécution', /\/runs\/run-depot-1$/.test(p.url()));
  }
  await p.screenshot({ path: C + 'depot-' + SC + '.png' });
  await b.close(); process.exit(ok ? 0 : 1);
})();
