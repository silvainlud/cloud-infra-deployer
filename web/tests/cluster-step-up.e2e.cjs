const { chromium } = require('./lib/navigateur.cjs');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';

(async () => {
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  const definition = {
    cluster: 'demo', titre: 'Cluster démo', ordre: ['a', 'b'],
    membres: {
      a: { titre: 'Serveur A', ressources: [{ stack: 'srv/app', groupe: null, role: 'app', impact: null }, { stack: 'srv/db', groupe: 'db', role: 'database', impact: 'service' }] },
      b: { titre: 'Serveur B', ressources: [{ stack: 'srv/app2', groupe: null, role: 'app', impact: null }] },
    },
    groupes_optionnels: { db: { titre: 'Base de données' } },
  };
  const snapshot = { definition, liaisons: {
    'srv/app': { equipe: 'infra', uuid: 'uuid-app', kind: 'service' },
    'srv/db': { equipe: 'infra', uuid: 'uuid-db', kind: 'database' },
    'srv/app2': { equipe: 'infra', uuid: 'uuid-app2', kind: 'service' },
  } };
  let real = 0, params, stepUp = 0, validationOK = true, preparationOK = true, hasImpact = true;
  await page.route('**/api/me', (r) => r.fulfill({ json: { identity: { subject: 'test', name: 'Test', groups: [] }, role: 'operator', step_up_test: true } }));
  await page.route('**/api/clusters', (r) => r.fulfill({ json: { clusters: [], problemes: [], mode: 'ecriture' } }));
  await page.route('**/api/clusters/demo', (r) => r.fulfill({ json: { definition, mode_ecriture: 'ecriture', peut_lancer: true, en_operation: null, etat: null } }));
  await page.route('**/api/step-up', async (r) => {
    stepUp++;
    if (!preparationOK) return r.fulfill({ status: 503, json: { code: 'step_up_indisponible', message: 'Validation indisponible.' } });
    params = r.request().postDataJSON().params;
    if ('confirmation' in params) throw new Error('Le mot ne doit pas être envoyé avant Keycloak');
    await r.fulfill({ json: { id: 'cluster-intent', url: '/step-up?intention=cluster-intent', pipeline: 'cluster-redemarrage', params, snapshot } });
  });
  await page.route('**/api/step-up/cluster-intent', (r) => validationOK
    ? r.fulfill({ json: { pipeline: 'cluster-redemarrage', params, snapshot } })
    : r.fulfill({ status: 404, json: { code: 'step_up_invalide', message: 'Validation expirée.' } }));
  await page.route('**/api/tasks', async (r) => {
    const body = r.request().postDataJSON();
    if (body.params.apercu) return r.fulfill({ status: 202, json: { id: 'preview' } });
    real++;
    const { confirmation, ...action } = body.params;
    if (body.step_up !== 'cluster-intent' || confirmation !== 'redemarrer' || JSON.stringify(action) !== JSON.stringify(params)) throw new Error('Action, confirmation ou preuve modifiée');
    return r.fulfill({ status: 202, json: { id: 'restart-run' } });
  });
  await page.route('**/api/tasks/preview/result', (r) => r.fulfill({ json: { id: 'preview', statut: 'succeeded', termine: true, resultat: { membres: [{ id: 'a', impact: hasImpact, stacks: ['srv/app', ...(hasImpact ? ['srv/db'] : [])] }] } } }));
  await page.route('**/api/tasks/preview', (r) => r.fulfill({ json: { id: 'preview', report: { steps: [] } } }));
  try {
    await page.goto(`${BASE}/clusters/demo/redemarrage?reprise=run-1`);
    const steps = page.getByRole('list', { name: 'Étapes du redémarrage' });
    await steps.getByText('Choix').waitFor();
    await page.locator('[data-membre="b"]').click();
    await page.getByTestId('continuer-groupes').click();
    await page.locator('[data-groupe="db"]').click();
    await page.getByTestId('continuer-verif').click();
    await page.getByTestId('continuer-recap').click();
    await page.getByTestId('continuer-confirmation').click();
    await page.getByTestId('case-forte').check();
    await page.getByTestId('forte-continuer').click();
    await page.getByTestId('etape-validation').waitFor();
    await steps.locator('[aria-current="step"]').getByText('Confirmation').waitFor();
    if (await steps.getByText('Validation', { exact: true }).count()) throw new Error('Les étapes confirmation et validation doivent être fusionnées');
    if (await page.getByTestId('confirmation-mot').count()) throw new Error('Le mot ne doit être demandé qu’après Keycloak');
    const active = await steps.locator('[aria-current="step"]').boundingBox();
    const navigation = await page.getByTestId('navigation-etapes').boundingBox();
    if (!active || !navigation || active.x < navigation.x - 1 || active.x + active.width > navigation.x + navigation.width + 1) throw new Error('L’étape active doit rester visible sur mobile');
    if (await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth)) throw new Error('La page ne doit pas déborder horizontalement sur mobile');
    await page.getByTestId('validation-recap').getByText('Groupes : Base de données').waitFor();
    await page.getByTestId('validation-recap').getByText('Impact', { exact: true }).waitFor();
    await page.getByText('Liaisons Coolify').click();
    await page.getByText('srv/db · infra · uuid-db', { exact: true }).waitFor();
    if (params.membres.join() !== 'a' || params.groupes_optionnels.join() !== 'db' || params.reprise_de !== 'run-1' || params.confirmation_forte !== true || real !== 0) throw new Error('Choix ou confirmation perdus');
    await page.reload();
    await page.getByRole('button', { name: 'Valider avec Keycloak' }).click();
    await page.getByRole('button', { name: 'Lancer le redémarrage' }).waitFor();
    if (!page.url().includes('/clusters/demo/redemarrage') || page.url().includes('/step-up?')) throw new Error('Le retour ne reprend pas l’assistant');
    if (real !== 0 || stepUp !== 1) throw new Error('Action lancée avant confirmation finale');
    await page.reload();
    await page.getByTestId('confirmation-mot').waitFor();
    if (await page.getByRole('button', { name: 'Lancer le redémarrage' }).isEnabled()) throw new Error('Le mot est requis après la validation');
    await page.getByTestId('confirmation-mot').fill('incorrect');
    if (await page.getByRole('button', { name: 'Lancer le redémarrage' }).isEnabled()) throw new Error('Un mot incorrect doit bloquer le lancement');
    await page.getByTestId('confirmation-mot').fill('redemarrer');
    await page.getByRole('button', { name: 'Lancer le redémarrage' }).click();
    await page.waitForURL('**/runs/restart-run');
    if (real !== 1) throw new Error('Le redémarrage ne doit être soumis qu’une fois');
    await page.goto(`${BASE}/step-up?erreur=refuse&intention=cluster-intent`);
    await page.getByTestId('etape-validation').getByRole('alert').getByText(/Validation refusée ou annulée/).waitFor();
    validationOK = false;
    await page.evaluate(() => {
      const key = 'deployer-step-up-cluster-intent';
      const context = JSON.parse(sessionStorage.getItem(key));
      delete context.runId;
      context.soumissionEnCours = false;
      sessionStorage.setItem(key, JSON.stringify(context));
    });
    await page.goto(`${BASE}/step-up?intention=cluster-intent`);
    await page.getByTestId('etape-validation').getByText('Validation expirée.').waitFor();
    if (await page.getByRole('button', { name: 'Lancer le redémarrage' }).count()) throw new Error('Une validation expirée ne doit pas permettre le lancement');
    hasImpact = false;
    preparationOK = false;
    await page.goto(`${BASE}/clusters/demo/redemarrage`);
    await page.getByTestId('continuer-groupes').click();
    await page.getByTestId('continuer-verif').click();
    await page.getByTestId('continuer-recap').click();
    await page.getByTestId('continuer-confirmation').click();
    await page.getByTestId('refus').getByText('Validation indisponible.').waitFor();
    if (await page.getByTestId('confirmation-mot').count()) throw new Error('Le mot ne doit pas être demandé si la préparation échoue');
    preparationOK = true;
    await page.getByTestId('continuer-confirmation').click();
    await page.getByTestId('etape-validation').waitFor();
    if (params.confirmation_forte || real !== 1) throw new Error('La préparation sans impact ne doit pas lancer le redémarrage');
    console.log('OK assistant cluster : étapes, retour Keycloak, reprise, confirmation forte et refus');
  } finally { await browser.close(); }
})().catch((e) => { console.error(e); process.exitCode = 1; });
