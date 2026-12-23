// Package fakezerobyte simule l'API /api/v1 de Zerobyte (contrat relevé dans le code de la v0.47.1) pour les tests :
// authentification x-api-key, dépôts, volumes (managed/filesystem), destinations « generic », plannings, rattachements.
// Points reproduits : noms uniques par organisation (409), `tags` acceptés mais non conservés, retentionPolicy vide → null,
// PATCH d'un planning sans volumeId et avec repositoryId + cronExpression obligatoires, secrets masqués en lecture,
// origine du webhook generic limitée à WEBHOOK_ALLOWED_ORIGINS.
package fakezerobyte

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
)

const secretMasque = "__ZEROBYTE_STORED_SECRET__"

type Fake struct {
	mu       sync.Mutex
	Cle      string
	Origines []string // WEBHOOK_ALLOWED_ORIGINS
	Machines []map[string]any

	Depots       []map[string]any
	Volumes      []map[string]any
	Destinations []map[string]any
	Plannings    []map[string]any
	Affectations map[int][]map[string]any // id planning → rattachements

	Appels []string // « METHODE chemin » dans l'ordre
	// SecretsRecus : corps des créations de dépôts, pour que les tests vérifient ce qui est envoyé (jamais exposé en lecture).
	SecretsRecus []map[string]any
	n            int
}

func New(cle string, origines ...string) *Fake {
	return &Fake{Cle: cle, Origines: origines, Affectations: map[int][]map[string]any{}}
}

func (f *Fake) id(prefixe string) string {
	f.n++
	return fmt.Sprintf("%s%06d", prefixe, f.n)
}

func (f *Fake) Compteurs() (depots, volumes, destinations, plannings int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.Depots), len(f.Volumes), len(f.Destinations), len(f.Plannings)
}

func ecrire(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	json.NewEncoder(w).Encode(v)
}

func erreur(w http.ResponseWriter, code int, m string) {
	ecrire(w, code, map[string]string{"message": m})
}

func nomPris(l []map[string]any, nom string, sauf any) bool {
	for _, e := range l {
		if e["name"] == nom && e["id"] != sauf {
			return true
		}
	}
	return false
}

func (f *Fake) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.Appels = append(f.Appels, r.Method+" "+r.URL.Path)
	if !strings.HasPrefix(r.URL.Path, "/api/v1/") {
		erreur(w, 404, "Not found")
		return
	}
	if r.Header.Get("x-api-key") != f.Cle || f.Cle == "" {
		erreur(w, 401, "Invalid or missing API key")
		return
	}
	var corps map[string]any
	if r.Body != nil && (r.Method == "POST" || r.Method == "PATCH" || r.Method == "PUT") {
		if err := json.NewDecoder(r.Body).Decode(&corps); err != nil {
			erreur(w, 400, "Invalid JSON")
			return
		}
	}
	p := strings.Split(strings.Trim(strings.TrimPrefix(r.URL.Path, "/api/v1/"), "/"), "/")
	switch p[0] {
	case "repositories":
		f.depots(w, r, p[1:], corps)
	case "volumes":
		f.volumes(w, r, p[1:], corps)
	case "notifications":
		if len(p) >= 2 && p[1] == "destinations" {
			f.destinations(w, r, p[2:], corps)
			return
		}
		erreur(w, 404, "Not found")
	case "backups":
		f.plannings(w, r, p[1:], corps)
	default:
		erreur(w, 404, "Not found")
	}
}

func (f *Fake) depots(w http.ResponseWriter, r *http.Request, p []string, c map[string]any) {
	switch {
	case len(p) == 0 && r.Method == "GET":
		ecrire(w, 200, f.Depots)
	case len(p) == 0 && r.Method == "POST":
		nom, _ := c["name"].(string)
		cfg, _ := c["config"].(map[string]any)
		if nom == "" || cfg == nil || cfg["backend"] != "s3" {
			erreur(w, 400, "Validation failed")
			return
		}
		for _, k := range []string{"endpoint", "bucket", "accessKeyId", "secretAccessKey"} {
			if s, _ := cfg[k].(string); s == "" {
				erreur(w, 400, "Validation failed : config."+k)
				return
			}
		}
		if nomPris(f.Depots, nom, nil) {
			erreur(w, 409, "Repository with this name already exists")
			return
		}
		f.SecretsRecus = append(f.SecretsRecus, c)
		pub := map[string]any{}
		for k, v := range cfg {
			pub[k] = v
		}
		pub["accessKeyId"], pub["secretAccessKey"] = secretMasque, secretMasque
		delete(pub, "customPassword")
		id := f.id("r")
		d := map[string]any{"id": "uuid-" + id, "shortId": id, "name": nom, "type": "s3", "config": pub, "compressionMode": "auto", "status": "unknown"}
		f.Depots = append(f.Depots, d)
		ecrire(w, 201, map[string]any{"message": "Repository created", "repository": map[string]any{"id": d["id"], "shortId": id, "name": nom}})
	default:
		erreur(w, 404, "Not found")
	}
}

