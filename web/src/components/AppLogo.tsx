import { useEffect, useMemo, useState, type CSSProperties, type ReactNode } from "react";
import { logoFor } from "../diagram/logos";

/** Icônes selfh.st/icons servies par jsDelivr (dépôt `selfhst/icons`) : `<base>/<nom>.svg`, noms en minuscules séparés par `-`. */
export const ICONS_CDN = "https://cdn.jsdelivr.net/gh/selfhst/icons@main/svg";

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

/** Logo embarqué d'abord (premier nom reconnu), sinon icônes du CDN l'une après l'autre, sinon `fallback`. Échec silencieux (hors ligne, 404, CSP). */
export function AppLogo({ names, fallback, alt = "", className = "", style, remote = true }: { names: string[]; fallback: ReactNode; alt?: string; className?: string; style?: CSSProperties; remote?: boolean }) {
  const key = names.join("|");
  const candidates = useMemo(() => {
    const local = names.map((n) => logoFor(n)).find((l): l is string => !!l);
    return local ? [local] : remote ? cdnIcons(names) : [];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, remote]);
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
