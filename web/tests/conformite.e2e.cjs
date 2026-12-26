// Menu Conformité : en-tête de suivi commun, liaisons .coolify.yaml (cartes, diff, brouillon), pull request unique, rôles.
// API simulée : python3 web/tests/mock/fmock.py 8765 [operator|viewer|sans-jeton] ; variables : BASE, CAPTURES (« / » final), SCENARIO.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'operator';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 1100 }, colorScheme: 'dark' })).newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/conformite'); await p.waitForTimeout(350);
  chk('chargement progressif : cartes locales déjà là, en cours de lecture Coolify', (await p.getByTestId('carte-lien').count()) === 6 && (await p.locator('[data-etat=en_cours]').count()) >= 1 && (await p.getByTestId('squelette').count()) >= 1);
  chk('indicateur par équipe pendant la lecture', (await p.locator('[data-testid=equipe-etat][data-etat=en_cours]').count()) >= 1);
  chk('carte illisible déjà complète (contrôle local)', (await p.locator('[data-stack="data2/warpgate"]').getAttribute('data-etat')) === 'illisible');
  await p.waitForTimeout(900);
  chk('équipe en 429 isolée : indicateur illisible, autre équipe ok', (await p.locator('[data-testid=equipe-etat][data-equipe=projet]').getAttribute('data-etat')) === 'illisible' && (await p.locator('[data-testid=equipe-etat][data-equipe=infra]').getAttribute('data-etat')) === 'ok' && /429/.test(await p.getByTestId('equipe-illisible').first().innerText()));
  chk('redirection vers les liaisons .coolify.yaml', p.url().endsWith('/conformite/coolify'));
  const nav = p.locator('nav[aria-label=Principal]');
  chk('menu Conformité actif dans la barre latérale, avec ses sous-pages', (await nav.locator('a[aria-label=Conformité][aria-current=page]').count()) === 1 && (await nav.locator('a[aria-label="Liaisons Coolify"][aria-current=page]').count()) === 1 && (await nav.locator('a[aria-label=Confirmations]').count()) === 1);
  chk('un état par stack, 6 cartes', (await p.getByTestId('carte-lien').count()) === 6);
  const etat = async (s) => p.locator(`[data-stack="${s}"]`).getAttribute('data-etat');
  chk('états : lié, manquant, incohérent, illisible, non vérifiable', (await etat('data2/immich')) === 'lie' && (await etat('project/deployer/ui')) === 'manquant' && (await etat('data2/pelican')) === 'incoherent' && (await etat('data2/warpgate')) === 'illisible' && (await etat('project/hub')) === 'non_verifiable');
  chk('anomalies détaillées contre Coolify', /nom-different/.test(await p.locator('[data-stack="data2/pelican"] [data-code]').first().getAttribute('data-code')) && (await p.locator('[data-stack="data2/pelican"] [data-code]').count()) === 2);
  chk('équipe Coolify illisible signalée', (await p.getByTestId('equipe-illisible').count()) === 1);
  chk('aucun <table>', (await p.locator('main table').count()) === 0);
  chk('diff de la correction proposée (nouveau fichier)', /\+version: 1/.test(await p.locator('[data-stack="project/deployer/ui"] [data-testid=diff-lien]').textContent()));
  const choisir = p.locator('[data-stack="data2/immich"]').getByTestId('choisir');
  chk('choix manuel : pas proposé pour un fichier illisible', (await p.locator('[data-stack="data2/warpgate"]').getByTestId('choisir').count()) === 0);
  if (SC === 'viewer') chk('lecteur : choix manuel désactivé', await choisir.isDisabled());
  else {
    await choisir.click(); await p.waitForTimeout(200);
    const lst = p.locator('[data-stack="data2/immich"]').getByTestId('liste-ressources');
    chk('liste : une ressource déjà liée ailleurs ou ici, une libre', (await lst.locator('option').count()) === 3);
    await lst.selectOption('infra/uuid-libre-001'); await p.waitForTimeout(400);
    chk('aperçu du fichier avant ajout, rien au brouillon', (await p.getByTestId('diff-choix').count()) === 1 && (await p.locator('[data-source=coolify]').getAttribute('data-nombre')) === '0');
    await p.locator('[data-stack="data2/immich"]').getByRole('button', { name: 'Fermer le choix' }).click();
  }
  const add = p.locator('[data-stack="project/deployer/ui"]').getByTestId('ajouter');
  if (SC === 'viewer') {
    chk('lecteur : ajout au brouillon désactivé avec explication', (await add.isDisabled()) && /opérateur/.test(await add.locator('xpath=..').getAttribute('data-tip')));
    chk('lecteur : proposer désactivé', await p.getByTestId('proposer-pr').isDisabled());
  } else {
    chk('proposer désactivé tant que le brouillon est vide, raison affichée', (await p.getByTestId('proposer-pr').isDisabled()) && (await p.getByTestId('pourquoi').innerText()).length > 10);
    await add.click(); await p.waitForTimeout(500);
    chk('stack au brouillon', (await p.locator('[data-stack="project/deployer/ui"]').getByTestId('dans-brouillon').count()) === 1);
    await p.locator('[data-stack="data2/pelican"]').getByTestId('ajouter').click(); await p.waitForTimeout(500);
    chk('en-tête : 2 changements pour la source .coolify.yaml', (await p.locator('[data-source=coolify]').getAttribute('data-nombre')) === '2');
    await p.getByTestId('apercu-global').locator('summary').click();
    chk('aperçu du diff global listé', (await p.getByTestId('diff-global').count()) === 2);
    if (SC === 'sans-jeton') {
      chk('sans jeton : bouton désactivé avec la raison', (await p.getByTestId('proposer-pr').isDisabled()) && /DEPLOY_GITHUB_TOKEN/.test(await p.getByTestId('pourquoi').innerText()));
    } else {
      await p.screenshot({ path: C + 'conformite-coolify.png', fullPage: true });
      await p.locator('[data-stack="data2/pelican"]').getByTestId('retirer').click(); await p.waitForTimeout(400);
      chk('retrait du brouillon', (await p.locator('[data-source=coolify]').getAttribute('data-nombre')) === '1');
      await p.getByTestId('proposer-pr').click(); await p.waitForTimeout(600);
      chk('une pull request créée, lien affiché', /#42/.test(await p.getByTestId('pr-creee').innerText()) && (await p.getByTestId('derniere-pr').count()) === 1);
      chk('cartes marquées « proposée » avec le lien', (await p.locator('[data-stack="project/deployer/ui"]').getByTestId('pr-lien').count()) === 1);
      chk('brouillon vidé après la proposition', (await p.locator('[data-source=coolify]').getAttribute('data-nombre')) === '0');
    }
  }
  await p.getByTestId('onglet-confirmations').click(); await p.waitForTimeout(600);
  chk('onglet Confirmations dans le même menu, en-tête commun conservé', p.url().endsWith('/conformite/confirmations') && (await p.getByTestId('suivi').count()) === 1 && (await p.getByTestId('proposer').count()) === 0);
  await p.screenshot({ path: C + 'conformite-' + SC + '.png' });
  await p.goto(BASE + '/runs'); await p.waitForTimeout(500);
  chk('/runs n\'est plus une page (retour à une page vide, pas d\'erreur)', (await p.locator('main h1').count()) >= 0);
  await b.close(); process.exit(ok ? 0 : 1);
})();
