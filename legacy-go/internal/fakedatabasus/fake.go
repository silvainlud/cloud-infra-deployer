// Package fakedatabasus simule l'API de Databasus v3.67.1 pour les tests : routes de openapi.yaml, authentification par
// jeton de session, et validation stricte des corps de requête d'après l'extrait du contrat (schema.go). Les secrets
// d'écriture sont conservés côté faux (Secrets) mais jamais renvoyés, comme le serveur réel.
package fakedatabasus

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"sync"
)

type Objet map[string]any

type Fake struct {
	mu sync.Mutex
	v  validateur

	Email, Mdp string
	Version    string
	Jeton      string

	Espaces   []Objet
	Stockages []Objet
	Notifiers []Objet
	Bases     []Objet
	Configs   map[string]Objet
	Secrets   map[string]map[string]string // id d'objet → secrets d'écriture reçus
	Appels    []string                     // « METHODE chemin »
	Requetes  []Requete                    // corps reçus (pour les tests de contrat)
	// Conf des comportements
	ComptesCrees    int
	NonAdvisable    bool            // /limited-user-checks répond isAdvisable=false
	BaseInjoignable map[string]bool // hôtes refusés par la connexion de création
	n               int
}

type Requete struct {
	Methode, Chemin string
	Corps           Objet
}

func New(email, mdp string) *Fake {
	return &Fake{v: validateur{chargerContrat()}, Email: email, Mdp: mdp, Version: "3.67.1", Jeton: "jeton-de-session-secret",
		Configs: map[string]Objet{}, Secrets: map[string]map[string]string{}, BaseInjoignable: map[string]bool{}}
}

func (f *Fake) id() string { f.n++; return fmt.Sprintf("00000000-0000-4000-8000-%012d", f.n) }

func probleme(w http.ResponseWriter, code int, c, detail string, champs ...[2]string) {
	w.Header().Set("Content-Type", "application/problem+json")
	w.WriteHeader(code)
	p := Objet{"type": "about:blank", "title": c, "status": code, "detail": detail, "code": c}
	if len(champs) > 0 {
		var l []Objet
		for _, c := range champs {
			l = append(l, Objet{"field": c[0], "detail": c[1]})
		}
		p["errors"] = l
	}
	json.NewEncoder(w).Encode(p)
}

func rep(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	json.NewEncoder(w).Encode(v)
}

func page(w http.ResponseWriter, r *http.Request, items []Objet) {
	limite := 20
	if l, err := strconv.Atoi(r.URL.Query().Get("limit")); err == nil && l > 0 && l <= 100 {
		limite = l
	}
	debut := 0
	if a := r.URL.Query().Get("after"); a != "" {
		debut, _ = strconv.Atoi(a)
	}
	if debut > len(items) {
		debut = len(items)
	}
	fin := debut + limite
	if fin > len(items) {
		fin = len(items)
	}
	p := Objet{"items": append([]Objet{}, items[debut:fin]...)}
	if fin < len(items) {
		p["nextCursor"] = strconv.Itoa(fin)
	}
	rep(w, 200, p)
}

// retire les secrets d'écriture d'un objet renvoyé.
var champsSecrets = map[string]bool{"password": true, "s3AccessKey": true, "s3SecretKey": true, "sslClientKey": true, "privateKey": true, "privateKeyPassphrase": true}

func masquer(x any) any {
	switch t := x.(type) {
	case map[string]any:
		o := Objet{}
		for k, v := range t {
			if champsSecrets[k] {
				continue
			}
			if k == "headers" {
				var hs []any
				for _, h := range v.([]any) {
					hm := Objet{"name": h.(map[string]any)["name"]}
					hs = append(hs, hm)
				}
				o[k] = hs
				continue
			}
			o[k] = masquer(v)
		}
		return o
	case Objet:
		return masquer(map[string]any(t))
	case []any:
		var o []any
		for _, v := range t {
			o = append(o, masquer(v))
		}
		return o
	}
	return x
}

