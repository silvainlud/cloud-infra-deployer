package server

import (
	"context"
	"net/http"
	"strings"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/authz"
	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
)

type vue struct {
	ID         string `json:"id"`
	Ressource  string `json:"ressource"`
	Statut     string `json:"statut"`
	Sante      string `json:"sante"`
	Commit     string `json:"commit"`
	DureeS     int    `json:"duree_s"`
	URLCoolify string `json:"url_coolify"`
	Erreur     string `json:"erreur"`
	RollbackID string `json:"rollback_id,omitempty"`
}

func (s *Server) vue(rec Record) vue {
	fin := rec.Fin
	if fin.IsZero() {
		fin = s.o.Now()
	}
	return vue{ID: rec.ID, Ressource: rec.Alias, Statut: rec.Statut, Sante: rec.Sante, Commit: rec.Commit,
		DureeS: int(fin.Sub(rec.Debut).Seconds()), Erreur: rec.Erreur, RollbackID: rec.RollbackID}
}

// retrouver applique authentification, appartenance au dépôt appelant et liste blanche.
func (s *Server) retrouver(w http.ResponseWriter, r *http.Request) (*oidc.Claims, *Record, *config.Ressource) {
	cl := s.authentifier(w, r)
	if cl == nil {
		return nil, nil, nil
	}
	id := r.PathValue("id")
	s.mu.Lock()
	rec := s.st.Records[id]
	s.mu.Unlock()
	if rec == nil || !strings.EqualFold(rec.Depot, cl.Repository) {
		s.audit(r, cl, "", "", "refus", 404, "déploiement inconnu", "id", id)
		erreur(w, 404, "introuvable", "déploiement introuvable")
		return nil, nil, nil
	}
	res, err := authz.Autoriser(s.o.Cfg, cl, rec.Alias)
	if err != nil {
		s.audit(r, cl, rec.Alias, "", "refus", 403, "non autorisé", "id", id)
		erreur(w, 403, "non_autorise", "non autorisé")
		return nil, nil, nil
	}
	return cl, rec, res
}

func (s *Server) lire(w http.ResponseWriter, r *http.Request) {
	cl, rec, res := s.retrouver(w, r)
	if rec == nil {
		return
	}
	cp, err := s.rafraichir(r.Context(), rec, res)
	if err != nil {
		s.audit(r, cl, rec.Alias, res.Variable.Nom, "echec", 502, err.Error(), "id", rec.ID)
		erreur(w, 502, "coolify_indisponible", "Coolify indisponible")
		return
	}
	ecrire(w, 200, s.vue(cp))
}

