import { NodeIcon } from "../diagram/icons";

/** Couleur du serveur pour les icônes de repli (data2 / project). */
const SERVER_TINT: Record<string, string> = { data2: "text-info", project: "text-secondary" };

/** Logo de l'application d'une stack (puis de son service, puis des dossiers parents : embarqué, sinon CDN selfh.st), sinon icône lucide teintée par serveur. Réutilise les logos du diagramme. */
export default function StackIcon({ stack, service, server, size = 20 }: { stack: string; service?: string | null; server?: string; size?: number }) {
  const parts = stack.split("/");
  const candidates = [parts[parts.length - 1], service ?? "", ...parts.slice(0, -1).reverse()].filter(Boolean);
  // Chemin du dépôt (`<serveur>/<stack>`) pour l'icône personnalisée : certains écrans ne donnent que `<stack>` et le serveur à part.
  const path = server && !stack.startsWith(`${server}/`) ? `${server}/${stack}` : stack;
  const tint = server ? SERVER_TINT[server] ?? "text-primary" : "text-primary";
  return <NodeIcon name={candidates[0] ?? stack} names={candidates} stack={path} kind="stack" size={size} className={tint} />;
}
