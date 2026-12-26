export const fmtDate = (iso: string) =>
  new Date(iso).toLocaleString("fr-FR", { dateStyle: "short", timeStyle: "medium" });
export const fmtTime = (iso: string) => new Date(iso).toLocaleTimeString("fr-FR", { hour12: false });
export const fmtDuration = (start: string, end: string | null) => {
  const ms = (end ? new Date(end).getTime() : Date.now()) - new Date(start).getTime();
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
};

/** Équipe Coolify affichée : `projet` (identifiant conservé dans les .coolify.yaml) s'appelle « project », comme le serveur. */
export const equipeLabel = (id: string) => (id.toLowerCase() === "projet" ? "project" : id);
