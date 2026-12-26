import { DatabaseBackup, FileCheck2, History, LayoutDashboard, LogOut, Menu, Monitor, Moon, Network, Package, Rocket, Sun, Timer, Waypoints } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { NavLink } from "react-router-dom";
import { api } from "../api";
import { type ThemeChoice, useTheme } from "../theme";
import type { Me } from "../types";
import { DepotChip, useDepot } from "./DepotFraicheur";

/** Entrées de navigation. */
const NAV: { to: string; label: string; icon: typeof Rocket; end?: boolean }[] = [
  { to: "/", label: "Tableau de bord", icon: LayoutDashboard, end: true },
  { to: "/pipelines", label: "Pipelines", icon: Rocket },
  { to: "/executions", label: "Exécutions", icon: History },
  { to: "/applications", label: "Applications", icon: Package },
  { to: "/sauvegardes", label: "Sauvegardes", icon: DatabaseBackup },
  { to: "/traefik", label: "Traefik", icon: Waypoints },
  { to: "/crons", label: "Crons", icon: Timer },
  { to: "/diagramme", label: "Diagramme", icon: Network },
  { to: "/conformite", label: "Conformité", icon: FileCheck2 },
];

const THEMES: { id: ThemeChoice; label: string; icon: typeof Sun }[] = [
  { id: "light", label: "Clair", icon: Sun },
  { id: "dark", label: "Sombre", icon: Moon },
  { id: "system", label: "Système", icon: Monitor },
];

const ROLE: Record<string, { label: string; ring: string }> = {
  operator: { label: "Opérateur : peut lancer et confirmer", ring: "ring-success" },
  viewer: { label: "Lecteur : consultation seule", ring: "ring-info" },
  none: { label: "Aucun rôle : accès limité", ring: "ring-warning" },
};

function initials(name: string): string {
  const p = name.split(/[\s@._-]+/).filter(Boolean);
  return ((p[0]?.[0] ?? "?") + (p.length > 1 ? p[p.length - 1][0] : "")).toUpperCase();
}
function hue(s: string): number { let h = 0; for (const c of s) h = (h * 31 + c.charCodeAt(0)) % 360; return h; }

function Avatar({ me, size = "w-9" }: { me: Me; size?: string }) {
  const id = me.identity, name = id.name || id.subject;
  const [broken, setBroken] = useState(false);
  const pic = id.picture && !broken ? id.picture : null;
  return (
    <div className="avatar avatar-placeholder">
      <div className={`${size} rounded-full`} style={pic ? undefined : { background: `oklch(0.42 0.09 ${hue(id.subject)})`, color: "oklch(0.96 0.02 0)" }}>
        {pic
          ? <img src={pic} alt="" referrerPolicy="no-referrer" onError={() => setBroken(true)} />
          : <span className="text-xs font-semibold">{initials(name)}</span>}
      </div>
    </div>
  );
}

