import { LogIn } from "lucide-react";
import Logo from "./components/Logo";
import { useEffect, useState } from "react";
import { BrowserRouter, Navigate, Route, Routes, useLocation, useOutletContext } from "react-router-dom";
import { api, ApiError } from "./api";
import { useAsync } from "./hooks";
import Applications from "./pages/Applications";
import Backups from "./pages/Backups";
import DiagramPage from "./pages/DiagramPage";
import { CronsPage, TraefikPage } from "./pages/Operations";
import Confirmations from "./pages/Confirmations";
import Conformite, { type ConformiteCtx } from "./pages/Conformite";
import CoolifyLiens from "./pages/CoolifyLiens";
import Dashboard from "./pages/Dashboard";
import Executions from "./pages/Executions";
import Pipelines from "./pages/Pipelines";
import RunDetail from "./pages/RunDetail";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { BarreMobile, Sidebar } from "./components/Sidebar";
import { DepotBandeau, useDepot } from "./components/DepotFraicheur";
import type { Me } from "./types";

function ConfirmationsEmbedded() {
  const { me, refresh } = useOutletContext<ConformiteCtx>();
  return <Confirmations me={me} embedded onChange={refresh} />;
}

function Shell({ me }: { me: Me }) {
  const path = useLocation().pathname;
  const wide = path.startsWith("/diagramme") || path.startsWith("/sauvegardes");
  const depot = useDepot();
  const [drawer, setDrawer] = useState(false);
  useEffect(() => setDrawer(false), [path]);
  return (
    <div className="min-h-screen bg-base-200 overflow-x-clip lg:flex">
      <Sidebar me={me} depot={depot} drawer={drawer} onClose={() => setDrawer(false)} />
      <div className="flex-1 min-w-0">
      <BarreMobile drawer={drawer} onOpen={() => setDrawer(true)} />
      <DepotBandeau depot={depot} />
      <main className={wide ? "p-4" : "p-6 max-w-7xl mx-auto"}>
        <ErrorBoundary key={path}>
        <Routes>
          <Route path="/" element={<Dashboard me={me} depot={depot} />} />
          <Route path="/pipelines" element={<Pipelines me={me} />} />
          <Route path="/executions" element={<Executions />} />
          <Route path="/runs/:id" element={<RunDetail me={me} />} />
          <Route path="/applications" element={<Applications me={me} />} />
          <Route path="/sauvegardes" element={<Backups me={me} />} />
          <Route path="/traefik" element={<TraefikPage />} />
          <Route path="/crons" element={<CronsPage />} />
          <Route path="/diagramme" element={<DiagramPage />} />
          <Route path="/confirmations" element={<Confirmations me={me} />} />
          <Route path="/conformite" element={<Conformite me={me} />}>
            <Route index element={<Navigate to="coolify" replace />} />
            <Route path="coolify" element={<CoolifyLiens />} />
            <Route path="confirmations" element={<ConfirmationsEmbedded />} />
          </Route>
        </Routes>
        </ErrorBoundary>
      </main>
      </div>
    </div>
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
  if (!me.data) return <div role="alert" className="alert alert-error m-6">{me.error?.message}</div>;
  return <ErrorBoundary><BrowserRouter><Shell me={me.data} /></BrowserRouter></ErrorBoundary>;
}
