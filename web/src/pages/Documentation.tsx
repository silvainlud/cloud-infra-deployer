import { ArrowLeft, BookOpen, ChevronRight, FileText, Layers3, Search, X } from "lucide-react";
import { useEffect, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import { Link, useParams } from "react-router-dom";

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
  "parcours/confirmations": "✅ Confirmations",
  "parcours/conformite": "🔗 Conformité Coolify",
};

const SECTIONS: { titre: string; pages: string[] }[] = [
  { titre: "✨ Commencer", pages: ["demarrage", "interface", "diagnostic"] },
  { titre: "🚀 Déploiements", pages: ["configuration/deploiement-application", "actions/deployer"] },
  { titre: "🛡️ Sauvegardes", pages: ["configuration/sauvegarde", "actions/sauvegardes"] },
  { titre: "⚡ GitHub Actions", pages: ["actions/README", "actions/installation", "actions/crons", "actions/traefik", "actions/traefik-proxy", "actions/cluster"] },
  { titre: "⚙️ Configuration", pages: ["configuration/ressources"] },
  { titre: "🔧 Interface", pages: ["parcours/confirmations", "parcours/conformite"] },
];

function slugPath(params: Readonly<Record<string, string | undefined>>): string {
  const rest = params["*"]?.replace(/\.md$/, "") ?? "";
  const detail = rest.replace(/^lire\//, "");
  return detail || "README";
}

function headingId(text: string): string {
  return text.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "section";
}

export default function Documentation() {
  const params = useParams();
  const slug = slugPath(params);
  const [markdown, setMarkdown] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [search, setSearch] = useState("");
  const [headings, setHeadings] = useState<{ id: string; level: number; text: string }[]>([]);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError("");
    fetch(`/docs/utilisateurs/${slug}.md`, { credentials: "same-origin" })
      .then(async (r) => {
        if (!r.ok) throw new Error(`Document introuvable (${r.status})`);
        return r.text();
      })
      .then((text) => {
        if (!active) return;
        setMarkdown(text);
        const found = Array.from(text.matchAll(/^#{2,3}\s+(.+)$/gm)).map((match) => {
          const line = match[0];
          const level = line.startsWith("###") ? 3 : 2;
          const raw = match[1].replace(/[*_`]/g, "").trim();
          return { id: headingId(raw), level, text: raw };
        });
        setHeadings(found);
      })
      .catch((e) => { if (active) setError(e instanceof Error ? e.message : "Document indisponible"); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [slug]);

  const titre = TITRES[slug] ?? "Documentation";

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
                    page.includes("actions") ? "Installer et paramétrer une GitHub Action." :
                    page.includes("diagnostic") ? "Identifier et résoudre les erreurs courantes." :
                    "Consulter les informations utiles à cette fonctionnalité.";
                  return (
                    <Link key={page} to={`/documentation/lire/${page}`} className="documentation-guide-card">
                      <div className="documentation-guide-icon"><Layers3 size={20} /></div>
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
      <header className="documentation-reader-header">
        <Link to="/documentation" className="documentation-back"><ArrowLeft size={16} /> Toutes les documentations</Link>
        <div className="documentation-document-title"><FileText size={16} /><span>{titre}</span></div>
      </header>

      <div className="documentation-reader-layout">
        <article className="documentation-reader-content">
          {loading && <div className="grid min-h-60 place-items-center"><span className="loading loading-spinner loading-lg" /></div>}
          {!loading && error && <div role="alert" className="alert alert-error">{error}</div>}
          {!loading && !error && (
            <div className="doc-markdown">
              <ReactMarkdown
                remarkPlugins={[remarkGfm]}
                rehypePlugins={[rehypeHighlight]}
                components={{
                  h2: ({ children }) => <h2 id={headingId(String(children))}>{children}</h2>,
                  h3: ({ children }) => <h3 id={headingId(String(children))}>{children}</h3>,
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
            <div className="documentation-toc-title">Dans cette page</div>
            <nav>
              {headings.map((heading) => (
                <a key={heading.id} href={`#${heading.id}`} className={heading.level === 3 ? "documentation-toc-level-3" : ""}>{heading.text}</a>
              ))}
            </nav>
          </aside>
        )}
      </div>
    </div>
  );
}
