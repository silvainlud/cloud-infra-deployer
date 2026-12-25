// Package crons décrit les crons surveillés par Healthchecks que déclare un dépôt applicatif (.cloud-infra/crons.yaml) :
// schéma strict, validation, plan résolu sans secret envoyé à la gateway, et valeurs à écrire dans les fichiers de destination.
package crons

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"os"

	"gopkg.in/yaml.v3"
)

const (
	// TagMarque et PrefixeTagSource : marques d'appartenance des checks gérés (le second porte l'alias de la ressource).
	// Surtout pas le tag des sauvegardes (cloud-infra-deployer) : leur synchronisation supprime les checks qui le portent.
	TagMarque        = "cloud-infra-crons"
	PrefixeTagSource = "cron-source:"

	MaxDestinations  = 5   // décision du 23/12
	MaxCrons         = 200 // plafond absolu ; la gateway applique en plus le « maximum » de la ressource
	tailleMaxFichier = 256 << 10
)

// Formats de fichier de destination.
const (
	FormatProperties = "properties"
	FormatDotenv     = "dotenv"
	FormatYAML       = "yaml"
)

// Valeurs écrites dans une destination.
const (
	ValeurURL  = "url"
	ValeurUUID = "uuid"
)

// Fichier : contenu de crons.yaml.
type Fichier struct {
	Version   int    `yaml:"version"`
	Ressource string `yaml:"ressource"`
	// PurgeComplete autorise un plan vide (suppression de tous les checks de la ressource) : sans lui, la gateway refuse.
	PurgeComplete bool                   `yaml:"purge_complete"`
	Defauts       Defauts                `yaml:"defauts"`
	Destinations  map[string]Destination `yaml:"destinations"`
	Crons         map[string]Cron        `yaml:"crons"`
}

type Defauts struct {
	Fuseau string `yaml:"fuseau"` // IANA ; défaut UTC
	Grace  string `yaml:"grace"`  // défaut 1h
}

type Destination struct {
	Fichier string `yaml:"fichier"`
	Format  string `yaml:"format"`
	Valeur  string `yaml:"valeur"` // uuid | url (défaut)
}

type Cron struct {
	Nom         string            `yaml:"nom"`
	Cron        string            `yaml:"cron"`
	Periode     string            `yaml:"periode"`
	Fuseau      string            `yaml:"fuseau"`
	Grace       string            `yaml:"grace"`
	Description string            `yaml:"description"`
	Adopter     string            `yaml:"adopter"`
	Chemins     map[string]string `yaml:"chemins"`
	Canaux      []string          `yaml:"canaux"`
	Tags        []string          `yaml:"tags"`
	Actif       *bool             `yaml:"actif"`
}

// Parse décode crons.yaml en mode strict (clés inconnues refusées, un seul document).
func Parse(b []byte) (*Fichier, error) {
	if len(b) > tailleMaxFichier {
		return nil, fmt.Errorf("fichier trop volumineux (%d octets, maximum %d)", len(b), tailleMaxFichier)
	}
	dec := yaml.NewDecoder(bytes.NewReader(b))
	dec.KnownFields(true)
	var f Fichier
	if err := dec.Decode(&f); err != nil {
		if errors.Is(err, io.EOF) {
			return nil, errors.New("fichier vide")
		}
		return nil, fmt.Errorf("décodage YAML : %w", err)
	}
	var extra yaml.Node
	if err := dec.Decode(&extra); !errors.Is(err, io.EOF) {
		return nil, errors.New("un seul document YAML est attendu")
	}
	return &f, nil
}

// Charger lit et décode crons.yaml.
func Charger(chemin string) (*Fichier, error) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return nil, err
	}
	return Parse(b)
}
