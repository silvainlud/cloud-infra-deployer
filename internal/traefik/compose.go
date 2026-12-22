package traefik

import (
	"encoding/base64"
	"encoding/json"

	"gopkg.in/yaml.v3"

	"github.com/silvainlud/cloud-infra-deployer/internal/writer"
)

// Compose produit le docker-compose du service éphémère. Seule FICHIERS_B64 dépend de l'appelant,
// et c'est une chaîne base64 : rien n'est interpolé dans une commande, un chemin ou une option.
func (c *Config) Compose(commande string, args []string, lot *writer.Lot) (string, error) {
	env := map[string]string{
		"CIBLE":          "/cible",
		"HISTORIQUE":     "/historique",
		"HISTORIQUE_MAX": itoa(c.Historique),
	}
	if lot != nil {
		b, err := json.Marshal(lot)
		if err != nil {
			return "", err
		}
		env["FICHIERS_B64"] = base64.StdEncoding.EncodeToString(b)
	}
	cmd := append([]string{commande}, args...)
	doc := map[string]any{
		"services": map[string]any{
			NomServiceCompose: map[string]any{
				"image":        c.Image,
				"command":      cmd,
				"restart":      "no",
				"user":         "0:0",
				"read_only":    true,
				"cap_drop":     []string{"ALL"},
				"security_opt": []string{"no-new-privileges:true"},
				"network_mode": "none",
				"environment":  env,
				"volumes": []string{
					DossierHoteDynamique + ":/cible",
					DossierHoteHistorique + ":/historique",
				},
			},
		},
	}
	b, err := yaml.Marshal(doc)
	return string(b), err
}

func itoa(n int) string {
	b, _ := json.Marshal(n)
	return string(b)
}
