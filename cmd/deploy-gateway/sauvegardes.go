package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/syncsauv"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

// parserArgs accepte les options avant ou après l'argument positionnel (jobs.yaml).
func parserArgs(fs *flag.FlagSet, args []string) ([]string, error) {
	var pos []string
	for len(args) > 0 {
		if err := fs.Parse(args); err != nil {
			return nil, err
		}
		args = fs.Args()
		if len(args) > 0 {
			pos = append(pos, args[0])
			args = args[1:]
		}
	}
	return pos, nil
}

// analyserJobs charge jobs.yaml et l'analyse contre le dépôt.
func analyserJobs(jobsYAML, depot string, secrets bool) (*sauvegardes.Fichier, *sauvegardes.Resultat, string, error) {
	f, err := sauvegardes.Charger(jobsYAML)
	if err != nil {
		return nil, nil, "", err
	}
	verrouChemin := filepath.Join(filepath.Dir(jobsYAML), sauvegardes.NomVerrou)
	verrou, err := sauvegardes.ChargerVerrou(verrouChemin)
	if err != nil {
		return nil, nil, "", err
	}
	r := sauvegardes.Analyser(f, sauvegardes.Options{Depot: depot, Verrou: verrou, VerifierSecrets: secrets})
	sauvegardes.ControlerBackupsMD(r, f, depot)
	return f, r, verrouChemin, nil
}

func afficherDiagnostics(w io.Writer, r *sauvegardes.Resultat) {
	for _, d := range r.Diagnostics {
		fmt.Fprintln(w, "  "+d.String())
	}
}

// cmdValiderSauvegardes : valider-sauvegardes <jobs.yaml> --depot <chemin cloud-infra> [--secrets] [--generer]
func cmdValiderSauvegardes(args []string) error {
	fs := flag.NewFlagSet("valider-sauvegardes", flag.ContinueOnError)
	depot := fs.String("depot", "", "chemin du dépôt cloud-infra (contient src/)")
	secrets := fs.Bool("secrets", false, "exige la présence des variables d'environnement secrètes")
	planOut := fs.String("plan", "", "écrit le plan résolu (JSON, sans secret) dans ce fichier")
	generer := fs.Bool("generer", false, "écrit jobs.lock.yaml et le serve.json des passerelles (si la validation réussit)")
	pos, err := parserArgs(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 || *depot == "" {
		return errors.New("usage: deploy-gateway valider-sauvegardes <jobs.yaml> --depot <cloud-infra> [--secrets] [--generer]")
	}
	_, r, verrou, err := analyserJobs(pos[0], *depot, *secrets)
	if err != nil {
		return err
	}
	afficherDiagnostics(os.Stdout, r)
	if !r.OK() {
		return fmt.Errorf("%d erreur(s) de validation", len(r.Erreurs()))
	}
	if *planOut != "" {
		b, _ := json.MarshalIndent(r.Plan, "", "  ")
		if err := os.WriteFile(*planOut, append(b, '\n'), 0o644); err != nil {
			return err
		}
	}
	fichiers, err := sauvegardes.Generer(r, *depot, verrou, *generer)
	if err != nil {
		return err
	}
	for _, g := range fichiers {
		etat := "inchangé"
		switch {
		case g.Change && *generer:
			etat = "écrit"
		case g.Change:
			etat = "à régénérer (relancer avec --generer)"
		}
		fmt.Printf("  fichier %s : %s\n", g.Chemin, etat)
	}
	fmt.Printf("OK: %d job(s) database, %d job(s) files, %d namespace(s), jobs.yaml sha256=%s\n", len(r.Plan.Jobs), len(r.Plan.Fichiers), len(r.Plan.Namespaces), r.Plan.SHA256)
	return nil
}

// cmdSyncSauvegardes : sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--dry-run=false] [--supprimer-orphelins] [--rapport fichier.json]
// Exécution locale (hors gateway) : les secrets viennent de l'environnement du processus, les URL de DATABASUS_URL et
// HC_URL (sinon déduites du dépôt). Simulation par défaut : il faut --dry-run=false pour écrire.
func cmdSyncSauvegardes(args []string) error {
	fs := flag.NewFlagSet("sync-sauvegardes", flag.ContinueOnError)
	depot := fs.String("depot", "", "chemin du dépôt cloud-infra (contient src/)")
	dry := fs.Bool("dry-run", true, "simulation : lit les deux outils sans rien écrire (défaut) ; --dry-run=false pour appliquer")
	orph := fs.Bool("supprimer-orphelins", false, "supprime les checks Healthchecks marqués cloud-infra-deployer et absents de jobs.yaml")
	rapport := fs.String("rapport", "", "écrit le rapport JSON dans ce fichier")
	pos, err := parserArgs(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 || *depot == "" {
		return errors.New("usage: deploy-gateway sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--dry-run=false] [--supprimer-orphelins] [--rapport fichier.json]")
	}
	_, r, _, err := analyserJobs(pos[0], *depot, false)
	if err != nil {
		return err
	}
	afficherDiagnostics(os.Stdout, r)
	if !r.OK() {
		return fmt.Errorf("%d erreur(s) de validation : synchronisation annulée", len(r.Erreurs()))
	}
	plan := r.Plan
	if u := os.Getenv("DATABASUS_URL"); u != "" {
		plan.DatabasusURL = u
	}
	if u := os.Getenv("HC_URL"); u != "" {
		plan.HCURL = u
	}
	if u := os.Getenv("ZEROBYTE_URL"); u != "" {
		plan.ZerobyteURL = u
	}
	plan.HCSiteURL = strings.TrimRight(os.Getenv("HC_SITE_URL"), "/")
	if (len(plan.Jobs) > 0 && plan.DatabasusURL == "") || plan.HCURL == "" {
		return errors.New("URL de Databasus ou de Healthchecks introuvable : définissez DATABASUS_URL et HC_URL")
	}
	deps := syncsauv.Dependances{Databasus: databasus.New(plan.DatabasusURL),
		HC: func(cle string) *healthchecks.Client { return healthchecks.New(plan.HCURL, cle) }}
	if len(plan.Fichiers) > 0 {
		if plan.ZerobyteURL == "" {
			return errors.New("URL de Zerobyte introuvable : définissez ZEROBYTE_URL (ou ajoutez endpoint.md à la stack Zerobyte)")
		}
		deps.Zerobyte = zerobyte.New(plan.ZerobyteURL, os.Getenv(sauvegardes.VarZerobyteAPI))
	}
	rap, err := syncsauv.Synchroniser(context.Background(), plan, deps, syncsauv.Options{DryRun: *dry, SupprimerOrphelins: *orph, Log: slog.New(slog.NewTextHandler(os.Stderr, &slog.HandlerOptions{ReplaceAttr: func(_ []string, a slog.Attr) slog.Attr {
		if a.Key == slog.TimeKey {
			return slog.Attr{}
		}
		return a
	}}))})
	if rap != nil {
		fmt.Print(rap.Texte())
		if *rapport != "" {
			b, _ := json.MarshalIndent(rap, "", "  ")
			if werr := os.WriteFile(*rapport, append(b, '\n'), 0o644); werr != nil {
				return werr
			}
		}
	}
	return err
}
