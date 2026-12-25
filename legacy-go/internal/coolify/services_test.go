package coolify

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestServicesCycleDeVie(t *testing.T) {
	var vus []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		vus = append(vus, r.Method+" "+r.URL.Path)
		if r.Header.Get("Authorization") != "Bearer tok" {
			w.WriteHeader(401)
			return
		}
		switch {
		case r.Method == "POST" && r.URL.Path == "/api/v1/services":
			var b map[string]any
			json.NewDecoder(r.Body).Decode(&b)
			raw, _ := base64.StdEncoding.DecodeString(b["docker_compose_raw"].(string))
			if b["server_uuid"] != "srv" || b["project_uuid"] != "prj" || b["instant_deploy"] != true || !strings.Contains(string(raw), "services:") {
				t.Errorf("corps inattendu : %v", b)
			}
			w.WriteHeader(201)
			w.Write([]byte(`{"uuid":"svc1","domains":[]}`))
		case r.Method == "GET" && r.URL.Path == "/api/v1/services/svc1/logs":
			if r.URL.Query().Get("sub_service_name") != "traefik-writer" || r.URL.Query().Get("lines") != "50" {
				t.Errorf("query : %v", r.URL.RawQuery)
			}
			w.Write([]byte(`{"logs":"{\"ok\":true}"}`))
		case r.Method == "GET" && r.URL.Path == "/api/v1/services/svc1":
			w.Write([]byte(`{"status":"exited:unhealthy"}`))
		case r.Method == "GET" && r.URL.Path == "/api/v1/services":
			w.Write([]byte(`[{"uuid":"svc1","name":"traefik-sync-x"}]`))
		case r.Method == "DELETE" && r.URL.Path == "/api/v1/services/svc1":
			if r.URL.Query().Get("delete_volumes") != "true" {
				t.Errorf("query suppression : %v", r.URL.RawQuery)
			}
			w.Write([]byte(`{"message":"ok"}`))
		default:
			w.WriteHeader(404)
		}
	}))
	defer srv.Close()
	c := New(srv.URL, "tok")
	ctx := context.Background()
	u, err := c.CreerService(ctx, CreationService{Nom: "n", ProjetUUID: "prj", Environment: "production", ServeurUUID: "srv", Compose: "services: {}\n"})
	if err != nil || u != "svc1" {
		t.Fatal(u, err)
	}
	if l, err := c.LogsService(ctx, u, "traefik-writer", 50); err != nil || l != `{"ok":true}` {
		t.Fatal(l, err)
	}
	if s, err := c.EtatService(ctx, u); err != nil || s != "exited:unhealthy" {
		t.Fatal(s, err)
	}
	if l, err := c.ListerServices(ctx); err != nil || len(l) != 1 || l[0].Name != "traefik-sync-x" {
		t.Fatal(l, err)
	}
	if err := c.SupprimerService(ctx, u); err != nil {
		t.Fatal(err)
	}
	if _, err := New(srv.URL, "mauvais").CreerService(ctx, CreationService{}); err == nil {
		t.Error("401 attendu")
	}
}

func TestProxyLectureEcritureRedemarrage(t *testing.T) {
	var corps map[string]string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == "GET" && r.URL.Path == "/api/v1/servers/srv1/proxy":
			w.Write([]byte(`{"proxy_type":"TRAEFIK","status":"running","configuration":"name: coolify-proxy\n"}`))
		case r.Method == "PUT" && r.URL.Path == "/api/v1/servers/srv1/proxy/configuration":
			json.NewDecoder(r.Body).Decode(&corps)
			w.Write([]byte(`{"message":"Proxy configuration saved."}`))
		case r.Method == "POST" && r.URL.Path == "/api/v1/servers/srv1/proxy/restart":
			w.Write([]byte(`{"message":"ok"}`))
		default:
			w.WriteHeader(404)
		}
	}))
	defer srv.Close()
	c := New(srv.URL, "tok")
	ctx := context.Background()
	e, err := c.LireProxy(ctx, "srv1")
	if err != nil || e.Statut != "running" || e.Configuration != "name: coolify-proxy\n" {
		t.Fatal(e, err)
	}
	if err := c.EcrireConfigurationProxy(ctx, "srv1", "name: x\n"); err != nil {
		t.Fatal(err)
	}
	if raw, _ := base64.StdEncoding.DecodeString(corps["configuration"]); string(raw) != "name: x\n" {
		t.Errorf("configuration envoyée : %q", corps)
	}
	if err := c.RedemarrerProxy(ctx, "srv1"); err != nil {
		t.Fatal(err)
	}
}

func TestErreurServiceInclutLeMessageDeCoolify(t *testing.T) {
	cas := map[string]struct{ corps, attendu string }{
		"json":     {`{"message":"Project not found."}`, "HTTP 404 : Project not found."},
		"long":     {`{"message":"` + strings.Repeat("x", 300) + `"}`, strings.Repeat("x", 200) + "…"},
		"non json": {`<html>404</html>`, ""},
	}
	for nom, c := range cas {
		t.Run(nom, func(t *testing.T) {
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("X-Secret", "tok")
				w.WriteHeader(404)
				_, _ = w.Write([]byte(c.corps))
			}))
			defer srv.Close()
			_, err := New(srv.URL, "tok").CreerService(context.Background(), CreationService{Nom: "n", ProjetUUID: "p", Environment: "production", ServeurUUID: "s", Compose: "x"})
			var h *ErreurHTTP
			if !errors.As(err, &h) || h.Code != 404 {
				t.Fatalf("%v", err)
			}
			if c.attendu == "" {
				if h.Message != "" || err.Error() != "coolify: création du service: POST /api/v1/services: HTTP 404" {
					t.Fatalf("format actuel attendu pour un corps non JSON : %q", err.Error())
				}
				return
			}
			if !strings.Contains(err.Error(), c.attendu) || strings.Contains(err.Error(), "tok") {
				t.Fatalf("%q", err.Error())
			}
		})
	}
}
