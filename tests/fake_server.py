#!/usr/bin/env python3
"""Faux proxy + faux API GitHub + faux application, pour les tests bats.
Usage: fake_server.py PORT SCENARIO_DIR
Volet sauvegardes : POST /v1/sauvegardes/syncs (sauv_post_code, défaut 202 ; sauv_busy = nombre de 409 avant d'accepter),
GET /v1/sauvegardes/syncs/sv1 (corps = sauv_reponse.json).
Volet crons : POST /v1/crons/syncs (crons_post_code, crons_busy), GET /v1/crons/syncs/cr1 (crons_reponse.json) ; API GitHub : GET /repos/o/r (repo.json),
GET .../pulls (pulls.json), POST .../pulls (pr_post_code, défaut 201).
Fichiers de SCENARIO_DIR : statuts.txt (un statut par GET /v1/deployments/dep1, le dernier se répète),
rollback_statuts.txt, post_code (code du POST /v1/deployments, défaut 202), health.json (corps de /health), appels.log.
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

    def do_GET(self):
        self.noter()
        p = self.path.split("?")[0]
        if p == "/token":
            return self.rep(200, {"value": "jeton-oidc-test"})
        if p == "/health":
            code = int(lire("health_code", "200"))
            return self.rep(code, brut=lire("health.json", "{}").encode())
        if p == "/v1/sauvegardes/syncs/sv1":
            return self.rep(200, brut=lire("sauv_reponse.json", '{"id":"sv1","etat":"reussi","rapport":{"dry_run":true,"elements":[]}}').encode())
        if p == "/v1/crons/syncs/cr1":
            return self.rep(200, brut=lire("crons_reponse.json", '{"id":"cr1","etat":"reussi","dry_run":true,"rapport":{"dry_run":true,"ressource":"riftbound-batch","elements":[]}}').encode())
        if p.startswith("/repos/") and p.count("/") == 3:
            return self.rep(200, brut=lire("repo.json", '{"private":true}').encode())
        if p.startswith("/repos/") and p.endswith("/pulls"):
            return self.rep(200, brut=lire("pulls.json", "[]").encode())
        if p.startswith("/v1/deployments/") and lire("get_raw"):
            return self.rep(int(lire("get_code", "404")), brut=lire("get_raw").encode())
        if p.startswith("/v1/deployments/"):
            id_ = p.rsplit("/", 1)[1]
            nom = "statuts.txt" if id_ == "dep1" else "rollback_statuts.txt"
            lst = lire(nom, "termine").split()
            st = lst[min(compteur(nom), len(lst) - 1)]
            return self.rep(200, {"id": id_, "ressource": "x", "statut": st, "sante": lire("sante", "running:healthy"), "etat_coolify": lire("etat_coolify", "finished"), "commit": "abc", "duree_s": 1,
                                  "url_coolify": "https://coolify.example/dep", "erreur": lire("erreur")})
        if "/issues/" in p and p.endswith("/comments"):
            return self.rep(200, json.loads(lire("comments.json", "[]")))
        self.rep(404, {"code": "introuvable", "message": "non"})

    def do_POST(self):
        c = self.corps()
        self.noter(c)
        p = self.path
        if p == "/v1/sauvegardes/syncs":
            if compteur("sauv_busy") < int(lire("sauv_busy", "0")):
                return self.rep(409, {"code": "conflit", "message": "occupée"})
            code = int(lire("sauv_post_code", "202"))
            if code == 202:
                return self.rep(202, {"id": "sv1", "etat": "en_cours"})
            return self.rep(code, {"code": "requete_invalide", "message": "plan refusé"})
        if p == "/v1/crons/syncs":
            if compteur("crons_busy") < int(lire("crons_busy", "0")):
                return self.rep(409, {"code": "conflit", "message": "occupée"})
            code = int(lire("crons_post_code", "202"))
            if code == 202:
                return self.rep(202, {"id": "cr1", "etat": "en_cours"})
            return self.rep(code, {"code": "requete_invalide", "message": "plan refusé"})
        if p.startswith("/repos/") and p.endswith("/pulls"):
            code = int(lire("pr_post_code", "201"))
            if code == 201:
                return self.rep(201, {"number": 7, "html_url": "https://github.example/pull/7"})
            return self.rep(code, {"message": "Resource not accessible by integration"})
        if p == "/v1/deployments" and os.path.exists(os.path.join(d, "post_raw")):
            return self.rep(int(lire("post_code", "200")), brut=lire("post_raw").encode())
        if p == "/v1/deployments":
            code = int(lire("post_code", "202"))
            if code == 202:
                return self.rep(202, {"id": "dep1", "statut": "en_attente", "ancienne_valeur": "1.0.0", "deploiement_coolify": "u"})
            return self.rep(code, {"code": "non_autorise", "message": "non autorisé"})
        if p.endswith("/rollback"):
            code = int(lire("rollback_code", "202"))
            if code == 202:
                return self.rep(202, {"id": "dep2", "statut": "en_attente"})
            return self.rep(code, {"code": "conflit", "message": "aucune ancienne valeur"})
        if p.endswith("/deployments"):
            return self.rep(201, {"id": 42})
        if "/statuses" in p or p.endswith("/comments"):
            return self.rep(201, {})
        self.rep(404)

    def do_PATCH(self):
        self.noter(self.corps())
        self.rep(200, {})


HTTPServer(("127.0.0.1", port), H).serve_forever()