func collecterSecrets(x any, dst map[string]string, prefixe string) {
	if m, ok := x.(map[string]any); ok {
		for k, v := range m {
			if champsSecrets[k] {
				if s, ok := v.(string); ok {
					dst[prefixe+k] = s
				}
				continue
			}
			if k == "headers" {
				for _, h := range v.([]any) {
					hm := h.(map[string]any)
					if val, ok := hm["value"].(string); ok {
						dst[prefixe+"header:"+hm["name"].(string)] = val
					}
				}
				continue
			}
			collecterSecrets(v, dst, prefixe)
		}
	}
}

func (f *Fake) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	chemin := strings.TrimPrefix(r.URL.Path, "/api/v1")
	f.Appels = append(f.Appels, r.Method+" "+chemin)
	var corps Objet
	if r.Body != nil && (r.Method == "POST" || r.Method == "PUT") {
		if err := json.NewDecoder(r.Body).Decode(&corps); err != nil {
			probleme(w, 400, "invalid_request", "corps JSON invalide")
			return
		}
		f.Requetes = append(f.Requetes, Requete{r.Method, chemin, corps})
	}
	valide := func(schema string) bool {
		if erreurs := f.v.Valider(schema, map[string]any(corps)); len(erreurs) > 0 {
			var ch [][2]string
			for _, e := range erreurs {
				a, b, _ := strings.Cut(e, " : ")
				ch = append(ch, [2]string{a, b})
			}
			probleme(w, 400, "invalid_request", "le corps ne respecte pas le contrat "+schema, ch...)
			return false
		}
		return true
	}
	if chemin == "/system/version" {
		rep(w, 200, Objet{"version": f.Version})
		return
	}
	if chemin == "/sessions" && r.Method == "POST" {
		if !valide("SignInRequest") {
			return
		}
		if corps["email"] != f.Email || corps["password"] != f.Mdp {
			probleme(w, 401, "password_incorrect", "mot de passe incorrect")
			return
		}
		rep(w, 200, Objet{"outcome": "COMPLETED", "userId": f.id(), "email": f.Email, "token": f.Jeton})
		return
	}
	if r.Header.Get("Authorization") != "Bearer "+f.Jeton {
		probleme(w, 401, "unauthenticated", "jeton absent ou invalide")
		return
	}
	parts := strings.Split(strings.Trim(chemin, "/"), "/")
	switch parts[0] {
	case "workspaces":
		f.espaces(w, r, parts, corps, valide)
	case "storages":
		f.ressource(w, r, parts, corps, valide, &f.Stockages, "Storage", "StorageCreate", "StorageUpdate", "settings")
	case "notifiers":
		f.ressource(w, r, parts, corps, valide, &f.Notifiers, "Notifier", "NotifierCreate", "NotifierUpdate", "settings")
	case "databases":
		f.bases(w, r, parts, corps, valide)
	case "limited-user-checks":
		if !valide("DatabaseSettingsTarget") {
			return
		}
		rep(w, 200, Objet{"isAdvisable": !f.NonAdvisable, "privileges": []string{"CREATE"}})
	case "limited-users":
		if !valide("DatabaseSettingsTarget") {
			return
		}
		f.ComptesCrees++
		rep(w, 201, Objet{"username": fmt.Sprintf("databasus-ro-%d", f.ComptesCrees), "password": fmt.Sprintf("mdp-genere-%d", f.ComptesCrees), "isForcedWalRotationAvailable": false})
	case "backup-configs":
		f.configs(w, r, parts, corps, valide)
	default:
		probleme(w, 404, "not_found", "route inconnue")
	}
}

func (f *Fake) espaces(w http.ResponseWriter, r *http.Request, parts []string, corps Objet, valide func(string) bool) {
	switch {
	case len(parts) == 1 && r.Method == "GET":
		page(w, r, f.Espaces)
	case len(parts) == 1 && r.Method == "POST":
		if !valide("WorkspaceCreate") {
			return
		}
		e := Objet{"id": f.id(), "name": corps["name"], "createdAt": "2026-12-23T12:00:00Z", "currentUserRole": "WORKSPACE_OWNER"}
		f.Espaces = append(f.Espaces, e)
		rep(w, 201, e)
	default:
		probleme(w, 404, "not_found", "route inconnue")
	}
}

func (f *Fake) existeEspace(id any) bool {
	for _, e := range f.Espaces {
		if e["id"] == id {
			return true
		}
	}
	return false
}

