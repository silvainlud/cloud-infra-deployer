package coolify

import (
	"context"
	"net/http"
	"net/http/httptest"
	"testing"
)

// real_value (variables partagées résolues) est préféré à value quand Coolify le renvoie.
func TestLireVariableValeurReelle(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte(`[{"key":"A","value":"{{team.A}}","real_value":"vrai"},{"key":"B","value":"direct"}]`))
	}))
	defer srv.Close()
	c := New(srv.URL, "jeton")
	for cle, attendu := range map[string]string{"A": "vrai", "B": "direct"} {
		v, ok, err := c.LireVariable(context.Background(), "application", "uuid", cle)
		if err != nil || !ok || v != attendu {
			t.Errorf("%s : %q %v %v", cle, v, ok, err)
		}
	}
}

// Réponses réalistes de /envs : doublon preview, référence partagée résolue ou non, valeur littérale entre guillemets.
func TestLireVariableCasReels(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte(`[
 {"key":"USER","value":"preview-valeur","is_preview":true},
 {"key":"USER","value":"{{environment.USER}}","real_value":"admin","is_preview":false},
 {"key":"PW","value":"{{environment.PW}}","real_value":"","is_preview":false},
 {"key":"LIT","value":"\"a b\"","is_literal":true,"is_multiline":true},
 {"key":"NU","value":"\"garde\""}]`))
	}))
	defer srv.Close()
	c := New(srv.URL, "jeton")
	lire := func(n string) Variable {
		v, ok, err := c.LireVariableDetail(context.Background(), "application", "u", n)
		if err != nil || !ok {
			t.Fatalf("%s : %v %v", n, ok, err)
		}
		return v
	}
	if v := lire("USER"); v.Valeur != "admin" || v.Source != "real_value" || !v.Reference {
		t.Errorf("référence résolue : %+v", v)
	}
	if v := lire("PW"); v.Valeur != "{{environment.PW}}" || v.Source != "value" || !v.Reference {
		t.Errorf("référence non résolue : %+v", v)
	}
	if v := lire("LIT"); v.Valeur != "a b" || !v.Entouree {
		t.Errorf("guillemets d'une valeur multiligne/littérale : %+v", v)
	}
	if v := lire("NU"); v.Valeur != "\"garde\"" || v.Entouree {
		t.Errorf("guillemets conservés hors littérale : %+v", v)
	}
}

func TestLirePartageeRoutes(t *testing.T) {
	var vus []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		vus = append(vus, r.URL.Path)
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte(`[{"key":"X","value":"v-brute","real_value":"v-reelle"},{"key":"Y","value":"direct"}]`))
	}))
	defer srv.Close()
	c := New(srv.URL, "jeton")
	for _, cas := range []struct{ portee, chemin string }{
		{"team", "/api/v1/team/envs"},
		{"project", "/api/v1/projects/p1/envs"},
		{"environment", "/api/v1/projects/p1/environments/e1/envs"},
	} {
		v, ok, err := c.LirePartagee(context.Background(), cas.portee, "p1", "e1", "X")
		if err != nil || !ok || v != "v-reelle" || vus[len(vus)-1] != cas.chemin {
			t.Errorf("%s : %q %v %v (chemin %v)", cas.portee, v, ok, err, vus)
		}
	}
	if _, _, err := c.LirePartagee(context.Background(), "environment", "", "", "X"); err == nil {
		t.Error("environnement sans projet accepté")
	}
}
