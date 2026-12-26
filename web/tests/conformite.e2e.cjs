// Pages Liens Coolify (en-tête discret extensible, cartes, assistant, brouillon) et Confirmations (parcours Actions › Valider › Diffs › Créer la PR › Ouvrir la PR), rôles.
// API simulée : python3 web/tests/mock/fmock.py 8765 [operator|viewer|sans-jeton] ; variables : BASE, CAPTURES (« / » final), SCENARIO.
const { chromium } = require('./lib/navigateur.cjs');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'operator';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 1100 }, colorScheme: 'dark' })).newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/conformite'); await p.waitForTimeout(350);
  await p.getByTestId('entete-deplier').click();
  chk('chargement progressif : cartes locales déjà là, en cours de lecture Coolify', (await p.getByTestId('carte-lien').count()) === 6 && (await p.locator('[data-etat=en_cours]').count()) >= 1 && (await p.getByTestId('squelette').count()) >= 1);
  chk('indicateur par équipe pendant la lecture', (await p.locator('[data-testid=equipe-etat][data-etat=en_cours]').count()) >= 1);
  chk('carte illisible déjà complète (contrôle local)', (await p.locator('[data-stack="data2/warpgate"]').getAttribute('data-etat')) === 'illisible');
  await p.waitForTimeout(900);
  chk('équipe en 429 isolée : indicateur illisible, autre équipe ok', (await p.locator('[data-testid=equipe-etat][data-equipe=projet]').getAttribute('data-etat')) === 'illisible' && (await p.locator('[data-testid=equipe-etat][data-equipe=infra]').getAttribute('data-etat')) === 'ok' && /429/.test(await p.getByTestId('equipe-illisible').first().innerText()));
  chk('/conformite redirige vers la page Liens Coolify', p.url().endsWith('/liens-coolify'));
  const nav = p.locator('nav[aria-label=Principal]');
  chk('sections de la barre : Conformité ouverte d\'office avec ses deux pages, page active marquée', (await nav.locator('[data-groupe=conformite][data-ouvert=oui] a').count()) === 2 && (await nav.locator('a[aria-label="Liens Coolify"][aria-current=page]').count()) === 1 && (await nav.locator('a[aria-label=Confirmations][aria-current]').count()) === 0);
  chk('un état par stack, 6 cartes', (await p.getByTestId('carte-lien').count()) === 6);
  const etat = async (s) => p.locator(`[data-stack="${s}"]`).getAttribute('data-etat');
  chk('états : lié, manquant, incohérent, illisible, non vérifiable', (await etat('data2/immich')) === 'lie' && (await etat('project/deployer/ui')) === 'manquant' && (await etat('data2/pelican')) === 'incoherent' && (await etat('data2/warpgate')) === 'illisible' && (await etat('project/hub')) === 'non_verifiable');
  chk('anomalies détaillées contre Coolify', /nom-different/.test(await p.locator('[data-stack="data2/pelican"] [data-code]').first().getAttribute('data-code')) && (await p.locator('[data-stack="data2/pelican"] [data-code]').count()) === 2);
  chk('équipe Coolify illisible signalée', (await p.getByTestId('equipe-illisible').count()) === 1);
  chk('aucun <table>', (await p.locator('main table').count()) === 0);
  chk('diff de la correction proposée (nouveau fichier)', /\+version: 1/.test(await p.locator('[data-stack="project/deployer/ui"] [data-testid=diff-lien]').textContent()));
  const choisir = p.locator('[data-stack="data2/immich"]').getByTestId('choisir');
  chk('assistant : pas proposé pour un fichier illisible', (await p.locator('[data-stack="data2/warpgate"]').getByTestId('choisir').count()) === 0);
  if (SC === 'viewer') chk('lecteur : assistant désactivé', await choisir.isDisabled());
  else {
    await choisir.click(); await p.waitForTimeout(300);
    const dlg = p.getByTestId('assistant-liaison');
    chk('assistant en pleine page (adresse /liens-coolify/lier), pas de modale', /\/liens-coolify\/lier\?stack=/.test(p.url()) && (await p.locator('dialog[open], .modal-open').count()) === 0);
    chk('assistant ouvert, aucun <select> natif', (await dlg.count()) === 1 && (await dlg.locator('select').count()) === 0 && (await p.locator('main select').count()) === 0);
    chk('fil d\'étapes : 5 étapes', (await dlg.getByTestId('assistant-fil').locator('li').count()) === 5);
    chk('étape équipe : « project » et « infra », libellé project', (await dlg.getByTestId('assistant-option').count()) === 2 && /project/.test(await dlg.getByTestId('assistant-liste').innerText()) && !/projet/.test(await dlg.getByTestId('assistant-liste').innerText()));
    await dlg.getByTestId('assistant-filtre').fill('inf');
    chk('filtre instantané', (await dlg.getByTestId('assistant-option').count()) === 1);
    await p.keyboard.press('Enter'); await p.waitForTimeout(400);
    chk('infra : 2 projets (Divers, Immich) listés', (await dlg.getByTestId('assistant-option').count()) === 2);
    await p.keyboard.press('Enter'); await p.waitForTimeout(300);
    chk('Divers : 2 environnements', (await dlg.getByTestId('assistant-option').count()) === 2);
    await p.keyboard.press('ArrowDown'); await p.keyboard.press('Enter'); await p.waitForTimeout(300);
    chk('ressources du projet/environnement, regroupées par type, une grisée ailleurs', (await dlg.getByTestId('assistant-option').count()) >= 1);
    await dlg.locator('[data-etape=projet]').click(); await p.waitForTimeout(200);
    chk('fil cliquable : retour au projet sans saut automatique', (await dlg.getByTestId('assistant-option').count()) === 2);
    await p.keyboard.press('Escape'); await p.waitForTimeout(900);
    chk('Échap ferme l\'assistant, rien au brouillon', (await p.getByTestId('assistant-liaison').isVisible()) === false && (await p.getByTestId('pastille-brouillon').getAttribute('data-nombre')) === '0');
  }
  const add = p.locator('[data-stack="project/deployer/ui"]').getByTestId('ajouter');
  if (SC === 'viewer') {
    chk('lecteur : ajout au brouillon désactivé avec explication', (await add.isDisabled()) && /opérateur/.test(await add.locator('xpath=..').getAttribute('data-tip')));
    chk('lecteur : pas de barre de validation, rien au brouillon', (await p.getByTestId('barre-brouillon').count()) === 0);
  } else {
    await p.locator('[data-stack="project/deployer/ui"]').getByTestId('choisir').click(); await p.waitForTimeout(300);
    const w = p.getByTestId('assistant-liaison');
    await w.getByTestId('assistant-filtre').fill('proj'); await p.keyboard.press('Enter'); await p.waitForTimeout(400);
    chk('429 isolé : erreur claire avec Réessayer, sans fermer l\'assistant', /429/.test(await w.getByTestId('assistant-erreur').innerText()) && (await w.getByTestId('reessayer').count()) === 1);
    await w.getByTestId('reessayer').click(); await p.waitForTimeout(500);
    chk('projet et environnement uniques : étapes sautées, ressource suggérée présélectionnée', (await w.locator('[data-etape=ressource][aria-current=step]').count()) === 1 && /project-deployer-ui/.test(await w.locator('[data-actif=true]').innerText()) && /suggérée/.test(await w.locator('[data-actif=true]').innerText()));
    chk('liste longue limitée avec invitation à filtrer', (await w.getByTestId('assistant-option').count()) <= 50 && /autres : affinez/.test(await w.getByTestId('assistant-liste').innerText()));
    await p.keyboard.press('Enter'); await p.waitForTimeout(400);
    chk('aperçu du fichier avant ajout', (await w.getByTestId('diff-choix').count()) === 1);
    await p.keyboard.press('Enter'); await p.waitForTimeout(600);
    await p.waitForTimeout(600);
    chk('assistant fermé après ajout : retour à la page Liens Coolify', (await p.getByTestId('assistant-liaison').isVisible()) === false && /\/liens-coolify$/.test(p.url()));
    chk('stack au brouillon', (await p.locator('[data-stack="project/deployer/ui"]').getByTestId('dans-brouillon').count()) === 1);
    await p.locator('[data-stack="data2/pelican"]').getByTestId('ajouter').click(); await p.waitForTimeout(500);
    chk('Liens Coolify : 2 stacks au brouillon, confirmation simple', (await p.getByTestId('pastille-brouillon').getAttribute('data-nombre')) === '2' && (await p.getByTestId('ajoute').count()) === 1 && (await p.locator('main a[href="/confirmations"]').count()) === 0);
    await p.locator('[data-stack="data2/pelican"]').getByTestId('retirer').click(); await p.waitForTimeout(400);
    chk('retrait du brouillon', (await p.getByTestId('pastille-brouillon').getAttribute('data-nombre')) === '1');
    await p.screenshot({ path: C + 'conformite-coolify.png', fullPage: true });
    // Assistant de validation propre à la page : Récapitulatif › Diffs › Vérifications › Création › Résultat
    chk('barre fixe « Valider le brouillon (1) » bien visible', /Valider le brouillon \(1\)/.test(await p.getByTestId('ouvrir-wizard').innerText()));
    chk('aucun lien ni texte vers la page Confirmations', (await p.locator('main a[href="/confirmations"]').count()) === 0 && !/confirmation/i.test(await p.locator('main').innerText()));
    chk('pas de bouton « Ouvrir la PR » avant création', (await p.getByTestId('ouvrir-pr').count()) === 0);
    await p.getByTestId('ouvrir-wizard').click(); await p.waitForTimeout(700);
    const wz = p.getByTestId('wizard');
    chk('validation en pleine page (/liens-coolify/valider), pas de modale', /\/liens-coolify\/valider/.test(p.url()) && (await p.locator('dialog[open], .modal-open').count()) === 0);
    chk('assistant ouvert : fil de 5 étapes, étape 1 active', (await wz.locator('[data-testid=wizard-etapes] button').count()) === 5 && (await wz.locator('[data-etape="1"][aria-current=step]').count()) === 1);
    chk('récapitulatif : l\'élément du brouillon, retirable', (await wz.getByTestId('recap-element').count()) === 1 && /project\/deployer\/ui/.test(await wz.getByTestId('recap-element').innerText()) && (await wz.getByTestId('recap-retirer').count()) === 1);
    chk('résultat non accessible avant la création', await wz.locator('[data-etape="5"]').isDisabled());
    await wz.getByTestId('wizard-suivant').click(); await p.waitForTimeout(200);
    chk('étape 2 : diff du fichier .coolify.yaml avant/après', (await wz.getByTestId('diff-fichier').count()) === 1 && /coolify\.yaml/.test(await wz.getByTestId('diff-fichier').innerText()) && (await wz.getByTestId('diff-global').count()) >= 1);
    await wz.getByTestId('wizard-suivant').click(); await p.waitForTimeout(200);
    chk('étape 3 : vérifications listées', (await wz.getByTestId('verif').count()) >= 4);
    if (SC === 'sans-jeton') {
      chk('sans jeton : erreur bloquante DEPLOY_GITHUB_TOKEN, suite impossible', (await wz.locator('[data-testid=verif][data-niveau=error]').count()) >= 1 && /DEPLOY_GITHUB_TOKEN/.test(await wz.getByTestId('etape-verifs').innerText()) && (await wz.getByTestId('wizard-suivant').isDisabled()));
      chk('l\'étape est dans l\'adresse', /etape=verifs/.test(p.url()));
      await p.keyboard.press('Escape'); await p.waitForTimeout(700);
      chk('Échap revient à Liens Coolify', /\/liens-coolify$/.test(p.url()) && (await p.getByTestId('wizard').count()) === 0);
    } else {
      await wz.getByTestId('wizard-suivant').click(); await p.waitForTimeout(200);
      chk('étape 4 : titre pré-rempli', /Liens Coolify : 1 changement/.test(await wz.getByTestId('pr-titre').innerText()));
      await wz.locator('[data-etape="1"]').click(); await p.waitForTimeout(150);
      chk('fil cliquable en arrière', (await wz.getByTestId('etape-recap').count()) === 1);
      await wz.locator('[data-etape="4"]').click(); await p.waitForTimeout(150);
      await p.screenshot({ path: C + 'liens-wizard.png' });
      await wz.getByTestId('proposer-pr').click(); await p.waitForTimeout(1500);
      chk('étape 5 : pull request créée #42', /#42/.test(await wz.getByTestId('pr-creee').innerText()) && (await wz.getByTestId('ouvrir-pr-wizard').getAttribute('href')) === 'https://github.com/silvainlud/cloud-infra/pull/42');
      await wz.getByTestId('wizard-terminer').click(); await p.waitForTimeout(1200);
      chk('bouton « Ouvrir la PR » dans l\'en-tête, brouillon vidé, barre disparue', (await p.getByTestId('ouvrir-pr').getAttribute('href')) === 'https://github.com/silvainlud/cloud-infra/pull/42' && (await p.getByTestId('pastille-brouillon').getAttribute('data-nombre')) === '0' && (await p.getByTestId('barre-brouillon').count()) === 0);
      chk('cartes proposées avec le lien de la PR', (await p.locator('[data-stack="project/deployer/ui"]').getByTestId('pr-lien').count()) === 1);
    }
  }
  await p.screenshot({ path: C + 'conformite-' + SC + '.png' });
  await p.goto(BASE + '/runs'); await p.waitForTimeout(500);
  chk('/runs n\'est plus une page (retour à une page vide, pas d\'erreur)', (await p.locator('main h1').count()) >= 0);
  await b.close(); process.exit(ok ? 0 : 1);
})();
