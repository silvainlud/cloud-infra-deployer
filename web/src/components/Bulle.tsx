// Bulle interactive (survol ou focus) : contrairement à l'infobulle d'avertissement, son contenu peut porter des liens.
import type { ReactNode } from "react";

export default function Bulle({ declencheur, titre, children, aligne = "gauche", largeur = "w-80", testId }: { declencheur: ReactNode; titre: string; children: ReactNode; aligne?: "gauche" | "droite"; largeur?: string; testId?: string }) {
  return (
    <span className="relative group inline-flex align-middle" data-testid={testId}>
      <button type="button" className="inline-flex items-center rounded-full outline-none focus-visible:ring-2 focus-visible:ring-primary/40" aria-haspopup="true">{declencheur}</button>
      {/* pt-2 (et non une marge) : la zone de survol reste continue entre le déclencheur et la carte. */}
      <span className={`invisible opacity-0 group-hover:visible group-hover:opacity-100 group-focus-within:visible group-focus-within:opacity-100 transition-opacity absolute top-full z-30 pt-2 max-w-[85vw] ${largeur} ${aligne === "droite" ? "right-0" : "left-0"}`}>
        <span className="block rounded-box border border-base-300 bg-base-100 p-3 text-left shadow-lg">
          <span className="mb-1.5 block text-xs font-semibold text-base-content/70">{titre}</span>
          <span className="block space-y-1">{children}</span>
        </span>
      </span>
    </span>
  );
}
