// Panneau d'un connecteur de bord (Playwright) : clic, mise en avant des liens, Échap, fil d'Ariane. Variables : BASE, THEME, CAPTURES (avec « / » final).
const { chromium } = require(process.env.PW || 'playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765', C = process.env.CAPTURES || '', theme = process.env.THEME || 'light';
let fails = 0; const chk = (n, ok, extra = '') => { console.log((ok ? 'OK  ' : 'KO  ') + n + (ok ? '' : ' ' + extra)); if (!ok) fails++; };
(async () => {
  const b = await chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await b.newPage({ viewport: { width: 1600, height: 1000 }, colorScheme: theme });
  await p.goto(BASE + '/diagramme?focus=data2/paperless'); await p.waitForTimeout(2500);
  const panel = () => p.locator('aside[aria-label="Détail"]');
  const chip = (stack, key) => p.locator(`[data-port="${key}"][data-port-owner="${stack}"]`);
  const dimmed = () => p.evaluate(() => [...document.querySelectorAll('.react-flow__edge-path')].filter((e) => +getComputedStyle(e).opacity < 0.5).length);
  // HTTP entrant : domaines, fil d'Ariane, liens mis en avant
  await p.keyboard.press('Escape'); await p.waitForTimeout(500);
  await chip('data2/paperless', 'in:http').click(); await p.waitForTimeout(900);
  let t = await panel().innerText();
  chk('titre HTTP exposé', /HTTP exposé/.test(t), t.slice(0, 120));
  chk('section Exposition avec domaine', /paperless\.silvain\.eu/.test(t), t.slice(0, 300));
  chk('fil d\'Ariane serveur › stack › connecteur', await panel().locator('nav[aria-label="Fil d\'Ariane"]').innerText().then((x) => /data2/.test(x) && /paperless/.test(x) && /HTTP/.test(x)));
  chk('liens du connecteur en avant, le reste estompé', (await dimmed()) > 0);
  await p.screenshot({ path: C ? `${C}21-connecteur-http-${theme}.png` : undefined });
  // Échap : retour à la stack, puis rien
  await p.keyboard.press('Escape'); await p.waitForTimeout(600);
  t = await panel().innerText().catch(() => '');
  chk('Échap remonte à la stack', /Stack · data2/.test(t) && /paperless/.test(t), t.slice(0, 120));
  // fil d'Ariane : stack
  await chip('data2/paperless', 'in:http').click(); await p.waitForTimeout(700);
  await panel().locator('nav[aria-label="Fil d\'Ariane"] button', { hasText: 'paperless' }).click(); await p.waitForTimeout(600);
  t = await panel().innerText();
  chk('fil d\'Ariane : retour à la stack', /Stack · data2/.test(t), t.slice(0, 120));
  // sauvegarde
  const bk = p.locator('[data-port^="svc:backup"][data-port-owner="data2/paperless"]').first();
  if (await bk.count()) { await bk.click(); await p.waitForTimeout(700); t = await panel().innerText(); chk('connecteur sauvegarde : jobs, cron, dernier ping', /Sauvegarde (Databasus|Zerobyte)/.test(t) && /dernier ping/.test(t) && /Healthchecks/.test(t), t.slice(0, 200)); await p.screenshot({ path: C ? `${C}21-connecteur-sauvegarde-${theme}.png` : undefined }); }
  else chk('connecteur sauvegarde présent', false);
  // VPN et SSO sur une stack qui en a
  const vpn = p.locator('[data-port="svc:vpn"]').first();
  await vpn.click(); await p.waitForTimeout(700); t = await panel().innerText();
  chk('connecteur VPN : rôle', /VPN/.test(t) && /(Nœud tailnet|Client tailnet|Serveur Headscale)/.test(t), t.slice(0, 200));
  const sso = p.locator('[data-port="svc:sso"]').first();
  await sso.click(); await p.waitForTimeout(700); t = await panel().innerText();
  chk('connecteur SSO', /SSO Keycloak/.test(t), t.slice(0, 120));
  await p.screenshot({ path: C ? `${C}21-connecteur-sso-${theme}.png` : undefined });
  await b.close();
  console.log(fails ? 'ECHEC' : 'TOUT OK'); process.exit(fails ? 1 : 0);
})();
