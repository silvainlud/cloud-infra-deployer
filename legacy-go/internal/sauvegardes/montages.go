package sauvegardes

import (
	"fmt"
	"path"
	"strings"
)

// Nature d'un montage de service.
const (
	MontageBind    = "bind"    // chemin hôte absolu
	MontageRelatif = "relatif" // ./config : fichier du dépôt déployé par Coolify
	MontageNomme   = "nomme"   // volume nommé Docker
	MontageTmpfs   = "tmpfs"
)

// Montage : un montage d'un service du compose (forme courte « src:dst[:opts] » ou longue).
type Montage struct {
	Nature       string
	Hote         string // chemin hôte (bind), nom du volume (nommé) ou source relative
	Conteneur    string
	LectureSeule bool
}

// Montages liste les montages d'un service, avec les ${X} interpolées par .env et env_file de la stack. Un montage sans destination
// absolue (volume anonyme) est ignoré.
func (c *Compose) Montages(s *ServiceCompose) []Montage {
	base := c.base(s)
	interp := func(v string) string {
		r, ok := interpoler(v, base)
		if !ok {
			return v
		}
		return r
	}
	var out []Montage
	for _, v := range s.Volumes {
		switch x := v.(type) {
		case string:
			parts := strings.Split(x, ":")
			if len(parts) < 2 {
				continue
			}
			src, dst := interp(parts[0]), interp(parts[1])
			m := Montage{Hote: src, Conteneur: dst}
			for _, o := range parts[2:] {
				if o == "ro" {
					m.LectureSeule = true
				}
			}
			m.Nature = natureMontage(src)
			if strings.HasPrefix(dst, "/") {
				out = append(out, m)
			}
		case map[string]any:
			typ, _ := x["type"].(string)
			src, _ := x["source"].(string)
			dst, _ := x["target"].(string)
			ro, _ := x["read_only"].(bool)
			src, dst = interp(src), interp(dst)
			m := Montage{Hote: src, Conteneur: dst, LectureSeule: ro}
			switch typ {
			case "tmpfs":
				m.Nature = MontageTmpfs
			case "volume":
				m.Nature = MontageNomme
			default:
				m.Nature = natureMontage(src)
			}
			if strings.HasPrefix(dst, "/") {
				out = append(out, m)
			}
		}
	}
	return out
}

func natureMontage(src string) string {
	switch {
	case strings.HasPrefix(src, "/"):
		return MontageBind
	case strings.HasPrefix(src, "./"), strings.HasPrefix(src, "../"), src == ".", strings.HasPrefix(src, "~"):
		return MontageRelatif
	}
	return MontageNomme
}

// ErreurSource : cause d'un chemin de conteneur introuvable parmi les montages (message à destination de l'utilisateur).
type ErreurSource struct{ Msg string }

func (e *ErreurSource) Error() string { return e.Msg }

// CheminHote déduit le chemin de l'hôte d'un chemin de conteneur : le montage bind le plus spécifique qui le couvre. Un volume nommé ou un
// montage relatif au dépôt est refusé avec un message qui dit quoi faire.
func CheminHote(montages []Montage, cheminConteneur string) (string, error) {
	cp := path.Clean(cheminConteneur)
	var meilleur *Montage
	var nomme, relatif *Montage
	for i := range montages {
		m := &montages[i]
		if !(cp == m.Conteneur || strings.HasPrefix(cp, strings.TrimSuffix(m.Conteneur, "/")+"/")) {
			continue
		}
		switch m.Nature {
		case MontageBind:
			if meilleur == nil || len(m.Conteneur) > len(meilleur.Conteneur) {
				meilleur = m
			}
		case MontageNomme:
			nomme = m
		case MontageRelatif:
			relatif = m
		}
	}
	switch {
	case meilleur != nil:
		return path.Clean(meilleur.Hote + strings.TrimPrefix(cp, strings.TrimSuffix(meilleur.Conteneur, "/"))), nil
	case nomme != nil:
		return "", &ErreurSource{fmt.Sprintf("%s est sur le volume nommé Docker %q : Zerobyte ne peut pas l'atteindre ; remplacez-le par un bind mount (chemin hôte sous /app-data ou /mnt/hdd)", cp, nomme.Hote)}
	case relatif != nil:
		return "", &ErreurSource{fmt.Sprintf("%s est monté depuis %q (relatif à la stack : fichier du dépôt déployé par Coolify, pas une donnée persistante) ; utilisez un bind mount absolu", cp, relatif.Hote)}
	}
	return "", &ErreurSource{fmt.Sprintf("aucun montage du service ne couvre %s", cp)}
}