func (f *Fake) volumes(w http.ResponseWriter, r *http.Request, p []string, c map[string]any) {
	switch {
	case len(p) == 1 && p[0] == "source-machines" && r.Method == "GET":
		m := f.Machines
		if m == nil {
			m = []map[string]any{}
		}
		ecrire(w, 200, m)
	case len(p) == 0 && r.Method == "GET":
		ecrire(w, 200, f.Volumes)
	case len(p) == 0 && r.Method == "POST":
		nom, _ := c["name"].(string)
		if nom == "" {
			erreur(w, 400, "Validation failed")
			return
		}
		if nomPris(f.Volumes, nom, nil) {
			erreur(w, 409, "Volume already exists")
			return
		}
		f.n++
		v := map[string]any{"id": f.n, "shortId": f.id("v"), "name": nom, "status": "mounted", "sourceKind": c["sourceKind"]}
		switch c["sourceKind"] {
		case "managed":
			cfg, _ := c["config"].(map[string]any)
			if cfg == nil || cfg["backend"] != "directory" || cfg["path"] == "" || cfg["path"] == nil {
				erreur(w, 400, "Validation failed : config")
				return
			}
			v["config"], v["sourceLocation"] = cfg, nil
		case "filesystem":
			ag, _ := c["agentId"].(string)
			racine, _ := c["trustedRootId"].(string)
			rel, _ := c["relativePath"].(string)
			var m map[string]any
			for _, x := range f.Machines {
				if x["id"] == ag {
					m = x
				}
			}
			if m == nil || racine == "" {
				erreur(w, 400, "Unknown agent or trusted root")
				return
			}
			v["config"] = map[string]any{}
			v["sourceLocation"] = map[string]any{"machine": m["name"], "location": racine, "path": "/" + strings.TrimLeft(rel, "/")}
		default:
			erreur(w, 400, "Validation failed : sourceKind")
			return
		}
		f.Volumes = append(f.Volumes, v)
		ecrire(w, 201, v)
	case len(p) == 1 && r.Method == "DELETE":
		for i, v := range f.Volumes {
			if v["shortId"] == p[0] {
				for _, pl := range f.Plannings {
					if pl["volumeId"] == v["id"] {
						erreur(w, 409, "Volume is used by a backup schedule")
						return
					}
				}
				f.Volumes = append(f.Volumes[:i], f.Volumes[i+1:]...)
				ecrire(w, 200, map[string]string{"message": "Volume deleted"})
				return
			}
		}
		erreur(w, 404, "Volume not found")
	default:
		erreur(w, 404, "Not found")
	}
}

func (f *Fake) origineAutorisee(u string) bool {
	pu, err := url.Parse(u)
	if err != nil || pu.Scheme == "" || pu.Host == "" {
		return false
	}
	o := pu.Scheme + "://" + pu.Host
	for _, a := range f.Origines {
		if a == o {
			return true
		}
	}
	return false
}

