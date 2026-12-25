// Test de bout en bout de la page Sauvegardes (Playwright, API simulée : voir mock/bmock.py). Variables : BASE, CAPTURES (avec « / » final), SCENARIO.
// Scénarios pilotés par l'environnement du mock : ROLE=viewer, ZBDOWN=1, BKDOWN=1, EMPTY=1 (le script lit SCENARIO : normal|viewer|outil|erreur|vide).
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'normal';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
// Mesure le contenu de la page (<main>) : la barre de navigation globale (App.tsx) déborde sur mobile, hors périmètre de cette page.
const noOverflow = (p) => p.evaluate(() => { const w = document.documentElement.clientWidth; return [...document.querySelectorAll('main, main *')].every((e) => { const r = e.getBoundingClientRect(); return r.width === 0 || r.right <= w + 1 || e.closest('svg'); }); });
const theme = (p, t) => p.evaluate((x) => { localStorage.setItem('deployer-theme', x); document.documentElement.setAttribute('data-theme', x); }, t);
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await b.newPage({ viewport: { width: 1440, height: 1000 }, deviceScaleFactor: 1 });
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.goto(BASE + '/sauvegardes'); await p.waitForTimeout(1500);
  if (SC === 'normal') {
    // 1. Accueil : état global + namespaces, aucun détail par ressource, aucun tableau
    chk('état global affiché', await p.getByRole('region', { name: 'État global' }).isVisible());
    chk('verdict', /échec|surveiller|sauvegardé/i.test(await p.getByRole('region', { name: 'État global' }).innerText()));
    const cards = p.locator('a[href*="?ns="]');
    chk('cartes de namespaces (≥ 3)', (await cards.count()) >= 3);
    chk('aucune ressource listée sur l\'accueil', (await p.locator('[data-job]').count()) === 0);
    chk('aucun <table>', (await p.locator('table').count()) === 0);
    chk('logos sur les cartes d\'accueil', (await cards.first().locator('img').count()) >= 1);
    chk('pas de débordement (accueil)', await noOverflow(p));
    await p.screenshot({ path: C + '19-sauvegardes-accueil-clair.png' });
    // 2. Historique de synchro
    await p.getByText(/Historique \(\d+\)/).click();
    chk('historique de synchronisation', (await p.getByText('simulation').count()) >= 1);
    await p.getByText(/Historique \(\d+\)/).click();
    // 3. Namespace : cartes de ressources, détail latéral
    await p.locator('a[href*="ns=silvain-eu-cloud-provider"]').click(); await p.waitForTimeout(500);
    chk('URL ?ns=', /[?&]ns=silvain-eu-cloud-provider/.test(p.url()));
    const res = p.locator('[data-job]');
    chk('lignes de sauvegarde (≥ 8)', (await res.count()) >= 8);
    chk('aucun <table> (namespace)', (await p.locator('table').count()) === 0);
    chk('regroupé par application (stack)', (await p.locator('main section[aria-label="Pelican"] [data-job]').count()) === 2);
    chk('une carte par ressource (moins de cartes que de jobs)', (await p.locator('main section[aria-label]:has([data-job])').count()) < (await res.count()));
    chk('carte de ressource : logo et nom', await p.locator('main section[aria-label="Pelican"] img').first().isVisible());
    chk('filtre : une ressource plusieurs jobs, outils mélangés', /Databasus/.test(await p.locator('main section[aria-label="Pelican"]').innerText()) && /Zerobyte/.test(await p.locator('main section[aria-label="Pelican"]').innerText()));
    chk('logos présents', (await p.locator('main section:has([data-job]) img').count()) >= 5);
    chk('les ressources en difficulté d\'abord', /Pelican|Garage|Keycloak|Warpgate|Healthcheck/i.test(await res.first().innerText()));
    chk('pas de débordement (namespace)', await noOverflow(p));
    await res.first().click(); await p.waitForTimeout(400);
    chk('détail latéral', await p.locator('aside[aria-label^="Détail"]').isVisible());
    chk('URL ?job=', /job=/.test(p.url()));
    await p.screenshot({ path: C + '19-sauvegardes-namespace-clair.png' });
    await p.getByRole('button', { name: 'Fermer le détail' }).click();
    // 4. Filtres
    await p.getByRole('button', { name: 'Fichiers', exact: true }).click(); await p.waitForTimeout(300);
    chk('filtre outil', (await res.allInnerTexts()).every((t) => /Zerobyte/.test(t)));
    await p.getByRole('button', { name: 'Tous', exact: true }).click();
    await p.getByLabel('Rechercher').fill('pelican'); await p.waitForTimeout(300);
    const hits = await res.allInnerTexts();
    chk('recherche', hits.length >= 1 && hits.length < 6 && hits.every((t) => /pelican/i.test(t)));
    await p.getByLabel('Rechercher').fill('');
    // 5. Retour accueil puis synchro simulation → appliquer
    await p.getByRole('link', { name: /Tous les namespaces/ }).click(); await p.waitForTimeout(300);
    chk('retour à l\'accueil', (await p.locator('a[href*="?ns="]').count()) >= 3);
    await p.getByRole('button', { name: 'Synchroniser' }).click(); await p.waitForTimeout(600);
    chk('simulation lancée à l\'ouverture', await p.getByText('Simulation de la synchronisation').isVisible());
    await p.waitForTimeout(4200);
    chk('plan affiché (créations/orphelins)', (await p.getByText('Orphelin').count()) > 0);
    chk('« Appliquer » proposé après relecture', await p.getByRole('button', { name: /Appliquer/ }).isVisible());
    await p.screenshot({ path: C + '19-sauvegardes-simulation-clair.png' });
    await p.getByRole('button', { name: /Appliquer/ }).click(); await p.waitForTimeout(4200);
    chk('synchro appliquée', await p.getByText('Synchronisation appliquée').isVisible());
    await p.getByRole('button', { name: 'Fermer', exact: true }).first().click();
    // 6. Thème sombre : accueil et namespace
    await theme(p, 'dark'); await p.reload(); await p.waitForTimeout(1200);
    chk('thème sombre appliqué', (await p.evaluate(() => document.documentElement.getAttribute('data-theme'))) === 'dark');
    chk('fond sombre (accueil)', await p.evaluate(() => { const [r, g, bl] = getComputedStyle(document.body).backgroundColor.match(/\d+/g).map(Number); return (r + g + bl) / 3 < 100; }));
    chk('cartes lisibles en sombre', await p.locator('a[href*="?ns="]').first().isVisible());
    await p.screenshot({ path: C + '19-sauvegardes-accueil-sombre.png' });
    await p.goto(BASE + '/sauvegardes?ns=silvain-eu-cloud-provider'); await p.waitForTimeout(1200);
    chk('ressources en sombre', (await p.locator('[data-job]').count()) >= 8);
    chk('aucun <table> (sombre)', (await p.locator('table').count()) === 0);
    await p.locator('[data-job]').first().click(); await p.waitForTimeout(400);
    await p.screenshot({ path: C + '19-sauvegardes-namespace-sombre.png' });
    // 7. Mobile 390
    for (const t of ['light', 'dark']) {
      await theme(p, t);
      await p.setViewportSize({ width: 390, height: 844 });
      await p.goto(BASE + '/sauvegardes'); await p.waitForTimeout(1200);
      chk(`mobile ${t} : pas de débordement (accueil)`, await noOverflow(p));
      await p.screenshot({ path: C + `19-sauvegardes-accueil-mobile-${t}.png`, fullPage: true });
      await p.goto(BASE + '/sauvegardes?ns=silvain-eu-cloud-provider'); await p.waitForTimeout(1200);
      chk(`mobile ${t} : pas de débordement (namespace)`, await noOverflow(p));
      await p.screenshot({ path: C + `19-sauvegardes-namespace-mobile-${t}.png`, fullPage: true });
    }
  } else if (SC === 'viewer') {
    chk('bouton désactivé pour viewer', await p.getByRole('button', { name: 'Synchroniser' }).isDisabled());
    chk('explication affichée', await p.getByText(/rôle operator/).first().isVisible());
    await p.screenshot({ path: C + '19-sauvegardes-viewer.png' });
  } else if (SC === 'outil') {
    chk('alerte outil injoignable', await p.getByText(/injoignable/).first().isVisible());
    chk('namespaces toujours listés', (await p.locator('a[href*="?ns="]').count()) >= 3);
    await p.screenshot({ path: C + '19-sauvegardes-outil-injoignable.png' });
  } else if (SC === 'erreur') {
    chk('erreur API sans crash', await p.getByRole('alert').isVisible());
    await p.screenshot({ path: C + '19-sauvegardes-erreur.png' });
  } else if (SC === 'vide') {
    chk('état vide', await p.getByText('Aucun job de sauvegarde').isVisible());
    await p.screenshot({ path: C + '19-sauvegardes-vide.png' });
  }
  console.log(ok ? 'TOUT OK' : 'ECHEC'); await b.close(); process.exit(ok ? 0 : 1);
})();
