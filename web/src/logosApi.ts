import { request } from "./api";

/** Logos des clients Keycloak publiés sur S3 (page Diagnostic, administrateurs seulement). */
export type EtatLogo = "a_jour" | "sans_image" | "erreur";

export interface ResumePassage { clients: number; envoyes: number; inchanges: number; sans_image: number; supprimes: number; erreurs: number; force: boolean }

export interface EtatLogos {
  actif: boolean;
  /** Variables d'environnement absentes qui désactivent la fonctionnalité. */
  manquantes: string[];
  reglage: { bucket: string; region: string; hote: string; style_chemin: boolean; intervalle_secondes: number | null } | null;
  en_cours: boolean;
  dernier_passage: string | null;
  prochain_passage: string | null;
  dernier_resume: ResumePassage | null;
  derniere_erreur: string | null;
}

export interface LigneLogo {
  realm: string;
  client_id: string;
  cle: string;
  source: string | null;
  largeur: number | null;
  hauteur: number | null;
  envoye_le: string | null;
  etat: EtatLogo;
  erreur: string | null;
  apercu: boolean;
}

export interface LogosClients { etat: EtatLogos; clients: LigneLogo[] }

export const logosApi = {
  lire: () => request<LogosClients>("/api/diagnostic/logos"),
  rafraichir: () => request<{ demarre: boolean }>("/api/diagnostic/logos/rafraichir", { method: "POST" }),
  /** Aperçu servi par le deployer (jamais l'URL publique du bucket). */
  apercu: (realm: string, clientId: string) => `/api/diagnostic/logos/apercu?realm=${encodeURIComponent(realm)}&client_id=${encodeURIComponent(clientId)}`,
};
