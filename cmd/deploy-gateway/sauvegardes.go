package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"

	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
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
	fmt.Printf("OK: %d job(s), %d namespace(s), jobs.yaml sha256=%s\n", len(r.Plan.Jobs), len(r.Plan.Namespaces), r.Plan.SHA256)
	return nil
}
