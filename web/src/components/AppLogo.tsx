import { useEffect, useMemo, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from "react";
import { iconNamesFor } from "../diagram/logos";

/** Icônes selfh.st/icons servies par jsDelivr (dépôt `selfhst/icons`) : `<base>/<nom>.svg`, noms en minuscules séparés par `-`. */
export const ICONS_CDN = "https://cdn.jsdelivr.net/gh/selfhst/icons@main/svg";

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

/** Nom d'icône selfh.st : minuscules, séparateurs `-` (`Immich_Server` → `immich-server`). */
export const iconName = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

/** Noms génériques de conteneurs ou de dossiers : jamais cherchés sur le CDN (risque d'icône sans rapport). */
const GENERIC = new Set(["library", "web", "app", "api", "db", "database", "server", "worker", "backend", "frontend", "cache", "proxy", "init", "cron", "data", "config", "src", "docker", "compose", "main", "default", "test", "tests", "client", "agent", "job", "jobs", "scheduler", "queue", "broker", "storage", "backup", "backups", "volume", "volumes", "data2", "project", "app-server"]);

/** Adresses CDN candidates, dans l'ordre des noms, sans doublon. */
export function cdnIcons(names: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of names) {
    const n = iconName(raw);
    if (!n || GENERIC.has(n) || seen.has(n)) continue;
    seen.add(n);
    out.push(`${ICONS_CDN}/${encodeURIComponent(n)}.svg`);
  }
  return out;
}

/** Icône personnalisée de la stack (`icon.<extension>` du dépôt) d'abord, sinon icônes du CDN selfh.st l'une après l'autre (par nom), sinon l'icône du parent (sous-stack), sinon `fallback`. Échec silencieux (hors ligne, 404, CSP). */
export function AppLogo({ stack, names, fallback, alt = "", className = "", style, remote = true }: { stack?: string; names: string[]; fallback: ReactNode; alt?: string; className?: string; style?: CSSProperties; remote?: boolean }) {
  const { own, inherited } = useStackIcons(stack);
  const key = `${own ?? ""}|${inherited ?? ""}#${names.join("|")}`;
  const candidates = useMemo(
    () => [...(own ? [own] : []), ...(remote ? cdnIcons(names.flatMap(iconNamesFor)) : []), ...(inherited ? [inherited] : [])],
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
