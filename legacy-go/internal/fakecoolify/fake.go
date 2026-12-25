// Package fakecoolify : faux serveur Coolify pour les tests de contrat (succès, échec, délai, 5xx).
package fakecoolify

import (
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
)

type Env struct{ Key, Value string }

type Fake struct {
	*httptest.Server
	Token string

	mu           sync.Mutex
	Envs         map[string][]Env  // uuid app -> variables
	Statuts      map[string]string // uuid déploiement -> statut courant
	Commit       string
	Sante        map[string]string // uuid app -> santé
	Panne        bool              // répond 503 partout
	Deploiements int
	GETSeulement bool     // ancienne API : /deploy refuse POST
	Auto         bool     // déploiements immédiatement « finished » (usage local)
	Appels       []string // « METHODE chemin » (traçabilité)
}

func New(token string) *Fake {
	f := &Fake{Token: token, Envs: map[string][]Env{}, Statuts: map[string]string{}, Sante: map[string]string{}, Commit: "abc1234"}
	f.Server = httptest.NewServer(http.HandlerFunc(f.handle))
	return f
}

// Ecouter démarre le faux sur une adresse précise (usage local, voir cmd/dev).
func Ecouter(addr, token string) (*Fake, error) {
	l, err := net.Listen("tcp", addr)
	if err != nil {
		return nil, err
	}
	f := &Fake{Token: token, Envs: map[string][]Env{}, Statuts: map[string]string{}, Sante: map[string]string{}, Commit: "abc1234"}
	f.Server = httptest.NewUnstartedServer(http.HandlerFunc(f.handle))
	f.Server.Listener.Close()
	f.Server.Listener = l
	f.Server.Start()
	return f, nil
}

func (f *Fake) Fixer(deployUUID, statut string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.Statuts[deployUUID] = statut
}

func (f *Fake) FixerSante(app, s string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.Sante[app] = s
}

func (f *Fake) Valeur(app, key string) (string, bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	for _, e := range f.Envs[app] {
		if e.Key == key {
			return e.Value, true
		}
	}
	return "", false
}

func (f *Fake) NbDeploiements() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.Deploiements
}

func (f *Fake) SetGETSeulement(v bool) { f.mu.Lock(); f.GETSeulement = v; f.mu.Unlock() }

func (f *Fake) SetPanne(p bool) { f.mu.Lock(); f.Panne = p; f.mu.Unlock() }

func (f *Fake) handle(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.Appels = append(f.Appels, r.Method+" "+r.URL.Path)
	if r.Header.Get("Authorization") != "Bearer "+f.Token {
		http.Error(w, `{"message":"Unauthenticated."}`, 401)
		return
	}
	if f.Panne {
		http.Error(w, "boom", 503)
		return
	}
	if strings.HasPrefix(r.URL.Path, "//") {
		http.NotFound(w, r) // un « // » devant /api donne 404 sur un vrai Coolify
		return
	}
	p := strings.Split(strings.Trim(r.URL.Path, "/"), "/") // api v1 ...
	if len(p) < 3 || p[0] != "api" || p[1] != "v1" {
		http.NotFound(w, r)
		return
	}
	switch {
	case len(p) == 4 && p[2] == "applications" && r.Method == http.MethodGet:
		json.NewEncoder(w).Encode(map[string]any{"uuid": p[3], "status": f.Sante[p[3]]})
	case len(p) == 5 && p[2] == "applications" && p[4] == "envs":
		app := p[3]
		switch r.Method {
		case http.MethodGet:
			out := []map[string]any{}
			for _, e := range f.Envs[app] {
				out = append(out, map[string]any{"key": e.Key, "value": e.Value, "is_preview": false})
			}
			json.NewEncoder(w).Encode(out)
		case http.MethodPatch, http.MethodPost:
			var b struct {
				Key, Value string
			}
			if json.NewDecoder(r.Body).Decode(&b) != nil || b.Key == "" {
				http.Error(w, "bad", 422)
				return
			}
			found := false
			for i := range f.Envs[app] {
				if f.Envs[app][i].Key == b.Key {
					found = true
					if r.Method == http.MethodPost {
						http.Error(w, `{"message":"exists"}`, 409)
						return
					}
					f.Envs[app][i].Value = b.Value
				}
			}
			if !found {
				if r.Method == http.MethodPatch {
					http.Error(w, `{"message":"Environment variable not found."}`, 404)
					return
				}
				f.Envs[app] = append(f.Envs[app], Env{b.Key, b.Value})
			}
			w.WriteHeader(201)
			w.Write([]byte(`{"message":"ok"}`))
		default:
			http.NotFound(w, r)
		}
	case len(p) == 3 && p[2] == "deploy" && (r.Method == http.MethodGet || r.Method == http.MethodPost):
		if r.Method == http.MethodPost && f.GETSeulement {
			http.Error(w, "method not allowed", 405)
			return
		}
		f.Deploiements++
		id := fmt.Sprintf("dep%04d", f.Deploiements)
		if _, ok := f.Statuts[id]; !ok {
			f.Statuts[id] = "queued"
			if f.Auto {
				f.Statuts[id] = "finished"
			}
		}
		json.NewEncoder(w).Encode(map[string]any{"deployments": []map[string]any{
			{"message": "queued", "resource_uuid": r.URL.Query().Get("uuid"), "deployment_uuid": id}}})
	case len(p) == 4 && p[2] == "deployments" && r.Method == http.MethodGet:
		s, ok := f.Statuts[p[3]]
		if !ok {
			http.NotFound(w, r)
			return
		}
		json.NewEncoder(w).Encode(map[string]any{"deployment_uuid": p[3], "status": s, "commit": f.Commit})
	default:
		http.NotFound(w, r)
	}
}
