// Gestion des accès : définition des groupes périmétrés (les membres s'affectent dans Keycloak) (`/api/acces/*`, droit global `access.manage`). Le serveur décide de tout.
import { request } from "./api";

export interface GroupeAcces { id: string; nom: string; type: string | null; perimetre: string; permissions: string[]; membres: number; sujets: string[]; profil: "lecteur" | "operateur" | null }
export interface ProfilAcces { cle: "lecteur" | "operateur"; libelle: string; permissions: string[] }
export interface DroitAcces { nom: string; description: string }
export interface VueAcces { groupes: GroupeAcces[]; profils: ProfilAcces[]; catalogue: DroitAcces[]; console_groupes: string | null }
export interface StackApercu { stack: string; serveurs: string[]; sous_stacks: string[]; services: string[] }
export interface ApercuAcces { perimetre: string; stacks: StackApercu[]; non_resolus: number; suggestions: string[] }

const json = (method: string, body?: unknown): RequestInit =>
  ({ method, ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) });

export const accesApi = {
  vue: () => request<VueAcces>("/api/acces/groupes"),
  creer: (b: { nom?: string; perimetre: string; profil?: string; permissions?: string[] }) => request<{ membres_affectes: number }>("/api/acces/groupes", json("POST", b)),
  modifier: (id: string, b: { nom?: string; perimetre?: string; permissions?: string[] }) => request<{ membres_affectes: number }>(`/api/acces/groupes/${encodeURIComponent(id)}`, json("PATCH", b)),
  supprimer: (id: string) => request<{ membres_affectes: number }>(`/api/acces/groupes/${encodeURIComponent(id)}`, json("DELETE")),
  apercu: (perimetre: string) => request<ApercuAcces>(`/api/acces/apercu?perimetre=${encodeURIComponent(perimetre)}`),
};
