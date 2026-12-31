import { Box, Boxes, Database, Globe, GitBranch, Network, Server, Users, Waypoints, Zap } from "lucide-react";
import type { ComponentType } from "react";
import { AppLogo } from "../components/AppLogo";

type Lucide = ComponentType<{ size?: number; className?: string }>;

const DB = /(^|[-_])(postgres|postgresql|db|database|mongodb|mongo|mysql|mariadb|pgdog|meilisearch|activemq)([-_]|$)/;
const CACHE = /(^|[-_])(redis|valkey|memcached|broker|cache)([-_]|$)/;
const VPN = /(tailscale|headscale|headplane|wireguard)/;

/** Icône lucide de repli quand aucun logo n'est embarqué pour ce nom. */
export function fallbackIcon(name: string, kind: "stack" | "container" | "external" | "server" | "traefik" | "host" = "container"): Lucide {
  const n = name.toLowerCase();
  if (kind === "server" || kind === "host") return Server;
  if (kind === "traefik") return Waypoints;
  if (kind === "external") return /utilisateur|user/.test(n) ? Users : /github|git/.test(n) ? GitBranch : Globe;
  if (VPN.test(n)) return Network;
  if (DB.test(n)) return Database;
  if (CACHE.test(n)) return Zap;
  return kind === "stack" ? Boxes : Box;
}

/** Logo de l'application : embarqué, sinon icône selfh.st (CDN) pour les stacks et conteneurs, sinon icône lucide selon le type de service. `names` : autres noms à essayer. */
export function NodeIcon({ name, kind, size = 20, className = "", names }: { name: string; kind?: Parameters<typeof fallbackIcon>[1]; size?: number; className?: string; names?: string[] }) {
  const Icon = fallbackIcon(name, kind);
  const fallback = <Icon size={size} className={className} />;
  if (kind === "server" || kind === "host") return fallback;
  return <AppLogo names={names ?? [name.toLowerCase().split("/").pop() ?? name]} fallback={fallback} remote={kind !== "external" && kind !== "traefik"} className={`shrink-0 ${className}`} style={{ width: size, height: size }} />;
}
