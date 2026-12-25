import { DatabaseBackup, FileCheck2, LogIn, LogOut, Monitor, Moon, Network, Rocket, Sun, Timer, Waypoints } from "lucide-react";
import { BrowserRouter, Navigate, NavLink, Route, Routes, useLocation, useOutletContext } from "react-router-dom";
import { api, ApiError } from "./api";
import { useAsync } from "./hooks";
import Backups from "./pages/Backups";
import DiagramPage from "./pages/DiagramPage";
import { CronsPage, TraefikPage } from "./pages/Operations";
import Confirmations from "./pages/Confirmations";
import Conformite, { type ConformiteCtx } from "./pages/Conformite";
import CoolifyLiens from "./pages/CoolifyLiens";
import Dashboard from "./pages/Dashboard";
import RunDetail from "./pages/RunDetail";
import { DepotBandeau, DepotChip, useDepot } from "./components/DepotFraicheur";
import { type ThemeChoice, useTheme } from "./theme";
import type { Me } from "./types";

const THEMES: { id: ThemeChoice; label: string; icon: typeof Sun }[] = [
  { id: "light", label: "Thème clair", icon: Sun },
  { id: "dark", label: "Thème sombre", icon: Moon },
  { id: "system", label: "Thème du système", icon: Monitor },
];

function ThemeToggle() {
  const { choice, set } = useTheme();
  return (
    <div className="join" role="radiogroup" aria-label="Thème">
      {THEMES.map(({ id, label, icon: Icon }) => (
        <button key={id} role="radio" aria-checked={choice === id} aria-label={label} title={label} data-theme-choice={id}
          className={`btn btn-sm btn-square join-item ${choice === id ? "btn-active btn-primary" : "btn-ghost"}`} onClick={() => set(id)}><Icon size={15} /></button>
      ))}
    </div>
  );
}

function ConfirmationsEmbedded() {
  const { me, refresh } = useOutletContext<ConformiteCtx>();
  return <Confirmations me={me} embedded onChange={refresh} />;
}

function Shell({ me }: { me: Me }) {
  const path = useLocation().pathname;
  const wide = path.startsWith("/diagramme") || path.startsWith("/sauvegardes");
  const depot = useDepot();
  const link = ({ isActive }: { isActive: boolean }) => (isActive ? "menu-active" : "");
  return (
    <div className="min-h-screen bg-base-200">
      <div className="navbar bg-base-100 border-b border-base-300 px-4">
        <div className="flex-1 gap-6">
          <span className="text-lg font-semibold flex items-center gap-2"><Rocket size={20} /> Deployer</span>
          <ul className="menu menu-horizontal gap-1">
            <li><NavLink to="/" end className={link}><Rocket size={16} /> Pipelines</NavLink></li>
            <li><NavLink to="/sauvegardes" className={link}><DatabaseBackup size={16} /> Sauvegardes</NavLink></li>
            <li><NavLink to="/traefik" className={link}><Waypoints size={16} /> Traefik</NavLink></li>
            <li><NavLink to="/crons" className={link}><Timer size={16} /> Crons</NavLink></li>
            <li><NavLink to="/diagramme" className={link}><Network size={16} /> Diagramme</NavLink></li>
            <li><NavLink to="/conformite" className={link}><FileCheck2 size={16} /> Conformité</NavLink></li>
          </ul>
        </div>
        <div className="flex items-center gap-3 text-sm">
          <DepotChip me={me} depot={depot} />
          <ThemeToggle />
          <span>{me.identity.name || me.identity.subject}</span>
          <span className="badge badge-outline">{me.role}</span>
          <button className="btn btn-ghost btn-sm" onClick={async () => { await api.logout(); location.href = "/"; }}><LogOut size={16} /> Quitter</button>
        </div>
      </div>
      <DepotBandeau depot={depot} />
      <main className={wide ? "p-4" : "p-6 max-w-7xl mx-auto"}>
        <Routes>
          <Route path="/" element={<Dashboard me={me} />} />
          <Route path="/runs/:id" element={<RunDetail />} />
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
      </main>
    </div>
  );
}

export default function App() {
  const me = useAsync(api.me, []);
  if (me.loading) return <div className="min-h-screen grid place-items-center"><span className="loading loading-spinner loading-lg" /></div>;
  if (me.error instanceof ApiError && me.error.status === 401)
    return (
      <div className="min-h-screen grid place-items-center bg-base-200">
        <div className="card bg-base-100 border border-base-300 w-96">
          <div className="card-body items-center text-center">
            <Rocket size={32} />
            <h1 className="card-title">Deployer</h1>
            <p className="text-base-content/70">Accès réservé, via le VPN, avec votre compte Keycloak.</p>
            <a className="btn btn-primary" href="/auth/login"><LogIn size={16} /> Se connecter</a>
          </div>
        </div>
      </div>
    );
  if (!me.data) return <div role="alert" className="alert alert-error m-6">{me.error?.message}</div>;
  return <BrowserRouter><Shell me={me.data} /></BrowserRouter>;
}
