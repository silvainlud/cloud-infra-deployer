const { chromium } = require('./lib/navigateur.cjs');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';

(async () => {
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  const page = await browser.newPage();
  const params = { empreinte: 'a'.repeat(64), lignes: ['realm/client'], confirmation_forte: false };
  let applications = 0, injections = 0;
  await page.route('**/api/me', (route) => route.fulfill({ json: { identity: { subject: 'test', name: 'Test', groups: [] }, role: 'operator', step_up_test: true } }));
  await page.route('**/api/clusters', (route) => route.fulfill({ json: { clusters: [], problemes: [], mode: 'lecture' } }));
  await page.route('**/api/step-up/intent-test', (route) => route.fulfill({ json: { pipeline: 'keycloak-application', params, snapshot: null } }));
  await page.route('**/api/tasks', async (route) => {
    const body = route.request().postDataJSON();
    if (body.pipeline === 'keycloak-application') {
      applications++;
      if (body.step_up !== 'intent-test' || JSON.stringify(body.params) !== JSON.stringify(params)) throw new Error('action ou preuve incorrecte');
      await route.fulfill({ status: 202, json: { id: 'apply-1' } });
    } else if (body.pipeline === 'keycloak-injection') {
      injections++;
      if (JSON.stringify(body.params.lignes) !== JSON.stringify(['stack:VAR'])) throw new Error('variables perdues');
      await route.fulfill({ status: 202, json: { id: 'inject-1' } });
    } else await route.continue();
  });
  await page.route('**/api/tasks/*/result', (route) => route.fulfill({ json: { id: 'task', pipeline: 'test', termine: true, statut: 'succeeded', resume: 'terminé', resultat: {} } }));
  try {
    await page.goto(BASE);
    await page.evaluate((params) => {
      sessionStorage.setItem('deployer-step-up-intent-test', JSON.stringify({
        preparation: { id: 'intent-test', url: '/step-up?intention=intent-test', pipeline: 'keycloak-application', params, snapshot: null },
        retour: '/keycloak', variables: ['stack:VAR'],
      }));
    }, params);
    await page.goto(`${BASE}/step-up?prepare=intent-test`);
    await page.getByText('realm/client').waitFor();
    await page.getByRole('button', { name: 'Valider avec Keycloak' }).click();
    await page.getByRole('button', { name: "Lancer l'action validée" }).click();
    await page.getByRole('link', { name: 'apply-1' }).waitFor();
    await page.getByRole('button', { name: 'Injecter les variables sélectionnées' }).waitFor();
    await page.reload();
    await page.getByRole('button', { name: 'Injecter les variables sélectionnées' }).click();
    await page.getByRole('link', { name: 'inject-1' }).waitFor();
    if (applications !== 1 || injections !== 1) throw new Error('action rejouée ou injection manquante');
    await page.goto(`${BASE}/step-up?erreur=refuse&intention=intent-test`);
    await page.getByRole('alert').getByText(/Validation refusée ou annulée/).waitFor();
    console.log('OK step-up : paramètres, retour, usage unique et injection distincte');
  } finally { await browser.close(); }
})().catch((e) => { console.error(e); process.exitCode = 1; });
