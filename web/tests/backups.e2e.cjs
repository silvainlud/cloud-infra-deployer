// Test de bout en bout de la page Sauvegardes (Playwright, API simulée : voir bmock.py). Variables : BASE, CAPTURES.
// Scénarios pilotés par l'environnement du mock (ROLE=viewer, ZBDOWN=1, HCDOWN=1, BKDOWN=1, EMPTY=1) : le script les lit via SCENARIO.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'normal';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await b.newPage({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 2 });
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.goto(BASE + '/sauvegardes'); await p.waitForTimeout(1500);
  if (SC === 'normal') {
    const rows = p.locator('tbody tr');
    chk('jobs listés', (await rows.count()) >= 10);
    chk('les problèmes d\'abord', /Riftbound|Pelican|Garage|Keycloak/.test(await rows.first().innerText()));
    await p.screenshot({ path: C + '18-sauvegardes-liste.png' });
    await rows.first().click(); await p.waitForTimeout(500);
    chk('panneau de détail', await p.locator('aside[aria-label^="Détail"]').isVisible());
    await p.screenshot({ path: C + '18-sauvegardes-detail.png' });
    await p.getByRole('button', { name: 'Zerobyte', exact: true }).click(); await p.waitForTimeout(300);
    chk('filtre outil', (await p.locator('tbody tr').allInnerTexts()).every((t) => /Zerobyte/.test(t)));
    await p.getByRole('button', { name: 'Tous', exact: true }).click();
    await p.getByLabel('Rechercher').fill('immich'); await p.waitForTimeout(300);
    const hits = await p.locator('tbody tr').allInnerTexts();
    chk('recherche', hits.length >= 1 && hits.length < 6 && hits.every((t) => /immich/i.test(t)));
    await p.getByLabel('Rechercher').fill('');
    await p.getByRole('button', { name: 'Synchroniser' }).click(); await p.waitForTimeout(600);
    chk('simulation lancée à l\'ouverture', await p.getByText('Simulation').first().isVisible());
    await p.waitForTimeout(4200);
    chk('plan affiché (créations/suppressions)', (await p.getByText('Suppression').count()) > 0);
    chk('« Appliquer » proposé après relecture', await p.getByRole('button', { name: /Appliquer/ }).isVisible());
    await p.screenshot({ path: C + '18-sauvegardes-simulation.png' });
    await p.getByRole('button', { name: /Appliquer/ }).click(); await p.waitForTimeout(4200);
    chk('synchro appliquée', await p.getByText('Synchronisation appliquée').isVisible());
    await p.getByRole('button', { name: 'Fermer', exact: true }).first().click();
  } else if (SC === 'viewer') {
    chk('bouton désactivé pour viewer', await p.getByRole('button', { name: 'Synchroniser' }).isDisabled());
    chk('explication affichée', await p.getByText('rôle operator').first().isVisible());
    await p.screenshot({ path: C + '18-sauvegardes-viewer.png' });
  } else if (SC === 'outil') {
    chk('alerte outil injoignable', await p.getByText(/injoignable/).first().isVisible());
    chk('page toujours listée', (await p.locator('tbody tr').count()) >= 10);
    await p.screenshot({ path: C + '18-sauvegardes-outil-injoignable.png' });
  } else if (SC === 'erreur') {
    chk('erreur API sans crash', await p.getByRole('alert').isVisible());
    await p.screenshot({ path: C + '18-sauvegardes-erreur.png' });
  } else if (SC === 'vide') {
    chk('état vide', await p.getByText('Aucun job de sauvegarde').isVisible());
    await p.screenshot({ path: C + '18-sauvegardes-vide.png' });
  }
  console.log(ok ? 'TOUT OK' : 'ECHEC'); await b.close(); process.exit(ok ? 0 : 1);
})();
