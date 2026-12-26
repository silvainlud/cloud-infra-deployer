// Lance Chrome/Chromium pour les tests e2e : playwright-core vient de web/node_modules (devDependency), le navigateur est trouvé dynamiquement.
// Ordre : CHROME_PATH / PLAYWRIGHT_CHROMIUM_EXECUTABLE (/ CHROME) › google-chrome, google-chrome-stable, chromium, chromium-browser (PATH puis /usr/bin)
// › Chromium téléchargé par Playwright (~/.cache/ms-playwright ou PLAYWRIGHT_BROWSERS_PATH). Sans rien : erreur explicite (voir `chercher()`).
// En ligne de commande (`node tests/lib/navigateur.cjs`) : affiche le chemin trouvé, code 1 sinon (utilisé par run-e2e.sh pour installer Chromium).
const fs = require('fs'), os = require('os'), path = require('path');
const { chromium } = require('playwright-core');

const lisible = (f) => { try { fs.accessSync(f, fs.constants.X_OK); return fs.statSync(f).isFile(); } catch { return false; } };

function chercher() {
  for (const v of ['CHROME_PATH', 'PLAYWRIGHT_CHROMIUM_EXECUTABLE', 'CHROME']) {
    const f = process.env[v];
    if (f) { if (lisible(f)) return f; throw new Error(`${v}=${f} : fichier introuvable ou non exécutable`); }
  }
  const dirs = [...(process.env.PATH || '').split(path.delimiter), '/usr/bin', '/usr/local/bin', '/snap/bin'].filter(Boolean);
  for (const nom of ['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser']) {
    for (const d of dirs) { const f = path.join(d, nom); if (lisible(f)) return f; }
  }
  try { const f = chromium.executablePath(); if (f && lisible(f)) return f; } catch { /* pas de navigateur Playwright pour cette plateforme */ }
  const base = process.env.PLAYWRIGHT_BROWSERS_PATH && process.env.PLAYWRIGHT_BROWSERS_PATH !== '0' ? process.env.PLAYWRIGHT_BROWSERS_PATH : path.join(os.homedir(), '.cache', 'ms-playwright');
  let reps = [];
  try { reps = fs.readdirSync(base).filter((n) => /^chromium-\d+$/.test(n)).sort((a, b) => Number(b.split('-')[1]) - Number(a.split('-')[1])); } catch { /* dossier absent */ }
  for (const r of reps) for (const sous of ['chrome-linux64/chrome', 'chrome-linux/chrome', 'chrome-mac/Chromium.app/Contents/MacOS/Chromium']) { const f = path.join(base, r, sous); if (lisible(f)) return f; }
  return null;
}

module.exports = {
  chercher,
  /** Même interface que `chromium` : `chromium.launch(opts)` ; `executablePath` est choisi ici. */
  chromium: {
    launch(opts = {}) {
      const exe = chercher();
      if (!exe) throw new Error('Aucun Chrome/Chromium trouvé : installez google-chrome ou chromium, définissez CHROME_PATH, ou lancez `npx playwright-core install chromium`.');
      const { executablePath: _ignore, ...reste } = opts;
      return chromium.launch({ ...reste, executablePath: exe, args: [...new Set(['--no-sandbox', ...(reste.args || [])])] });
    },
  },
};

if (require.main === module) { const f = chercher(); if (f) { console.log(f); } else { process.exitCode = 1; } }