// ressource : stockages et notifiers (même forme : liste par workspaceId, création, mise à jour par PUT).
func (f *Fake) ressource(w http.ResponseWriter, r *http.Request, parts []string, corps Objet, valide func(string) bool, liste *[]Objet, _, creation, maj, cle string) {
	switch {
	case len(parts) == 1 && r.Method == "GET":
		ws := r.URL.Query().Get("workspaceId")
		if ws == "" {
			probleme(w, 400, "invalid_request", "workspaceId requis")
			return
		}
		var o []Objet
		for _, x := range *liste {
			if x["workspaceId"] == ws {
				o = append(o, masquer(x).(Objet))
			}
		}
		page(w, r, o)
	case len(parts) == 1 && r.Method == "POST":
		if !valide(creation) {
			return
		}
		if !f.existeEspace(corps["workspaceId"]) {
			probleme(w, 404, "not_found", "workspace inconnu")
			return
		}
		x := Objet{"id": f.id(), "workspaceId": corps["workspaceId"], "name": corps["name"], cle: corps[cle]}
		if creation == "NotifierCreate" {
			x["lastSendError"] = nil
		}
		s := map[string]string{}
		collecterSecrets(corps[cle], s, "")
		f.Secrets[x["id"].(string)] = s
		*liste = append(*liste, x)
		rep(w, 201, masquer(x))
	case len(parts) == 2 && r.Method == "PUT":
		if !valide(maj) {
			return
		}
		for _, x := range *liste {
			if x["id"] == parts[1] {
				ancien, _ := x[cle].(map[string]any)
				nouveau := corps[cle].(map[string]any)
				if ancien["type"] != nouveau["type"] {
					probleme(w, 400, "invalid_request", "le type ne peut pas changer")
					return
				}
				x["name"], x[cle] = corps["name"], corps[cle]
				s := f.Secrets[x["id"].(string)]
				collecterSecrets(corps[cle], s, "")
				rep(w, 200, masquer(x))
				return
			}
		}
		probleme(w, 404, "not_found", "introuvable")
	default:
		probleme(w, 404, "not_found", "route inconnue")
	}
}

func adresse(s map[string]any) string {
	return fmt.Sprint(s["host"], ":", s["port"])
}

func (f *Fake) bases(w http.ResponseWriter, r *http.Request, parts []string, corps Objet, valide func(string) bool) {
	notifiersValides := func(ws any, ids []any) bool {
		for _, id := range ids {
			ok := false
			for _, n := range f.Notifiers {
				if n["id"] == id && n["workspaceId"] == ws {
					ok = true
				}
			}
			if !ok {
				probleme(w, 400, "invalid_request", "notifier hors du workspace", [2]string{".notifierIds", "inconnu"})
				return false
			}
		}
		return true
	}
	switch {
	case len(parts) == 1 && r.Method == "GET":
		ws := r.URL.Query().Get("workspaceId")
		if ws == "" {
			probleme(w, 400, "invalid_request", "workspaceId requis")
			return
		}
		var o []Objet
		for _, x := range f.Bases {
			if x["workspaceId"] == ws {
				o = append(o, masquer(x).(Objet))
			}
		}
		page(w, r, o)
	case len(parts) == 1 && r.Method == "POST":
		if !valide("DatabaseCreate") {
			return
		}
		if !f.existeEspace(corps["workspaceId"]) {
			probleme(w, 404, "not_found", "workspace inconnu")
			return
		}
		s := corps["settings"].(map[string]any)
		if !notifiersValides(corps["workspaceId"], corps["notifierIds"].([]any)) {
			return
		}
		if f.BaseInjoignable[fmt.Sprint(s["host"])] {
			probleme(w, 400, "database_connection_failed", "connexion impossible")
			return
		}
		x := Objet{"id": f.id(), "workspaceId": corps["workspaceId"], "name": corps["name"], "settings": s, "notifierIds": corps["notifierIds"]}
		sec := map[string]string{}
		collecterSecrets(s, sec, "")
		f.Secrets[x["id"].(string)] = sec
		f.Bases = append(f.Bases, x)
		rep(w, 201, masquer(x))
	case len(parts) == 2 && r.Method == "PUT":
		if !valide("DatabaseUpdate") {
			return
		}
		for _, x := range f.Bases {
			if x["id"] != parts[1] {
				continue
			}
			ancien := x["settings"].(map[string]any)
			nouveau := corps["settings"].(map[string]any)
			if ancien["type"] != nouveau["type"] {
				probleme(w, 400, "invalid_request", "le type ne peut pas changer")
				return
			}
			if adresse(ancien) != adresse(nouveau) {
				if _, ok := nouveau["password"]; !ok {
					probleme(w, 400, "invalid_request", "secret à renvoyer à une autre adresse", [2]string{".settings.password", "doit être renvoyé"})
					return
				}
			}
			if !notifiersValides(x["workspaceId"], corps["notifierIds"].([]any)) {
				return
			}
			if f.BaseInjoignable[fmt.Sprint(nouveau["host"])] {
				probleme(w, 400, "database_connection_failed", "connexion impossible")
				return
			}
			x["name"], x["settings"], x["notifierIds"] = corps["name"], nouveau, corps["notifierIds"]
			collecterSecrets(nouveau, f.Secrets[x["id"].(string)], "")
			rep(w, 200, masquer(x))
			return
		}
		probleme(w, 404, "not_found", "introuvable")
	default:
		probleme(w, 404, "not_found", "route inconnue")
	}
}

