#!/usr/bin/env python3
"""Faux proxy + faux API GitHub + faux application, pour les tests bats.
Usage: fake_server.py PORT SCENARIO_DIR
PORT = 0 : le système choisit un port libre ; le port réel est écrit dans SCENARIO_DIR/port (après le bind, avant serve_forever).
Tout est une tâche : POST /api/tasks {pipeline, params} répond 202 {id} (tk-dep1, tk-dep2, tk-sv1, tk-cr1, tk-tr1, tk-tp1), puis
GET /api/tasks/<id>/result répond 202 tant que la tâche tourne et 200 {statut, termine, resultat} une fois finie.
Volet sauvegardes : pipeline sauvegardes-synchronisation (sauv_post_code, défaut 202 ; sauv_busy = nombre de 409 avant d'accepter),
résultat = sauv_reponse.json. Volet crons : crons-synchronisation (crons_post_code, crons_busy), résultat = crons_reponse.json.
Traefik : traefik-synchronisation et traefik-proxy (traefik_post_code, traefik_reponse.json).
API GitHub : GET /repos/o/r (repo.json), GET .../pulls (pulls.json), POST .../pulls (pr_post_code, défaut 201).
Fichiers de SCENARIO_DIR : statuts.txt (un statut par lecture du résultat de la tâche de déploiement, `en_cours` = encore en cours,
le dernier se répète), rollback_statuts.txt (idem pour le retour arrière), post_code (code du POST du déploiement, défaut 202),
post_raw (corps brut), get_raw/get_code (réponse brute à la lecture du résultat), health.json (corps de /health), appels.log.
"""
import json, os, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

port, d = int(sys.argv[1]), sys.argv[2]


def lire(nom, defaut=""):
    try:
        return open(os.path.join(d, nom)).read().strip()
    except FileNotFoundError:
        return defaut