// rafraichir interroge Coolify (hors verrou) et met à jour l'enregistrement tant qu'il n'est pas terminal.
func (s *Server) rafraichir(ctx context.Context, rec *Record, res *config.Ressource) (Record, error) {
	s.mu.Lock()
	cp := *rec
	s.mu.Unlock()
	if cp.termine() || cp.DeployUUID == "" {
		return cp, nil
	}
	c := s.o.Coolify[res.Serveur]
	e, err := c.Deploiement(ctx, cp.DeployUUID)
	if err != nil {
		return cp, err
	}
	now := s.o.Now()
	cp.Commit = e.Commit
	switch e.Statut {
	case "queued":
		cp.Statut = StatutAttente
	case "in_progress":
		cp.Statut = StatutCours
	case "failed":
		cp.terminer(StatutEchec, "le déploiement Coolify a échoué", now)
	case "cancelled-by-user", "cancelled":
		cp.terminer(StatutAnnule, "déploiement annulé", now)
	case "finished":
		sante, err := c.Sante(ctx, res.UUID)
		if err != nil {
			return cp, err
		}
		cp.Sante = sante
		if cp.FinCoolify.IsZero() {
			cp.FinCoolify = now
		}
		if sante == santeOK {
			cp.terminer(StatutTermine, "", now)
		} else if now.Sub(cp.FinCoolify) > time.Duration(res.DelaiSante)*time.Second {
			cp.terminer(StatutDelai, "délai de santé dépassé", now)
		} else {
			cp.Statut = StatutCours
		}
	default:
		cp.Statut = StatutCours
	}
	if !cp.termine() && now.Sub(cp.Debut) > time.Duration(res.DelaiDeploiement)*time.Second {
		cp.terminer(StatutDelai, "délai de déploiement dépassé", now)
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if !rec.termine() {
		rec.Statut, rec.Sante, rec.Commit, rec.FinCoolify, rec.Fin, rec.Erreur = cp.Statut, cp.Sante, cp.Commit, cp.FinCoolify, cp.Fin, cp.Erreur
		if rec.Statut == StatutTermine && rec.RollbackDe != "" {
			if parent := s.st.Records[rec.RollbackDe]; parent != nil {
				parent.Statut = StatutRestaure
			}
		}
		s.st.sauver()
	}
	return *rec, nil
}

func (s *Server) rollback(w http.ResponseWriter, r *http.Request) {
	cl, rec, res := s.retrouver(w, r)
	if rec == nil {
		return
	}
	refus := func(code int, id, msg, detail string) {
		s.audit(r, cl, rec.Alias, res.Variable.Nom, "refus", code, detail, "id", rec.ID)
		erreur(w, code, id, msg)
	}
	if !res.Variable.Rollback {
		refus(409, "conflit", "rollback non autorisé pour cette variable", "rollback interdit")
		return
	}
	if _, err := s.rafraichir(r.Context(), rec, res); err != nil {
		refus(502, "coolify_indisponible", "Coolify indisponible", err.Error())
		return
	}
	now := s.o.Now()
	s.mu.Lock()
	switch {
	case rec.RollbackID != "":
		child := s.st.Records[rec.RollbackID]
		s.mu.Unlock()
		if child == nil {
			refus(409, "conflit", "rollback déjà demandé", "rollback orphelin")
			return
		}
		s.audit(r, cl, rec.Alias, res.Variable.Nom, "rejeu", 200, "rollback déjà demandé", "id", child.ID)
		ecrire(w, 200, vueInitiale{ID: child.ID, Statut: child.Statut, Deploiement: child.DeployUUID})
		return
	case rec.RollbackDe != "":
		s.mu.Unlock()
		refus(409, "conflit", "un rollback ne peut pas être annulé", "rollback de rollback")
		return
	case !rec.AncienneConnue:
		s.mu.Unlock()
		refus(409, "conflit", "aucune ancienne valeur mémorisée : rollback impossible", "ancienne valeur absente")
		return
	case !rec.termine():
		s.mu.Unlock()
		refus(409, "conflit", "le déploiement est encore en cours", "déploiement actif")
		return
	}
	if s.st.actif(rec.Alias, now, res) != nil {
		s.mu.Unlock()
		refus(409, "conflit", "un déploiement est déjà en cours sur cette ressource", "verrou")
		return
	}
	if retry := s.rl.autoriser(now, "depot:"+cl.Repository, s.o.LimiteDepot, "ressource:"+rec.Alias, s.o.LimiteRessource); retry > 0 {
		s.mu.Unlock()
		w.Header().Set("Retry-After", itoa(retry))
		refus(429, "trop_de_requetes", "limite de débit atteinte", "limite de débit")
		return
	}
	child := &Record{ID: nouvelID(), Alias: rec.Alias, Depot: rec.Depot, Ref: cl.Ref, Env: cl.Environment, Acteur: cl.Actor,
		Valeur: rec.AncienneValeur, Statut: StatutAttente, Debut: now, RollbackDe: rec.ID}
	rec.RollbackID = child.ID
	s.st.ajouter(child)
	s.mu.Unlock()

	if err := s.lancer(r.Context(), child, res, child.Valeur); err != nil {
		s.finir(child, StatutEchec, "rollback non lancé")
		s.mu.Lock()
		rec.RollbackID = ""
		s.st.sauver()
		s.mu.Unlock()
		refus(502, "coolify_indisponible", "Coolify indisponible ou a refusé la requête", err.Error())
		return
	}
	s.mu.Lock()
	child.Reponse = s.reponseInitiale(child)
	s.st.sauver()
	s.mu.Unlock()
	s.audit(r, cl, rec.Alias, res.Variable.Nom, "accepte", 202, "rollback déclenché", "id", child.ID, "valeur", child.Valeur)
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(202)
	w.Write(child.Reponse)
}
