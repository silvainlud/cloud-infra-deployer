const assert = require('node:assert/strict');
const { chromium } = require('./lib/navigateur.cjs');

const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const space = '\n\n' + Array(18).fill('Texte de documentation pour tester le défilement.').join('\n\n') + '\n\n';
const markdown = [
  '# Guide de test',
  '## Première section',
  space,
  '### Sous-section `code`',
  space,
  '#### Niveau quatre',
  space,
  '##### Niveau cinq',
  space,
  '###### Niveau six',
  space,
  '## Première section',
  space,
  '```text\n## Ce titre est du code\n```',
].join('\n');

(async () => {
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, reducedMotion: 'reduce' });
    await page.route('**/docs/utilisateurs/demarrage.md', (route) =>
      route.fulfill({ contentType: 'text/markdown', body: markdown }));
    await page.goto(`${BASE}/documentation`);
    await page.getByLabel('Rechercher une documentation').waitFor();
    assert.equal(await page.locator('.documentation-search').evaluate((e) => getComputedStyle(e).boxShadow), 'none');
    assert.ok(await page.locator('.documentation-guide-icon img').count() > 0);
    await page.getByLabel('Rechercher une documentation').fill('Keycloak');
    const keycloak = page.getByRole('link', { name: /Configurer un client Keycloak/ });
    assert.equal(await keycloak.count(), 1);
    assert.equal(await keycloak.locator('img').count(), 1);
    assert.equal(await keycloak.getAttribute('href'), '/documentation/lire/configuration/client-keycloak');
    await keycloak.click();
    await page.getByRole('heading', { name: 'Configurer un client Keycloak pour une application' }).waitFor();
    assert.equal(await page.getByRole('heading', { name: '7. Lier un client existant sans le modifier' }).count(), 1);
    assert.equal(await page.getByRole('heading', { name: 'Informations disponibles' }).count(), 1);
    const injectionTable = page.locator('.doc-markdown table').filter({ hasText: 'url_discovery' });
    for (const information of ['secret', 'client_id', 'realm', 'issuer', 'url_discovery', 'url_jwks', 'url_token', 'url_userinfo', 'url_auth', 'redirection', 'jwt_audience']) {
      assert.equal(await injectionTable.getByRole('cell', { name: information, exact: true }).count(), 1);
    }
    await page.goto(`${BASE}/documentation/lire/actions/crons`);
    await page.getByRole('heading', { name: 'Fichier de configuration des crons' }).waitFor();
    assert.ok((await page.locator('.doc-markdown').innerText()).includes('config/healthchecks.env'));
    await page.goto(`${BASE}/documentation`);
    await page.getByLabel('Rechercher une documentation').waitFor();

    await page.getByRole('link', { name: /Premiers pas Accéder/ }).click();
    await page.getByRole('heading', { name: 'Guide de test' }).waitFor();
    const toc = page.getByRole('navigation', { name: 'Sommaire de la page' });
    await toc.getByRole('link', { name: 'Niveau six' }).waitFor();
    assert.equal(await page.getByRole('navigation', { name: "Fil d'Ariane" }).getByRole('link', { name: 'Documentation' }).count(), 1);
    assert.equal(await toc.locator('a').count(), 6);
    assert.equal(await toc.locator('ul ul ul ul ul a').count(), 1);
    assert.equal(await page.locator('#premiere-section').count(), 1);
    assert.equal(await page.locator('#premiere-section-1').count(), 1);
    assert.equal(await toc.getByRole('link', { name: 'Ce titre est du code' }).count(), 0);
    assert.equal(await toc.getByRole('link', { name: 'Sous-section code' }).getAttribute('href'), '#sous-section-code');
    await toc.getByRole('link', { name: 'Niveau quatre' }).click();
    await page.waitForFunction(() => document.querySelector('.documentation-toc a[aria-current="location"]')?.textContent === 'Niveau quatre');
    assert.equal(await page.locator('html').evaluate((e) => getComputedStyle(e).scrollBehavior), 'auto');

    await page.emulateMedia({ reducedMotion: 'no-preference' });
    assert.equal(await page.locator('html').evaluate((e) => getComputedStyle(e).scrollBehavior), 'smooth');
    await page.setViewportSize({ width: 390, height: 844 });
    assert.equal(await page.locator('.documentation-toc').isVisible(), true);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth), true);
    console.log('TOUT OK : documentation, sommaire hiérarchique et navigation');
  } finally {
    await browser.close();
  }
})().catch((error) => { console.error(error); process.exitCode = 1; });
