// Package fakehc simule l'API v3 de Healthchecks.io (comportement lu dans hc/api/views.py, v5.0.3) pour les tests :
// un projet par clé d'API, upsert par slug (201 créé, 200 mis à jour), validation des champs, GET ?slug=, DELETE.
package fakehc

import (
	"encoding/json"
	"fmt"
	"net/http"
	"regexp"
	"strings"
	"sync"
)

type Check struct {
	UUID              string `json:"uuid"`
	Name              string `json:"name"`
	Slug              string `json:"slug"`
	Tags              string `json:"tags"`
	Desc              string `json:"desc"`
	Schedule          string `json:"schedule"`
	Tz                string `json:"tz"`
	Timeout           int    `json:"timeout"`
	Grace             int    `json:"grace"`
	Methods           string `json:"methods"`
	FilterHTTPBody    bool   `json:"filter_http_body"`
	SuccessKw         string `json:"success_kw"`
	FailureKw         string `json:"failure_kw"`
	FilterDefaultFail bool   `json:"filter_default_fail"`
	Status            string `json:"status"`
	Channels          string `json:"channels"`
}

// Canal : intégration d'un projet.
type Canal struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	Kind string `json:"kind"`
}

type Fake struct {
	mu      sync.Mutex
	Projets map[string][]*Check // clé d'API → checks
	Canaux  map[string][]Canal  // clé d'API → intégrations (par défaut : une intégration « Email »)
	Appels  []string            // « METHODE chemin » dans l'ordre
	n       int
}

// New accepte les clés d'API valides.
func New(cles ...string) *Fake {
	f := &Fake{Projets: map[string][]*Check{}, Canaux: map[string][]Canal{}}
	for i, c := range cles {
		f.Projets[c] = nil
		f.Canaux[c] = []Canal{{ID: fmt.Sprintf("11111111-0000-4000-8000-%012d", i+1), Name: "Email", Kind: "email"}}
	}
	return f
}

var reSlug = regexp.MustCompile(`^[a-z0-9-_]*$`)

func (f *Fake) Checks(cle string) []Check {
	f.mu.Lock()
	defer f.mu.Unlock()
	var o []Check
	for _, c := range f.Projets[cle] {
		o = append(o, *c)
	}
	return o
}

func (f *Fake) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.Appels = append(f.Appels, r.Method+" "+r.URL.Path)
	cle := r.Header.Get("X-Api-Key")
	if _, ok := f.Projets[cle]; !ok {
		http.Error(w, `{"error": "wrong api key"}`, 401)
		return
	}
	rep := func(code int, v any) {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(code)
		json.NewEncoder(w).Encode(v)
	}
	switch {
	case r.URL.Path == "/api/v3/checks/" && r.Method == "GET":
		var o []Check
		for _, c := range f.Projets[cle] {
			if s := r.URL.Query().Get("slug"); s == "" || s == c.Slug {
				o = append(o, *c)
			}
		}
		rep(200, map[string]any{"checks": o})
	case r.URL.Path == "/api/v3/channels/" && r.Method == "GET":
		rep(200, map[string]any{"channels": f.Canaux[cle]})
	case r.URL.Path == "/api/v3/checks/" && r.Method == "POST":
		var spec map[string]any
		if json.NewDecoder(r.Body).Decode(&spec) != nil {
			rep(400, map[string]string{"error": "could not parse request body"})
			return
		}
		code, ck, msg := f.ecrire(cle, spec, nil)
		if msg != "" {
			rep(code, map[string]string{"error": msg})
			return
		}
		rep(code, ck)
	case strings.HasPrefix(r.URL.Path, "/api/v3/checks/") && strings.HasSuffix(r.URL.Path, "/pause") && r.Method == "POST":
		id := strings.TrimSuffix(strings.TrimPrefix(r.URL.Path, "/api/v3/checks/"), "/pause")
		for _, c := range f.Projets[cle] {
			if c.UUID == id {
				c.Status = "paused"
				rep(200, c)
				return
			}
		}
		rep(404, map[string]string{"error": "not found"})
	case strings.HasPrefix(r.URL.Path, "/api/v3/checks/") && r.Method == "GET":
		id := strings.TrimPrefix(r.URL.Path, "/api/v3/checks/")
		for _, c := range f.Projets[cle] {
			if c.UUID == id {
				rep(200, c)
				return
			}
		}
		rep(404, map[string]string{"error": "not found"})
	case strings.HasPrefix(r.URL.Path, "/api/v3/checks/") && r.Method == "POST":
		id := strings.TrimPrefix(r.URL.Path, "/api/v3/checks/")
		var cible *Check
		for _, c := range f.Projets[cle] {
			if c.UUID == id {
				cible = c
			}
		}
		if cible == nil {
			rep(404, map[string]string{"error": "not found"})
			return
		}
		var spec map[string]any
		if json.NewDecoder(r.Body).Decode(&spec) != nil {
			rep(400, map[string]string{"error": "could not parse request body"})
			return
		}
		code, ck, msg := f.ecrire(cle, spec, cible)
		if msg != "" {
			rep(code, map[string]string{"error": msg})
			return
		}
		rep(code, ck)
	case strings.HasPrefix(r.URL.Path, "/api/v3/checks/") && r.Method == "DELETE":
		id := strings.TrimPrefix(r.URL.Path, "/api/v3/checks/")
		for i, c := range f.Projets[cle] {
			if c.UUID == id {
				f.Projets[cle] = append(f.Projets[cle][:i], f.Projets[cle][i+1:]...)
				rep(200, c)
				return
			}
		}
		rep(404, map[string]string{"error": "not found"})
	default:
		http.NotFound(w, r)
	}
}

