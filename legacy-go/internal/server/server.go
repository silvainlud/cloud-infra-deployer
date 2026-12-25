// Package server implémente l'API HTTP du proxy (contrat du §6 de la spécification).
package server

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/authz"
	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/synccrons"
	"github.com/silvainlud/cloud-infra-deployer/internal/syncsauv"
	"github.com/silvainlud/cloud-infra-deployer/internal/traefik"
)

const (
	tailleCorpsMax = 8 << 10
	retentionEtat  = 24 * time.Hour
	margeVerrou    = 60 * time.Second
	santeOK        = "running:healthy"
	StatutAttente  = "en_attente"
	StatutCours    = "en_cours"
	StatutTermine  = "termine"
	StatutEchec    = "echec"
	StatutAnnule   = "annule"
	StatutDelai    = "delai_depasse"
	StatutRestaure = "restaure"
)

var reCle = regexp.MustCompile(`^[A-Za-z0-9._:-]{1,128}$`)

// Authenticator vérifie un jeton OIDC (implémenté par *oidc.Verifier).
type Authenticator interface {
	Verify(ctx context.Context, token string) (*oidc.Claims, error)
}

// Coolify est la surface minimale utilisée (implémentée par *coolify.Client).
type Coolify interface {
	GetEnv(ctx context.Context, uuid, nom string) (string, bool, error)
	SetEnv(ctx context.Context, uuid, nom, valeur string, existe bool) error
	Deploy(ctx context.Context, uuid string) (string, error)
	Deploiement(ctx context.Context, deployUUID string) (coolify.EtatDeploiement, error)
	Sante(ctx context.Context, uuid string) (string, error)
}

type Options struct {
	Cfg     *config.Config
	Auth    Authenticator
	Coolify map[string]Coolify // par nom de serveur du fichier (ex. project)
	Now     func() time.Time
	Etat    string // chemin du fichier d'état ; vide = mémoire seule
	Log     *slog.Logger
	// Version : version publiée du binaire, exposée par /healthz (confirme un redéploiement automatique). Vide = omise.
	Version string
	// Limites de débit par minute (0 = valeurs par défaut).
	LimiteDepot, LimiteRessource int
	// DelaiInconnu : durée après la fin du déploiement Coolify au-delà de laquelle « running:starting » / « running:unknown »
	// vaut succès (le healthcheck de l'action confirme ensuite). 0 = 30 s.
	DelaiInconnu time.Duration
	// Traefik active la synchronisation de la configuration dynamique (routes /v1/traefik/*) ; nil = désactivée.
	Traefik *traefik.Manager
	// Sauvegardes active la synchronisation Databasus + Healthchecks.io (routes /v1/sauvegardes/*) ; nil = désactivée.
	Sauvegardes *syncsauv.Manager
	// Crons active la synchronisation des crons Healthchecks (routes /v1/crons/*) ; nil = désactivée.
	Crons *synccrons.Manager
}

type Server struct {
	o   Options
	mux *http.ServeMux
	mu  sync.Mutex
	st  *etat
	rl  *limiteur
}

