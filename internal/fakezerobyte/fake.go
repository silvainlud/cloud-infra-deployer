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
	// MachinesDesactivees : GET /volumes/source-machines répond 503 « Remote agents are disabled on this instance. ».
	MachinesDesactivees bool

	Depots       []map[string]any
	Volumes      []map[string]any
	Destinations []map[string]any
	Plannings    []map[string]any
	Affectations map[int][]map[string]any // id planning → rattachements

	// ResticDansLeBucket : le bucket contient déjà un dépôt restic : l'initialisation échoue (HTTP 500 « already initialized »), l'enregistrement
	// d'un dépôt existant (isExistingRepository) n'est accepté qu'avec MotDePasseRestic (s'il est défini).
	ResticDansLeBucket bool
	MotDePasseRestic   string
	// Echec500ApresCreation : la prochaine création de dépôt enregistre la ligne puis répond 500 (état ambigu).
	Echec500ApresCreation bool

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

func compression(c map[string]any) string {
	if m, _ := c["compressionMode"].(string); m != "" {
		return m
	}
	return "auto"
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
	case len(p) == 1 && r.Method == "PATCH":
		for _, d := range f.Depots {
			if d["shortId"] == p[0] {
				if m, ok := c["compressionMode"].(string); ok {
					d["compressionMode"] = m
				}
				ecrire(w, 200, d)
				return
			}
		}
		erreur(w, 404, "Repository not found")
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
		existant := cfg["isExistingRepository"] == true
		if f.ResticDansLeBucket && !existant {
			erreur(w, 500, `Failed to initialize repository: {"message_type":"exit_error","code":1,"message":"Fatal: Fatal: create key in repository at s3:`+fmt.Sprint(cfg["endpoint"])+`/`+fmt.Sprint(cfg["bucket"])+` failed: repository master key and config already initialized"}`)
			return
		}
		if existant && f.MotDePasseRestic != "" && cfg["customPassword"] != f.MotDePasseRestic {
			erreur(w, 500, "Failed to initialize repository: Fatal: wrong password or no key found")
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
		d := map[string]any{"id": "uuid-" + id, "shortId": id, "name": nom, "type": "s3", "config": pub, "compressionMode": compression(c), "status": "unknown"}
		f.Depots = append(f.Depots, d)
		if f.Echec500ApresCreation {
			f.Echec500ApresCreation = false
			erreur(w, 500, "Failed to initialize repository: timeout")
			return
		}
		ecrire(w, 201, map[string]any{"message": "Repository created", "repository": map[string]any{"id": d["id"], "shortId": id, "name": nom}})
	default:
		erreur(w, 404, "Not found")
	}
}

func (f *Fake) volumes(w http.ResponseWriter, r *http.Request, p []string, c map[string]any) {
	switch {
	case len(p) == 1 && p[0] == "source-machines" && r.Method == "GET":
		if f.MachinesDesactivees {
			erreur(w, 503, "Remote agents are disabled on this instance.")
			return
		}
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
		// Corps strict comme Zerobyte (createVolumeBody : z.strictObject) : un champ inconnu est refusé.
		autorises := map[string]bool{"sourceKind": true, "name": true, "config": true}
		if c["sourceKind"] == "filesystem" {
			autorises = map[string]bool{"sourceKind": true, "name": true, "agentId": true, "trustedRootId": true, "relativePath": true}
		}
		for k := range c {
			if !autorises[k] {
				erreur(w, 400, "Validation failed : champ inconnu "+k)
				return
			}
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
			// normalizeTrustedSourceRelativePath (packages/contracts/src/volumes.ts)
			msg := ""
			switch {
			case strings.Contains(rel, "\x00"):
				msg = "Trusted source path contains a null byte"
			case strings.Contains(rel, "\\"):
				msg = "Trusted source path contains an invalid separator"
			case strings.HasPrefix(rel, "/"):
				msg = "Trusted source path must be relative"
			}
			var segs []string
			for _, s := range strings.Split(rel, "/") {
				if s == ".." && msg == "" {
					msg = "Trusted source path cannot traverse outside its root"
				}
				if s != "" && s != "." {
					segs = append(segs, s)
				}
			}
			if msg != "" {
				erreur(w, 400, `{"error":[{"code":"custom","message":"`+msg+`","path":["relativePath"]}]}`)
				return
			}
			rel = strings.Join(segs, "/")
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
			// volume-presentation.ts : location = libellé de la racine (sinon son id), path = location[/relativePath]
			location := racine
			if rs, ok := m["trustedRoots"].([]map[string]any); ok {
				for _, x := range rs {
					if x["id"] == racine {
						if l, ok := x["label"].(string); ok && l != "" {
							location = l
						}
					}
				}
			}
			chemin := location
			if rel != "" {
				chemin += "/" + rel
			}
			v["relativePath"] = rel
			v["sourceLocation"] = map[string]any{"machine": m["name"], "location": location, "path": chemin}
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
	case len(p) == 2 && p[1] == "enabled" && r.Method == "PATCH":
		_, pl := trouver(p[0])
		e, ok := c["enabled"].(bool)
		if pl == nil || !ok {
			erreur(w, 404, "Backup schedule not found")
			return
		}
		pl["enabled"] = e
		ecrire(w, 200, map[string]bool{"success": true})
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
		if _, ok := c["excludePatterns"]; ok {
			pl["excludePatterns"] = c["excludePatterns"]
		}
		if _, ok := c["includePaths"]; ok {
			pl["includePaths"] = c["includePaths"]
		}
		if m, ok := c["retentionPolicy"].(map[string]any); ok && len(m) > 0 {
			pl["retentionPolicy"] = m // renvoyée telle quelle (keepLast, keepWithinDuration… conservés)
		}
		if x, ok := c["retryDelay"].(float64); ok {
			pl["retryDelay"] = int(x)
		}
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

// AjouterDestinationHistorique crée une destination de notification « à la main » (non gérée) et renvoie son id.
func (f *Fake) AjouterDestinationHistorique(nom string) int {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.n++
	f.Destinations = append(f.Destinations, map[string]any{"id": f.n, "name": nom, "enabled": true, "status": "unknown", "type": "generic",
		"config": map[string]any{"type": "generic", "url": "https://hooks.example.test/x", "method": "POST"}})
	return f.n
}

// AjouterPlanningHistorique crée un planning « à la main » (rétention riche, 3 essais, 20 min), rattaché aux destinations données
// (succès et échec). Renvoie son shortId et son id.
func (f *Fake) AjouterPlanningHistorique(nom, volume, depot string, actif bool, destinations ...int) (string, int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.n++
	id := f.n
	short := f.id("b")
	f.Plannings = append(f.Plannings, map[string]any{
		"id": id, "shortId": short, "name": nom, "volumeId": 1, "repositoryId": depot, "enabled": actif, "cronExpression": "0 3 * * *",
		"retentionPolicy": map[string]any{"keepLast": 3.0, "keepDaily": 7.0, "keepWithinDuration": "30d"},
		"excludePatterns": []any{"*.tmp"}, "includePaths": []any{"/x"}, "maxRetries": 3, "retryDelay": 20,
		"volume": map[string]any{"name": volume}, "repository": map[string]any{"shortId": depot}})
	var a []map[string]any
	for _, d := range destinations {
		a = append(a, map[string]any{"scheduleId": id, "destinationId": d, "notifyOnStart": false, "notifyOnSuccess": true, "notifyOnWarning": true, "notifyOnFailure": true})
	}
	f.Affectations[id] = a
	return short, id
}
