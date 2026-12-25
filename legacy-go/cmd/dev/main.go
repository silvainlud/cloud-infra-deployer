// Commande dev : environnement local pour essayer le proxy sans Coolify ni GitHub.
//
// Démarre un faux Coolify (:18081, jeton « dev-token ») et un faux émetteur OIDC (:18082, JWKS),
// écrit un jeton valide (dépôt silvainlud/riftbound-api, ref main, environnement production) dans le fichier donné.
package main

import (
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakecoolify"
)

func b64(b []byte) string { return base64.RawURLEncoding.EncodeToString(b) }

func main() {
	if len(os.Args) != 3 {
		fmt.Fprintln(os.Stderr, "usage: dev <ressources.yaml> <fichier-jeton>")
		os.Exit(2)
	}
	cfg, err := config.Charger(os.Args[1])
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	f, err := fakecoolify.Ecouter("127.0.0.1:18081", "dev-token")
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	f.Auto = true
	var alias string
	for a, r := range cfg.Ressources { // première ressource par ordre alphabétique serait mieux ; une seule en pratique
		alias = a
		f.Envs[r.UUID] = []fakecoolify.Env{{Key: r.Variable.Nom, Value: "1.0.0"}}
		f.Sante[r.UUID] = "running:healthy"
		break
	}
	r := cfg.Ressources[alias]

	key, _ := rsa.GenerateKey(rand.Reader, 2048)
	mux := http.NewServeMux()
	mux.HandleFunc("/jwks", func(w http.ResponseWriter, _ *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{"keys": []map[string]any{{"kty": "RSA", "kid": "dev", "alg": "RS256", "use": "sig",
			"n": b64(key.N.Bytes()), "e": b64([]byte{1, 0, 1})}}})
	})
	go http.ListenAndServe("127.0.0.1:18082", mux)

	now := time.Now()
	h, _ := json.Marshal(map[string]any{"alg": "RS256", "typ": "JWT", "kid": "dev"})
	c, _ := json.Marshal(map[string]any{
		"iss": "http://127.0.0.1:18082", "aud": "deploy-gateway", "iat": now.Unix(), "nbf": now.Unix(), "exp": now.Add(time.Hour).Unix(),
		"repository": r.Depots[0], "repository_owner_id": "37145433", "ref": "refs/heads/main", "environment": r.Environnements[0],
		"actor": "dev", "job_workflow_ref": r.Depots[0] + "/.github/workflows/deploy.yml@refs/heads/main"})
	in := b64(h) + "." + b64(c)
	d := sha256.Sum256([]byte(in))
	sig, _ := rsa.SignPKCS1v15(rand.Reader, key, crypto.SHA256, d[:])
	os.WriteFile(os.Args[2], []byte(in+"."+b64(sig)), 0o600)

	fmt.Printf("faux Coolify : %s (jeton dev-token), faux OIDC : http://127.0.0.1:18082/jwks\nressource : %s, variable %s, uuid %s\njeton valide 1 h : %s\n",
		f.URL, alias, r.Variable.Nom, r.UUID, os.Args[2])
	select {}
}
