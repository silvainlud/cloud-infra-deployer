// Package oidc vérifie les jetons OIDC de GitHub Actions (RS256 uniquement), sans dépendance externe.
package oidc

import (
	"context"
	"crypto"
	"crypto/rsa"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"strings"
	"sync"
	"time"
)

const (
	Issuer         = "https://token.actions.githubusercontent.com"
	JWKSURL        = Issuer + "/.well-known/jwks"
	leeway         = 60 * time.Second
	dureeMax       = 2 * time.Hour // GitHub émet des jetons de quelques minutes
	rechargeMin    = time.Minute   // délai minimal entre deux rechargements du JWKS
	tailleMaxJeton = 16 << 10
)

// Claims regroupe les revendications utilisées pour l'autorisation.
type Claims struct {
	Issuer            string
	Subject           string
	Repository        string
	RepositoryOwnerID string
	Ref               string
	Environment       string
	JobWorkflowRef    string
	Actor             string
	SHA               string
	RunID             string
}

type KeySource interface {
	Key(ctx context.Context, kid string) (*rsa.PublicKey, error)
}

type Verifier struct {
	Issuer   string
	Audience string
	OwnerID  string // repository_owner_id attendu
	Keys     KeySource
	Now      func() time.Time
}

var ErrJeton = errors.New("jeton invalide")

func (v *Verifier) now() time.Time {
	if v.Now != nil {
		return v.Now()
	}
	return time.Now()
}

type brut struct {
	Iss   string          `json:"iss"`
	Sub   string          `json:"sub"`
	Aud   json.RawMessage `json:"aud"`
	Exp   *float64        `json:"exp"`
	Nbf   *float64        `json:"nbf"`
	Iat   *float64        `json:"iat"`
	Repo  string          `json:"repository"`
	Owner string          `json:"repository_owner_id"`
	Ref   string          `json:"ref"`
	Env   string          `json:"environment"`
	JWR   string          `json:"job_workflow_ref"`
	Actor string          `json:"actor"`
	SHA   string          `json:"sha"`
	Run   string          `json:"run_id"`
}

func (v *Verifier) Verify(ctx context.Context, token string) (*Claims, error) {
	fail := func(f string, a ...any) (*Claims, error) {
		return nil, fmt.Errorf("%w: %s", ErrJeton, fmt.Sprintf(f, a...))
	}
	if token == "" || len(token) > tailleMaxJeton {
		return fail("taille")
	}
	p := strings.Split(token, ".")
	if len(p) != 3 || p[2] == "" {
		return fail("format")
	}
	var h struct {
		Alg string `json:"alg"`
		Kid string `json:"kid"`
	}
	if err := decode(p[0], &h); err != nil {
		return fail("en-tête")
	}
	if h.Alg != "RS256" || h.Kid == "" {
		return fail("algorithme ou kid non accepté")
	}
	sig, err := base64.RawURLEncoding.DecodeString(p[2])
	if err != nil {
		return fail("signature")
	}
	key, err := v.Keys.Key(ctx, h.Kid)
	if err != nil {
		return fail("clé inconnue")
	}
	d := sha256.Sum256([]byte(p[0] + "." + p[1]))
	if err := rsa.VerifyPKCS1v15(key, crypto.SHA256, d[:], sig); err != nil {
		return fail("signature incorrecte")
	}
	var b brut
	if err := decode(p[1], &b); err != nil {
		return fail("charge utile")
	}
	if b.Iss != v.Issuer {
		return fail("émetteur")
	}
	if !audienceOK(b.Aud, v.Audience) {
		return fail("audience")
	}
	now := v.now()
	if b.Exp == nil || b.Nbf == nil && b.Iat == nil {
		return fail("exp ou nbf/iat absent")
	}
	exp := time.Unix(int64(*b.Exp), 0)
	if now.After(exp.Add(leeway)) {
		return fail("expiré")
	}
	if exp.Sub(now) > dureeMax {
		return fail("durée de vie excessive")
	}
	if b.Nbf != nil && now.Add(leeway).Before(time.Unix(int64(*b.Nbf), 0)) {
		return fail("pas encore valide")
	}
	if b.Owner == "" || b.Owner != v.OwnerID {
		return fail("propriétaire")
	}
	return &Claims{
		Issuer: b.Iss, Subject: b.Sub, Repository: b.Repo, RepositoryOwnerID: b.Owner, Ref: b.Ref,
		Environment: b.Env, JobWorkflowRef: b.JWR, Actor: b.Actor, SHA: b.SHA, RunID: b.Run,
	}, nil
}

func decode(seg string, v any) error {
	raw, err := base64.RawURLEncoding.DecodeString(seg)
	if err != nil {
		return err
	}
	return json.Unmarshal(raw, v)
}

func audienceOK(raw json.RawMessage, want string) bool {
	var s string
	if json.Unmarshal(raw, &s) == nil {
		return s == want
	}
	var l []string
	if json.Unmarshal(raw, &l) == nil {
		for _, a := range l {
			if a == want {
				return true
			}
		}
	}
	return false
}

// JWKS récupère et met en cache les clés publiques de l'émetteur.
type JWKS struct {
	url    string
	client *http.Client
	now    func() time.Time

	mu      sync.Mutex
	keys    map[string]*rsa.PublicKey
	dernier time.Time
}

func NewJWKS(url string, c *http.Client) *JWKS {
	if c == nil {
		c = &http.Client{Timeout: 10 * time.Second}
	}
	return &JWKS{url: url, client: c, now: time.Now, keys: map[string]*rsa.PublicKey{}}
}

func (j *JWKS) Key(ctx context.Context, kid string) (*rsa.PublicKey, error) {
	j.mu.Lock()
	defer j.mu.Unlock()
	if k, ok := j.keys[kid]; ok {
		return k, nil
	}
	// kid inconnu : rechargement, au plus un par délai minimal (évite l'amplification)
	if !j.dernier.IsZero() && j.now().Sub(j.dernier) < rechargeMin {
		return nil, errors.New("kid inconnu")
	}
	j.dernier = j.now()
	if err := j.charger(ctx); err != nil {
		return nil, err
	}
	if k, ok := j.keys[kid]; ok {
		return k, nil
	}
	return nil, errors.New("kid inconnu")
}

func (j *JWKS) charger(ctx context.Context) error {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, j.url, nil)
	if err != nil {
		return err
	}
	resp, err := j.client.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("JWKS: HTTP %d", resp.StatusCode)
	}
	var doc struct {
		Keys []struct {
			Kty, Kid, N, E string
		} `json:"keys"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&doc); err != nil {
		return err
	}
	keys := map[string]*rsa.PublicKey{}
	for _, k := range doc.Keys {
		if k.Kty != "RSA" || k.Kid == "" {
			continue
		}
		n, err1 := base64.RawURLEncoding.DecodeString(k.N)
		e, err2 := base64.RawURLEncoding.DecodeString(k.E)
		if err1 != nil || err2 != nil || len(e) > 4 {
			continue
		}
		ei := 0
		for _, b := range e {
			ei = ei<<8 | int(b)
		}
		keys[k.Kid] = &rsa.PublicKey{N: new(big.Int).SetBytes(n), E: ei}
	}
	if len(keys) == 0 {
		return errors.New("JWKS vide")
	}
	j.keys = keys
	return nil
}
