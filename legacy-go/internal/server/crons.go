package server

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/authz"
	"github.com/silvainlud/cloud-infra-deployer/internal/synccrons"
)

// Corps maximal de POST /v1/crons/syncs : un plan de crons (200 au plus).
const tailleCorpsCrons = 64 << 10

func (s *Server) routesCrons() {
	if s.o.Crons == nil {
		return
	}
	s.mux.HandleFunc("POST /v1/crons/syncs", s.cronsSync)
	s.mux.HandleFunc("GET /v1/crons/syncs/{id}", s.cronsLire)
}

func (s *Server) cronsSync(w http.ResponseWriter, r *http.Request) {
	cl := s.authentifier(w, r)
	if cl == nil {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, tailleCorpsCrons)
	corps, err := io.ReadAll(r.Body)
	if err != nil {
		var tl *http.MaxBytesError
		if errors.As(err, &tl) {
			s.o.Log.Error("❌ corps de la requête de synchronisation des crons trop volumineux", "limite_octets", tl.Limit, "chemin", r.URL.Path)
			s.audit(r, cl, "crons", "", "refus", 413, "corps trop volumineux")
			erreur(w, 413, "corps_trop_volumineux", fmt.Sprintf("corps trop volumineux (limite %d octets)", tl.Limit))
			return
		}
		s.audit(r, cl, "crons", "", "refus", 400, "corps illisible")
		erreur(w, 400, "requete_invalide", "corps illisible")
		return
	}
	var d synccrons.Demande
	if err := decoderStrict(corps, &d); err != nil {
		// Champ inconnu : action et gateway ne sont pas de la même version ; le plan est de toute façon revalidé champ par champ.
		if !strings.Contains(err.Error(), "unknown field") {
			s.o.Log.Error("❌ corps de la requête de synchronisation des crons refusé", "erreur", err.Error(), "taille_octets", len(corps), "version_gateway", s.o.Version)
			s.audit(r, cl, "crons", "", "refus", 400, "corps invalide")
			erreur(w, 400, "requete_invalide", "corps JSON invalide : "+causeDecodage(err))
			return
		}
		d = synccrons.Demande{}
		if e2 := json.Unmarshal(corps, &d); e2 != nil {
			s.audit(r, cl, "crons", "", "refus", 400, "corps invalide")
			erreur(w, 400, "requete_invalide", "corps JSON invalide : "+causeDecodage(e2))
			return
		}
		s.o.Log.Warn("⚠️ champs inconnus ignorés dans le plan des crons : versions action/gateway différentes ?", "champs", strings.Join(champsInconnus(corps, d), ", "), "version_gateway", s.o.Version)
	}
	if d.Plan == nil || d.Plan.Ressource == "" {
		s.audit(r, cl, "crons", "", "refus", 400, "plan absent")
		erreur(w, 400, "requete_invalide", "plan absent ou sans ressource")
		return
	}
	alias := d.Plan.Ressource
	if _, raison, err := authz.AutoriserCrons(s.o.Cfg, cl, alias); err != nil {
		s.audit(r, cl, alias, "", "refus", 403, raison)
		erreur(w, 403, "non_autorise", "non autorisé")
		return
	}
	if retry := s.rl.autoriser(s.o.Now(), "depot:"+cl.Repository, s.o.LimiteDepot, "ressource:crons:"+alias, s.o.LimiteRessource); retry > 0 {
		w.Header().Set("Retry-After", strconv.Itoa(retry))
		s.audit(r, cl, alias, "", "refus", 429, "limite de débit")
		erreur(w, 429, "trop_de_requetes", "limite de débit atteinte")
		return
	}
	op, err := s.o.Crons.Lancer(cl.Repository, d)
	var occ *synccrons.ErrOccupe
	var rq *synccrons.ErrRequete
	switch {
	case errors.As(err, &occ):
		w.Header().Set("Retry-After", "30")
		s.audit(r, cl, alias, "", "refus", 409, "opération en cours : "+occ.Actif)
		ecrire(w, 409, map[string]string{"code": "conflit", "message": "une synchronisation est déjà en cours pour cette ressource", "actif": occ.Actif, "etat": synccrons.EtatEnCours})
		return
	case errors.As(err, &rq):
		s.audit(r, cl, alias, "", "refus", 400, rq.Msg)
		erreur(w, 400, "requete_invalide", rq.Msg)
		return
	case err != nil:
		s.audit(r, cl, alias, "", "echec", 500, err.Error())
		erreur(w, 500, "erreur_interne", "erreur interne")
		return
	}
	// L'audit ne porte ni URL de ping ni contenu du plan : dépôt, ref, acteur (ajoutés par audit), alias, nombre de crons, empreinte.
	s.audit(r, cl, alias, "", "accepte", 202, "synchronisation des crons", "id", op.ID, "commit", d.Commit, "dry_run", op.DryRun, "crons", len(d.Plan.Crons), "plan_sha256", d.Plan.SHA256)
	ecrire(w, 202, map[string]any{"id": op.ID, "etat": op.Etat, "dry_run": op.DryRun})
}

func (s *Server) cronsLire(w http.ResponseWriter, r *http.Request) {
	cl := s.authentifier(w, r)
	if cl == nil {
		return
	}
	// Seul le dépôt qui a lancé la synchronisation la relit (elle contient les URL de ping) ; sinon « inconnue », sans distinction.
	op, ok := s.o.Crons.Lire(r.PathValue("id"), cl.Repository)
	if !ok {
		s.audit(r, cl, "crons", "", "refus", 404, "opération inconnue ou d'un autre dépôt")
		erreur(w, 404, "introuvable", "opération inconnue")
		return
	}
	if _, raison, err := authz.AutoriserCrons(s.o.Cfg, cl, op.Ressource); err != nil {
		s.audit(r, cl, op.Ressource, "", "refus", 403, raison)
		erreur(w, 403, "non_autorise", "non autorisé")
		return
	}
	ecrire(w, 200, op)
}
