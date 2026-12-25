// Test de bout en bout de l'onglet Confirmations (Playwright, API simulée : voir mock/cmock.py). Thème sombre.
// Variables : BASE, CAPTURES (avec « / » final), SCENARIO = normal | viewer | sans-jeton | echec-pr | vide
// (le mock se lance avec ROLE=viewer, NOTOKEN=1, FAILPR=1 ou EMPTY=1 selon le scénario).
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'normal';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
const noOverflow = (p) => p.evaluate(() => { const w = document.documentElement.clientWidth; return [...document.querySelectorAll('main, main *')].every((e) => { const r = e.getBoundingClientRect(); return r.width === 0 || r.right <= w + 1 || e.closest('svg') || e.closest('pre'); }); });
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const ctx = await b.newContext({ viewport: { width: 1440, height: 1000 }, deviceScaleFactor: 1, colorScheme: 'dark' });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/confirmations'); await p.waitForTimeout(1200);
  chk('thème sombre', (await p.evaluate(() => document.documentElement.getAttribute('data-theme'))) === 'dark');
  chk('entrée Conformité dans le menu (les confirmations y vivent)', await p.getByRole('link', { name: /Conformité/ }).isVisible());
  const cards = p.locator('[data-item]');
  const decide = (id, name) => p.locator(`[data-item="${id}"]`).getByRole('button', { name }).click();
  if (SC === 'vide') {
    chk('message « plus rien à confirmer »', await p.getByTestId('vide').isVisible());
    chk('aucune carte', (await cards.count()) === 0);
    chk('bouton désactivé (rien à proposer)', await p.getByTestId('proposer').isDisabled());
  } else {
    // 1. Cartes (pas de tableau), source et état
    chk('une carte par élément (6)', (await cards.count()) === 6);
    chk('aucun <table>', (await p.locator('table').count()) === 0);
    chk('source fichier:ligne', /diagrammes\/reseau\.yaml:129/.test(await cards.first().getByTestId('source').innerText()));
    chk('état « En attente » au départ', (await p.locator('[data-state="en_attente"]').count()) === 6);
    chk('extrait du flux affiché', /a_confirmer: true/.test(await cards.first().getByTestId('extrait').innerText()));
    chk('pas de débordement', await noOverflow(p));
    // 2. Filtres et recherche
    await p.getByRole('button', { name: /^Flux/ }).click();
    chk('filtre Flux (2)', (await cards.count()) === 2);
    await p.getByRole('button', { name: /^Mentions/ }).click();
    chk('filtre Mentions (4)', (await cards.count()) === 4);
    await p.getByRole('button', { name: /^Tous/ }).click();
    await p.getByLabel('Rechercher').fill('paperless');
    chk('recherche', (await cards.count()) === 1);
    await p.getByLabel('Rechercher').fill('');
    await p.screenshot({ path: C + '20-confirmations-attente-sombre.png' });
  }
  if (SC === 'normal' || SC === 'sans-jeton' || SC === 'echec-pr') {
    // 3. Décider : le brouillon s'accumule et l'aperçu apparaît
    const flux = 'flux:aa11bb22cc:0', note = 'mention:BACKUPS.md:44cc55dd66:0';
    await decide(flux, 'Confirmer'); await p.waitForTimeout(400);
    await decide(note, 'Infirmer'); await p.waitForTimeout(400);
    chk('carte confirmée', (await p.locator(`[data-item="${flux}"]`).getAttribute('data-state')) === 'confirme');
    chk('carte infirmée', (await p.locator(`[data-item="${note}"]`).getAttribute('data-state')) === 'infirme');
    chk('résumé du brouillon (2 à proposer)', /2 décisions à proposer/.test(await p.getByTestId('brouillon-resume').innerText()));
    chk('aperçu du diff (fichiers modifiés)', (await p.getByTestId('apercu').locator('[data-testid="diff"]').count()) === 2);
    chk('diff coloré (+/-)', (await p.getByTestId('diff').first().locator('.text-error').count()) >= 1);
    chk('filtre Confirmés', (await (async () => { await p.getByRole('button', { name: /^Confirmés/ }).click(); const n = await cards.count(); await p.getByRole('button', { name: /^Tous/ }).click(); return n; })()) === 1);
    await decide(note, 'Remettre en attente'); await p.waitForTimeout(400);
    chk('remise en attente', (await p.locator(`[data-item="${note}"]`).getAttribute('data-state')) === 'en_attente' && /1 décision à proposer/.test(await p.getByTestId('brouillon-resume').innerText()));
    await decide(note, 'Confirmer'); await p.waitForTimeout(400);
    await p.screenshot({ path: C + '20-confirmations-brouillon-sombre.png' });
    // 4. Proposer
    const btn = p.getByTestId('proposer');
    if (SC === 'sans-jeton') {
      chk('bouton désactivé sans jeton', await btn.isDisabled());
      chk('explication DEPLOY_GITHUB_TOKEN', /DEPLOY_GITHUB_TOKEN/.test(await p.getByTestId('pourquoi').innerText()));
      await p.screenshot({ path: C + '20-confirmations-sans-jeton-sombre.png' });
    } else {
      chk('bouton actif', await btn.isEnabled());
      await btn.click(); await p.waitForTimeout(600);
      if (SC === 'echec-pr') {
        chk('erreur GitHub affichée', /403/.test(await p.getByRole('alert').first().innerText()));
        chk('brouillon conservé', /2 décisions à proposer/.test(await p.getByTestId('brouillon-resume').innerText()));
      } else {
        const ok_ = p.getByTestId('pr-creee');
        chk('lien de la pull request', (await ok_.locator('a').getAttribute('href')) === 'https://github.com/silvainlud/cloud-infra/pull/41');
        chk('cartes rattachées à la pull request', (await p.locator('a[href$="/pull/41"]').count()) >= 3);
        chk('plus rien à proposer', /0 décision/.test(await p.getByTestId('brouillon-resume').innerText()) && (await btn.isDisabled()));
        await p.reload(); await p.waitForTimeout(800);
        chk('état conservé après rechargement (brouillon en base)', (await p.locator('[data-state="confirme"]').count()) === 2);
        await p.screenshot({ path: C + '20-confirmations-pr-sombre.png' });
      }
    }
  }
  if (SC === 'viewer') {
    chk('boutons de décision désactivés', await cards.first().getByRole('button', { name: 'Confirmer' }).isDisabled());
    chk('bouton « Proposer » désactivé', await p.getByTestId('proposer').isDisabled());
    chk('explication du rôle', /opérateur/.test(await p.getByTestId('pourquoi').innerText()));
    await p.screenshot({ path: C + '20-confirmations-lecteur-sombre.png' });
  }
  // Mobile : pas de débordement
  await p.setViewportSize({ width: 390, height: 900 }); await p.waitForTimeout(300);
  chk('pas de débordement (mobile)', await noOverflow(p));
  await b.close();
  console.log(ok ? 'TOUT OK' : 'ÉCHECS'); process.exit(ok ? 0 : 1);
})();
