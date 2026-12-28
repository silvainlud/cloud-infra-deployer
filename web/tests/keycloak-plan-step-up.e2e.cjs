const { chromium } = require('./lib/navigateur.cjs');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';

(async () => {
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(10000);
  const empreinte = 'a'.repeat(64);
  const plan = {
    empreinte, cree_a: new Date().toISOString(), expire_a: new Date(Date.now() + 3600000).toISOString(),
    lignes: [{ realm: 'realm', client_id: 'client', id: 'client', fichier: 'src/srv/app/keycloak.yaml', action: 'creer', raison: null, ecarts: [] }],
  };
  const variable = { realm: 'realm', client_id: 'client', ressource: 'srv/app', variable: 'VAR', information: '', confidentielle: false, etat: 'absent', coolify: null, motif: '' };
  let plans = 0, applications = 0, injections = 0, params, valide = true, failSubmit = false;
  await page.route('**/api/me', (r) => r.fulfill({ json: { identity: { subject: 'test', name: 'Test', groups: [] }, role: 'operator', step_up_test: true } }));
  await page.route('**/api/clusters', (r) => r.fulfill({ json: { clusters: [], problemes: [], mode: 'ecriture' } }));
  await page.route('**/api/diagram', (r) => r.fulfill({ json: { catalog: { nodes: {} } } }));
  await page.route('**/api/keycloak', (r) => r.fulfill({ json: { actif: true, mode: 'ecriture', role_keycloak: 'operateur', inventaire_lu_a: null } }));
  await page.route('**/api/keycloak/inventaire', (r) => r.fulfill({ json: { mode: 'ecriture', inventaire: { lu_a: new Date().toISOString(), realms: [{ realm: 'realm', couvert: true, erreur: null, clients: [] }], problemes: [] } } }));
  await page.route('**/api/keycloak/variables', (r) => r.fulfill({ json: { variables: [variable] } }));
  await page.route('**/api/keycloak/liens', (r) => r.fulfill({ json: { liens: [], declarations: [], problemes: [] } }));
  await page.route('**/api/keycloak/brouillon', (r) => r.fulfill({ json: { suivi: { total: 0 }, fichiers: [] } }));
  await page.route('**/api/keycloak/derive', (r) => r.fulfill({ json: { ecarts: 0, lignes: [] } }));
  await page.route('**/api/step-up', (r) => {
    params = r.request().postDataJSON().params;
    return r.fulfill({ json: { id: 'intent-plan', url: '/step-up?intention=intent-plan', pipeline: 'keycloak-application', params, snapshot: null } });
  });
  await page.route('**/api/step-up/intent-plan', (r) => valide
    ? r.fulfill({ json: { pipeline: 'keycloak-application', params, snapshot: null } })
    : r.fulfill({ status: 404, json: { code: 'step_up_invalide', message: 'Validation expirée.' } }));
  await page.route('**/api/tasks', async (r) => {
    const body = r.request().postDataJSON();
    if (body.pipeline === 'keycloak-plan') { plans++; return r.fulfill({ status: 202, json: { id: 'plan' } }); }
    if (body.pipeline === 'keycloak-application') {
      applications++;
      if (body.step_up !== 'intent-plan' || JSON.stringify(body.params) !== JSON.stringify(params)) throw new Error('Action ou preuve modifiée');
      if (failSubmit) return r.abort('failed');
      return r.fulfill({ status: 202, json: { id: 'apply-1' } });
    }
    if (body.pipeline === 'keycloak-injection') {
      injections++;
      if (JSON.stringify(body.params.lignes) !== JSON.stringify(['srv/app:VAR'])) throw new Error('Variables perdues');
      return r.fulfill({ status: 202, json: { id: 'inject-1' } });
    }
    return r.fulfill({ status: 404, json: { message: 'Pipeline inattendue' } });
  });
  await page.route('**/api/tasks/*/result', (r) => {
    const id = r.request().url().split('/').at(-2);
    return r.fulfill({ json: { id, pipeline: id, termine: true, statut: 'succeeded', resume: 'terminé', resultat: id === 'plan' ? { plan } : id === 'inject-1' ? { ecrites: ['srv/app:VAR'] } : {} } });
  });
  try {
    await page.goto(`${BASE}/keycloak`);
    await page.getByTestId('calculer-plan').click();
    await page.getByTestId('coche-client').check();
    await page.getByTestId('tout').click();
    await page.getByTestId('suivant').click();
    await page.getByTestId('suivant').click();
    if (await page.getByTestId('plan-confirmation').count()) throw new Error('Empreinte demandée avant Keycloak');
    await page.getByTestId('appliquer-plan').click();
    await page.getByTestId('etape-confirmation').waitFor();
    await page.getByRole('list', { name: 'Étapes du plan' }).locator('[aria-current="step"]').getByText('Confirmation').waitFor();
    const active = await page.getByRole('list', { name: 'Étapes du plan' }).locator('[aria-current="step"]').boundingBox();
    const navigation = await page.getByTestId('navigation-etapes').boundingBox();
    if (!active || !navigation || active.x < navigation.x - 1 || active.x + active.width > navigation.x + navigation.width + 1) throw new Error('Étape active masquée sur mobile');
    await page.getByTestId('validation-recap').getByText('realm/client').waitFor();
    if ((await page.getByTestId('validation-recap').innerText()).includes(empreinte)) throw new Error('Empreinte affichée dans le récapitulatif');
    await page.getByTestId('validation-recap').locator('.badge').getByText('Confirmation forte : non').waitFor();
    if (await page.getByTestId('plan-confirmation').count() || applications || plans !== 1) throw new Error('Application ou confirmation prématurée');
    await page.reload();
    await page.getByRole('button', { name: 'Valider avec Keycloak' }).click();
    await page.getByTestId('plan-confirmation').waitFor();
    if (!page.url().includes('/keycloak?') || plans !== 1 || applications) throw new Error('Le retour ne reprend pas le plan');
    await page.getByTestId('plan-confirmation').fill('incorrect');
    if (await page.getByRole('button', { name: 'Appliquer le plan' }).isEnabled()) throw new Error('Empreinte incorrecte acceptée');
    await page.reload();
    await page.getByTestId('plan-confirmation').fill('aaaaaaaa');
    await page.getByRole('button', { name: 'Appliquer le plan' }).click();
    await page.getByTestId('etape-resultat').getByRole('link', { name: 'apply-1' }).waitFor();
    await page.reload();
    await page.getByRole('button', { name: 'Injecter les variables sélectionnées' }).click();
    await page.getByRole('link', { name: 'inject-1' }).waitFor();
    if (applications !== 1 || injections !== 1 || plans !== 1) throw new Error('Action rejouée ou variables perdues');
    await page.goto(`${BASE}/step-up?erreur=refuse&intention=intent-plan`);
    await page.evaluate(() => {
      const key = 'deployer-step-up-intent-plan';
      const c = JSON.parse(sessionStorage.getItem(key));
      delete c.runId; delete c.injectionRunId;
      sessionStorage.setItem(key, JSON.stringify(c));
    });
    await page.goto(`${BASE}/step-up?erreur=refuse&intention=intent-plan`);
    await page.getByRole('alert').getByText(/Validation refusée ou annulée/).waitFor();
    if (await page.getByTestId('plan-confirmation').count()) throw new Error('Confirmation visible après refus');
    valide = false;
    await page.goto(`${BASE}/step-up?intention=intent-plan`);
    await page.getByText('Validation expirée.').waitFor();
    if (await page.getByRole('button', { name: 'Appliquer le plan' }).count()) throw new Error('Validation expirée acceptée');
    valide = true; failSubmit = true;
    await page.goto(`${BASE}/step-up?intention=intent-plan`);
    await page.getByTestId('plan-confirmation').fill('aaaaaaaa');
    await page.getByRole('button', { name: 'Appliquer le plan' }).click();
    await page.getByText(/Résultat de soumission inconnu/).waitFor();
    await page.reload();
    await page.getByText(/Résultat de soumission inconnu/).waitFor();
    if (await page.getByRole('button', { name: 'Appliquer le plan' }).count()) throw new Error('Soumission incertaine relançable');
    await page.goto(`${BASE}/keycloak`);
    await page.getByTestId('calculer-plan').click();
    await page.getByTestId('coche-var-client-VAR').check();
    await page.getByTestId('suivant').click();
    await page.getByTestId('suivant').click();
    await page.getByTestId('plan-confirmation').fill('aaaaaaaa');
    await page.getByTestId('appliquer-plan').click();
    await page.getByTestId('etape-resultat').getByText('écrite', { exact: true }).waitFor();
    if (injections !== 2 || applications !== 2) throw new Error('Injection seule modifiée ou application inattendue');
    console.log('OK wizard Keycloak : validation intégrée, retour, confirmation, injection, refus et expiration');
  } catch (e) {
    console.error('Page au moment de l’échec :', await page.locator('body').innerText());
    throw e;
  } finally { await browser.close(); }
})().catch((e) => { console.error(e); process.exitCode = 1; });
