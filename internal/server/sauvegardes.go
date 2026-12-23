package server

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"sort"
	"strings"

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
	corps, err := io.ReadAll(r.Body)
	if err != nil {
		var tl *http.MaxBytesError
		if errors.As(err, &tl) {
			s.o.Log.Error("❌ corps de la requête de synchronisation trop volumineux", "limite_octets", tl.Limit, "taille_annoncee_octets", r.ContentLength, "chemin", r.URL.Path)
			s.audit(r, cl, "sauvegardes", "", "refus", 413, "corps trop volumineux")
			erreur(w, 413, "corps_trop_volumineux", fmt.Sprintf("corps trop volumineux (%d octets annoncés, limite %d octets)", r.ContentLength, tl.Limit))
			return
		}
		s.o.Log.Error("❌ lecture du corps de la requête de synchronisation impossible", "erreur", err.Error())
		s.audit(r, cl, "sauvegardes", "", "refus", 400, "corps illisible")
		erreur(w, 400, "requete_invalide", "corps illisible")
		return
	}
	var d syncsauv.Demande
	if err := decoderStrict(corps, &d); err != nil {
		// Champ inconnu : action et gateway ne sont pas de la même version. Le plan est de toute façon revalidé champ par champ
		// (Controler) : on ignore les champs inconnus, avec avertissement dans les journaux, au lieu de refuser toute la synchronisation.
		if !strings.Contains(err.Error(), "unknown field") {
			s.o.Log.Error("❌ corps de la requête de synchronisation refusé", "erreur", err.Error(), "taille_octets", len(corps), "version_gateway", s.o.Version)
			s.audit(r, cl, "sauvegardes", "", "refus", 400, "corps invalide")
			erreur(w, 400, "requete_invalide", "corps JSON invalide : "+causeDecodage(err))
			return
		}
		d = syncsauv.Demande{}
		if e2 := json.Unmarshal(corps, &d); e2 != nil {
			s.o.Log.Error("❌ corps de la requête de synchronisation refusé", "erreur", e2.Error(), "taille_octets", len(corps), "version_gateway", s.o.Version)
			s.audit(r, cl, "sauvegardes", "", "refus", 400, "corps invalide")
			erreur(w, 400, "requete_invalide", "corps JSON invalide : "+causeDecodage(e2))
			return
		}
		ignores := champsInconnus(corps, d)
		s.o.Log.Warn("⚠️ champs inconnus ignorés dans le plan (inconnus de cette gateway, ou à valeur vide) : versions action/gateway différentes ? mettez la gateway à jour", "champs", strings.Join(ignores, ", "),
			"erreur_stricte", err.Error(), "version_gateway", s.o.Version)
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

// decoderStrict : JSON strict (champs inconnus refusés, rien après la valeur).
func decoderStrict(corps []byte, v any) error {
	d := json.NewDecoder(bytes.NewReader(corps))
	d.DisallowUnknownFields()
	if err := d.Decode(v); err != nil {
		return err
	}
	if d.More() {
		return errors.New("données après le JSON")
	}
	return nil
}

// causeDecodage résume l'erreur de décodage pour l'appelant : nom du champ ou position, jamais de valeur.
func causeDecodage(err error) string {
	var ue *json.UnmarshalTypeError
	var se *json.SyntaxError
	switch {
	case errors.As(err, &ue):
		return fmt.Sprintf("type inattendu pour le champ %q (attendu %s)", ue.Field, ue.Type)
	case errors.As(err, &se):
		return fmt.Sprintf("syntaxe invalide à l'octet %d", se.Offset)
	}
	return "voir les logs de la gateway"
}

// champsInconnus liste les chemins présents dans le corps reçu mais absents de ce que la gateway a décodé (versions différentes).
func champsInconnus(corps []byte, decode any) []string {
	var recu, connu any
	if json.Unmarshal(corps, &recu) != nil {
		return nil
	}
	b, _ := json.Marshal(decode)
	if json.Unmarshal(b, &connu) != nil {
		return nil
	}
	var out []string
	var marche func(chemin string, a, b any)
	marche = func(chemin string, a, b any) {
		switch x := a.(type) {
		case map[string]any:
			y, _ := b.(map[string]any)
			for k, v := range x {
				if w, ok := y[k]; ok {
					marche(chemin+"."+k, v, w)
				} else {
					out = append(out, strings.TrimPrefix(chemin+"."+k, "."))
				}
			}
		case []any:
			y, _ := b.([]any)
			for i, v := range x {
				if i < len(y) {
					marche(chemin+"[]", v, y[i])
				}
			}
		}
	}
	marche("", recu, connu)
	sort.Strings(out)
	// un champ présent dans plusieurs éléments d'un tableau n'est cité qu'une fois
	uniques := out[:0]
	for i, c := range out {
		if i == 0 || c != out[i-1] {
			uniques = append(uniques, c)
		}
	}
	return uniques
}
