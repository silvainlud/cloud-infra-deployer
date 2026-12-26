// Lance Chrome/Chromium pour les tests e2e : playwright-core vient de web/node_modules (devDependency), le navigateur est trouvé dynamiquement.
// Ordre : CHROME_PATH / PLAYWRIGHT_CHROMIUM_EXECUTABLE (/ CHROME) › google-chrome, google-chrome-stable, chromium, chromium-browser (PATH puis /usr/bin)
// › Chromium téléchargé par Playwright (~/.cache/ms-playwright ou PLAYWRIGHT_BROWSERS_PATH). Sans rien : erreur explicite (voir `chercher()`).
// Arguments : headless, --disable-gpu ; en conteneur ou root : --no-sandbox, --disable-setuid-sandbox, --disable-dev-shm-usage. E2E_CHROME_ARGS ajoute des arguments
// (séparés par des espaces) ; `!--no-sandbox` en retire un. Un échec de lancement remonte la vraie raison (binaire, args, sortie de Chrome, pistes).
// En ligne de commande : `node tests/lib/navigateur.cjs` affiche le chemin trouvé (code 1 sinon) ; `--verifier` lance une fois le navigateur sur about:blank.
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

/** Vrai dans un conteneur (Docker, devcontainer, Codespaces, Kubernetes) ou en root : Chrome y a besoin de --no-sandbox et d'un /dev/shm de secours. */
function conteneur() {
  if (typeof process.getuid === 'function' && process.getuid() === 0) return true;
  if (fs.existsSync('/.dockerenv') || process.env.REMOTE_CONTAINERS || process.env.DEVCONTAINER || process.env.CODESPACES || process.env.container) return true;
  try { return /docker|containerd|kubepods|lxc/.test(fs.readFileSync('/proc/1/cgroup', 'utf8')); } catch { return false; }
}

function arguments_() {
  const args = ['--disable-gpu'];
  if (conteneur()) args.push('--no-sandbox', '--disable-setuid-sandbox', '--disable-dev-shm-usage');
  for (const a of (process.env.E2E_CHROME_ARGS || '').split(/\s+/).filter(Boolean)) {
    if (a.startsWith('!')) { const i = args.indexOf(a.slice(1)); if (i >= 0) args.splice(i, 1); } else if (!args.includes(a)) args.push(a);
  }
  return args;
}

function explication(exe, args, e) {
  const msg = String((e && e.message) || e);
  const pistes = [];
  if (/\/snap\//.test(exe) || /snap/.test(exe)) pistes.push('Chrome/Chromium installé par snap ne tourne pas dans un conteneur : installez le .deb de google-chrome ou définissez CHROME_PATH.');
  if (/flatpak/.test(exe)) pistes.push('Chrome en flatpak est inutilisable ici : utilisez un binaire système.');
  if (/error while loading shared libraries|libnss3|libgbm|libatk|libxkbcommon|libasound|libcups|libglib/.test(msg)) pistes.unshift(`Bibliothèques système manquantes (première piste) : \`cd web && ${typeof process.getuid === 'function' && process.getuid() === 0 ? '' : 'sudo env "PATH=$PATH" '}npx playwright-core install-deps chromium\` (run-e2e.sh le fait seul si vous êtes root ou avez sudo sans mot de passe). À défaut : sudo apt-get install -y libglib2.0-0 libnss3 libgbm1 libatk-bridge2.0-0 libxkbcommon0 libasound2 libcups2 libxdamage1 libxrandr2 libxcomposite1`);
  if (/No usable sandbox|sandbox/i.test(msg)) pistes.push('Bac à sable : essayez E2E_CHROME_ARGS="--no-sandbox".');
  if (/ESRCH|exited|Target page, context or browser has been closed|SIGTRAP|SIGSEGV|crash/i.test(msg)) pistes.push('Chrome a quitté tout de suite : /dev/shm trop petit (--disable-dev-shm-usage est ajouté en conteneur), bibliothèques manquantes (voir plus haut), ou binaire incompatible (architecture, snap).');
  if (!pistes.length) pistes.push('Essayez de lancer le binaire à la main : ' + exe + ' --headless --no-sandbox --dump-dom about:blank');
  return `Impossible de lancer le navigateur.\n  binaire : ${exe}\n  arguments : ${args.join(' ') || '(aucun)'}\n  conteneur : ${conteneur() ? 'oui' : 'non'}\n  raison : ${msg.trim().split('\n').filter((l) => !/^\s*-?\s*<launching>/.test(l)).slice(0, 25).map((l) => (l.length > 300 ? l.slice(0, 300) + '…' : l)).join('\n    ')}\n  pistes :\n    - ${pistes.join('\n    - ')}`;
}

module.exports = {
  chercher,
  conteneur,
  /** Même interface que `chromium` : `chromium.launch(opts)` ; `executablePath`, headless et arguments sont choisis ici. */
  chromium: {
    async launch(opts = {}) {
      const exe = chercher();
      if (!exe) throw new Error('Aucun Chrome/Chromium trouvé : installez google-chrome ou chromium, définissez CHROME_PATH, ou lancez `npx playwright-core install chromium`.');
      const { executablePath: _ignore, args: demandes = [], ...reste } = opts;
      const args = [...new Set([...arguments_(), ...demandes.filter((a) => !a.startsWith('--no-sandbox') || conteneur())])];
      try {
        return await chromium.launch({ ...reste, headless: true, executablePath: exe, args });
      } catch (e) {
        throw new Error(explication(exe, args, e));
      }
    },
  },
};

if (require.main === module) {
  if (process.argv.includes('--verifier')) {
    const t = setTimeout(() => { console.error('Le lancement du navigateur dépasse 45 s (bloqué ?).'); process.exit(1); }, 45000);
    module.exports.chromium.launch().then(async (b) => { const p = await b.newPage(); await p.goto('about:blank'); await b.close(); clearTimeout(t); console.log('Navigateur OK : ' + chercher()); })
      .catch((e) => { clearTimeout(t); console.error(e.message); process.exit(1); });
  } else { const f = chercher(); if (f) { console.log(f); } else { process.exitCode = 1; } }
}
