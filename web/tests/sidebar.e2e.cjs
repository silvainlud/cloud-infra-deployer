// Barre latérale : navigation en sections repliables (Déploiement, Infrastructure, Conformité), état mémorisé, clavier, repli en icônes (infobulles, état mémorisé), tiroir mobile, pied (puce du clone, avatar), pas de débordement.
// API simulée : python3 web/tests/mock/mock.py 8765 ; variables : BASE, CAPTURES (« / » final).
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const C = process.env.CAPTURES || 'captures/';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
const debordement = (p) => p.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark' })).newPage();
  const errs = []; p.on('pageerror', (e) => errs.push(e.message));
  await p.addInitScript(() => localStorage.setItem('deployer-theme', 'dark'));
  await p.goto(BASE + '/pipelines'); await p.waitForTimeout(1200);
  const side = p.getByTestId('sidebar'), nav = p.locator('nav[aria-label=Principal]');
  chk('barre latérale à gauche, dépliée', (await side.getAttribute('data-collapsed')) === 'non' && (await side.boundingBox()).x === 0 && (await side.boundingBox()).width > 200);
  chk('plus de bandeau horizontal en haut (pas de header sur desktop)', !(await p.locator('header').first().isVisible()));
  chk('trois sections dans l\'ordre, celle de la page active (Déploiement) ouverte d\'office', (await nav.locator('button[data-nav=groupe]').evaluateAll((a) => a.map((x) => x.getAttribute('aria-label')))).join() === 'Déploiement,Infrastructure,Conformité' && (await nav.locator('[data-groupe=deploiement]').getAttribute('data-ouvert')) === 'oui' && (await nav.locator('[data-groupe=infrastructure]').getAttribute('data-ouvert')) === 'non' && (await nav.locator('a').evaluateAll((a) => a.map((x) => x.getAttribute('aria-label')))).join() === 'Tableau de bord,Applications,Pipelines,Exécutions');
  chk('libellés visibles', /Pipelines/.test(await nav.innerText()) && /Tableau de bord/.test(await nav.innerText()));
  chk('page active signalée (aria-current + barre primaire)', (await nav.locator('a[aria-current=page]').count()) === 1 && (await nav.locator('a[aria-label=Pipelines]').getAttribute('class')).includes('border-primary'));
  chk('puce du clone et bouton de synchronisation en pied', (await side.getByTestId('depot-sha').isVisible()) && (await side.getByTestId('depot-sync').isVisible()));
  chk('un seul bouton « Synchroniser » nommé ainsi', (await p.getByRole('button', { name: 'Synchroniser' }).count()) === 0);
  chk('avatar + anneau de rôle en pied', (await side.getByTestId('role-ring').getAttribute('data-role')) === 'operator');
  await p.getByTestId('user-menu').click();
  chk('menu du compte : thème et déconnexion', (await p.locator('[data-theme-choice]').count()) === 3 && (await p.getByRole('menuitem', { name: /déconnecter/i }).isVisible()));
  await p.screenshot({ path: C + 'sidebar-menu-compte.png' });
  await p.keyboard.press('Escape');
  // Sections : ouverture, page active, mémorisation, clavier
  await nav.locator('button[aria-label=Conformité]').click(); await p.waitForTimeout(200);
  chk('Conformité se déplie : Liens Coolify et Confirmations', (await nav.locator('[data-groupe=conformite] a').count()) === 2 && (await nav.locator('button[aria-label=Conformité]').getAttribute('aria-expanded')) === 'true');
  await nav.locator('a[aria-label=Confirmations]').click(); await p.waitForTimeout(600);
  chk('page Confirmations active, section marquée', /\/confirmations$/.test(p.url()) && (await nav.locator('a[aria-label=Confirmations][aria-current=page]').count()) === 1 && (await nav.locator('a[aria-current=page]').count()) === 1);
  await nav.locator('button[aria-label=Déploiement]').click(); await p.waitForTimeout(150);
  chk('section repliable à la main', (await nav.locator('[data-groupe=deploiement] a').count()) === 0);
  await p.reload(); await p.waitForTimeout(900);
  chk('état des sections mémorisé après rechargement (Déploiement replié, Conformité ouverte)', (await nav.locator('[data-groupe=deploiement]').getAttribute('data-ouvert')) === 'non' && (await nav.locator('[data-groupe=conformite]').getAttribute('data-ouvert')) === 'oui');
  await p.goto(BASE + '/traefik'); await p.waitForTimeout(900);
  chk('la section de la page active s\'ouvre d\'office (Infrastructure)', (await nav.locator('[data-groupe=infrastructure]').getAttribute('data-ouvert')) === 'oui' && (await nav.locator('a[aria-label=Traefik][aria-current=page]').count()) === 1);
  await nav.locator('button[aria-label=Infrastructure]').focus(); await p.keyboard.press('ArrowDown');
  chk('clavier : ↓ passe à la première page de la section', (await p.evaluate(() => document.activeElement.getAttribute('aria-label'))) === 'Sauvegardes');
  await p.keyboard.press('ArrowLeft');
  chk('clavier : ← replie la section et revient sur son en-tête', (await p.evaluate(() => document.activeElement.getAttribute('aria-label'))) === 'Infrastructure' && (await nav.locator('[data-groupe=infrastructure]').getAttribute('data-ouvert')) === 'non');
  await p.keyboard.press('ArrowRight');
  chk('clavier : → déplie', (await nav.locator('[data-groupe=infrastructure]').getAttribute('data-ouvert')) === 'oui');
  await p.keyboard.press('End');
  chk('clavier : Fin va à la dernière entrée visible', (await p.evaluate(() => document.activeElement.getAttribute('aria-label'))) === 'Confirmations');
  await p.goto(BASE + '/pipelines'); await p.waitForTimeout(900);
  await p.screenshot({ path: C + 'sidebar-deplie.png' });
  // repli
  await p.getByTestId('sidebar-toggle').click(); await p.waitForTimeout(400);
  chk('repliée en icônes', (await side.getAttribute('data-collapsed')) === 'oui' && (await side.boundingBox()).width < 100);
  chk('libellés masqués, icônes conservées', !/Pipelines/.test(await nav.innerText()) && (await nav.locator('a svg').count()) >= 10);
  await nav.locator('a[aria-label=Traefik]').hover(); await p.waitForTimeout(500);
  chk('infobulle au survol', (await p.locator('.tooltip[data-tip="Traefik"]').count()) === 1 && (await p.locator('.tooltip[data-tip="Traefik"]').evaluate((e) => getComputedStyle(e, ':before').content)) !== 'none');
  chk('contenu élargi, pas de débordement', !(await debordement(p)));
  await p.screenshot({ path: C + 'sidebar-replie.png' });
  await p.reload(); await p.waitForTimeout(1000);
  chk('état mémorisé après rechargement', (await p.getByTestId('sidebar').getAttribute('data-collapsed')) === 'oui');
  await p.getByTestId('user-menu').click();
  chk('menu du compte replié : visible dans la fenêtre', await p.getByRole('menuitem', { name: /déconnecter/i }).isVisible() && (await p.getByRole('menuitem', { name: /déconnecter/i }).boundingBox()).x + 100 < 1440);
  await p.screenshot({ path: C + 'sidebar-replie-compte.png' });
  await p.keyboard.press('Escape'); await p.getByTestId('user-menu').click();
  await p.getByTestId('sidebar-toggle').click(); await p.waitForTimeout(300);
  chk('redéplie', (await p.getByTestId('sidebar').getAttribute('data-collapsed')) === 'non');
  // mobile
  for (const w of [390, 768]) {
    await p.setViewportSize({ width: w, height: 844 }); await p.goto(BASE + '/pipelines'); await p.waitForTimeout(900);
    chk(`mobile ${w} : pas de barre latérale, hamburger`, (await p.getByTestId('sidebar').count()) === 0 && (await p.getByRole('button', { name: 'Menu' }).isVisible()));
    chk(`mobile ${w} : pas de débordement horizontal`, !(await debordement(p)));
    await p.getByRole('button', { name: 'Menu' }).click(); await p.waitForTimeout(300);
    chk(`mobile ${w} : tiroir ouvert, entrées et pied`, (await p.getByTestId('sidebar').isVisible()) && (await p.getByTestId('depot-sync').isVisible()) && (await p.getByTestId('user-menu').isVisible()) && /Pipelines/.test(await nav.innerText()));
    if (w === 390) await p.screenshot({ path: C + 'sidebar-mobile.png' });
    if ((await nav.locator('button[aria-label=Infrastructure]').getAttribute('aria-expanded')) !== 'true') await nav.locator('button[aria-label=Infrastructure]').click();
    await nav.locator('a[aria-label=Traefik]').click(); await p.waitForTimeout(600);
    chk(`mobile ${w} : tiroir refermé après navigation`, /\/traefik$/.test(p.url()) && (await p.getByTestId('sidebar').count()) === 0);
    await p.getByRole('button', { name: 'Menu' }).click(); await p.mouse.click(w - 5, 400); await p.waitForTimeout(300);
    chk(`mobile ${w} : fond cliquable referme`, (await p.getByTestId('sidebar').count()) === 0);
  }
  chk('aucune exception JavaScript', errs.length === 0);
  await b.close(); process.exit(ok ? 0 : 1);
})();