func New(o Options) (*Server, error) {
	if o.Cfg == nil || o.Auth == nil {
		return nil, errors.New("configuration et authentification requises")
	}
	for nom := range o.Cfg.Serveurs {
		if o.Cfg.ServeurUtilise(nom) && o.Coolify[nom] == nil {
			return nil, errors.New("client Coolify manquant pour le serveur " + nom)
		}
	}
	if o.Now == nil {
		o.Now = time.Now
	}
	if o.Log == nil {
		o.Log = slog.New(slog.NewJSONHandler(io.Discard, nil))
	}
	if o.DelaiInconnu == 0 {
		o.DelaiInconnu = 30 * time.Second
	}
	if o.LimiteDepot == 0 {
		o.LimiteDepot = 20
	}
	if o.LimiteRessource == 0 {
		o.LimiteRessource = 10
	}
	st, err := chargerEtat(o.Etat, o.Now())
	if err != nil {
		return nil, err
	}
	s := &Server{o: o, st: st, rl: newLimiteur()}
	s.mux = http.NewServeMux()
	s.mux.HandleFunc("GET /healthz", s.healthz)
	s.mux.HandleFunc("POST /v1/deployments", s.creer)
	s.mux.HandleFunc("GET /v1/deployments/{id}", s.lire)
	s.mux.HandleFunc("POST /v1/deployments/{id}/rollback", s.rollback)
	s.routesTraefik()
	s.routesSauvegardes()
	s.routesCrons()
	return s, nil
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	limite := int64(tailleCorpsMax)
	switch {
	case strings.HasPrefix(r.URL.Path, "/v1/traefik/"):
		limite = tailleCorpsTraefik
	case strings.HasPrefix(r.URL.Path, "/v1/crons/"):
		limite = tailleCorpsCrons
	case strings.HasPrefix(r.URL.Path, "/v1/sauvegardes/"):
		// Le plan de sauvegardes (jobs, namespaces, passerelles) dépasse 8 Ko : sans cette branche, la limite globale ci-dessus
		// coupait le corps AVANT celle du handler (512 Ko) et la réponse annonçait pourtant « limite 512 Ko ».
		limite = tailleCorpsSauvegardes
	}
	r.Body = http.MaxBytesReader(w, r.Body, limite)
	w.Header().Set("Cache-Control", "no-store")
	s.mux.ServeHTTP(w, r)
}

// ---- réponses ----

func ecrire(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	json.NewEncoder(w).Encode(v)
}

func erreur(w http.ResponseWriter, http_ int, code, msg string) {
	ecrire(w, http_, map[string]string{"code": code, "message": msg})
}

func (s *Server) healthz(w http.ResponseWriter, r *http.Request) {
	if s.o.Cfg == nil {
		erreur(w, 503, "indisponible", "non prêt")
		return
	}
	rep := map[string]string{"statut": "ok"}
	if s.o.Version != "" {
		rep["version"] = s.o.Version
	}
	ecrire(w, 200, rep)
}

// ---- authentification ----

func (s *Server) authentifier(w http.ResponseWriter, r *http.Request) *oidc.Claims {
	h := r.Header.Get("Authorization")
	tok, ok := strings.CutPrefix(h, "Bearer ")
	if !ok || strings.TrimSpace(tok) == "" {
		d := "jeton absent : en-tête Authorization manquant"
		if h != "" {
			d = "en-tête Authorization sans schéma « Bearer »"
		}
		s.audit(r, nil, "", "", "refus", 401, d)
		erreur(w, 401, "jeton_invalide", "jeton absent ou invalide")
		return nil
	}
	cl, err := s.o.Auth.Verify(r.Context(), strings.TrimSpace(tok))
	if errors.Is(err, oidc.ErrJWKS) {
		// Défaut d'infrastructure (réseau, DNS, certificats), pas du jeton : 503, réessayable par l'action.
		s.audit(r, nil, "", "", "echec", 503, err.Error())
		erreur(w, 503, "service_indisponible", "vérification du jeton momentanément indisponible")
		return nil
	}
	if err != nil {
		// La raison exacte reste dans le journal d'audit ; le client reçoit toujours la même réponse.
		s.audit(r, nil, "", "", "refus", 401, err.Error())
		erreur(w, 401, "jeton_invalide", "jeton absent ou invalide")
		return nil
	}
	return cl
}

func (s *Server) audit(r *http.Request, cl *oidc.Claims, alias, variable, decision string, code int, detail string, extra ...any) {
	a := []any{"evt", "audit", "methode", r.Method, "chemin", r.URL.Path, "alias", alias, "variable", variable,
		"decision", decision, "code", code, "detail", detail}
	if cl != nil {
		a = append(a, "depot", cl.Repository, "ref", cl.Ref, "environnement", cl.Environment, "acteur", cl.Actor)
	}
	s.o.Log.Info("audit", append(a, extra...)...)
}

// ---- POST /v1/deployments ----

type demande struct {
	Ressource      string  `json:"ressource"`
	Valeur         *string `json:"valeur"`
	CleIdempotence string  `json:"cle_idempotence"`
	Rollback       bool    `json:"rollback"`
}

// journaliserCorps écrit dans les journaux la vraie raison du refus d'un corps (champ inconnu, type, syntaxe, taille), sans valeur.
func (s *Server) journaliserCorps(r *http.Request, err error) {
	if err != nil {
		s.o.Log.Error("❌ corps de requête refusé", "chemin", r.URL.Path, "erreur", err.Error(), "version_gateway", s.o.Version)
	}
}

