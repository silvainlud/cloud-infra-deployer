import { LogIn } from "lucide-react";
import Logo from "./components/Logo";
import { useEffect, useState } from "react";
import { BrowserRouter, Navigate, Route, Routes, useLocation } from "react-router-dom";
import { api, ApiError } from "./api";
import { useAsync } from "./hooks";
import Acces from "./pages/Acces";
import AccesGroupe from "./pages/AccesGroupe";
import AccesNouveau from "./pages/AccesNouveau";
import Applications from "./pages/Applications";
import Backups from "./pages/Backups";
import DiagramPage from "./pages/DiagramPage";
import { CronsPage, TraefikPage } from "./pages/Operations";
import Confirmations from "./pages/Confirmations";
import CoolifyLiens from "./pages/CoolifyLiens";
import LierStacks from "./pages/LierStacks";
import ValiderKeycloak from "./pages/ValiderKeycloak";
import ValiderLiens from "./pages/ValiderLiens";
import ValiderConfirmations from "./pages/ValiderConfirmations";
import Documentation from "./pages/Documentation";
import Dashboard from "./pages/Dashboard";
import Diagnostic from "./pages/Diagnostic";
import StepUp from "./pages/StepUp";
import Executions from "./pages/Executions";
import Keycloak from "./pages/Keycloak";
import DockerImages from "./pages/DockerImages";
import DockerImageDetail from "./pages/DockerImageDetail";
import DockerImagesAssistant from "./pages/DockerImagesAssistant";
import Clusters from "./pages/Clusters";
import ClusterPage from "./pages/ClusterPage";
import ClusterRedemarrage from "./pages/ClusterRedemarrage";
import { BandeauCluster } from "./components/BandeauCluster";
import Pipelines from "./pages/Pipelines";
import RunDetail from "./pages/RunDetail";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { genreDe, PageErreur } from "./components/PageErreur";
import { BarreMobile, Sidebar } from "./components/Sidebar";
import { FilArianeProvider } from "./components/FilAriane";
import { DepotBandeau, useDepot } from "./components/DepotFraicheur";
import type { Me } from "./types";

function Shell({ me }: { me: Me }) {
  const location = useLocation();
  const path = location.pathname;
  const authError = new URLSearchParams(location.search).get("auth_error");
  const plein = path.startsWith("/diagramme");
  const wide = plein || path.startsWith("/sauvegardes");
  const depot = useDepot();
  const [drawer, setDrawer] = useState(false);
  useEffect(() => setDrawer(false), [path]);
  return (
    <FilArianeProvider>
    <div className={`bg-base-200 overflow-x-clip lg:flex ${plein ? "h-dvh" : "min-h-screen"}`}>
      <Sidebar me={me} depot={depot} drawer={drawer} onClose={() => setDrawer(false)} />
      <div className={`flex-1 min-w-0 ${plein ? "flex flex-col min-h-0 h-full" : ""}`}>
      <BarreMobile drawer={drawer} onOpen={() => setDrawer(true)} />
      <DepotBandeau depot={depot} />
      <BandeauCluster />
      <main className={plein ? "flex-1 min-h-0 p-2 overflow-auto" : wide ? "p-4" : "p-6 max-w-7xl mx-auto"}>
        {authError && <div role="alert" className="alert alert-error mb-4">{ERREURS_CONNEXION[authError] ?? "La validation a échoué. Recommencez depuis l'action."}</div>}
        <ErrorBoundary key={path}>
        <Routes>
          <Route path="/" element={<Dashboard me={me} depot={depot} />} />
          <Route path="/diagnostic" element={<Diagnostic me={me} />} />
          <Route path="/step-up" element={<StepUp />} />
          <Route path="/pipelines" element={<Pipelines me={me} />} />
          <Route path="/executions" element={<Executions />} />
          <Route path="/runs/:id" element={<RunDetail me={me} />} />
          <Route path="/applications" element={<Applications me={me} />} />
          <Route path="/sauvegardes" element={<Backups me={me} />} />
          <Route path="/traefik" element={<TraefikPage />} />
          <Route path="/crons" element={<CronsPage />} />
          <Route path="/diagramme" element={<DiagramPage />} />
          <Route path="/keycloak" element={<Keycloak />} />
          <Route path="/keycloak/valider" element={<ValiderKeycloak />} />
          <Route path="/keycloak/:realm" element={<Keycloak />} />
          <Route path="/clusters" element={<Clusters />} />
          <Route path="/clusters/:nom" element={<ClusterPage />} />
          <Route path="/clusters/:nom/redemarrage" element={<ClusterRedemarrage />} />
          <Route path="/liens-coolify" element={<CoolifyLiens me={me} />} />
          <Route path="/images-docker" element={<DockerImages />} />
          <Route path="/images-docker/assistant" element={<DockerImagesAssistant />} />
          <Route path="/images-docker/*" element={<DockerImageDetail />} />
          <Route path="/liens-coolify/valider" element={<ValiderLiens me={me} />} />
          <Route path="/liens-coolify/lier" element={<LierStacks me={me} />} />
          <Route path="/confirmations" element={<Confirmations me={me} />} />
          <Route path="/confirmations/valider" element={<ValiderConfirmations me={me} />} />
          <Route path="/acces" element={<Acces />} />
          <Route path="/acces/nouveau" element={<AccesNouveau />} />
          <Route path="/acces/:id" element={<AccesGroupe />} />
          <Route path="/documentation" element={<Documentation />} />
          <Route path="/documentation/lire/*" element={<Documentation />} />
          <Route path="/documentation/*" element={<Documentation />} />
          <Route path="/conformite" element={<Navigate to="/liens-coolify" replace />} />
          <Route path="/conformite/coolify" element={<Navigate to="/liens-coolify" replace />} />
          <Route path="/conformite/confirmations" element={<Navigate to="/confirmations" replace />} />
          <Route path="*" element={<PageErreur genre="introuvable" detail={path} />} />
        </Routes>
        </ErrorBoundary>
      </main>
      </div>
    </div>
    </FilArianeProvider>
  );
}

