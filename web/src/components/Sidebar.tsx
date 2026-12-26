import { ChevronDown, DatabaseBackup, FileCheck2, History, LayoutDashboard, Link2, ListChecks, LogOut, Menu, Monitor, Moon, Network, Package, PanelLeftClose, PanelLeftOpen, Rocket, Sun, Timer, Waypoints, X } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { NavLink, useLocation } from "react-router-dom";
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
];

/** Menu « Conformité » et ses sous-pages (la route /conformite redirige vers « coolify »). */
const CONFORMITE = {
  to: "/conformite", label: "Conformité", icon: FileCheck2,
  children: [
    { to: "/conformite/coolify", label: "Liaisons Coolify", icon: Link2 },
    { to: "/conformite/confirmations", label: "Confirmations", icon: ListChecks },
  ],
};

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

function UserMenu({ me, collapsed }: { me: Me; collapsed: boolean }) {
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
      <span className={open || !collapsed ? "block" : "tooltip tooltip-right block"} data-tip={`${name} · ${role.label}`} title={open ? undefined : `${name} · ${role.label}`}>
        <button className={`btn btn-ghost h-auto min-h-0 p-2 gap-3 justify-start font-normal ${collapsed ? "btn-circle p-1 mx-auto flex" : "w-full"}`} aria-label={`Compte de ${name}`} aria-haspopup="menu" aria-expanded={open} data-testid="user-menu" onClick={() => setOpen(!open)}>
          <span className={`shrink-0 rounded-full ring-2 ring-offset-2 ring-offset-base-100 ${role.ring}`} data-testid="role-ring" data-role={me.role ?? "none"}><Avatar me={me} /></span>
          {!collapsed && (
            <span className="min-w-0 flex-1 text-left leading-tight">
              <span className="block text-sm font-medium truncate">{name}</span>
              <span className="block text-[11px] text-base-content/60 truncate">{role.label.split(" : ")[0]}</span>
            </span>
          )}
        </button>
      </span>
      {open && (
        <div role="menu" className={`absolute z-50 w-64 rounded-box border border-base-content/30 bg-[color-mix(in_oklab,var(--color-base-100),var(--color-base-content)_16%)] shadow-2xl shadow-black/60 ring-1 ring-black/30 p-2 ${collapsed ? "left-full bottom-0 ml-3" : "left-0 bottom-full mb-2"}`}>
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


const KEY = "deployer-sidebar";
const storedCollapsed = (): boolean => { try { return localStorage.getItem(KEY) === "1"; } catch { return false; } };

/** Vrai à partir de 1024 px : barre latérale fixe ; en dessous, tiroir ouvert par le bouton hamburger. */
function useDesktop(): boolean {
  const q = "(min-width: 1024px)";
  return useSyncExternalStore(
    (cb) => { const m = window.matchMedia(q); m.addEventListener("change", cb); return () => m.removeEventListener("change", cb); },
    () => window.matchMedia(q).matches,
    () => true,
  );
}

const itemBase = "flex items-center gap-3 rounded-lg text-sm whitespace-nowrap border-l-2 transition-colors";
const itemClass = (collapsed: boolean) => ({ isActive }: { isActive: boolean }) =>
  `${itemBase} ${collapsed ? "justify-center size-10 mx-auto" : "px-3 h-10"} ${isActive ? "border-primary bg-base-200 text-base-content font-medium" : "border-transparent text-base-content/65 hover:text-base-content hover:bg-base-200/60"}`;

/** Infobulle à droite, seulement quand la barre est repliée (les libellés sont alors masqués). */
function Tip({ label, on, children }: { label: string; on: boolean; children: ReactNode }): ReactNode {
  return on ? <span className="tooltip tooltip-right block" data-tip={label}>{children}</span> : <>{children}</>;
}

function NavItem({ to, label, icon: Icon, end, collapsed, onNavigate }: { to: string; label: string; icon: typeof Rocket; end?: boolean; collapsed: boolean; onNavigate: () => void }): ReactNode {
  return (
    <Tip label={label} on={collapsed}>
      <NavLink to={to} end={end} className={itemClass(collapsed)} aria-label={label} onClick={onNavigate}>
        <Icon size={17} className="shrink-0" />{!collapsed && <span className="truncate">{label}</span>}
      </NavLink>
    </Tip>
  );
}

/** Menu Conformité : entrée parente (active sur toutes ses sous-pages) et sous-pages dépliées sous elle. */
function ConformiteMenu({ collapsed, onNavigate }: { collapsed: boolean; onNavigate: () => void }): ReactNode {
  const { pathname } = useLocation();
  const inside = pathname.startsWith(CONFORMITE.to);
  const [open, setOpen] = useState(inside);
  useEffect(() => { if (inside) setOpen(true); }, [inside]);
  const { icon: Icon, label } = CONFORMITE;
  const expanded = collapsed ? inside : open;
  return (
    <div>
      <div className="flex items-center">
        <div className="flex-1 min-w-0">
          <Tip label={label} on={collapsed}>
            <NavLink to={CONFORMITE.to} className={itemClass(collapsed)} aria-label={label} onClick={onNavigate}>
              <Icon size={17} className="shrink-0" />{!collapsed && <span className="truncate">{label}</span>}
            </NavLink>
          </Tip>
        </div>
        {!collapsed && (
          <button className="btn btn-ghost btn-xs btn-square ml-1" aria-label={open ? "Replier Conformité" : "Déplier Conformité"} aria-expanded={open} onClick={() => setOpen(!open)}>
            <ChevronDown size={14} className={`transition-transform ${open ? "" : "-rotate-90"}`} />
          </button>
        )}
      </div>
      {expanded && (
        <div className={collapsed ? "mt-1 space-y-1" : "mt-0.5 ml-5 pl-2 border-l border-base-300 space-y-0.5"} role="group" aria-label="Sous-pages de Conformité">
          {CONFORMITE.children.map(({ to, label: l, icon: I }) => (
            <Tip key={to} label={l} on={collapsed}>
              <NavLink to={to} className={itemClass(collapsed)} aria-label={l} onClick={onNavigate}>
                <I size={collapsed ? 15 : 15} className="shrink-0" />{!collapsed && <span className="truncate">{l}</span>}
              </NavLink>
            </Tip>
          ))}
        </div>
      )}
    </div>
  );
}

/** Barre latérale : marque, navigation, puis en pied révision du clone, bouton Synchroniser et menu du compte. Repliable (état mémorisé), tiroir sur mobile. */
export function Sidebar({ me, depot, drawer, onClose }: { me: Me; depot: ReturnType<typeof useDepot>; drawer: boolean; onClose: () => void }): ReactNode {
  const desktop = useDesktop();
  const [pref, setPref] = useState(storedCollapsed);
  const collapsed = desktop && pref;
  const toggle = () => { const v = !pref; setPref(v); try { localStorage.setItem(KEY, v ? "1" : "0"); } catch { /* stockage indisponible */ } };
  useEffect(() => {
    if (desktop || !drawer) return;
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [desktop, drawer, onClose]);
  const nav = () => { if (!desktop) onClose(); };
  if (!desktop && !drawer) return null;
  const aside = (
    <aside
      className={`flex flex-col bg-base-100 border-r border-base-300 ${desktop ? `sticky top-0 z-40 h-screen shrink-0 transition-[width] duration-200 ${collapsed ? "w-[4.5rem]" : "w-64"}` : "fixed inset-y-0 left-0 z-50 w-72 max-w-[85vw] shadow-2xl"}`}
      aria-label="Barre latérale" data-testid="sidebar" data-collapsed={collapsed ? "oui" : "non"}>
      <div className={`flex items-center h-14 shrink-0 border-b border-base-300 ${collapsed ? "justify-center" : "px-4 justify-between"}`}>
        <NavLink to="/" onClick={nav} className="flex items-center gap-2 font-semibold tracking-tight min-w-0" aria-label="Deployer, accueil">
          <span className="grid place-items-center size-8 rounded-lg bg-primary text-primary-content shrink-0"><Rocket size={16} /></span>
          {!collapsed && <span className="truncate">Deployer</span>}
        </NavLink>
        {!desktop && <button className="btn btn-ghost btn-square btn-sm" aria-label="Fermer le menu" onClick={onClose}><X size={18} /></button>}
      </div>
      <nav className={`flex-1 py-3 space-y-1 ${collapsed ? "px-2 overflow-visible" : "px-3 overflow-y-auto"}`} aria-label="Principal">
        {NAV.map((n) => <NavItem key={n.to} {...n} collapsed={collapsed} onNavigate={nav} />)}
        <ConformiteMenu collapsed={collapsed} onNavigate={nav} />
      </nav>
      <div className={`shrink-0 border-t border-base-300 py-2 space-y-1 ${collapsed ? "px-2" : "px-3"}`}>
        <DepotChip me={me} depot={depot} collapsed={collapsed} />
        <UserMenu me={me} collapsed={collapsed} />
        {desktop && (
          <Tip label="Déplier la barre latérale" on={collapsed}>
            <button className={`btn btn-ghost btn-sm text-base-content/60 ${collapsed ? "btn-square mx-auto flex" : "w-full justify-start gap-3"}`} onClick={toggle} aria-label={collapsed ? "Déplier la barre latérale" : "Replier la barre latérale"} aria-pressed={collapsed} data-testid="sidebar-toggle">
              {collapsed ? <PanelLeftOpen size={17} /> : <><PanelLeftClose size={17} /> Replier</>}
            </button>
          </Tip>
        )}
      </div>
    </aside>
  );
  if (desktop) return aside;
  return (<><div className="fixed inset-0 z-40 bg-black/50" onClick={onClose} aria-hidden="true" data-testid="sidebar-fond" />{aside}</>);
}

/** Fine barre du haut (mobile seulement) : hamburger et marque. */
export function BarreMobile({ onOpen, drawer }: { onOpen: () => void; drawer: boolean }): ReactNode {
  return (
    <header className="lg:hidden sticky top-0 z-30 flex items-center h-14 px-3 gap-2 bg-base-100 border-b border-base-300">
      <button className="btn btn-ghost btn-square btn-sm" aria-label="Menu" aria-expanded={drawer} onClick={onOpen}><Menu size={18} /></button>
      <NavLink to="/" className="flex items-center gap-2 font-semibold tracking-tight" aria-label="Deployer, accueil">
        <span className="grid place-items-center size-7 rounded-lg bg-primary text-primary-content"><Rocket size={15} /></span>
        <span>Deployer</span>
      </NavLink>
    </header>
  );
}