function UserMenu({ me }: { me: Me }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const { choice, set } = useTheme();
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setOpen(false); };
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") setOpen(false); };
    document.addEventListener("mousedown", down); document.addEventListener("keydown", key);
    return () => { document.removeEventListener("mousedown", down); document.removeEventListener("keydown", key); };
  }, [open]);
  const role = ROLE[me.role ?? "none"];
  const name = me.identity.name || me.identity.subject;
  return (
    <div className="relative" ref={ref}>
      <span className={open ? "" : "tooltip tooltip-bottom tooltip-left max-sm:before:hidden"} data-tip={`${name} · ${role.label}`} title={open ? undefined : `${name} · ${role.label}`}>
        <button className="btn btn-ghost btn-circle p-0" aria-label={`Compte de ${name}`} aria-haspopup="menu" aria-expanded={open} data-testid="user-menu" onClick={() => setOpen(!open)}>
          <span className={`rounded-full ring-2 ring-offset-2 ring-offset-base-100 ${role.ring}`} data-testid="role-ring" data-role={me.role ?? "none"}><Avatar me={me} /></span>
        </button>
      </span>
      {open && (
        <div role="menu" className="absolute right-0 mt-2 w-64 z-50 rounded-box border border-base-content/30 bg-[color-mix(in_oklab,var(--color-base-100),var(--color-base-content)_16%)] shadow-2xl shadow-black/60 ring-1 ring-black/30 p-2">
          <div className="px-3 py-2">
            <div className="font-medium truncate">{name}</div>
            {me.identity.email && <div className="text-xs text-base-content/60 truncate">{me.identity.email}</div>}
            <div className="text-xs text-base-content/60 mt-1">{role.label}</div>
          </div>
          <div className="border-t border-base-content/15 my-1" />
          <div className="px-3 py-2 flex items-center justify-between gap-3">
            <span className="text-sm">Thème</span>
            <div className="flex gap-0.5 p-0.5 rounded-lg bg-base-100/70" role="radiogroup" aria-label="Thème">
              {THEMES.map(({ id, label, icon: Icon }) => (
                <button key={id} role="radio" aria-checked={choice === id} aria-label={label} title={label} data-theme-choice={id}
                  className={`grid place-items-center size-8 rounded-md transition-colors ${choice === id ? "bg-primary text-primary-content shadow-sm" : "text-base-content/60 hover:text-base-content"}`} onClick={() => set(id)}><Icon size={15} /></button>
              ))}
            </div>
          </div>
          <div className="border-t border-base-content/15 my-1" />
          <button role="menuitem" className="btn btn-ghost btn-sm w-full justify-start" onClick={async () => { await api.logout(); location.href = "/"; }}><LogOut size={15} /> Se déconnecter</button>
        </div>
      )}
    </div>
  );
}

const navClass = ({ isActive }: { isActive: boolean }) =>
  `flex items-center gap-2 px-3 h-14 text-sm whitespace-nowrap border-b-2 transition-colors ${isActive ? "border-primary text-base-content font-medium" : "border-transparent text-base-content/65 hover:text-base-content"}`;

export function Navbar({ me, depot }: { me: Me; depot: ReturnType<typeof useDepot> }): ReactNode {
  const [drawer, setDrawer] = useState(false);
  return (
    <header className="bg-base-100 border-b border-base-300 sticky top-0 z-40">
      <div className="flex items-center h-14 px-4 gap-2">
        <button className="btn btn-ghost btn-square btn-sm lg:hidden" aria-label="Menu" aria-expanded={drawer} onClick={() => setDrawer(!drawer)}><Menu size={18} /></button>
        <NavLink to="/" className="flex items-center gap-2 pr-4 mr-2 font-semibold tracking-tight" aria-label="Deployer, accueil">
          <span className="grid place-items-center size-7 rounded-lg bg-primary text-primary-content"><Rocket size={15} /></span>
          <span>Deployer</span>
        </NavLink>
        <nav className="hidden lg:flex self-stretch" aria-label="Principal">
          {NAV.map(({ to, label, icon: Icon, end }) => <NavLink key={to} to={to} end={end} className={navClass} title={label} aria-label={label}><Icon size={15} /><span className="hidden min-[1500px]:inline">{label}</span></NavLink>)}
        </nav>
        <div className="flex-1" />
        <div className="hidden sm:block"><DepotChip me={me} depot={depot} /></div>
        <UserMenu me={me} />
      </div>
      {drawer && (
        <nav className="lg:hidden border-t border-base-300 px-2 py-2 flex flex-col" aria-label="Principal (mobile)">
          {NAV.map(({ to, label, icon: Icon, end }) => (
            <NavLink key={to} to={to} end={end} onClick={() => setDrawer(false)}
              className={({ isActive }) => `flex items-center gap-3 px-3 py-2 rounded-lg text-sm ${isActive ? "bg-base-200 font-medium" : "text-base-content/70"}`}><Icon size={16} />{label}</NavLink>
          ))}
          <div className="sm:hidden px-3 py-2"><DepotChip me={me} depot={depot} /></div>
        </nav>
      )}
    </header>
  );
}