func (f *Fake) destinations(w http.ResponseWriter, r *http.Request, p []string, c map[string]any) {
	valider := func(partiel bool) (string, map[string]any, bool) {
		nom, _ := c["name"].(string)
		cfg, _ := c["config"].(map[string]any)
		if !partiel && (nom == "" || cfg == nil) {
			erreur(w, 400, "Validation failed")
			return "", nil, false
		}
		if cfg != nil {
			if cfg["type"] != "generic" || cfg["method"] != "GET" && cfg["method"] != "POST" {
				erreur(w, 400, "Validation failed : config")
				return "", nil, false
			}
			if u, _ := cfg["url"].(string); !f.origineAutorisee(u) {
				erreur(w, 400, "Webhook origin is not allowed (WEBHOOK_ALLOWED_ORIGINS)")
				return "", nil, false
			}
		}
		return nom, cfg, true
	}
	switch {
	case len(p) == 0 && r.Method == "GET":
		ecrire(w, 200, f.Destinations)
	case len(p) == 0 && r.Method == "POST":
		nom, cfg, ok := valider(false)
		if !ok {
			return
		}
		if nomPris(f.Destinations, nom, nil) {
			erreur(w, 409, "Notification destination with this name already exists")
			return
		}
		f.n++
		d := map[string]any{"id": f.n, "name": nom, "enabled": true, "status": "unknown", "type": "generic", "config": cfg}
		f.Destinations = append(f.Destinations, d)
		ecrire(w, 201, d)
	case len(p) == 1 && (r.Method == "PATCH" || r.Method == "DELETE"):
		id, _ := strconv.Atoi(p[0])
		for i, d := range f.Destinations {
			if d["id"] != id {
				continue
			}
			if r.Method == "DELETE" {
				f.Destinations = append(f.Destinations[:i], f.Destinations[i+1:]...)
				for k, a := range f.Affectations {
					var reste []map[string]any
					for _, x := range a {
						if x["destinationId"] != id {
							reste = append(reste, x)
						}
					}
					f.Affectations[k] = reste
				}
				ecrire(w, 200, map[string]string{"message": "Notification destination deleted"})
				return
			}
			nom, cfg, ok := valider(true)
			if !ok {
				return
			}
			if nom != "" {
				if nomPris(f.Destinations, nom, id) {
					erreur(w, 409, "Notification destination with this name already exists")
					return
				}
				d["name"] = nom
			}
			if cfg != nil {
				d["config"] = cfg
			}
			if e, ok := c["enabled"].(bool); ok {
				d["enabled"] = e
			}
			ecrire(w, 200, d)
			return
		}
		erreur(w, 404, "Notification destination not found")
	default:
		erreur(w, 404, "Not found")
	}
}

func entiers(v any) []any { l, _ := v.([]any); return l }

