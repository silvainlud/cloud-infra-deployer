// Bouton « Débloquer » : libère le verrou de déploiement d'une ressource restée posée (« un déploiement est déjà en cours »). Réservé aux
// opérateurs, avec confirmation. C'est une tâche (`deblocage-ressource`) : elle marque la tâche détentrice comme interrompue manuellement
// et reste dans l'historique ; on est ensuite conduit vers son exécution.
import { LockOpen } from "lucide-react";
import { useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { api, ApiError } from "../api";

export function Debloquer({ alias, canUnlock, holder }: { alias: string; canUnlock: boolean; holder: string }) {
  const nav = useNavigate();
  const dialog = useRef<HTMLDialogElement>(null);
  const [error, setError] = useState<string>();
  const [sending, setSending] = useState(false);
  const submit = async () => {
    setSending(true); setError(undefined);
    try {
      const { id } = await api.submitTask("deblocage-ressource", { ressource: alias });
      dialog.current?.close();
      nav(`/runs/${id}`);
    } catch (e) { setError(e instanceof ApiError ? e.message : (e as Error).message); }
    finally { setSending(false); }
  };
  return (
    <>
      <span className={canUnlock ? "" : "tooltip tooltip-left"} data-tip={canUnlock ? undefined : "Droit d'opération requis"}>
        <button className="btn btn-warning btn-sm" disabled={!canUnlock} onClick={() => { setError(undefined); dialog.current?.showModal(); }} data-testid={`debloquer-${alias}`}>
          <LockOpen size={15} /> Débloquer
        </button>
      </span>
      <dialog ref={dialog} className="modal" data-testid={`dialogue-debloquer-${alias}`}>
        <div className="modal-box">
          <h3 className="font-semibold text-lg">Débloquer {alias} ?</h3>
          <p className="text-sm mt-2">Le verrou est tenu par {holder}. Le débloquer l'interrompt manuellement : si un déploiement tourne encore dans Coolify, il n'est pas annulé et le suivi s'arrête.</p>
          <p className="text-xs text-base-content/60 mt-2">L'action est tracée comme une tâche (qui, quand, ce qui a été libéré).</p>
          {error && <div role="alert" className="alert alert-error mt-3 text-sm" data-testid="erreur-deblocage">{error}</div>}
          <div className="modal-action">
            <button className="btn btn-ghost" onClick={() => dialog.current?.close()}>Annuler</button>
            <button className="btn btn-warning" disabled={sending} onClick={() => void submit()} data-testid="confirmer-deblocage">
              {sending ? <span className="loading loading-spinner loading-sm" /> : <LockOpen size={15} />} Débloquer
            </button>
          </div>
        </div>
        <form method="dialog" className="modal-backdrop"><button aria-label="Fermer">fermer</button></form>
      </dialog>
    </>
  );
}
