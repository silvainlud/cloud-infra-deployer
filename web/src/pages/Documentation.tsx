import { BookOpen, Boxes, ChevronRight, CircleCheck, FileCheck2, Gauge, KeyRound, Link2, Monitor, PackageOpen, Rocket, Search, ServerCog, ShieldCheck, Stethoscope, Timer, Workflow, X, type LucideIcon } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import { Link, useParams } from "react-router-dom";
import { useFilAriane } from "../components/FilAriane";
import { PageHero } from "../components/PageHero";
import { logoFor } from "../diagram/logos";

const TITRES: Record<string, string> = {
  "README": "📚 Documentation",
  "demarrage": "🚀 Premiers pas",
  "interface": "🖥️ Interface",
  "diagnostic": "🩺 Diagnostic",
  "actions/README": "⚡ GitHub Actions",
  "actions/installation": "🧩 Installation des actions",
  "actions/deployer": "🚀 Déployer une application",
  "actions/sauvegardes": "💾 Synchroniser les sauvegardes",
  "actions/crons": "⏰ Synchroniser les crons",
  "actions/traefik": "🌐 Synchroniser Traefik",
  "actions/traefik-proxy": "🔀 Mettre à jour le proxy",
  "actions/cluster": "🧱 Redémarrer un cluster",
  "configuration/ressources": "⚙️ Ressources",
  "configuration/deploiement-application": "➕ Ajouter une application",
  "configuration/sauvegarde": "🛡️ Ajouter une sauvegarde",
  "configuration/client-keycloak": "🔑 Configurer un client Keycloak",
  "parcours/confirmations": "✅ Confirmations",
  "parcours/conformite": "🔗 Conformité Coolify",
  "parcours/images-docker": "📦 Images Docker",
};

const SECTIONS: { titre: string; pages: string[] }[] = [
  { titre: "✨ Commencer", pages: ["demarrage", "interface", "diagnostic"] },
  { titre: "🚀 Déploiements", pages: ["configuration/deploiement-application", "actions/deployer"] },
  { titre: "🛡️ Sauvegardes", pages: ["configuration/sauvegarde", "actions/sauvegardes"] },
  { titre: "⚡ GitHub Actions", pages: ["actions/README", "actions/installation", "actions/crons", "actions/traefik", "actions/traefik-proxy", "actions/cluster"] },
  { titre: "⚙️ Configuration", pages: ["configuration/ressources", "configuration/client-keycloak"] },
  { titre: "🔧 Interface", pages: ["parcours/confirmations", "parcours/conformite", "parcours/images-docker"] },
];

const ICONES: Record<string, { icon: LucideIcon; logo?: string }> = {
  demarrage: { icon: Rocket },
  interface: { icon: Monitor },
  diagnostic: { icon: Stethoscope },
  "actions/README": { icon: Workflow, logo: "github" },
  "actions/installation": { icon: Workflow, logo: "github" },
  "actions/deployer": { icon: Rocket },
  "actions/sauvegardes": { icon: ShieldCheck, logo: "databasus" },
  "actions/crons": { icon: Timer, logo: "healthchecks" },
  "actions/traefik": { icon: Link2, logo: "traefik" },
  "actions/traefik-proxy": { icon: Link2, logo: "traefik" },
  "actions/cluster": { icon: Boxes },
  "configuration/ressources": { icon: ServerCog },
  "configuration/deploiement-application": { icon: Rocket },
  "configuration/sauvegarde": { icon: ShieldCheck, logo: "databasus" },
  "configuration/client-keycloak": { icon: KeyRound, logo: "keycloak" },
  "parcours/confirmations": { icon: CircleCheck },
  "parcours/conformite": { icon: FileCheck2 },
  "parcours/images-docker": { icon: PackageOpen },
};

function GuideIcon({ page }: { page: string }) {
  const { icon: Icon, logo } = ICONES[page] ?? { icon: Gauge };
  const image = logo ? logoFor(logo) : undefined;
  return <span className="documentation-guide-icon" aria-hidden="true">
    {image ? <img src={image} alt="" /> : <Icon size={20} />}
  </span>;
}

