// Page Traefik : routes par serveur (cartes, exposition), fichiers dynamiques parsés (comparaison dépôt ↔ déployé, graphe), synchronisation.
// API simulée : python3 web/tests/mock/tmock.py 8765 [vide] ; variables : BASE, CAPTURES (avec « / » final), SCENARIO = normal | vide.
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
const SC = process.env.SCENARIO || 'normal';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 1000 }, colorScheme: 'dark' })).newPage();
  p.on('pageerror', (e) => { console.log('pageerror', e.message); ok = false; });
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/traefik'); await p.waitForTimeout(1000);
  chk('aucun <table>', (await p.locator('main table').count()) === 0);
  if (SC === 'vide') {
    chk('non configurée, signalé (icône + info-bulle)', /non configurée/.test(await p.getByTestId('synchro-ko').getAttribute('data-tip')));
    await p.getByTestId('onglet-dynamique').click();
    chk('absence de fichiers dynamiques dite clairement', /Aucun dossier commun\/traefik\/dynamic/.test(await p.getByTestId('dynamique-absent').innerText()));
    await p.getByTestId('onglet-synchro').click();
    chk('variables manquantes nommées', /DEPLOY_TRAEFIK_COOLIFY/.test(await p.getByTestId('traefik-config').innerText()));
    await p.screenshot({ path: C + 'traefik-vide.png', fullPage: true });
  } else {
    chk('serveurs data2 et project', (await p.getByTestId('serveur-data2').isVisible()) && (await p.getByTestId('serveur-project').isVisible()));
    chk('URL non renseignée explicite avec le fichier fautif', /src\/sans-url\/endpoint\.md/.test(await p.getByTestId('url-non-renseignee').first().innerText()));
  chk('logo de l\'application dans les cartes de stacks', (await p.locator('[data-testid=carte-stack] img').count()) >= 3);
    chk('carte par stack, y compris deployer/ui', (await p.getByText('deployer/ui').count()) > 0);
    chk('icônes réseau : public et VPN requis', (await p.getByTestId('icone-public').count()) > 0 && (await p.getByTestId('icone-vpn').count()) > 0);
    chk('icône OIDC cumulée avec l\'accès', (await p.getByTestId('icone-oidc').count()) === 2 && (await p.locator('[data-reseau=restreint_vpn][data-auth=oidc_forward_auth]').count()) === 1);
    chk('DNS Headscale : présent et manquant signalés', (await p.getByTestId('icone-dns-ok').count()) > 0 && (await p.getByTestId('icone-dns-manquant').count()) === 1);
    chk('info-bulle accessible (aria-label + libellé complet)', /Accès restreint · VPN requis — réservé au réseau Headscale/.test(await p.getByTestId('icone-vpn').first().getAttribute('data-tip')) && /Accès restreint/.test(await p.getByTestId('icone-vpn').first().locator('[role=img]').getAttribute('aria-label')));
    chk('plus de badges texte d\'exposition', (await p.locator('main .badge:has-text("private-app")').count()) === 0);
    await p.getByTestId('icone-vpn').first().hover(); await p.waitForTimeout(300);
    await p.screenshot({ path: C + 'traefik-routes.png', fullPage: true });
    await p.getByTestId('onglet-dynamique').click(); await p.waitForTimeout(300);
    chk('lot commun : 2 fichiers', (await p.getByTestId('fichier-dynamique').count()) === 2);
    await p.getByRole('tab', { name: /^data2/ }).click(); await p.waitForTimeout(300);
    chk('lot data2 : 5 fichiers (yaml, certificat, erreur)', (await p.getByTestId('fichier-dynamique').count()) === 5);
    chk('YAML illisible signalé', await p.getByText('YAML illisible').isVisible());
    chk('certificat sans contenu', await p.getByText('contenu non affiché').isVisible());
    chk('comparaison : fichier absent de la dernière synchro', (await p.locator('[data-sync=ok]').count()) > 0 && (await p.locator('[data-sync=absent]').count()) > 0);
    await p.getByRole('button', { name: 'Voir le détail' }).nth(1).click();
    chk('valeur secrète masquée', (await p.getByText('(masqué)').count()) > 0);
    await p.screenshot({ path: C + 'traefik-dynamique.png', fullPage: true });
    await p.getByRole('button', { name: /Routeurs → services/ }).click(); await p.waitForTimeout(800);
    chk('graphe routeurs → services', (await p.getByTestId('noeud-dynamique').count()) >= 4);
    await p.screenshot({ path: C + 'traefik-graphe.png', fullPage: true });
    await p.getByTestId('onglet-synchro').click(); await p.waitForTimeout(300);
    chk('historique en cartes', (await p.getByTestId('operation').count()) === 2);
    chk('diff de la prochaine synchro : non disponible avec la raison', /non disponible/.test(await p.getByTestId('simulation').innerText()));
    await p.screenshot({ path: C + 'traefik-synchro.png', fullPage: true });
  }
  await b.close(); process.exit(ok ? 0 : 1);
})();
