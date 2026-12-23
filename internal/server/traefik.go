package server

import (
	"errors"
	"net/http"
	"strconv"

	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/traefik"
)

// Corps maximal des routes /v1/traefik/* : un lot de 256 Ko encodé en base64 dans du JSON.
const tailleCorpsTraefik = 512 << 10

func (s *Server) routesTraefik() {
	if s.o.Traefik == nil {
		return
	}
	s.mux.HandleFunc("POST /v1/traefik/syncs", s.traefikSync)
	s.mux.HandleFunc("GET /v1/traefik/syncs/{id}", s.traefikLire)
	s.mux.HandleFunc("POST /v1/traefik/restaurations", s.traefikRestaurer)
	s.mux.HandleFunc("GET /v1/traefik/etat", s.traefikEtat)
	s.mux.HandleFunc("POST /v1/traefik/proxy", s.traefikProxy)
	s.mux.HandleFunc("GET /v1/traefik/proxy/{id}", s.traefikProxyLire)
}

// autoriserTraefik : OIDC valide + claims épinglés de traefik.yaml. Toute erreur renvoie la même réponse.
func (s *Server) autoriserTraefik(w http.ResponseWriter, r *http.Request) *oidc.Claims {
	return s.autoriserVolet(w, r, s.o.Traefik.Cfg.Autoriser)
}

// autoriserVolet : même contrôle pour les deux volets (fichiers dynamiques, compose du proxy), avec leurs claims propres.
func (s *Server) autoriserVolet(w http.ResponseWriter, r *http.Request, regle func(*oidc.Claims) (string, error)) *oidc.Claims {
	return s.autoriserVoletNomme(w, r, regle, "traefik")
}

// autoriserVoletNomme : le nom du volet sert au journal d'audit et à la clé de limitation de débit.
func (s *Server) autoriserVoletNomme(w http.ResponseWriter, r *http.Request, regle func(*oidc.Claims) (string, error), volet string) *oidc.Claims {
	cl := s.authentifier(w, r)
	if cl == nil {
		return nil
	}
	if raison, err := regle(cl); err != nil {
		s.audit(r, cl, volet, "", "refus", 403, raison)
		erreur(w, 403, "non_autorise", "non autorisé")
		return nil
	}
	if retry := s.rl.autoriser(s.o.Now(), "depot:"+cl.Repository, s.o.LimiteDepot, "ressource:"+volet, s.o.LimiteRessource); retry > 0 {
		w.Header().Set("Retry-After", strconv.Itoa(retry))
		s.audit(r, cl, volet, "", "refus", 429, "limite de débit")
		erreur(w, 429, "trop_de_requetes", "limite de débit atteinte")
		return nil
	}
	return cl
}

func (s *Server) erreurTraefik(w http.ResponseWriter, r *http.Request, cl *oidc.Claims, err error) {
	var occ *traefik.ErrOccupe
	var rq *traefik.ErrRequete
	switch {
	case errors.As(err, &occ):
		w.Header().Set("Retry-After", "30")
		s.audit(r, cl, "traefik", "", "refus", 409, "opération en cours : "+occ.Actif)
		ecrire(w, 409, map[string]string{"code": "conflit", "message": "une opération est déjà en cours", "actif": occ.Actif, "etat": traefik.EtatEnCours})
	case errors.As(err, &rq):
		s.audit(r, cl, "traefik", "", "refus", 400, rq.Msg)
		erreur(w, 400, "requete_invalide", rq.Msg)
	default:
		s.audit(r, cl, "traefik", "", "echec", 500, err.Error())
		erreur(w, 500, "erreur_interne", "erreur interne")
	}
}

func (s *Server) traefikSync(w http.ResponseWriter, r *http.Request) {
	cl := s.autoriserTraefik(w, r)
	if cl == nil {
		return
	}
	var d traefik.Demande
	if err := decoder(r, &d); err != nil {
		s.journaliserCorps(r, err)
		s.audit(r, cl, "traefik", "", "refus", 400, "corps invalide")
		erreur(w, 400, "requete_invalide", "corps JSON invalide")
		return
	}
	op, rejeu, err := s.o.Traefik.Synchroniser(d)
	if err != nil {
		s.erreurTraefik(w, r, cl, err)
		return
	}
	code := 202
	if rejeu {
		code = 200
	}
	s.audit(r, cl, "traefik", "", "accepte", code, "synchronisation", "id", op.ID, "commit", d.Commit)
	ecrire(w, code, map[string]string{"id": op.ID, "etat": op.Etat})
}

func (s *Server) traefikLire(w http.ResponseWriter, r *http.Request) {
	cl := s.autoriserTraefik(w, r)
	if cl == nil {
		return
	}
	op, ok := s.o.Traefik.Lire(r.PathValue("id"))
	if !ok {
		erreur(w, 404, "introuvable", "opération inconnue")
		return
	}
	ecrire(w, 200, op)
}

type demandeRestauration struct {
	Cible  string `json:"cible"`
	Entree string `json:"entree"`
}

func (s *Server) traefikRestaurer(w http.ResponseWriter, r *http.Request) {
	cl := s.autoriserTraefik(w, r)
	if cl == nil {
		return
	}
	var d demandeRestauration
	if err := decoder(r, &d); err != nil || d.Cible == "" || d.Entree == "" {
		s.journaliserCorps(r, err)
		s.audit(r, cl, "traefik", "", "refus", 400, "corps invalide")
		erreur(w, 400, "requete_invalide", "corps JSON invalide ou champ manquant")
		return
	}
	op, err := s.o.Traefik.Restaurer(d.Cible, d.Entree)
	if err != nil {
		s.erreurTraefik(w, r, cl, err)
		return
	}
	s.audit(r, cl, "traefik", "", "accepte", 202, "restauration", "id", op.ID, "cible", d.Cible, "entree", d.Entree)
	ecrire(w, 202, map[string]string{"id": op.ID, "etat": op.Etat})
}

func (s *Server) traefikEtat(w http.ResponseWriter, r *http.Request) {
	if cl := s.autoriserTraefik(w, r); cl == nil {
		return
	}
	ecrire(w, 200, s.o.Traefik.EtatVerrou())
}

func (s *Server) traefikProxy(w http.ResponseWriter, r *http.Request) {
	cl := s.autoriserVolet(w, r, s.o.Traefik.Cfg.AutoriserProxy)
	if cl == nil {
		return
	}
	var d traefik.DemandeProxy
	if err := decoder(r, &d); err != nil {
		s.journaliserCorps(r, err)
		s.audit(r, cl, "traefik-proxy", "", "refus", 400, "corps invalide")
		erreur(w, 400, "requete_invalide", "corps JSON invalide")
		return
	}
	op, err := s.o.Traefik.MettreAJourProxy(d)
	if err != nil {
		s.erreurTraefik(w, r, cl, err)
		return
	}
	s.audit(r, cl, "traefik-proxy", "", "accepte", 202, "mise à jour du proxy", "id", op.ID, "commit", d.Commit)
	ecrire(w, 202, map[string]string{"id": op.ID, "etat": op.Etat})
}

func (s *Server) traefikProxyLire(w http.ResponseWriter, r *http.Request) {
	if cl := s.autoriserVolet(w, r, s.o.Traefik.Cfg.AutoriserProxy); cl == nil {
		return
	}
	op, ok := s.o.Traefik.Lire(r.PathValue("id"))
	if !ok || op.Type != "proxy" {
		erreur(w, 404, "introuvable", "opération inconnue")
		return
	}
	ecrire(w, 200, op)
}
