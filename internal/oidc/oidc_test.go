package oidc

import (
	"context"
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

const (
	iss = "https://token.actions.githubusercontent.com"
	aud = "deploy-gateway"
)

var maintenant = time.Unix(1_800_000_000, 0)

type emetteur struct {
	key  *rsa.PrivateKey
	kid  string
	srv  *httptest.Server
	hits atomic.Int32
}

func nouvelEmetteur(t *testing.T, kid string) *emetteur {
	t.Helper()
	k, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	e := &emetteur{key: k, kid: kid}
	e.srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		e.hits.Add(1)
		json.NewEncoder(w).Encode(map[string]any{"keys": []map[string]any{{
			"kty": "RSA", "alg": "RS256", "use": "sig", "kid": e.kid,
			"n": b64(k.N.Bytes()), "e": b64([]byte{1, 0, 1}),
		}}})
	}))
	t.Cleanup(e.srv.Close)
	return e
}

func b64(b []byte) string { return base64.RawURLEncoding.EncodeToString(b) }

func (e *emetteur) signer(t *testing.T, header, claims map[string]any) string {
	t.Helper()
	h, _ := json.Marshal(header)
	c, _ := json.Marshal(claims)
	in := b64(h) + "." + b64(c)
	d := sha256.Sum256([]byte(in))
	sig, err := rsa.SignPKCS1v15(rand.Reader, e.key, crypto.SHA256, d[:])
	if err != nil {
		t.Fatal(err)
	}
	return in + "." + b64(sig)
}

func claimsValides() map[string]any {
	return map[string]any{
		"iss": iss, "aud": aud, "sub": "repo:silvainlud/riftbound-api:environment:production",
		"exp": maintenant.Add(5 * time.Minute).Unix(), "nbf": maintenant.Add(-time.Minute).Unix(), "iat": maintenant.Unix(),
		"repository": "silvainlud/riftbound-api", "repository_owner_id": "37145433",
		"ref": "refs/heads/main", "environment": "production", "actor": "silvainlud",
		"job_workflow_ref": "silvainlud/riftbound-api/.github/workflows/d.yml@refs/heads/main",
	}
}

func (e *emetteur) verificateur() *Verifier {
	return &Verifier{
		Issuer: iss, Audience: aud, OwnerIDs: []string{"37145433", "362718870"},
		Keys: NewJWKS(e.srv.URL, e.srv.Client()),
		Now:  func() time.Time { return maintenant },
	}
}

func hdr(kid string) map[string]any { return map[string]any{"alg": "RS256", "typ": "JWT", "kid": kid} }

