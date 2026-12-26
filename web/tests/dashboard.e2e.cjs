// Tableau de bord : bilan chiffré (24 h / 7 j), santé, verrous, alertes, activité par pipeline, accès rapides, tâches en cours ; navbar
// (Tableau de bord, Pipelines, Exécutions) ; résistance aux réponses inattendues (erreur, mauvaise forme) sans planter la page.
// API simulée : python3 web/tests/mock/mock.py 8765 [RUNSERR=erreur|forme] [NOAPPS=1] [DEPOT_AGE=7200] [ROLE=viewer] ; variables : BASE, CAPTURES.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const MODE = process.env.RUNSERR || '';
const C = process.env.CAPTURES || 'captures/';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 1100 }, colorScheme: 'dark' })).newPage();
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  const errs = []; p.on('pageerror', (e) => errs.push(e.message));
  await p.goto(BASE + '/'); await p.waitForTimeout(1500);
  chk('aucune exception JavaScript', errs.length === 0);
  chk('la page ne plante pas (pas de filet d\'erreur)', (await p.getByTestId('erreur-affichage').count()) === 0 && (await p.getByTestId('erreur-carte').count()) === 0);
  chk('titre « Tableau de bord »', /Tableau de bord/.test(await p.locator('h1').first().innerText()));
  chk('barre de navigation : Tableau de bord puis trois sections repliées', (await p.locator('nav[aria-label=Principal] a').evaluateAll((a) => a.map((x) => x.getAttribute('aria-label')))).join() === 'Tableau de bord' && (await p.locator('nav[aria-label=Principal] button[data-nav=groupe]').evaluateAll((a) => a.map((x) => x.getAttribute('aria-label')))).join() === 'Déploiement,Infrastructure,Conformité');
  chk('plus de cartes de pipelines sur le tableau de bord', (await p.locator('.card-title').count()) === 0);

  if (MODE) {
    chk('erreur explicite sur le bilan', await p.getByTestId('erreur-bilan').isVisible());
    chk('erreur explicite sur les dernières exécutions', await p.getByTestId('erreur-recentes').isVisible());
    chk('santé : service signalé en défaut', (await p.getByTestId('sante-service').getAttribute('data-ok')) === 'non');
    chk('les autres cartes restent là (accès rapides)', await p.getByTestId('carte-acces').isVisible());
    await p.screenshot({ path: C + `tableau-de-bord-${MODE}.png`, fullPage: true });
    await b.close(); process.exit(ok ? 0 : 1);
  }

  const n = (id) => p.getByTestId(id).innerText();
  const echecs24 = Number(await n('bilan-echecs')), ok24 = Number(await n('bilan-reussis'));
  chk('bilan 24 h : des réussites et des tâches en cours', ok24 > 0 && Number(await n('bilan-en-cours')) >= 1);
  chk('durée médiane renseignée', /\d/.test(await n('bilan-mediane')));
  chk('histogramme horaire présent', await p.getByTestId('histogramme').isVisible());
  await p.getByTestId('fenetre-7j').click(); await p.waitForTimeout(300);
  chk('bilan 7 j : au moins autant d\'échecs et de réussites que sur 24 h', Number(await n('bilan-echecs')) >= echecs24 && Number(await n('bilan-reussis')) >= ok24);
  chk('fenêtre mémorisée dans l\'URL', /fenetre=7j/.test(p.url()));
  await p.reload(); await p.waitForTimeout(1200);
  chk('fenêtre 7 j restaurée après rechargement', (await p.getByTestId('fenetre-7j').getAttribute('aria-pressed')) === 'true');
  await p.getByTestId('bilan-echecs').click(); await p.waitForTimeout(800);
  chk('clic sur « Échecs » : liste filtrée (statut + période dans l\'URL)', /\/executions\?.*statut=failed/.test(p.url()) && /periode=7j/.test(p.url()));
  chk('… et toutes les lignes sont en échec', (await p.locator('[data-testid=ligne-execution]').evaluateAll((r) => r.every((x) => /Échec/.test(x.innerText)))) && (await p.locator('[data-testid=ligne-execution]').count()) > 0);
  await p.goto(BASE + '/'); await p.waitForTimeout(1500);

  chk('santé : service joignable', (await p.getByTestId('sante-service').getAttribute('data-ok')) === 'oui');
  chk('santé : clone (SHA court, ' + (process.env.DEPOT_AGE ? 'périmé' : 'à jour') + ')', /abc1234/.test(await p.getByTestId('sante-clone').innerText()) && (await p.getByTestId('sante-clone').getAttribute('data-ok')) === (process.env.DEPOT_AGE ? 'non' : 'oui'));
  chk('santé : Coolify résumé', /ressources suivies/.test(await p.getByTestId('sante-coolify').innerText()));
  if (process.env.NOAPPS) chk('verrous : volet inactif expliqué', /ressources\.yaml absent/.test(await p.getByTestId('carte-verrous').innerText()));
  else {
    chk('verrou en cours listé avec son détenteur', /tenu par Ludwig/.test(await p.getByTestId('verrou-api-prod').innerText()));
    chk('bouton Débloquer actif pour l\'opérateur', await p.getByTestId('debloquer-api-prod').isEnabled());
    if (process.env.ROLE === 'viewer') chk('bouton Débloquer inactif pour un lecteur', await p.getByTestId('debloquer-api-prod').isDisabled());
  }
  chk('alerte : échecs récents', /échec/.test(await p.getByTestId('alerte-echecs').innerText()));
  chk('alerte : éléments à confirmer', await p.getByTestId('alerte-confirmations').isVisible());
  chk('alerte : liens Coolify à corriger', /2 stacks/.test(await p.getByTestId('alerte-liens').innerText()));
  chk('alertes : deux brouillons distincts, chacun vers sa page', (await p.getByTestId('alerte-brouillon-liens').locator('a').getAttribute('href')) === '/liens-coolify' && (await p.getByTestId('alerte-brouillon-confirmations').locator('a').getAttribute('href')) === '/confirmations');
  if (process.env.DEPOT_AGE) chk('alerte : clone périmé', await p.getByTestId('alerte-clone').isVisible());
  chk('tâche en cours listée en direct', (await p.getByTestId('tache-en-cours').count()) >= 1);
  chk('activité par pipeline : plusieurs pipelines', (await p.getByTestId('ligne-activite').count()) >= 3);
  chk('accès rapides : 8 liens', (await p.locator('[data-testid^=acces-]').count()) === 8);
  chk('dernières exécutions : 8 lignes', (await p.getByTestId('ligne-recente').count()) === 8);
  await p.screenshot({ path: C + 'tableau-de-bord.png', fullPage: true });
  await p.getByTestId('toutes-les-executions').click(); await p.waitForTimeout(600);
  chk('lien « Toutes les exécutions »', /\/executions$/.test(p.url()));
  chk('aucune exception JavaScript (parcours complet)', errs.length === 0);
  await b.close(); process.exit(ok ? 0 : 1);
})();
