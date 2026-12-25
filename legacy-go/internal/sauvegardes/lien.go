package sauvegardes

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"

	"gopkg.in/yaml.v3"
)

// NomLienCoolify : fichier de liaison d'une stack avec ses ressources Coolify, écrit par l'outil local interactif (aucun secret).
// Schéma JSON : docs/schemas/coolify-lien.schema.json ; exemple : docs/exemples/coolify-lien.yaml.
const NomLienCoolify = ".coolify.yaml"

// LienCoolify : contenu de src/<serveur>/<stack>/.coolify.yaml. Une stack à sous-dossiers (data2/keycloak/{database,keycloak}) peut
// porter un seul fichier à sa racine : « ressources » est alors indexé par chemin relatif de la sous-stack ; « . » désigne la stack
// qui contient le fichier.
type LienCoolify struct {
	Version       int                        `yaml:"version" json:"version"` // 1
	Serveur       string                     `yaml:"serveur" json:"serveur"` // clé de « serveurs » de ressources.yaml (data2, project)
	Coolify       string                     `yaml:"coolify" json:"coolify"` // alias de l'instance Coolify
	Projet        NomUUID                    `yaml:"projet" json:"projet"`   // projet Coolify
	Environnement NomUUID                    `yaml:"environnement" json:"environnement"`
	Ressources    map[string]RessourceDuLien `yaml:"ressources" json:"ressources"`
}

type NomUUID struct {
	Nom  string `yaml:"nom" json:"nom"`
	UUID string `yaml:"uuid" json:"uuid"`
}

type RessourceDuLien struct {
	UUID string `yaml:"uuid" json:"uuid"`
	Type string `yaml:"type" json:"type"` // application | service | database
	Nom  string `yaml:"nom" json:"nom"`
}

var (
	reLienUUID = regexp.MustCompile(`^[A-Za-z0-9-]{8,64}$`)
	reLienNom  = regexp.MustCompile(`^[A-Za-z0-9 ._:/@()+-]{1,100}$`)
	reLienSrv  = regexp.MustCompile(`^[a-z0-9-]{1,32}$`)
	reLienCle  = regexp.MustCompile(`^(\.|[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)*)$`)
)

func lireFichierLien(chemin string) (*LienCoolify, error) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return nil, err
	}
	dec := yaml.NewDecoder(bytes.NewReader(b))
	dec.KnownFields(true)
	var l LienCoolify
	if err := dec.Decode(&l); err != nil {
		return nil, fmt.Errorf("%s invalide : %w", NomLienCoolify, err)
	}
	e := func(m string) (*LienCoolify, error) { return nil, fmt.Errorf("%s : %s", NomLienCoolify, m) }
	switch {
	case l.Version != 1:
		return e("version 1 attendue")
	case !reLienSrv.MatchString(l.Serveur) || !reLienSrv.MatchString(l.Coolify):
		return e("serveur et coolify (alias) attendus")
	case !reLienNom.MatchString(l.Projet.Nom) || !reLienUUID.MatchString(l.Projet.UUID):
		return e("projet {nom, uuid} invalide")
	case !reLienNom.MatchString(l.Environnement.Nom) || !reLienUUID.MatchString(l.Environnement.UUID):
		return e("environnement {nom, uuid} invalide")
	case len(l.Ressources) == 0:
		return e("ressources vide")
	}
	for k, r := range l.Ressources {
		switch {
		case !reLienCle.MatchString(k):
			return e(fmt.Sprintf("clé de ressource %q invalide (chemin relatif de la sous-stack, « . » pour la stack elle-même)", k))
		case r.Type != "application" && r.Type != "service" && r.Type != "database":
			return e(fmt.Sprintf("ressource %q : type application, service ou database attendu", k))
		case !reLienUUID.MatchString(r.UUID) || !reLienNom.MatchString(r.Nom):
			return e(fmt.Sprintf("ressource %q : uuid ou nom invalide", k))
		}
	}
	return &l, nil
}

// LireLien trouve la ressource Coolify d'une stack « <serveur>/<stack> » : fichier .coolify.yaml de la stack (clé « . »), sinon d'un
// dossier parent (clé = chemin relatif de la stack sous ce dossier), jusqu'au dossier du serveur.
func LireLien(depot, serveur, stack string) (RessourceLien, error) {
	racine := filepath.Join(RacineStacks(depot), serveur)
	dossier := dossierStack(depot, serveur, stack)
	vu := false
	for {
		rel, err := filepath.Rel(dossier, dossierStack(depot, serveur, stack))
		if err != nil {
			return RessourceLien{}, err
		}
		cle := filepath.ToSlash(rel)
		l, err := lireFichierLien(filepath.Join(dossier, NomLienCoolify))
		switch {
		case errors.Is(err, os.ErrNotExist):
		case err != nil:
			return RessourceLien{}, err
		default:
			vu = true
			if r, ok := l.Ressources[cle]; ok {
				if l.Serveur != serveur {
					return RessourceLien{}, fmt.Errorf("%s de %s : serveur %q différent de %q", NomLienCoolify, dossier, l.Serveur, serveur)
				}
				return RessourceLien{Stack: serveur + "/" + stack, Serveur: l.Serveur, Type: r.Type, UUID: r.UUID}, nil
			}
		}
		if dossier == racine || !strings.HasPrefix(dossier, racine) {
			break
		}
		dossier = filepath.Dir(dossier)
	}
	if vu {
		return RessourceLien{}, fmt.Errorf("%s trouvé mais sans entrée pour la stack %s/%s : relancez l'outil local de liaison Coolify", NomLienCoolify, serveur, stack)
	}
	return RessourceLien{}, fmt.Errorf("%s absent pour la stack %s/%s : lancez l'outil local de liaison Coolify", NomLienCoolify, serveur, stack)
}

// RessourceLien : ressource Coolify d'une stack, telle que transmise à la gateway (uuid issu de coolify.yaml).
type RessourceLien struct {
	Stack   string `json:"stack"`
	Serveur string `json:"serveur"`
	Type    string `json:"type"`
	UUID    string `json:"uuid"`
}
