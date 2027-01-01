import { Lock, Wrench } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { api } from "../api";
import { PageHero } from "../components/PageHero";
import LogosClientsCarte from "../components/LogosClientsCarte";
import MesDroitsCarte, { NonResolusCarte } from "../components/MesDroitsCarte";
import type { Me } from "../types";

export default function Diagnostic({ me }: { me: Me }) {
  const [sp, setSp] = useSearchParams();
  const resultId = useRef(sp.get("step_up_test"));
  const requested = useRef(false);
  const [loading, setLoading] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  useEffect(() => {
    const id = resultId.current;
    if (!id || requested.current) return;
    requested.current = true;
    setSp((previous) => {
      const next = new URLSearchParams(previous);
      next.delete("step_up_test");
      return next;
    }, { replace: true });
    setLoading(true);
    api.stepUpTestResult(id)
      .then(({ valide }) => setMessage(valide
        ? { ok: true, text: "Jeton accepté pour votre compte avec le niveau demandé. Vérifiez aussi qu'un facteur a bien été demandé à chaque essai." }
        : { ok: false, text: "Validation refusée, annulée ou identité différente. Consultez les journaux du deployer." }))
      .catch((e: unknown) => setMessage({ ok: false, text: e instanceof Error ? e.message : "Impossible de lire le résultat du diagnostic." }))
      .finally(() => setLoading(false));
  }, [setSp]);

  async function lancer() {
    setLoading(true);
    setMessage(null);
    try {
      const { url } = await api.stepUpTestStart();
      window.location.assign(url);
    } catch (e: unknown) {
      setMessage({ ok: false, text: e instanceof Error ? e.message : "Impossible de démarrer le diagnostic." });
      setLoading(false);
    }
  }

  return (
    <div className="space-y-4">
      <PageHero icon={Wrench} titre="Diagnostic" sousTitre="Outils de vérification du deployer." />
      <MesDroitsCarte />
      {me.menu?.acces && <NonResolusCarte />}
      <section className="card bg-base-100 border border-base-300" data-testid="carte-step-up-test">
        <div className="card-body gap-3">
          <h2 className="card-title text-base"><Lock size={16} /> Test du step-up Keycloak</h2>
          <p className="text-sm">Teste le retour Keycloak, sans lancer d'action ni accorder d'autorisation. Ne prouve pas à lui seul que le facteur est redemandé.</p>
          {!me.step_up_test && <p className="text-sm">Ce test nécessite une authentification OIDC Keycloak.</p>}
          {message && <div role={message.ok ? "status" : "alert"} className={`alert text-sm ${message.ok ? "alert-success" : "alert-error"}`}>{message.text}</div>}
          <div><button type="button" className="btn btn-sm btn-outline" onClick={lancer} disabled={loading || !me.step_up_test}>{loading ? "Diagnostic en cours…" : "Tester le step-up Keycloak"}</button></div>
        </div>
      </section>
      <LogosClientsCarte />
    </div>
  );
}
