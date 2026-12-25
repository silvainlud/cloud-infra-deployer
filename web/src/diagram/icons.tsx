import { Box, Boxes, Database, Globe, GitBranch, Network, Server, Users, Waypoints, Zap } from "lucide-react";
import type { ComponentType } from "react";
import { logoFor } from "./logos";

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

/** Logo de l'application s'il est embarqué, sinon icône lucide selon le type de service. */
export function NodeIcon({ name, kind, size = 20, className = "" }: { name: string; kind?: Parameters<typeof fallbackIcon>[1]; size?: number; className?: string }) {
  const logo = kind === "server" || kind === "host" ? undefined : logoFor(name);
  if (logo) return <img src={logo} alt="" width={size} height={size} draggable={false} className={`object-contain shrink-0 ${className}`} style={{ width: size, height: size }} />;
  const Icon = fallbackIcon(name, kind);
  return <Icon size={size} className={className} />;
}
