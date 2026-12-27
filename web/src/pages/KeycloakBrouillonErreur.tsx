// Erreur de brouillon (client ou fichier déjà au brouillon, brouillon périmé) : un seul composant pour tous les parcours Keycloak qui
// alimentent le brouillon (Lier, Resynchroniser). Sous le message : « Retirer le brouillon de ce fichier » (confirmation en deux clics,
// sans modale) et « Ouvrir le brouillon » (page de validation, qui liste tous les fichiers du brouillon).
import { CircleX } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { keycloakApi } from "../keycloakApi";

const FICHIER = /src\/\S+?keycloak\.yaml/;
/** Vrai si l'erreur vient d'un brouillon à retirer ou à ouvrir. */
export const erreurDeBrouillon = (message: string, code?: string) => code === "deja_au_brouillon" || (/brouillon/i.test(message) && FICHIER.test(message));

export default function ErreurBrouillon({ message, onRetire, testId = "erreur-brouillon" }: { message: string; onRetire: () => void; testId?: string }) {
  const fichier = FICHIER.exec(message)?.[0];
  const [confirme, setConfirme] = useState(false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const retirer = async () => { if (!fichier) return; setBusy(true); setErr(undefined); try { await keycloakApi.retirerBrouillon(fichier); onRetire(); } catch (e) { setErr((e as Error).message); setConfirme(false); } finally { setBusy(false); } };
  return (
    <div className="space-y-2" data-testid={testId}>
      <div role="alert" className="alert alert-error text-sm"><CircleX size={16} />{message}</div>
      <div className="flex flex-wrap items-center gap-2 text-sm" data-testid="retrait-brouillon">
        {fichier && (!confirme
          ? <button type="button" className="btn btn-sm btn-soft" onClick={() => setConfirme(true)}>Retirer le brouillon de ce fichier</button>
          : <><span>Tous les liens en attente de <code className="font-mono">{fichier}</code> seront abandonnés.</span><button type="button" className="btn btn-sm btn-error" disabled={busy} onClick={() => void retirer()} data-testid="confirmer-retrait-brouillon">{busy ? <span className="loading loading-spinner loading-xs" /> : null}Confirmer le retrait</button><button type="button" className="btn btn-sm btn-ghost" onClick={() => setConfirme(false)}>Annuler</button></>)}
        <Link className="btn btn-sm btn-ghost" to="/keycloak/valider" data-testid="ouvrir-brouillon">Ouvrir le brouillon</Link>
        {err && <span role="alert" className="text-error">{err}</span>}
      </div>
    </div>
  );
}