// ecrire applique un corps de création/mise à jour : cible nil = création ou upsert par slug (mutex déjà pris).
func (f *Fake) ecrire(cle string, spec map[string]any, cible *Check) (int, *Check, string) {
	str := func(k string) (string, bool) { v, ok := spec[k].(string); return v, ok }
	slug, _ := str("slug")
	if !reSlug.MatchString(slug) {
		return 400, nil, "json validation error: slug: String should match pattern '^[a-z0-9-_]*$'"
	}
	if g, ok := spec["grace"].(float64); ok && (g < 60 || g > 31536000) {
		return 400, nil, "json validation error: grace: Input should be greater than or equal to 1 minute"
	}
	if t, ok := spec["timeout"].(float64); ok && (t < 60 || t > 31536000) {
		return 400, nil, "json validation error: timeout: Input should be greater than or equal to 1 minute"
	}
	if s, ok := str("schedule"); ok && len(strings.Fields(s)) != 5 {
		return 400, nil, "json validation error: schedule: not a valid cron expression"
	}
	canaux, avecCanaux := spec["channels"].(string)
	if avecCanaux && canaux != "*" && canaux != "" {
		for _, id := range strings.Split(canaux, ",") {
			ok := false
			for _, c := range f.Canaux[cle] {
				ok = ok || c.ID == id || c.Name == id
			}
			if !ok {
				return 400, nil, "invalid channel identifier: " + id
			}
		}
	}
	ck := cible
	if ck == nil {
		for _, c := range f.Projets[cle] {
			if c.Slug == slug && slug != "" {
				ck = c
			}
		}
	} else if slug != "" {
		for _, c := range f.Projets[cle] {
			if c.Slug == slug && c != ck {
				return 400, nil, "json validation error: slug already in use"
			}
		}
	}
	code := 200
	if ck == nil {
		f.n++
		ck = &Check{UUID: fmt.Sprintf("00000000-0000-4000-8000-%012d", f.n), Status: "new", Timeout: 86400}
		f.Projets[cle] = append(f.Projets[cle], ck)
		code = 201
	}
	set := func(k string, dst *string) {
		if v, ok := str(k); ok {
			*dst = v
		}
	}
	setB := func(k string, dst *bool) {
		if v, ok := spec[k].(bool); ok {
			*dst = v
		}
	}
	if avecCanaux {
		switch canaux {
		case "*":
			var ids []string
			for _, c := range f.Canaux[cle] {
				ids = append(ids, c.ID)
			}
			ck.Channels = strings.Join(ids, ",")
		default:
			ck.Channels = canaux
		}
	}
	set("name", &ck.Name)
	ck.Slug = slug
	set("tags", &ck.Tags)
	set("desc", &ck.Desc)
	if _, ok := spec["schedule"]; ok {
		set("schedule", &ck.Schedule)
		set("tz", &ck.Tz)
	}
	if t, ok := spec["timeout"].(float64); ok { // une période remplace le planning cron (check « simple »)
		ck.Timeout, ck.Schedule, ck.Tz = int(t), "", ""
	}
	set("methods", &ck.Methods)
	set("success_kw", &ck.SuccessKw)
	set("failure_kw", &ck.FailureKw)
	setB("filter_http_body", &ck.FilterHTTPBody)
	setB("filter_default_fail", &ck.FilterDefaultFail)
	if g, ok := spec["grace"].(float64); ok {
		ck.Grace = int(g)
	}
	return code, ck, ""
}
