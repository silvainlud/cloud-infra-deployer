import { useEffect, useMemo, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from "react";

// --- Icônes personnalisées : fichier `icon.<extension>` à la racine d'une stack ou sous-stack du dépôt (GET /api/icones) ---
let custom: Record<string, string> | null = null;
let loading = false;
const listeners = new Set<() => void>();

function loadCustom() {
  if (custom || loading) return;
  loading = true;
  fetch("/api/icones", { credentials: "same-origin" })
    .then((r) => (r.ok ? r.json() : { icones: {} }))
    .catch(() => ({ icones: {} }))
    .then((d: { icones?: Record<string, string> }) => { custom = d.icones ?? {}; listeners.forEach((l) => l()); });
}

const iconUrl = (stack: string, ext: string) => `/api/icones/${stack.split("/").map(encodeURIComponent).join("/")}?e=${ext}`;

/**
 * Icônes personnalisées d'une stack (chemin du dépôt sans `src/`, ex. `project/losc/api`) : `own` si son dossier a un `icon.*`,
 * `inherited` = celle de l'ancêtre le plus proche qui en a une (une sous-stack hérite de son parent, jamais du niveau serveur).
 */
export function useStackIcons(stack: string | undefined): { own?: string; inherited?: string } {
  const all = useSyncExternalStore((l) => { loadCustom(); listeners.add(l); return () => { listeners.delete(l); }; }, () => custom);
  if (!stack || !all) return {};
  const parts = stack.split("/");
  const own = all[stack] ? iconUrl(stack, all[stack]) : undefined;
  for (let n = parts.length - 1; n >= 2; n--) {
    const anc = parts.slice(0, n).join("/");
    if (all[anc]) return { own, inherited: iconUrl(anc, all[anc]) };
  }
  return { own };
}

/** Icône de la stack elle-même, sinon celle héritée de son parent. */
export function useStackIcon(stack: string | undefined): string | undefined {
  const { own, inherited } = useStackIcons(stack);
  return own ?? inherited;
}

/** Adresses déjà refusées (404, hors ligne, bloquées) : inutile de les redemander pendant la session. */
const failed = new Set<string>();

/**
 * Adresses CDN selfh.st à essayer pour ces noms, dans l'ordre : la règle (noms connus, normalisation, noms génériques écartés) n'existe
 * qu'une fois, côté serveur (`GET /api/icones/noms`, domaine Rust), et sert aussi la synchro Keycloak. `null` tant que la réponse n'est pas là.
 */
const cdnCache = new Map<string, Promise<string[]>>();
const cdnDone = new Map<string, string[]>();
function useCdnUrls(names: string[], actif: boolean): string[] | null {
  const k = names.join("\n");
  const [, refresh] = useState(0);
  useEffect(() => {
    if (!actif || cdnDone.has(k)) return;
    let p = cdnCache.get(k);
    if (!p) {
      const q = names.map((n) => `n=${encodeURIComponent(n)}`).join("&");
      p = fetch(`/api/icones/noms?${q}`, { credentials: "same-origin" })
        .then((r) => (r.ok ? r.json() : { urls: [] }))
        .catch(() => ({ urls: [] }))
        .then((d: { urls?: string[] }) => { cdnDone.set(k, d.urls ?? []); return d.urls ?? []; });
      cdnCache.set(k, p);
    }
    let vivant = true;
    p.then(() => vivant && refresh((x) => x + 1));
    return () => { vivant = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [k, actif]);
  return actif ? cdnDone.get(k) ?? null : [];
}

/** Icône personnalisée de la stack (`icon.<extension>` du dépôt) d'abord, sinon icônes du CDN selfh.st l'une après l'autre (par nom), sinon l'icône du parent (sous-stack), sinon `fallback`. Échec silencieux (hors ligne, 404, CSP). */
export function AppLogo({ stack, names, fallback, alt = "", className = "", style, remote = true }: { stack?: string; names: string[]; fallback: ReactNode; alt?: string; className?: string; style?: CSSProperties; remote?: boolean }) {
  const { own, inherited } = useStackIcons(stack);
  const cdn = useCdnUrls(names, remote);
  const key = `${own ?? ""}|${inherited ?? ""}#${names.join("|")}#${cdn === null}`;
  const candidates = useMemo(
    () => [...(own ? [own] : []), ...(cdn ?? []), ...(inherited ? [inherited] : [])],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [key, remote],
  );
  const [skipped, setSkipped] = useState(0);
  useEffect(() => setSkipped(0), [key]);
  const src = candidates.slice(skipped).find((u) => !failed.has(u));
  if (!src) return <>{fallback}</>;
  return (
    <img
      src={src}
      alt={alt}
      draggable={false}
      loading="lazy"
      referrerPolicy="no-referrer"
      className={`object-contain ${className}`}
      style={style}
      onError={() => { failed.add(src); setSkipped(candidates.indexOf(src) + 1); }}
    />
  );
}