func decoder(r *http.Request, v any) error {
	d := json.NewDecoder(r.Body)
	d.DisallowUnknownFields()
	if err := d.Decode(v); err != nil {
		return err
	}
	if d.More() {
		return errors.New("données après le JSON")
	}
	return nil
}

func (s *Server) creer(w http.ResponseWriter, r *http.Request) {
	cl := s.authentifier(w, r)
	if cl == nil {
		return
	}
	var d demande
	if err := decoder(r, &d); err != nil || d.Ressource == "" || d.Valeur == nil || !reCle.MatchString(d.CleIdempotence) {
		s.journaliserCorps(r, err)
		s.audit(r, cl, d.Ressource, "", "refus", 400, "requête invalide")
		erreur(w, 400, "requete_invalide", "corps JSON invalide ou champ manquant")
		return
	}
	res, raison, err := authz.AutoriserDetail(s.o.Cfg, cl, d.Ressource)
	if err != nil {
		s.audit(r, cl, d.Ressource, "", "refus", 403, raison)
		erreur(w, 403, "non_autorise", "non autorisé")
		return
	}
	valeur := *d.Valeur
	if retry := s.rl.autoriser(s.o.Now(), "depot:"+cl.Repository, s.o.LimiteDepot, "ressource:"+d.Ressource, s.o.LimiteRessource); retry > 0 {
		w.Header().Set("Retry-After", strconv.Itoa(retry))
		s.audit(r, cl, d.Ressource, res.Variable.Nom, "refus", 429, "limite de débit")
		erreur(w, 429, "trop_de_requetes", "limite de débit atteinte")
		return
	}
	if !res.Variable.ValeurAcceptee(valeur) {
		s.audit(r, cl, d.Ressource, res.Variable.Nom, "refus", 422, "valeur hors regex")
		erreur(w, 422, "valeur_refusee", "valeur non conforme à la variable déclarée")
		return
	}
	if d.Rollback && !res.Variable.Rollback {
		s.audit(r, cl, d.Ressource, res.Variable.Nom, "refus", 422, "rollback non autorisé")
		erreur(w, 422, "valeur_refusee", "rollback non autorisé pour cette variable")
		return
	}

	now := s.o.Now()
	corps := hash(d.Ressource, valeur, strconv.FormatBool(d.Rollback))
	cle := hash(cl.Repository, d.CleIdempotence)

	s.mu.Lock()
	s.st.purger(now)
	if prec := s.st.parCle[cle]; prec != nil {
		defer s.mu.Unlock()
		if len(prec.Reponse) == 0 {
			s.audit(r, cl, d.Ressource, res.Variable.Nom, "refus", 409, "clé d'idempotence en cours d'initialisation")
			erreur(w, 409, "conflit", "un appel avec cette clé d'idempotence est en cours")
			return
		}
		if prec.CorpsHash != corps {
			s.audit(r, cl, d.Ressource, res.Variable.Nom, "refus", 409, "clé d'idempotence réutilisée")
			erreur(w, 409, "conflit", "clé d'idempotence déjà utilisée avec un autre corps")
			return
		}
		s.audit(r, cl, d.Ressource, res.Variable.Nom, "rejeu", 200, "idempotence", "id", prec.ID)
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(200)
		w.Write(prec.Reponse)
		return
	}
	if actif := s.st.actif(d.Ressource, now, res); actif != nil {
		s.mu.Unlock()
		s.audit(r, cl, d.Ressource, res.Variable.Nom, "refus", 409, "déploiement en cours")
		erreur(w, 409, "conflit", "un déploiement est déjà en cours sur cette ressource")
		return
	}
	rec := &Record{ID: nouvelID(), Alias: d.Ressource, Depot: cl.Repository, Ref: cl.Ref, Env: cl.Environment, Acteur: cl.Actor,
		Valeur: valeur, Statut: StatutAttente, Debut: now, CleHash: cle, CorpsHash: corps}
	s.st.ajouter(rec)
	s.mu.Unlock()

	if err := s.lancer(r.Context(), rec, res, valeur); err != nil {
		s.echecLancement(rec)
		s.journaliserCoolify(rec.ID, "lancement du déploiement", d.Ressource, err)
		s.audit(r, cl, d.Ressource, res.Variable.Nom, "echec", 502, err.Error(), "id", rec.ID)
		erreur(w, 502, "coolify_indisponible", resumeCoolify(err)+" (opération "+rec.ID+" : voir les logs de la gateway)")
		return
	}
	s.mu.Lock()
	reponse := s.reponseInitiale(rec)
	rec.Reponse = reponse
	s.st.sauver()
	s.mu.Unlock()
	s.audit(r, cl, d.Ressource, res.Variable.Nom, "accepte", 202, "déploiement déclenché", "id", rec.ID, "valeur", valeur)
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(202)
	w.Write(reponse)
}

