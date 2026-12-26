// Génère <dossier>/index.html à partir de resultats.tsv (nom, slug, code, durée, script), logs/<slug>.log (lignes « OK  … » / « KO  … ») et captures/*.png.
// Sans dépendance. Usage : node tests/rapport.cjs tests/rapport
const fs = require('fs'), path = require('path');
const dir = path.resolve(process.argv[2] || 'tests/rapport');
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const lire = (f) => { try { return fs.readFileSync(f, 'utf8'); } catch { return ''; } };
const scen = lire(path.join(dir, 'resultats.tsv')).split('\n').filter(Boolean).map((l) => {
  const [nom, slug, code, duree, script] = l.split('\t');
  const log = lire(path.join(dir, 'logs', slug + '.log'));
  const checks = log.split('\n').map((x) => /^(OK|KO)\s+(.*)$/.exec(x)).filter(Boolean).map((m) => ({ ok: m[1] === 'OK', texte: m[2] }));
  const erreurs = log.split('\n').filter((x) => /pageerror|Error|waiting for|^\s+at /.test(x) && !/^(OK|KO)/.test(x)).slice(0, 12);
  return { nom, slug, code: Number(code), duree: Number(duree), script, checks, erreurs, log };
});
const erreur = lire(path.join(dir, 'erreur.txt')).trim();
const caps = fs.existsSync(path.join(dir, 'captures')) ? fs.readdirSync(path.join(dir, 'captures')).filter((f) => f.endsWith('.png')).sort() : [];
const total = scen.reduce((n, s) => n + s.checks.length, 0), ko = scen.reduce((n, s) => n + s.checks.filter((c) => !c.ok).length, 0);
const echecs = scen.filter((s) => s.code !== 0).length;
const html = `<!doctype html><html lang="fr" data-theme="dark"><head><meta charset="utf-8"><title>Rapport e2e</title>
<style>body{font:14px/1.5 system-ui,sans-serif;background:#12151c;color:#e6e8ee;margin:0;padding:24px;max-width:1100px;margin:auto}
h1{font-size:20px}h2{font-size:15px;margin:0}.ok{color:#4ade80}.ko{color:#f87171}.mut{color:#8b93a7}
section{border:1px solid #2a3040;border-radius:10px;margin:12px 0;padding:12px 16px;background:#181c26}
section.bad{border-color:#7f1d1d}ul{list-style:none;padding:0;margin:8px 0 0}li{padding:1px 0}
pre{background:#0d1017;padding:8px;border-radius:6px;overflow:auto;font-size:12px}details{margin-top:6px}
.caps{display:grid;grid-template-columns:repeat(auto-fill,minmax(260px,1fr));gap:12px}.caps img{width:100%;border-radius:6px;border:1px solid #2a3040}
.pill{display:inline-block;padding:0 8px;border-radius:99px;background:#232a3a;margin-left:8px;font-size:12px}</style></head><body>
<h1>Rapport e2e <span class="pill ${echecs || erreur ? 'ko' : 'ok'}">${erreur ? 'interrompu' : echecs ? echecs + ' scénario(s) en échec' : 'tout passe'}</span></h1>
${erreur ? `<section class="bad"><h2 class="ko">✗ Exécution interrompue avant les scénarios</h2><pre class="ko">${esc(erreur)}</pre></section>` : ''}
<p class="mut">${scen.length} scénarios · ${total} vérifications · <span class="${ko ? 'ko' : 'ok'}">${ko} KO</span> · généré le ${new Date().toLocaleString('fr-FR')}</p>
${scen.map((s) => `<section class="${s.code ? 'bad' : ''}"><h2><span class="${s.code ? 'ko' : 'ok'}">${s.code ? '✗' : '✓'}</span> ${esc(s.nom)} <span class="pill">${s.duree} s</span><span class="pill">${esc(s.script)}</span><span class="pill">${s.checks.filter((c) => c.ok).length}/${s.checks.length} OK</span></h2>
<ul>${s.checks.map((c) => `<li class="${c.ok ? 'ok' : 'ko'}">${c.ok ? '✓' : '✗'} <span style="color:#e6e8ee">${esc(c.texte)}</span></li>`).join('')}</ul>
${s.erreurs.length ? `<pre class="ko">${esc(s.erreurs.join('\n'))}</pre>` : ''}
<details><summary class="mut">Sortie complète</summary><pre>${esc(s.log)}</pre></details></section>`).join('\n')}
<h2 style="margin-top:24px">Captures (${caps.length})</h2><div class="caps">${caps.map((f) => `<a href="captures/${encodeURIComponent(f)}"><img loading="lazy" src="captures/${encodeURIComponent(f)}" alt="${esc(f)}"><div class="mut">${esc(f)}</div></a>`).join('')}</div>
</body></html>`;
fs.writeFileSync(path.join(dir, 'index.html'), html);
console.log('Rapport : ' + path.join(dir, 'index.html'));
