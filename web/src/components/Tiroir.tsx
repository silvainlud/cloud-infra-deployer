// Tiroir latéral générique (détail d'un élément d'une liste) : <dialog> natif modal (focus piégé et rendu au déclencheur, Échap, aria-modal).
// Seul le corps défile (jamais le tiroir entier, jamais en horizontal) ; clic hors du panneau ou croix pour fermer. Ce n'est pas un wizard.
import { X } from "lucide-react";
import { useEffect, useId, useRef, type ReactNode } from "react";

export default function Tiroir({ titre, sousTitre, icone, pastilles, pied, onFermer, children, largeur = "42rem", testId }: {
  titre: ReactNode; sousTitre?: ReactNode; icone?: ReactNode; pastilles?: ReactNode; pied?: ReactNode;
  onFermer: () => void; children: ReactNode; largeur?: string; testId?: string;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const hid = useId();
  useEffect(() => { const d = ref.current; if (d && !d.open) d.showModal(); }, []);
  return (
    <dialog ref={ref} className="ui-tiroir" style={{ ["--ui-tiroir-largeur" as string]: largeur }} aria-labelledby={hid} data-testid={testId} onClose={onFermer}
      onClick={(e) => { if (e.target === ref.current) ref.current?.close(); }}>
      <div className="ui-tiroir-panneau">
        <header className="ui-tiroir-entete">
          {icone && <div className="grid place-items-center size-12 shrink-0 rounded-2xl bg-base-200 ring-1 ring-base-300" aria-hidden>{icone}</div>}
          <div className="min-w-0 flex-1">
            <h2 id={hid} className="text-lg font-bold leading-tight truncate">{titre}</h2>
            {sousTitre && <p className="text-xs text-base-content/60 truncate">{sousTitre}</p>}
            {pastilles && <div className="mt-1.5 flex flex-wrap gap-1.5">{pastilles}</div>}
          </div>
          <button type="button" className="btn btn-ghost btn-sm btn-square" aria-label="Fermer le panneau" onClick={() => ref.current?.close()} data-testid="tiroir-fermer"><X size={18} /></button>
        </header>
        <div className="ui-tiroir-corps">{children}</div>
        {pied && <footer className="ui-tiroir-pied">{pied}</footer>}
      </div>
    </dialog>
  );
}
