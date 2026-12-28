const { chromium } = require('./lib/navigateur.cjs');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';

(async () => {
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  const page = await browser.newPage();
  let enabled = false, calls = 0, success = true;
  await page.route('**/api/me', async (route) => {
    await route.fulfill({ json: { identity: { subject: 'test', name: 'Test', email: null, picture: null, groups: [] }, role: 'operator', step_up_test: enabled } });
  });
  await page.route('**/api/clusters', async (route) => {
    await route.fulfill({ json: { clusters: [], problemes: [], mode: 'lecture' } });
  });
  await page.route('**/api/step-up-test', async (route) => {
    if (success) await route.fulfill({ json: { url: '/diagnostic?step_up_test=diagnostic-test' } });
    else await route.fulfill({ status: 502, json: { message: 'Keycloak indisponible' } });
  });
  await page.route('**/api/step-up-test/result', async (route) => {
    calls++;
    if (route.request().postDataJSON().id !== 'diagnostic-test') throw new Error('identifiant incorrect');
    await route.fulfill({ json: { valide: true } });
  });
  try {
    await page.goto(BASE);
    await page.getByRole('link', { name: 'Diagnostic' }).click();
    if (!page.url().endsWith('/diagnostic')) throw new Error('navigation vers Diagnostic incorrecte');
    const disabled = page.getByRole('button', { name: 'Tester le step-up Keycloak' });
    if (!(await disabled.isDisabled())) throw new Error('diagnostic disponible sans OIDC');
    enabled = true;
    await page.reload();
    const card = page.getByTestId('carte-step-up-test');
    await card.getByRole('button', { name: 'Tester le step-up Keycloak' }).click();
    await card.getByRole('status').waitFor();
    if (calls !== 1 || page.url().includes('step_up_test=')) throw new Error('résultat non consommé ou URL non nettoyée');
    if (!(await card.innerText()).includes("facteur a bien été demandé")) throw new Error('limite du diagnostic non indiquée');
    success = false;
    await card.getByRole('button', { name: 'Tester le step-up Keycloak' }).click();
    await card.getByRole('alert').getByText('Keycloak indisponible').waitFor();
    await page.getByTestId('sidebar-toggle').click();
    if (!(await page.getByRole('link', { name: 'Diagnostic' }).isVisible())) throw new Error('diagnostic absent de la barre repliée');
    await page.setViewportSize({ width: 390, height: 844 });
    await page.getByRole('button', { name: 'Menu' }).click();
    if (!(await page.getByRole('link', { name: 'Diagnostic' }).isVisible())) throw new Error('diagnostic absent du menu mobile');
    console.log('OK diagnostic step-up : navigation, OIDC requis, retour à usage unique et erreur');
  } finally {
    await browser.close();
  }
})().catch((e) => { console.error(e); process.exitCode = 1; });