// lancer mémorise l'ancienne valeur, écrit la variable puis déclenche le déploiement.
func (s *Server) lancer(ctx context.Context, rec *Record, res *config.Ressource, valeur string) error {
	c := s.o.Coolify[res.Serveur]
	ancienne, existe, err := c.GetEnv(ctx, res.UUID, res.Variable.Nom)
	if err != nil {
		return err
	}
	s.mu.Lock()
	if res.Variable.Rollback && existe {
		rec.AncienneValeur, rec.AncienneConnue = ancienne, true
	}
	s.mu.Unlock()
	if err := c.SetEnv(ctx, res.UUID, res.Variable.Nom, valeur, existe); err != nil {
		return err
	}
	dep, err := c.Deploy(ctx, res.UUID)
	if err != nil {
		return err
	}
	s.mu.Lock()
	rec.DeployUUID = dep
	s.mu.Unlock()
	return nil
}

type vueInitiale struct {
	ID             string  `json:"id"`
	Statut         string  `json:"statut"`
	AncienneValeur *string `json:"ancienne_valeur,omitempty"`
	Deploiement    string  `json:"deploiement_coolify"`
	URLCoolify     string  `json:"url_coolify"`
}

func (s *Server) reponseInitiale(rec *Record) []byte {
	v := vueInitiale{ID: rec.ID, Statut: StatutAttente, Deploiement: rec.DeployUUID}
	if rec.AncienneConnue {
		a := rec.AncienneValeur
		v.AncienneValeur = &a
	}
	b, _ := json.Marshal(v)
	return append(b, '\n')
}

// resumeCoolify décrit l'échec sans détail interne ni secret (code HTTP et opération).
func resumeCoolify(err error) string {
	if errors.Is(err, context.DeadlineExceeded) {
		return "délai dépassé en appelant Coolify"
	}
	var h *coolify.ErreurHTTP
	if errors.As(err, &h) {
		return fmt.Sprintf("Coolify a répondu HTTP %d", h.Code)
	}
	if errors.Is(err, coolify.ErrIndisponible) {
		return "Coolify injoignable ou en erreur 5xx"
	}
	return "Coolify a renvoyé une réponse inattendue"
}

// journaliserCoolify écrit la cause complète d'un échec d'appel à Coolify dans les journaux (⏱️ délai, ❌ sinon) ; l'appelant ne reçoit
// que resumeCoolify et l'identifiant d'opération.
func (s *Server) journaliserCoolify(id, phase, alias string, err error) {
	diag.Journaliser(s.o.Log, id, phase, alias, err)
}

// echecLancement termine l'enregistrement et libère sa clé d'idempotence : un nouvel essai avec la même clé
// doit relancer l'opération, jamais rejouer une réponse vide.
func (s *Server) echecLancement(rec *Record) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.st.parCle, rec.CleHash)
	rec.CleHash = ""
	rec.terminer(StatutEchec, "lancement échoué côté Coolify", s.o.Now())
	s.st.sauver()
}

func (s *Server) finir(rec *Record, statut, erreur string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rec.terminer(statut, erreur, s.o.Now())
	s.st.sauver()
}

func hash(parts ...string) string {
	h := sha256.New()
	for _, p := range parts {
		h.Write([]byte(strconv.Itoa(len(p)) + ":" + p))
	}
	return hex.EncodeToString(h.Sum(nil))
}

func nouvelID() string {
	b := make([]byte, 12)
	rand.Read(b)
	return "dep_" + hex.EncodeToString(b)
}
