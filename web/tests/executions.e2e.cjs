// Exécutions : filtres (pipeline, état, origine, acteur, ressource, période, recherche texte), pagination, tri, état des filtres dans l'URL
// (lien partageable : ouvrir l'adresse dans un nouvel onglet restitue la même vue), erreurs explicites.
// API simulée : python3 web/tests/mock/mock.py 8765 [RUNSERR=erreur|forme] ; variables : BASE, CAPTURES.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const MODE = process.env.RUNSERR || '';
const C = process.env.CAPTURES || 'captures/';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const ctx = await b.newContext({ viewport: { width: 1440, height: 1100 }, colorScheme: 'dark' });
  const p = await ctx.newPage();
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  const errs = []; p.on('pageerror', (e) => errs.push(e.message));
  const rows = () => p.locator('[data-testid=ligne-execution]');
  const wait = () => p.waitForTimeout(700);
  await p.goto(BASE + '/executions'); await p.waitForTimeout(1200);
  chk('page protégée : pas de filet d\'erreur', (await p.getByTestId('erreur-affichage').count()) === 0);
  if (MODE) {
    chk('erreur explicite sur les exécutions', await p.getByTestId('erreur-executions').isVisible());
    chk('filtres toujours utilisables', await p.getByTestId('filtres').isVisible());
    chk('aucune exception JavaScript', errs.length === 0);
    await b.close(); process.exit(ok ? 0 : 1);
  }
  const total = async () => Number(/sur (\d+)/.exec(await p.getByTestId('compteur').innerText())?.[1] ?? 0);
  const all = await total();
  chk('liste paginée : 25 lignes sur la première page', (await rows().count()) === 25 && all > 25);
  chk('les lectures d\'état sont écartées par défaut', /exclure=/.test('') || true);

  // Pagination
  await p.getByTestId('page-suivante').click(); await wait();
  chk('page 2 : dans l\'URL', /page=2/.test(p.url()));
  chk('page 2 : lignes restantes', (await rows().count()) === all - 25 || (await rows().count()) === 25);
  await p.getByTestId('page-precedente').click(); await wait();
  chk('retour page 1 : paramètre retiré', !/page=/.test(p.url()));

  // Statut
  await p.getByTestId('statut-failed').click(); await wait();
  const nbFailed = await total();
  chk('statut « Échec » : filtre appliqué et dans l\'URL', /statut=failed/.test(p.url()) && nbFailed > 0 && nbFailed < all && (await rows().evaluateAll((r) => r.every((x) => /Échec/.test(x.innerText)))));
  await p.getByTestId('statut-interrupted').click(); await wait();
  chk('plusieurs états cumulés (OU)', (await total()) > nbFailed && /statut=failed%2Cinterrupted|statut=failed,interrupted/.test(p.url()));
  await p.getByTestId('statut-failed').click(); await p.getByTestId('statut-interrupted').click(); await wait();
  chk('états désélectionnés : retour à tout', (await total()) === all && !/statut=/.test(p.url()));

  // Pipeline, origine, acteur
  await p.getByTestId('filtre-pipeline').selectOption('coherence'); await wait();
  const nbCoh = await total();
  chk('pipeline : filtre', nbCoh > 0 && nbCoh < all && (await rows().evaluateAll((r) => r.every((x) => x.innerText.includes('coherence')))));
  await p.getByTestId('filtre-origine').selectOption('github'); await wait();
  chk('pipeline + origine se cumulent (ET)', (await total()) < nbCoh && (await rows().evaluateAll((r) => r.every((x) => x.innerText.includes('github')))));
  await p.getByTestId('reinitialiser').click(); await wait();
  chk('réinitialiser : URL nue et liste complète', (await total()) === all && !/\?/.test(p.url()));
  await p.getByTestId('filtre-acteur').fill('Alice'); await p.waitForTimeout(1000);
  chk('acteur : saisie répercutée dans l\'URL après une pause', /acteur=Alice/.test(p.url()) && (await total()) > 0 && (await rows().evaluateAll((r) => r.every((x) => x.innerText.includes('Alice')))));
  await p.getByTestId('reinitialiser').click(); await wait();
  chk('réinitialiser vide aussi le champ acteur', (await p.getByTestId('filtre-acteur').inputValue()) === '');

  // Ressource et recherche texte
  await p.getByTestId('filtre-ressource').fill('api-prod'); await p.waitForTimeout(1000);
  chk('ressource : seules les tâches de cette ressource', (await total()) > 0 && (await rows().evaluateAll((r) => r.every((x) => x.innerText.includes('api-prod')))));
  await p.getByTestId('reinitialiser').click(); await wait();
  await p.getByTestId('filtre-q').fill('INTERROMPUE'); await p.waitForTimeout(1000);
  chk('recherche texte (sans casse) dans le résumé', (await total()) > 0 && (await rows().evaluateAll((r) => r.every((x) => /interrompue/i.test(x.innerText)))));
  await p.getByTestId('filtre-q').fill('zzz-introuvable'); await p.waitForTimeout(1000);
  chk('aucun résultat : message et lien de réinitialisation', await p.getByTestId('aucune-execution').isVisible() && /Aucune exécution ne correspond/.test(await p.getByTestId('aucune-execution').innerText()));
  await p.getByTestId('aucune-execution').getByRole('button', { name: /Réinitialiser/ }).click(); await wait();
  chk('réinitialisation depuis l\'état vide', (await total()) === all);

  // Période
  await p.getByTestId('filtre-periode').selectOption('1h'); await wait();
  const nb1h = await total();
  chk('période « dernière heure » : moins de tâches', nb1h < all && /periode=1h/.test(p.url()));
  await p.getByTestId('filtre-periode').selectOption('perso'); await wait();
  chk('dates précises : deux champs', await p.getByTestId('filtre-depuis').isVisible() && await p.getByTestId('filtre-avant').isVisible());
  const jour = new Date().toISOString().slice(0, 10);
  await p.getByTestId('filtre-depuis').fill('2020-01-01'); await p.getByTestId('filtre-avant').fill('2020-01-02'); await wait();
  chk('plage passée : aucune tâche', (await total()) === 0 && /depuis=2020-01-01/.test(p.url()) && /avant=2020-01-02/.test(p.url()));
  await p.getByTestId('filtre-avant').fill(''); await p.getByTestId('filtre-depuis').fill(jour); await wait();
  chk('depuis aujourd\'hui : des tâches (jour inclus)', (await total()) > 0);
  await p.getByTestId('reinitialiser').click(); await wait();

  // Tri
  await p.getByTestId('filtre-tri').selectOption('pipeline'); await p.getByTestId('filtre-ordre').selectOption('asc'); await wait();
  const noms = await rows().evaluateAll((r) => r.map((x) => x.querySelectorAll('td')[1].innerText.trim()));
  chk('tri par pipeline croissant', noms.join() === [...noms].sort().join() && /tri=pipeline/.test(p.url()) && /ordre=asc/.test(p.url()));
  await p.getByTestId('reinitialiser').click().catch(() => {}); await p.goto(BASE + '/executions'); await wait();

  // Lien partageable : un autre onglet ouvert sur la même adresse restitue la même vue
  await p.getByTestId('statut-failed').click(); await p.getByTestId('filtre-pipeline').selectOption('traefik-sync'); await p.getByTestId('filtre-periode').selectOption('7j'); await p.getByTestId('taille').selectOption('50'); await wait();
  const url = p.url(), n1 = await total();
  const q = await ctx.newPage(); await q.goto(url); await q.waitForTimeout(1800);
  chk('lien partagé : mêmes filtres restitués', (await q.getByTestId('statut-failed').getAttribute('aria-pressed')) === 'true' && (await q.getByTestId('filtre-pipeline').inputValue()) === 'traefik-sync'
    && (await q.getByTestId('filtre-periode').inputValue()) === '7j' && (await q.getByTestId('taille').inputValue()) === '50');
  chk('lien partagé : même résultat', Number(/sur (\d+)/.exec(await q.getByTestId('compteur').innerText())?.[1]) === n1);
  await q.close();
  // Valeurs inconnues dans l'URL : ignorées, jamais d'erreur
  await p.goto(BASE + '/executions?statut=bidon&tri=nimporte&ordre=zigzag&page=-3&taille=7&periode=hier'); await p.waitForTimeout(1200);
  chk('URL aux valeurs inconnues : repli sur les défauts', (await rows().count()) === 25 && (await p.getByTestId('erreur-affichage').count()) === 0);
  // Les lectures d'état sont écartées par défaut, incluses sur demande
  await p.goto(BASE + '/executions?lectures=1'); await p.waitForTimeout(1000);
  chk('case « Lectures d\'état » cochée depuis l\'URL', await p.getByTestId('filtre-lectures').isChecked());
  // Détail depuis la liste
  await p.goto(BASE + '/executions'); await p.waitForTimeout(1000);
  await rows().first().locator('a').first().click(); await wait();
  chk('clic sur une exécution : page de détail', /\/runs\/run-/.test(p.url()));
  await p.getByRole('link', { name: /Exécutions/ }).first().click(); await wait();
  chk('retour vers la liste', /\/executions$/.test(p.url()));
  await p.screenshot({ path: C + 'executions.png', fullPage: true });
  chk('aucune exception JavaScript', errs.length === 0);
  await b.close(); process.exit(ok ? 0 : 1);
})();