function slugPath(params: Readonly<Record<string, string | undefined>>): string {
  const rest = params["*"]?.replace(/\.md$/, "") ?? "";
  const detail = rest.replace(/^lire\//, "");
  return detail || "README";
}

function headingId(text: string): string {
  return text.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "section";
}

type Heading = { id: string; level: number; text: string };
type HeadingNode = Heading & { children: HeadingNode[] };

function headingTree(headings: Heading[]): HeadingNode[] {
  const roots: HeadingNode[] = [];
  const stack: HeadingNode[] = [];
  for (const heading of headings) {
    const node: HeadingNode = { ...heading, children: [] };
    while (stack.length && stack[stack.length - 1].level >= node.level) stack.pop();
    if (stack.length) stack[stack.length - 1].children.push(node);
    else roots.push(node);
    stack.push(node);
  }
  return roots;
}

function Sommaire({ nodes, active }: { nodes: HeadingNode[]; active: string }) {
  return <ul>
    {nodes.map((node) => <li key={node.id}>
      <a href={`#${node.id}`} aria-current={active === node.id ? "location" : undefined}>{node.text}</a>
      {node.children.length > 0 && <Sommaire nodes={node.children} active={active} />}
    </li>)}
  </ul>;
}

export default function Documentation() {
  const params = useParams();
  const slug = slugPath(params);
  const [markdown, setMarkdown] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [search, setSearch] = useState("");
  const [headings, setHeadings] = useState<Heading[]>([]);
  const [activeHeading, setActiveHeading] = useState("");
  const articleRef = useRef<HTMLElement>(null);
  const titre = TITRES[slug] ?? "Documentation";
  useFilAriane(slug === "README" ? undefined : titre.replace(/^[^ ]+\s*/, ""));

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError("");
    setHeadings([]);
    setActiveHeading("");
    fetch(`/docs/utilisateurs/${slug}.md`, { credentials: "same-origin" })
      .then(async (r) => {
        if (!r.ok) throw new Error(`Document introuvable (${r.status})`);
        return r.text();
      })
      .then((text) => {
        if (!active) return;
        setMarkdown(text);
      })
      .catch((e) => { if (active) setError(e instanceof Error ? e.message : "Document indisponible"); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [slug]);

  useLayoutEffect(() => {
    if (loading || error || slug === "README") return;
    const elements = Array.from(articleRef.current?.querySelectorAll<HTMLHeadingElement>(".doc-markdown h2, .doc-markdown h3, .doc-markdown h4, .doc-markdown h5, .doc-markdown h6") ?? []);
    const used = new Set<string>();
    const entries = elements.map((element) => {
      const text = element.textContent?.trim() ?? "";
      const base = headingId(text);
      let id = base;
      for (let suffix = 1; used.has(id); suffix++) id = `${base}-${suffix}`;
      used.add(id);
      element.id = id;
      return { id, level: Number(element.tagName.slice(1)), text };
    });
    setHeadings(entries);
    if (window.location.hash) {
      const target = elements.find((element) => `#${element.id}` === decodeURI(window.location.hash));
      target?.scrollIntoView();
    }

    let frame = 0;
    const update = () => {
      frame = 0;
      const threshold = 120;
      let current = elements[0];
      for (const element of elements) {
        if (element.getBoundingClientRect().top <= threshold) current = element;
        else break;
      }
      if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 2) {
        current = elements[elements.length - 1];
      }
      setActiveHeading(current?.id ?? "");
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    update();
    window.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    return () => {
      window.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [loading, error, markdown, slug]);

  const pageLink = (href: string) => {
    if (/^(https?:|mailto:|#)/.test(href)) return href;

    const absoluteExamples = href.match(/(?:^|\/)(exemples\/[^?#]+)$/);
    if (absoluteExamples) return `/docs/${absoluteExamples[1]}`;

    if (href.includes("/actions/") && !href.endsWith(".md")) {
      return `https://github.com/silvainlud/cloud-infra-deployer/blob/main/${href.replace(/^.*\/actions\//, "actions/")}`;
    }

    const clean = href.split("#")[0].replace(/^\.\//, "").replace(/\.md$/, "");
    if (!clean.endsWith(".yaml") && !clean.endsWith(".yml") && !clean.endsWith(".json") && clean !== "") {
      const dir = slug.includes("/") ? slug.slice(0, slug.lastIndexOf("/")) : "";
      const parts = [...dir.split("/"), ...clean.split("/")].filter(Boolean);
      const resolved: string[] = [];
      for (const part of parts) {
        if (part === "..") resolved.pop();
        else resolved.push(part);
      }
      const target = resolved.join("/").replace(/\/README$/, "");
      if (TITRES[target]) return `/documentation/lire/${target}`;
    }

    return href;
  };

  const filteredSections = SECTIONS.map((section) => ({
    ...section,
    pages: section.pages.filter((page) => {
      const query = search.trim().toLowerCase();
      return !query || `${section.titre} ${TITRES[page] ?? page}`.toLowerCase().includes(query);
    }),
  })).filter((section) => section.pages.length > 0);

  const isCatalog = slug === "README";

  if (isCatalog) {
    return (
      <div className="documentation-catalog space-y-6">
        <header className="documentation-hero">
          <div className="documentation-hero-icon"><BookOpen size={34} strokeWidth={1.8} /></div>
          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold uppercase tracking-[.18em] text-primary">Centre d'aide</div>
            <h1>Documentation du deployer <span aria-hidden>📘</span></h1>
            <p>Choisissez un parcours selon votre objectif.</p>
          </div>
        </header>

        <label className="documentation-search input input-lg w-full max-w-2xl">
          <Search size={18} className="text-base-content/45" />
          <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Rechercher une documentation…" aria-label="Rechercher une documentation" />
          {search && <button type="button" className="btn btn-ghost btn-sm btn-circle" aria-label="Effacer la recherche" onClick={() => setSearch("")}><X size={14} /></button>}
        </label>

        <div className="space-y-7">
          {filteredSections.map((section) => (
            <section key={section.titre}>
              <h2 className="documentation-section-title">{section.titre}</h2>
              <div className="documentation-card-grid">
                {section.pages.map((page) => {
                  const titles = TITRES[page]?.replace(/^[^ ]+\s*/, "") ?? page;
                  const description = page.includes("demarrage") ? "Accéder, se connecter et comprendre l'interface." :
                    page.includes("deploiement") ? "Configurer Coolify et lancer une première application." :
                    page.includes("sauvegarde") ? "Ajouter des bases ou des fichiers à sauvegarder." :
                    page.includes("keycloak") ? "Déclarer ou lier un client et configurer son accès OIDC." :
                    page.includes("actions") ? "Installer et paramétrer une GitHub Action." :
                    page.includes("diagnostic") ? "Identifier et résoudre les erreurs courantes." :
                    "Consulter les informations utiles à cette fonctionnalité.";
                  return (
                    <Link key={page} to={`/documentation/lire/${page}`} className="documentation-guide-card">
                      <GuideIcon page={page} />
                      <div className="min-w-0 flex-1">
                        <h3>{titles}</h3>
                        <p>{description}</p>
                      </div>
                      <ChevronRight size={18} className="documentation-guide-arrow" />
                    </Link>
                  );
                })}
              </div>
            </section>
          ))}
          {filteredSections.length === 0 && <div className="documentation-empty">Aucune documentation ne correspond à « {search} ».</div>}
        </div>
      </div>
    );
  }

  return (
    <div className="documentation-reader">
      <PageHero icon={ICONES[slug]?.icon ?? BookOpen} titre="Documentation" sousTitre={titre} />

      <div className="documentation-reader-layout">
        <article ref={articleRef} className="documentation-reader-content">
          {loading && <div className="grid min-h-60 place-items-center"><span className="loading loading-spinner loading-lg" /></div>}
          {!loading && error && <div role="alert" className="alert alert-error">{error}</div>}
          {!loading && !error && (
            <div className="doc-markdown">
              <ReactMarkdown
                remarkPlugins={[remarkGfm]}
                rehypePlugins={[rehypeHighlight]}
                components={{
                  a: ({ href = "", children }) => {
                    const resolved = pageLink(href);
                    return resolved.startsWith("/documentation")
                      ? <Link to={resolved}>{children}</Link>
                      : <a href={resolved} target={resolved.startsWith("http") || resolved.startsWith("/docs/") ? "_blank" : undefined} rel="noreferrer">{children}</a>;
                  },
                  code: ({ className, children, ...props }) => {
                    const language = className?.match(/language-(\S+)/)?.[1];
                    return <code className={className ? `${className}${language ? ` hljs language-${language}` : ""}` : undefined} {...props}>{children}</code>;
                  },
                }}
              >{markdown}</ReactMarkdown>
            </div>
          )}
        </article>

        {headings.length > 0 && (
          <aside className="documentation-toc" aria-label="Dans cette documentation">
            <details open>
            <summary className="documentation-toc-title">Dans cette page</summary>
            <nav aria-label="Sommaire de la page">
              <Sommaire nodes={headingTree(headings)} active={activeHeading} />
            </nav>
            </details>
          </aside>
        )}
      </div>
    </div>
  );
}