const ERREURS_CONNEXION: Record<string, string> = {
  oidc_indisponible: "Le fournisseur d'identité est injoignable. Réessayez dans un instant.",
  connexion_refusee: "La connexion a été refusée par le fournisseur d'identité.",
  jeton_invalide: "La connexion a échoué : la réponse du fournisseur d'identité n'a pas été acceptée.",
  etat_inconnu: "La tentative de connexion a expiré ou a déjà été utilisée : recommencez.",
  requete_invalide: "Le retour de connexion était incomplet : recommencez.",
};

/** Adresse courante sans le paramètre `auth_error` : la page à rouvrir après la connexion. */
function pageDemandee(): string {
  const p = new URLSearchParams(window.location.search);
  p.delete("auth_error");
  const q = p.toString();
  return window.location.pathname + (q ? `?${q}` : "") + window.location.hash;
}

export default function App() {
  const me = useAsync(api.me, []);
  const erreurConnexion = new URLSearchParams(window.location.search).get("auth_error");
  const aConnecter = me.error instanceof ApiError && me.error.status === 401;
  const lien = "/auth/login?next=" + encodeURIComponent(pageDemandee());
  // Connexion automatique, une seule fois : après un échec (`auth_error`), la carte reste affichée pour ne pas boucler.
  useEffect(() => {
    if (aConnecter && erreurConnexion === null) window.location.replace(lien);
  }, [aConnecter, erreurConnexion, lien]);
  if (me.loading || (aConnecter && erreurConnexion === null)) return <div className="min-h-screen grid place-items-center"><span className="loading loading-spinner loading-lg" /></div>;
  if (aConnecter)
    return (
      <div className="min-h-screen grid place-items-center bg-base-200">
        <div className="card bg-base-100 border border-base-300 w-96">
          <div className="card-body items-center text-center">
            <Logo size={48} />
            <h1 className="card-title">Deployer</h1>
            <p className="text-base-content/70">Accès réservé, via le VPN, avec votre compte Keycloak.</p>
            <div role="alert" className="alert alert-error text-left text-sm">
              {ERREURS_CONNEXION[erreurConnexion ?? ""] ?? "La connexion a échoué."}
            </div>
            <a className="btn btn-primary" href={lien}><LogIn size={16} /> Se connecter</a>
          </div>
        </div>
      </div>
    );
  if (!me.data) return <PageErreur plein genre={me.error ? genreDe(me.error) : "serveur"} detail={me.error?.message} onReessayer={me.reload} />;
  return <ErrorBoundary><BrowserRouter><Shell me={me.data} /></BrowserRouter></ErrorBoundary>;
}