func (f *Fake) plannings(w http.ResponseWriter, r *http.Request, p []string, c map[string]any) {
	trouver := func(s string) (int, map[string]any) {
		for i, x := range f.Plannings {
			if x["shortId"] == s {
				return i, x
			}
		}
		return -1, nil
	}
	retention := func() any {
		m, _ := c["retentionPolicy"].(map[string]any)
		out := map[string]any{}
		for k, v := range m {
			if n, _ := v.(float64); n > 0 {
				out[k] = v
			}
		}
		if len(out) == 0 {
			return nil // politique vide → null : aucun oubli (piège de l'API)
		}
		return out
	}
	switch {
	case len(p) == 0 && r.Method == "GET":
		l := []map[string]any{}
		for _, x := range f.Plannings {
			y := map[string]any{}
			for k, v := range x {
				y[k] = v
			}
			notifs := []map[string]any{}
			for _, a := range f.Affectations[x["id"].(int)] {
				for _, d := range f.Destinations {
					if d["id"] == a["destinationId"] {
						notifs = append(notifs, map[string]any{"destinationId": d["id"], "name": d["name"]})
					}
				}
			}
			y["notifications"], y["mirrors"] = notifs, []any{}
			l = append(l, y)
		}
		ecrire(w, 200, l)
	case len(p) == 0 && r.Method == "POST":
		nom, _ := c["name"].(string)
		cron, _ := c["cronExpression"].(string)
		dep, _ := c["repositoryId"].(string)
		if nom == "" || len(nom) > 128 || len(strings.Fields(cron)) != 5 || dep == "" || c["volumeId"] == nil || c["enabled"] == nil {
			erreur(w, 400, "Validation failed")
			return
		}
		var vol, rep map[string]any
		for _, v := range f.Volumes {
			if v["shortId"] == c["volumeId"] || fmt.Sprint(v["id"]) == fmt.Sprint(c["volumeId"]) {
				vol = v
			}
		}
		for _, d := range f.Depots {
			if d["shortId"] == dep {
				rep = d
			}
		}
		if vol == nil || rep == nil {
			erreur(w, 404, "Volume or repository not found")
			return
		}
		if nomPris(f.Plannings, nom, nil) {
			erreur(w, 409, "Backup schedule with this name already exists")
			return
		}
		mr := 2.0
		if x, ok := c["maxRetries"].(float64); ok {
			mr = x
		}
		f.n++
		pl := map[string]any{
			"id": f.n, "shortId": f.id("b"), "name": nom, "volumeId": vol["id"], "repositoryId": dep, "enabled": c["enabled"],
			"cronExpression": cron, "retentionPolicy": retention(), "excludePatterns": c["excludePatterns"], "includePaths": c["includePaths"],
			"maxRetries": int(mr), "retryDelay": 15,
			"volume":     map[string]any{"id": vol["id"], "shortId": vol["shortId"], "name": vol["name"]},
			"repository": map[string]any{"id": rep["id"], "shortId": rep["shortId"], "name": rep["name"]},
		}
		// c["tags"] est accepté puis ignoré, comme dans Zerobyte 0.47.1.
		f.Plannings = append(f.Plannings, pl)
		ecrire(w, 201, pl)
	case len(p) == 1 && r.Method == "PATCH":
		_, pl := trouver(p[0])
		if pl == nil {
			erreur(w, 404, "Backup schedule not found")
			return
		}
		cron, _ := c["cronExpression"].(string)
		dep, _ := c["repositoryId"].(string)
		if len(strings.Fields(cron)) != 5 || dep == "" {
			erreur(w, 400, "Validation failed : repositoryId et cronExpression sont obligatoires")
			return
		}
		if nom, _ := c["name"].(string); nom != "" {
			if nomPris(f.Plannings, nom, pl["id"]) {
				erreur(w, 409, "Backup schedule with this name already exists")
				return
			}
			pl["name"] = nom
		}
		pl["cronExpression"], pl["repositoryId"], pl["retentionPolicy"] = cron, dep, retention()
		pl["excludePatterns"], pl["includePaths"] = c["excludePatterns"], c["includePaths"]
		if e, ok := c["enabled"].(bool); ok {
			pl["enabled"] = e
		}
		if x, ok := c["maxRetries"].(float64); ok {
			pl["maxRetries"] = int(x)
		}
		ecrire(w, 200, pl)
	case len(p) == 1 && r.Method == "DELETE":
		i, pl := trouver(p[0])
		if pl == nil {
			erreur(w, 404, "Backup schedule not found")
			return
		}
		f.Plannings = append(f.Plannings[:i], f.Plannings[i+1:]...)
		delete(f.Affectations, pl["id"].(int))
		ecrire(w, 200, map[string]bool{"success": true})
	case len(p) == 2 && p[1] == "notifications" && r.Method == "GET":
		_, pl := trouver(p[0])
		if pl == nil {
			erreur(w, 404, "Backup schedule not found")
			return
		}
		a := f.Affectations[pl["id"].(int)]
		if a == nil {
			a = []map[string]any{}
		}
		ecrire(w, 200, a)
	case len(p) == 2 && p[1] == "notifications" && r.Method == "PUT":
		_, pl := trouver(p[0])
		if pl == nil {
			erreur(w, 404, "Backup schedule not found")
			return
		}
		var out []map[string]any
		for _, e := range entiers(c["assignments"]) {
			m, _ := e.(map[string]any)
			id, _ := m["destinationId"].(float64)
			ok := false
			for _, d := range f.Destinations {
				if d["id"] == int(id) {
					ok = true
				}
			}
			if !ok {
				erreur(w, 404, "Notification destination not found")
				return
			}
			out = append(out, map[string]any{"scheduleId": pl["id"], "destinationId": int(id), "notifyOnStart": m["notifyOnStart"] == true,
				"notifyOnSuccess": m["notifyOnSuccess"] == true, "notifyOnWarning": m["notifyOnWarning"] == true, "notifyOnFailure": m["notifyOnFailure"] == true})
		}
		f.Affectations[pl["id"].(int)] = out
		if out == nil {
			out = []map[string]any{}
		}
		ecrire(w, 200, out)
	default:
		erreur(w, 404, "Not found")
	}
}
