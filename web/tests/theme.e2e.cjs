// Test de bout en bout du thème (Playwright, API simulée sur 127.0.0.1:8765) : node web/tests/theme.e2e.cjs
const { chromium } = require('playwright-core');
const C='/home/ludwig/Documents/Dev/Silvain.EU/cloud-infra-deployer/web/captures/';
const choisir=async(p,sel)=>{if(!(await p.locator(sel).isVisible()))await p.click('[data-testid=user-menu]');await p.click(sel);};
const th=p=>p.evaluate(()=>document.documentElement.getAttribute('data-theme'));
(async()=>{const b=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
let ok=true;const chk=(n,c)=>{console.log(c?'OK ':'KO ',n);ok=ok&&c;};
// 1. système sombre sans choix
let ctx=await b.newContext({viewport:{width:1600,height:1000},deviceScaleFactor:2,colorScheme:'dark'});let p=await ctx.newPage();
await p.goto('http://127.0.0.1:8765/diagramme');await p.waitForTimeout(2200);
chk('système sombre => dark',await th(p)==='dark');
await p.screenshot({path:C+'17-sombre-diagramme.png'});
await p.locator('.react-flow__node[data-id="data2/keycloak"]').first().click({position:{x:10,y:10}});await p.waitForTimeout(700);
await p.screenshot({path:C+'17-sombre-panneau.png'});
// 2. bascule manuelle clair + persistance
await choisir(p,'[data-theme-choice="light"]');await p.waitForTimeout(300);
chk('bascule clair',await th(p)==='light');
await p.screenshot({path:C+'17-clair-panneau.png'});
await p.reload();await p.waitForTimeout(1500);
chk('persistance après rechargement',await th(p)==='light');
// 3. système : suit prefers-color-scheme en direct
await choisir(p,'[data-theme-choice="system"]');await p.waitForTimeout(200);
chk('système (écran sombre) => dark',await th(p)==='dark');
await p.emulateMedia({colorScheme:'light'});await p.waitForTimeout(300);
chk('suivi live => light',await th(p)==='light');
// 4. pas de flash : thème posé avant rendu
const p2=await ctx.newPage();await p2.addInitScript(()=>localStorage.setItem('deployer-theme','dark'));
await p2.emulateMedia({colorScheme:'light'});
await p2.goto('http://127.0.0.1:8765/',{waitUntil:'domcontentloaded'});
chk('thème dark posé dès domcontentloaded',await th(p2)==='dark');
await p2.waitForTimeout(1500);await p2.screenshot({path:C+'17-sombre-pipelines.png'});
await p2.goto('http://127.0.0.1:8765/');await p2.waitForTimeout(1200);await p2.screenshot({path:C+'17-sombre-executions.png'});
// niveaux conteneurs en sombre
await choisir(p,'[data-theme-choice="dark"]');await p.getByRole('button',{name:'Conteneurs',exact:true}).click();await p.waitForTimeout(2000);
await p.screenshot({path:C+'17-sombre-conteneurs.png'});
console.log(ok?'TOUT OK':'ECHEC');await b.close();})();
