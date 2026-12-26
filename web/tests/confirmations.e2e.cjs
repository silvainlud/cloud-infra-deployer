// Page Confirmations (Playwright, API simulée : python3 web/tests/mock/fmock.py 8765 [operator|viewer|sans-jeton], EMPTY=1 pour « rien à confirmer »).
// Variables : BASE, CAPTURES (avec « / » final), SCENARIO = normal | viewer | sans-jeton | vide. Thème sombre.
// Couvre : cartes, filtres, décisions, en-tête discret et assistant de validation (Récapitulatif › Diffs › Vérifications › Création › Résultat).
const { chromium } = require('./lib/navigateur.cjs');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'normal';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
const noOverflow = (p) => p.evaluate(() => { const w = document.documentElement.clientWidth; return [...document.querySelectorAll('main, main *')].every((e) => { const r = e.getBoundingClientRect(); return r.width === 0 || r.right <= w + 1 || e.closest('svg') || e.closest('pre'); }); });
(async () => {
  const b = await chromium.launch({ args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 1000 }, colorScheme: 'dark' })).newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/confirmations'); await p.waitForTimeout(1200);
  chk('thème sombre', (await p.evaluate(() => document.documentElement.getAttribute('data-theme'))) === 'dark');
  const cards = p.locator('[data-item]');
  const decide = (id, name) => p.locator(`[data-item="${id}"]`).getByRole('button', { name }).click();
  const enteteH = (await p.getByTestId('entete-confirmations').boundingBox()).height;
  chk('en-tête discret : une ligne mince, détail replié', enteteH < 70 && (await p.getByTestId('entete-detail').count()) === 0);
  await p.getByTestId('entete-deplier').click();
  chk('chevron : le détail se déplie (résumé du brouillon, dépôt)', (await p.getByTestId('entete-detail').count()) === 1 && /décision/.test(await p.getByTestId('brouillon-resume').innerText()));
  await p.getByTestId('entete-deplier').click();
  chk('aucun lien vers Liens Coolify dans la page', (await p.locator('main a[href="/liens-coolify"]').count()) === 0 && !/coolify/i.test(await p.locator('main').innerText()));
  if (SC === 'vide') {
    chk('message « plus rien à confirmer »', await p.getByTestId('vide').isVisible());
    chk('aucune carte', (await cards.count()) === 0);
    chk('aucune barre de validation (brouillon vide)', (await p.getByTestId('barre-brouillon').count()) === 0);
  } else {
    chk('une carte par élément (2 flux)', (await cards.count()) === 2);
    chk('aucun <table>', (await p.locator('table').count()) === 0);
    chk('source fichier:ligne', /diagrammes\/reseau\.yaml:129/.test(await cards.first().getByTestId('source').innerText()));
    chk('état « En attente » au départ', (await p.locator('[data-state="en_attente"]').count()) === 2);
    chk('plus de filtre « Mentions »', (await p.getByRole('button', { name: /^Mentions/ }).count()) === 0);
    await p.getByRole('button', { name: /^Flux/ }).click();
    chk('filtre Flux (2)', (await cards.count()) === 2);
    await p.getByRole('button', { name: /^Tous/ }).click();
    await p.getByLabel('Rechercher').fill('dozzle');
    chk('recherche', (await cards.count()) === 1);
    await p.getByLabel('Rechercher').fill('');
    chk('pas de débordement', await noOverflow(p));
  }
  if (SC === 'viewer') {
    chk('boutons de décision désactivés', await cards.first().getByRole('button', { name: 'Confirmer' }).isDisabled());
    chk('lecteur : pas de barre de validation', (await p.getByTestId('barre-brouillon').count()) === 0);
  }
  if (SC === 'normal' || SC === 'sans-jeton') {
    const flux = 'flux:aa11bb22cc:0', autre = 'flux:dd33ee44ff:0';
    chk('pas de barre tant que rien n\'est décidé', (await p.getByTestId('barre-brouillon').count()) === 0);
    await decide(flux, 'Confirmer'); await p.waitForTimeout(400);
    await decide(autre, 'Infirmer'); await p.waitForTimeout(400);
    chk('carte confirmée, carte infirmée', (await p.locator(`[data-item="${flux}"]`).getAttribute('data-state')) === 'confirme' && (await p.locator(`[data-item="${autre}"]`).getAttribute('data-state')) === 'infirme');
    chk('pastille : 2 changements au brouillon', (await p.getByTestId('pastille-brouillon').getAttribute('data-nombre')) === '2');
    await decide(autre, 'Remettre en attente'); await p.waitForTimeout(400);
    chk('remise en attente', (await p.locator(`[data-item="${autre}"]`).getAttribute('data-state')) === 'en_attente' && (await p.getByTestId('pastille-brouillon').getAttribute('data-nombre')) === '1');
    await decide(autre, 'Confirmer'); await p.waitForTimeout(400);
    chk('barre fixe « Valider le brouillon (2) »', /Valider le brouillon \(2\)/.test(await p.getByTestId('ouvrir-wizard').innerText()));
    await p.screenshot({ path: C + '20-confirmations-actions-sombre.png' });
    await p.getByTestId('ouvrir-wizard').click(); await p.waitForTimeout(900);
    const wz = p.getByTestId('wizard');
    chk('validation en pleine page (/confirmations/valider), pas de modale', /\/confirmations\/valider/.test(p.url()) && (await p.locator('dialog[open], .modal-open').count()) === 0);
    chk('assistant : récapitulatif des 2 décisions, retrait possible', (await wz.getByTestId('recap-element').count()) === 2);
    await wz.getByTestId('recap-retirer').first().click(); await p.waitForTimeout(500);
    chk('retrait depuis le récapitulatif', (await wz.getByTestId('recap-element').count()) === 1 && /1 changement/.test(await wz.getByTestId('etape-recap').innerText()));
    await wz.getByTestId('wizard-suivant').click(); await p.waitForTimeout(200);
    chk('diffs : un fichier, diff coloré', (await wz.getByTestId('diff-fichier').count()) === 1 && (await wz.getByTestId('diff-global').first().locator('.text-error').count()) >= 1);
    await p.screenshot({ path: C + '20-confirmations-diffs-sombre.png' });
    await wz.getByTestId('wizard-suivant').click(); await p.waitForTimeout(200);
    chk('vérifications affichées', (await wz.getByTestId('verif').count()) >= 4);
    if (SC === 'sans-jeton') {
      chk('sans jeton : erreur bloquante, suite impossible', /DEPLOY_GITHUB_TOKEN/.test(await wz.getByTestId('etape-verifs').innerText()) && (await wz.getByTestId('wizard-suivant').isDisabled()));
    } else {
      await wz.getByTestId('wizard-suivant').click(); await p.waitForTimeout(200);
      chk('pas de « Ouvrir la PR » avant création', (await p.getByTestId('ouvrir-pr').count()) === 0);
      await wz.getByTestId('proposer-pr').click(); await p.waitForTimeout(1500);
      chk('lien de la pull request (résultat)', (await wz.getByTestId('ouvrir-pr-wizard').getAttribute('href')) === 'https://github.com/silvainlud/cloud-infra/pull/41');
      await wz.getByTestId('wizard-terminer').click(); await p.waitForTimeout(1200);
      chk('bouton « Ouvrir la PR » dans l\'en-tête', (await p.getByTestId('ouvrir-pr').getAttribute('href')) === 'https://github.com/silvainlud/cloud-infra/pull/41');
      chk('plus rien au brouillon', (await p.getByTestId('pastille-brouillon').getAttribute('data-nombre')) === '0');
      await p.reload(); await p.waitForTimeout(900);
      chk('état conservé après rechargement', (await p.locator('[data-state="confirme"]').count()) >= 1 && (await p.getByTestId('ouvrir-pr').count()) === 1);
      await p.screenshot({ path: C + '20-confirmations-pr-sombre.png' });
    }
  }
  await p.setViewportSize({ width: 390, height: 900 }); await p.waitForTimeout(300);
  chk('pas de débordement (mobile)', await noOverflow(p));
  await b.close();
  console.log(ok ? 'TOUT OK' : 'ÉCHECS'); process.exit(ok ? 0 : 1);
})();