def compteur(nom):
    p = os.path.join(d, nom + ".n")
    n = int(open(p).read()) if os.path.exists(p) else 0
    open(p, "w").write(str(n + 1))
    return n


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def rep(self, code, obj=None, brut=None):
        b = brut if brut is not None else json.dumps(obj if obj is not None else {}).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def corps(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n).decode() if n else ""

    def noter(self, corps=""):
        with open(os.path.join(d, "appels.log"), "a") as f:
            f.write(f"{self.command} {self.path} auth={'oui' if self.headers.get('Authorization') else 'non'} {corps}\n")

    def fini(self, brut):
        """Résultat d'une tâche terminée : l'opération sous `resultat`, statut de la tâche selon son `etat`."""
        op = json.loads(brut)
        ok = op.get("etat") == "reussi"
        return self.rep(200, {"id": "t", "statut": "succeeded" if ok else "failed", "termine": True, "resultat": op})

    def tache(self, corps):
        """POST /api/tasks : une tâche par pipeline, avec les refus que scénarisent les fichiers de SCENARIO_DIR."""
        try:
            pipeline = json.loads(corps).get("pipeline", "")
        except ValueError:
            return self.rep(400, {"code": "demande_invalide", "message": "corps JSON invalide"})
        def accepter(prefixe, identifiant):
            return self.rep(202, {"id": identifiant, "pipeline": pipeline, "statut": "running", "url": "/api/tasks/" + identifiant,
                                  "resultat": "/api/tasks/" + identifiant + "/result"})
        for nom, pref, ident in (("sauv", "sauv", "tk-sv1"), ("crons", "crons", "tk-cr1")):
            if pipeline == {"sauv": "sauvegardes-synchronisation", "crons": "crons-synchronisation"}[nom]:
                if compteur(pref + "_busy") < int(lire(pref + "_busy", "0")):
                    return self.rep(409, {"code": "deja_en_cours", "message": "occupée"})
                code = int(lire(pref + "_post_code", "202"))
                if code == 202:
                    return accepter(pref, ident)
                return self.rep(code, {"code": "entrees_invalides", "message": "plan refusé"})
        if pipeline == "cluster-redemarrage-github":
            if compteur("cluster_busy") < int(lire("cluster_busy", "0")):
                return self.rep(409, {"code": "deja_en_cours", "message": "occupée"})
            code = int(lire("cluster_post_code", "202"))
            if code == 202:
                return accepter("cluster", "tk-cl1")
            return self.rep(code, {"code": "non_autorise", "message": lire("cluster_post_message", "non autorisé").strip()})
        if pipeline in ("traefik-synchronisation", "traefik-proxy"):
            code = int(lire("traefik_post_code", "202"))
            if code == 202:
                return accepter("traefik", "tk-tr1" if pipeline == "traefik-synchronisation" else "tk-tp1")
            return self.rep(code, {"code": "entrees_invalides", "message": "refus"})
        if pipeline == "deploiement":
            if os.path.exists(os.path.join(d, "post_raw")):
                return self.rep(int(lire("post_code", "200")), brut=lire("post_raw").encode())
            code = int(lire("post_code", "202"))
            if code == 202:
                return accepter("dep", "tk-dep1")
            return self.rep(code, {"code": "non_autorise", "message": "non autorisé"})
        if pipeline == "deploiement-retour-arriere":
            code = int(lire("rollback_code", "202"))
            if code == 202:
                return accepter("dep", "tk-dep2")
            return self.rep(code, {"code": "deja_en_cours", "message": "aucune ancienne valeur"})
        self.rep(404, {"code": "pipeline_inconnue", "message": "pipeline inconnue"})

    def do_GET(self):
        self.noter()
        p = self.path.split("?")[0]
        if p == "/token":
            return self.rep(200, {"value": "jeton-oidc-test"})
        if p == "/health":
            code = int(lire("health_code", "200"))
            return self.rep(code, brut=lire("health.json", "{}").encode())
        if p == "/api/tasks/tk-sv1/result":
            return self.fini(lire("sauv_reponse.json", '{"id":"sv1","etat":"reussi","rapport":{"dry_run":true,"elements":[]}}'))
        if p == "/api/tasks/tk-cr1/result":
            return self.fini(lire("crons_reponse.json", '{"id":"cr1","etat":"reussi","dry_run":true,"rapport":{"dry_run":true,"ressource":"riftbound-batch","elements":[]}}'))
        if p == "/api/tasks/tk-cl1/result":
            lst = lire("cluster_statuts.txt", "termine").split()
            st = lst[min(compteur("cluster_statuts.txt"), len(lst) - 1)]
            if st == "en_cours":
                return self.rep(202, {"id": "tk-cl1", "statut": "running", "termine": False, "resume": None, "resultat": None})
            return self.rep(200, brut=lire("cluster_reponse.json", '{"id":"tk-cl1","statut":"succeeded","termine":true,"resume":"redémarré project → data2","resultat":{"cluster":"keycloak","apercu":false,"groupes_optionnels":[],"membres":[{"id":"project","statut":"redémarré","avant":"26.0.1","apres":"26.0.1","duree_s":40},{"id":"data2","statut":"redémarré","avant":"26.0.1","apres":"26.0.1","duree_s":55}]}}').encode())
        if p in ("/api/tasks/tk-tr1/result", "/api/tasks/tk-tp1/result"):
            return self.fini(lire("traefik_reponse.json", '{"id":"tr1","etat":"reussi","cibles":{}}'))
        if p.startswith("/repos/") and p.count("/") == 3:
            return self.rep(200, brut=lire("repo.json", '{"private":true}').encode())
        if p.startswith("/repos/") and p.endswith("/pulls"):
            return self.rep(200, brut=lire("pulls.json", "[]").encode())
        if p.startswith("/api/tasks/") and lire("get_raw"):
            return self.rep(int(lire("get_code", "404")), brut=lire("get_raw").encode())
        if p in ("/api/tasks/tk-dep1/result", "/api/tasks/tk-dep2/result"):
            principal = p.endswith("tk-dep1/result")
            nom = "statuts.txt" if principal else "rollback_statuts.txt"
            lst = lire(nom, "termine").split()
            st = lst[min(compteur(nom), len(lst) - 1)]
            if st == "coupure":  # le proxy se redéploie : plus de réponse valable le temps du remplacement du conteneur
                return self.rep(502, brut=b"Bad Gateway")
            if st == "interrompue":
                return self.rep(200, {"id": p.split("/")[3], "pipeline": "deploiement", "statut": "interrupted", "termine": True, "resultat": None,
                                      "resume": "interrompue : le service a redémarré pendant l'exécution"})
            if st == "en_cours":
                return self.rep(202, {"id": p.split("/")[3], "pipeline": "deploiement", "statut": "running", "termine": False, "resultat": None})
            vue = {"id": "dep1" if principal else "dep2", "deploiement_id": "dep1" if principal else "dep2", "ressource": "x", "statut": st,
                   "sante": lire("sante", "running:healthy"), "etat_coolify": lire("etat_coolify", "finished"), "commit": "abc", "duree_s": 1,
                   "url_coolify": "https://coolify.example/dep", "erreur": lire("erreur"), "ancienne_valeur": "1.0.0"}
            return self.rep(200, {"id": p.split("/")[3], "pipeline": "deploiement", "statut": "succeeded" if st == "termine" else "failed", "termine": True, "resultat": vue})
        if "/issues/" in p and p.endswith("/comments"):
            return self.rep(200, json.loads(lire("comments.json", "[]")))
        self.rep(404, {"code": "introuvable", "message": "non"})

    def do_POST(self):
        c = self.corps()
        self.noter(c)
        p = self.path
        if p == "/api/tasks":
            return self.tache(c)
        if p.startswith("/repos/") and p.endswith("/pulls"):
            code = int(lire("pr_post_code", "201"))
            if code == 201:
                return self.rep(201, {"number": 7, "html_url": "https://github.example/pull/7"})
            return self.rep(code, {"message": "Resource not accessible by integration"})
        if p.endswith("/deployments"):
            return self.rep(201, {"id": 42})
        if "/statuses" in p or p.endswith("/comments"):
            return self.rep(201, {})
        self.rep(404)

    def do_PATCH(self):
        self.noter(self.corps())
        self.rep(200, {})


HTTPServer.allow_reuse_address = True
serveur = HTTPServer(("127.0.0.1", port), H)
with open(os.path.join(d, "port.tmp"), "w") as f:
    f.write(str(serveur.server_address[1]))
os.replace(os.path.join(d, "port.tmp"), os.path.join(d, "port"))
serveur.serve_forever()
