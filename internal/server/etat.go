package server

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
)

// Record est l'état mémorisé d'un déploiement (volume d'état, 24 h).
type Record struct {
	ID             string    `json:"id"`
	Alias          string    `json:"alias"`
	Depot          string    `json:"depot"`
	Ref            string    `json:"ref"`
	Env            string    `json:"env"`
	Acteur         string    `json:"acteur"`
	Valeur         string    `json:"valeur"`
	AncienneValeur string    `json:"ancienne_valeur,omitempty"`
	AncienneConnue bool      `json:"ancienne_connue,omitempty"`
	CleHash        string    `json:"cle_hash,omitempty"`
	CorpsHash      string    `json:"corps_hash,omitempty"`
	Reponse        []byte    `json:"reponse,omitempty"`
	DeployUUID     string    `json:"deploy_uuid,omitempty"`
	Statut         string    `json:"statut"`
	Sante          string    `json:"sante,omitempty"`
	EtatCoolify    string    `json:"etat_coolify,omitempty"` // statut brut du déploiement Coolify
	Commit         string    `json:"commit,omitempty"`
	Erreur         string    `json:"erreur,omitempty"`
	Debut          time.Time `json:"debut"`
	FinCoolify     time.Time `json:"fin_coolify,omitempty"` // 1re observation de « finished »
	Fin            time.Time `json:"fin,omitempty"`
	RollbackDe     string    `json:"rollback_de,omitempty"`
	RollbackID     string    `json:"rollback_id,omitempty"`
}

func (r *Record) termine() bool {
	switch r.Statut {
	case StatutTermine, StatutEchec, StatutAnnule, StatutDelai, StatutRestaure:
		return true
	}
	return false
}

func (r *Record) terminer(statut, erreur string, now time.Time) {
	r.Statut, r.Fin = statut, now
	if erreur != "" {
		r.Erreur = erreur
	}
}

type etat struct {
	chemin  string
	Records map[string]*Record `json:"records"`
	parCle  map[string]*Record
}

func chargerEtat(chemin string, now time.Time) (*etat, error) {
	e := &etat{chemin: chemin, Records: map[string]*Record{}, parCle: map[string]*Record{}}
	if chemin == "" {
		return e, nil
	}
	b, err := os.ReadFile(chemin)
	if errors.Is(err, os.ErrNotExist) {
		return e, nil
	}
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(b, e); err != nil {
		return nil, errors.New("fichier d'état illisible: " + err.Error())
	}
	if e.Records == nil {
		e.Records = map[string]*Record{}
	}
	for _, r := range e.Records {
		if r.CleHash != "" {
			e.parCle[r.CleHash] = r
		}
	}
	e.purger(now)
	return e, nil
}

func (e *etat) ajouter(r *Record) {
	e.Records[r.ID] = r
	if r.CleHash != "" {
		e.parCle[r.CleHash] = r
	}
	e.sauver()
}

func (e *etat) purger(now time.Time) {
	for id, r := range e.Records {
		if now.Sub(r.Debut) > retentionEtat {
			delete(e.Records, id)
			delete(e.parCle, r.CleHash)
		}
	}
}

// actif renvoie un déploiement non terminé de la ressource (verrou). Un enregistrement dépassant ses délais
// ne bloque plus : un plantage ne verrouille jamais la ressource.
func (e *etat) actif(alias string, now time.Time, res *config.Ressource) *Record {
	max := time.Duration(res.DelaiDeploiement+res.DelaiSante)*time.Second + margeVerrou
	for _, r := range e.Records {
		if r.Alias == alias && !r.termine() && now.Sub(r.Debut) < max {
			return r
		}
	}
	return nil
}

// sauver écrit atomiquement ; l'appelant détient le verrou. Une erreur d'écriture n'interrompt pas le service.
func (e *etat) sauver() {
	if e.chemin == "" {
		return
	}
	b, err := json.Marshal(e)
	if err != nil {
		return
	}
	tmp := filepath.Join(filepath.Dir(e.chemin), ".etat.tmp")
	if os.WriteFile(tmp, b, 0o600) == nil {
		os.Rename(tmp, e.chemin)
	}
}