func TestVerify(t *testing.T) {
	e := nouvelEmetteur(t, "k1")
	autre := nouvelEmetteur(t, "k1") // même kid, autre clé
	v := e.verificateur()

	modif := func(f func(m map[string]any)) string {
		m := claimsValides()
		f(m)
		return e.signer(t, hdr("k1"), m)
	}
	cas := []struct {
		nom   string
		token string
		ok    bool
	}{
		{"valide", e.signer(t, hdr("k1"), claimsValides()), true},
		{"aud en tableau", modif(func(m map[string]any) { m["aud"] = []string{"x", aud} }), true},
		{"signature d'une autre clé", autre.signer(t, hdr("k1"), claimsValides()), false},
		{"mauvaise audience", modif(func(m map[string]any) { m["aud"] = "autre" }), false},
		{"mauvais émetteur", modif(func(m map[string]any) { m["iss"] = "https://evil.example" }), false},
		{"expiré", modif(func(m map[string]any) { m["exp"] = maintenant.Add(-2 * time.Minute).Unix() }), false},
		{"expiré dans la tolérance", modif(func(m map[string]any) { m["exp"] = maintenant.Add(-30 * time.Second).Unix() }), true},
		{"pas encore valide", modif(func(m map[string]any) { m["nbf"] = maintenant.Add(2 * time.Minute).Unix() }), false},
		{"nbf dans la tolérance", modif(func(m map[string]any) { m["nbf"] = maintenant.Add(30 * time.Second).Unix() }), true},
		{"exp absent", modif(func(m map[string]any) { delete(m, "exp") }), false},
		{"durée de vie excessive", modif(func(m map[string]any) { m["exp"] = maintenant.Add(48 * time.Hour).Unix() }), false},
		{"propriétaire différent", modif(func(m map[string]any) { m["repository_owner_id"] = "1" }), false},
		{"propriétaire absent", modif(func(m map[string]any) { delete(m, "repository_owner_id") }), false},
		{"alg none", e.signer(t, map[string]any{"alg": "none", "kid": "k1"}, claimsValides()), false},
		{"alg HS256", e.signer(t, map[string]any{"alg": "HS256", "kid": "k1"}, claimsValides()), false},
		{"kid inconnu", e.signer(t, hdr("zzz"), claimsValides()), false},
		{"pas un jeton", "abc", false},
		{"vide", "", false},
		{"quatre segments", "a.b.c.d", false},
		{"signature vide", strings.Join(strings.Split(e.signer(t, hdr("k1"), claimsValides()), ".")[:2], ".") + ".", false},
	}
	for _, c := range cas {
		cl, err := v.Verify(context.Background(), c.token)
		if (err == nil) != c.ok {
			t.Errorf("%s: err=%v, attendu ok=%v", c.nom, err, c.ok)
		}
		if c.ok && (cl.Repository != "silvainlud/riftbound-api" || cl.Ref != "refs/heads/main" || cl.Environment != "production") {
			t.Errorf("%s: claims %+v", c.nom, cl)
		}
	}
}

func TestJWKS_Cache(t *testing.T) {
	e := nouvelEmetteur(t, "k1")
	v := e.verificateur()
	tok := e.signer(t, hdr("k1"), claimsValides())
	for i := 0; i < 5; i++ {
		if _, err := v.Verify(context.Background(), tok); err != nil {
			t.Fatal(err)
		}
	}
	if n := e.hits.Load(); n != 1 {
		t.Fatalf("JWKS non mis en cache: %d requêtes", n)
	}
}

func TestJWKS_RotationEtLimiteDeRechargement(t *testing.T) {
	e := nouvelEmetteur(t, "k1")
	v := e.verificateur()
	if _, err := v.Verify(context.Background(), e.signer(t, hdr("k1"), claimsValides())); err != nil {
		t.Fatal(err)
	}
	// rotation : nouveau kid publié, rechargement autorisé après le délai minimal
	e.kid = "k2"
	v.Keys.(*JWKS).now = func() time.Time { return maintenant.Add(time.Hour) }
	if _, err := v.Verify(context.Background(), e.signer(t, hdr("k2"), claimsValides())); err != nil {
		t.Fatalf("rotation non suivie: %v", err)
	}
	// des kid inconnus répétés ne doivent pas provoquer une requête chacun
	avant := e.hits.Load()
	for i := 0; i < 10; i++ {
		v.Verify(context.Background(), e.signer(t, hdr("inconnu"), claimsValides()))
	}
	if e.hits.Load()-avant > 1 {
		t.Fatalf("trop de rechargements JWKS: %d", e.hits.Load()-avant)
	}
}

