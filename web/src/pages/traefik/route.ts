// Types et état d'une route Traefik (domaine Coolify + accès déclaré par le compose du dépôt), partagés par la page et son panneau de détail.
export interface Route_ {
  stack: string; service: string | null; domaine: string | null; port: string | null; middlewares: string[];
  /** `null` quand l'accès est inconnu (association ou lecture impossible) : jamais présenté comme public. */
  reseau: "public" | "restreint_vpn" | null; auth: "aucune" | "oidc_forward_auth" | null; middlewares_inconnus: string[]; dns_headscale: boolean | null;
  acces: "connu" | "inconnu"; acces_cause?: string | null; routeur?: string | null;
  etat?: "url" | "aucun_domaine" | "non_verifiable"; source?: "coolify"; ressource?: string; equipe?: string; fichier?: string | null;
}

/** Gravité d'une route, pour la bande latérale : restreint = ok, public = info, à examiner (accès inconnu, lecture non vérifiable, DNS manquant, middleware inconnu), sans domaine = neutre. */
export type Accent = "ui-ok" | "ui-info" | "ui-examiner" | "ui-neutre";
export const accentRoute = (r: Route_): Accent =>
  r.etat === "aucun_domaine" ? "ui-neutre" : r.etat === "non_verifiable" || r.acces === "inconnu" || r.dns_headscale === false || r.middlewares_inconnus.length > 0 ? "ui-examiner" : r.reseau === "restreint_vpn" ? "ui-ok" : "ui-info";
