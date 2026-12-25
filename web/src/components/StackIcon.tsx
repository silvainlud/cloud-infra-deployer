import { logoFor } from "../diagram/logos";
import { NodeIcon } from "../diagram/icons";

/** Couleur du serveur pour les icônes de repli (data2 / project). */
const SERVER_TINT: Record<string, string> = { data2: "text-info", project: "text-secondary" };

/** Logo de l'application d'une stack (puis de son service, puis des dossiers parents), sinon icône lucide teintée par serveur. Réutilise les logos du diagramme. */
export default function StackIcon({ stack, service, server, size = 20 }: { stack: string; service?: string | null; server?: string; size?: number }) {
  const parts = stack.split("/");
  const candidates = [parts[parts.length - 1], service ?? "", ...parts.slice(0, -1).reverse()].filter(Boolean);
  const hit = candidates.find((c) => logoFor(c));
  const tint = server ? SERVER_TINT[server] ?? "text-primary" : "text-primary";
  return <NodeIcon name={hit ?? candidates[0] ?? stack} kind="stack" size={size} className={hit ? "" : tint} />;
}
