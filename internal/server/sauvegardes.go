package server

import (
	"errors"
	"net/http"

	"github.com/silvainlud/cloud-infra-deployer/internal/syncsauv"
)

// Corps maximal de POST /v1/sauvegardes/syncs : un plan de quelques dizaines de jobs.
const tailleCorpsSauvegardes = 512 << 10

func (s *Server) routesSauvegardes() {
	if s.o.Sauvegardes == nil {
		return
	}
	s.mux.HandleFunc("POST /v1/sauvegardes/syncs", s.sauvegardesSync)
	s.mux.HandleFunc("GET /v1/sauvegardes/syncs/{id}", s.sauvegardesLire)
}

func (s *Server) sauvegardesSync(w http.ResponseWriter, r *http.Request) {
	cl := s.autoriserVoletNomme(w, r, s.o.Sauvegardes.Cfg.Autoriser, "sauvegardes")
	if cl == nil {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, tailleCorpsSauvegardes)
	var d syncsauv.Demande
	if err := decoder(r, &d); err != nil {
		s.audit(r, cl, "sauvegardes", "", "refus", 400, "corps invalide")
		erreur(w, 400, "requete_invalide", "corps JSON invalide")
		return
	}
	op, err := s.o.Sauvegardes.Lancer(d)
	var occ *syncsauv.ErrOccupe
	var rq *syncsauv.ErrRequete
	switch {
	case errors.As(err, &occ):
		w.Header().Set("Retry-After", "30")
		s.audit(r, cl, "sauvegardes", "", "refus", 409, "opération en cours : "+occ.Actif)
		ecrire(w, 409, map[string]string{"code": "conflit", "message": "une synchronisation est déjà en cours", "actif": occ.Actif, "etat": syncsauv.EtatEnCours})
		return
	case errors.As(err, &rq):
		s.audit(r, cl, "sauvegardes", "", "refus", 400, rq.Msg)
		erreur(w, 400, "requete_invalide", rq.Msg)
		return
	case err != nil:
		s.audit(r, cl, "sauvegardes", "", "echec", 500, err.Error())
		erreur(w, 500, "erreur_interne", "erreur interne")
		return
	}
	s.audit(r, cl, "sauvegardes", "", "accepte", 202, "synchronisation", "id", op.ID, "commit", d.Commit, "dry_run", op.DryRun, "jobs", len(d.Plan.Jobs), "jobs_sha256", d.Plan.SHA256)
	ecrire(w, 202, map[string]any{"id": op.ID, "etat": op.Etat, "dry_run": op.DryRun})
}

func (s *Server) sauvegardesLire(w http.ResponseWriter, r *http.Request) {
	if cl := s.autoriserVoletNomme(w, r, s.o.Sauvegardes.Cfg.Autoriser, "sauvegardes"); cl == nil {
		return
	}
	op, ok := s.o.Sauvegardes.Lire(r.PathValue("id"))
	if !ok {
		erreur(w, 404, "introuvable", "opération inconnue")
		return
	}
	ecrire(w, 200, op)
}