func TestRaisonsDeRefus(t *testing.T) {
	e := nouvelEmetteur(t, "k1")
	v := e.verificateur()
	avecOwner := func(id string) string {
		c := claimsValides()
		c["repository_owner_id"] = id
		return e.signer(t, hdr("k1"), c)
	}
	// compte personnel ET organisation acceptés
	for _, id := range []string{"37145433", "362718870"} {
		if _, err := v.Verify(context.Background(), avecOwner(id)); err != nil {
			t.Errorf("%s: %v", id, err)
		}
	}
	// autre propriétaire : refusé, raison précise (obtenu, dépôt, acceptés) pour l'audit
	_, err := v.Verify(context.Background(), avecOwner("555"))
	if err == nil || !strings.Contains(err.Error(), `repository_owner_id non autorisé (obtenu "555", repository=silvainlud/riftbound-api ; acceptés : 37145433, 362718870)`) {
		t.Fatalf("raison propriétaire: %v", err)
	}
	// aucun propriétaire configuré : tout est refusé (jamais d'ouverture par défaut)
	v.OwnerIDs = nil
	if _, err := v.Verify(context.Background(), avecOwner("37145433")); err == nil {
		t.Fatal("sans propriétaire configuré, tout doit être refusé")
	}
	v = e.verificateur()

	cas := map[string]struct {
		token string
		want  string
	}{
		"émetteur": {func() string {
			c := claimsValides()
			c["iss"] = "https://autre.example"
			return e.signer(t, hdr("k1"), c)
		}(), "émetteur différent (attendu " + iss + ", obtenu https://autre.example)"},
		"audience": {func() string { c := claimsValides(); c["aud"] = "mauvaise"; return e.signer(t, hdr("k1"), c) }(), `audience différente (attendue deploy-gateway, obtenue "mauvaise")`},
		"expiré": {func() string {
			c := claimsValides()
			c["exp"] = maintenant.Add(-time.Hour).Unix()
			return e.signer(t, hdr("k1"), c)
		}(), "expiré (exp="},
		"futur": {func() string {
			c := claimsValides()
			c["nbf"] = maintenant.Add(time.Hour).Unix()
			return e.signer(t, hdr("k1"), c)
		}(), "pas encore valide"},
		"kid": {e.signer(t, hdr("inconnu"), claimsValides()), "clé inconnue"},
		"signature": {func() string {
			return strings.Join(strings.Split(nouvelEmetteur(t, "k1").signer(t, hdr("k1"), claimsValides()), "."), ".")
		}(), "signature incorrecte"},
		"vide":   {"", "jeton vide"},
		"format": {"a.b", "format incorrect"},
		"alg":    {e.signer(t, map[string]any{"alg": "HS256", "kid": "k1"}, claimsValides()), "algorithme ou kid non accepté (alg=HS256"},
	}
	for nom, c := range cas {
		_, err := v.Verify(context.Background(), c.token)
		if err == nil || !strings.Contains(err.Error(), c.want) {
			t.Errorf("%s: %v (attendu « %s »)", nom, err, c.want)
			continue
		}
		if c.token != "" && strings.Contains(err.Error(), c.token) {
			t.Errorf("%s: le jeton figure dans l'erreur", nom)
		}
	}
}

func TestJWKSInjoignableDistinctDuJetonInvalide(t *testing.T) {
	e := nouvelEmetteur(t, "k1")
	tok := e.signer(t, hdr("k1"), claimsValides())
	e.srv.Close() // le serveur de clés ne répond plus (réseau, DNS, certificats…)
	v := e.verificateur()
	_, err := v.Verify(context.Background(), tok)
	if !errors.Is(err, ErrJWKS) || errors.Is(err, ErrJeton) {
		t.Fatalf("doit être ErrJWKS et non ErrJeton: %v", err)
	}
	if strings.Contains(err.Error(), tok) {
		t.Fatal("jeton dans l'erreur")
	}
	// HTTP 500 du JWKS
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { http.Error(w, "x", 500) }))
	defer srv.Close()
	v.Keys = NewJWKS(srv.URL, srv.Client())
	if _, err := v.Verify(context.Background(), tok); !errors.Is(err, ErrJWKS) || !strings.Contains(err.Error(), "HTTP 500") {
		t.Fatalf("%v", err)
	}
	if n, err := NewJWKS(srv.URL, srv.Client()).Sonder(context.Background()); err == nil || n != 0 {
		t.Fatal("la sonde doit signaler l'erreur")
	}
}

func TestSonderJWKS(t *testing.T) {
	e := nouvelEmetteur(t, "k1")
	if n, err := NewJWKS(e.srv.URL, e.srv.Client()).Sonder(context.Background()); err != nil || n != 1 {
		t.Fatalf("%d %v", n, err)
	}
}
