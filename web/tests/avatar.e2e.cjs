// Avatar OIDC dans la barre de navigation. API simulée : PICTURE=ok|casse|(vide) python3 web/tests/mock/mock.py 8765 ; lancer avec la même valeur : PICTURE=ok node web/tests/avatar.e2e.cjs
const { chromium } = require('playwright-core');
const BASE = process.env.BASE || 'http://127.0.0.1:8765';
const MODE = process.env.PICTURE || '';
let ok = true; const chk = (n, c) => { console.log(c ? 'OK ' : 'KO ', n); ok = ok && !!c; };
(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', args: ['--no-sandbox'] });
  const p = await (await b.newContext({ viewport: { width: 1280, height: 900 } })).newPage();
  const errs = []; p.on('pageerror', (e) => errs.push(e.message));
  await p.goto(BASE + '/'); await p.waitForTimeout(1500);
  const btn = p.getByTestId('user-menu');
  const img = btn.locator('img');
  chk('anneau du rôle conservé', (await p.getByTestId('role-ring').getAttribute('data-role')) === 'operator');
  if (MODE === 'ok') {
    chk('image affichée', (await img.count()) === 1);
    chk('image chargée', await img.evaluate((i) => i.complete && i.naturalWidth > 0));
    chk('referrerpolicy no-referrer', (await img.getAttribute('referrerpolicy')) === 'no-referrer');
    chk('pas d\'initiales', (await btn.locator('span.text-xs').count()) === 0);
  } else {
    chk('pas d\'image (repli)', (await img.count()) === 0);
    chk('initiales affichées', (await btn.locator('span.text-xs').innerText()) === 'D');
  }
  chk('aucune exception JavaScript', errs.length === 0);
  await b.close(); process.exit(ok ? 0 : 1);
})();
