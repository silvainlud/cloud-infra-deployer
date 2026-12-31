// Gestion des accès : groupes périmétrés et membres (`/api/acces/*`, droit global `access.manage`). Le serveur décide de tout.
import { request } from "./api";

export interface GroupeAcces { id: string; nom: string; type: string | null; perimetre: string; permissions: string[]; membres: number; sujets: string[]; profil: "lecteur" | "operateur" | null }
export interface ProfilAcces { cle: "lecteur" | "operateur"; libelle: string; permissions: string[] }
export interface DroitAcces { nom: string; description: string }
export interface VueAcces { groupes: GroupeAcces[]; profils: ProfilAcces[]; catalogue: DroitAcces[] }
export interface UtilisateurAcces { subject: string; name: string }

const json = (method: string, body?: unknown): RequestInit =>
  ({ method, ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) });

export const accesApi = {
  vue: () => request<VueAcces>("/api/acces/groupes"),
  creer: (b: { nom?: string; perimetre: string; profil?: string; permissions?: string[] }) => request<{ membres_affectes: number }>("/api/acces/groupes", json("POST", b)),
  modifier: (id: string, b: { nom?: string; perimetre?: string; permissions?: string[] }) => request<{ membres_affectes: number }>(`/api/acces/groupes/${encodeURIComponent(id)}`, json("PATCH", b)),
  supprimer: (id: string) => request<{ membres_affectes: number }>(`/api/acces/groupes/${encodeURIComponent(id)}`, json("DELETE")),
  ajouterMembre: (id: string, sujet: string) => request<{ ok: boolean }>(`/api/acces/groupes/${encodeURIComponent(id)}/membres/${encodeURIComponent(sujet)}`, json("PUT")),
  retirerMembre: (id: string, sujet: string) => request<{ ok: boolean }>(`/api/acces/groupes/${encodeURIComponent(id)}/membres/${encodeURIComponent(sujet)}`, json("DELETE")),
  utilisateurs: (q: string) => request<{ utilisateurs: UtilisateurAcces[] }>(`/api/acces/utilisateurs?q=${encodeURIComponent(q)}`),
};