func (f *Fake) configs(w http.ResponseWriter, r *http.Request, parts []string, corps Objet, valide func(string) bool) {
	if len(parts) != 2 {
		probleme(w, 404, "not_found", "route inconnue")
		return
	}
	var base Objet
	for _, b := range f.Bases {
		if b["id"] == parts[1] {
			base = b
		}
	}
	if base == nil {
		probleme(w, 404, "not_found", "base inconnue")
		return
	}
	switch r.Method {
	case "GET":
		if c, ok := f.Configs[parts[1]]; ok {
			rep(w, 200, c)
			return
		}
		rep(w, 200, Objet{"databaseId": parts[1], "isBackupsEnabled": false, "storageId": nil, "encryption": "NONE",
			"cleanup": Objet{"pendingFileCount": 0, "failedFileCount": 0},
			"settings": Objet{"type": "LOGICAL", "schedule": Objet{"type": "DAILY", "timeOfDay": "04:00"},
				"retention":       Objet{"policy": "TIME_PERIOD", "period": "THREE_MONTHS", "count": 7, "gfsHours": 0, "gfsDays": 0, "gfsWeeks": 0, "gfsMonths": 0, "gfsYears": 0},
				"isRetryIfFailed": true, "maxFailedTriesCount": 3, "notificationTriggers": []string{"BACKUP_FAILED"}}})
	case "PUT":
		if !valide("BackupConfigInput") {
			return
		}
		if sid, ok := corps["storageId"].(string); ok {
			trouve := false
			for _, s := range f.Stockages {
				if s["id"] == sid && s["workspaceId"] == base["workspaceId"] {
					trouve = true
				}
			}
			if !trouve {
				probleme(w, 400, "invalid_request", "stockage hors du workspace", [2]string{".storageId", "inconnu"})
				return
			}
		}
		st := corps["settings"].(map[string]any)
		if sch := st["schedule"].(map[string]any); sch["type"] == "CRON" && len(strings.Fields(fmt.Sprint(sch["cronExpression"]))) != 5 {
			probleme(w, 400, "invalid_request", "cron invalide", [2]string{".settings.schedule.cronExpression", "cinq champs attendus"})
			return
		}
		if rt := st["retention"].(map[string]any); rt["policy"] == "GFS" {
			if rt["gfsHours"].(float64)+rt["gfsDays"].(float64)+rt["gfsWeeks"].(float64)+rt["gfsMonths"].(float64)+rt["gfsYears"].(float64) <= 0 {
				probleme(w, 400, "invalid_request", "rétention GFS vide", [2]string{".settings.retention", "must keep at least one GFS period"})
				return
			}
		}
		c := Objet{"databaseId": parts[1], "isBackupsEnabled": corps["isBackupsEnabled"], "storageId": corps["storageId"], "encryption": corps["encryption"],
			"settings": corps["settings"], "cleanup": Objet{"pendingFileCount": 0, "failedFileCount": 0}}
		f.Configs[parts[1]] = c
		rep(w, 200, c)
	default:
		probleme(w, 404, "not_found", "route inconnue")
	}
}
