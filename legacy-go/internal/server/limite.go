package server

import (
	"strconv"
	"sync"
	"time"
)

// limiteur : fenêtres fixes d'une minute, deux compteurs (dépôt, ressource) consommés ensemble.
type limiteur struct {
	mu sync.Mutex
	f  map[string]*fenetre
}

type fenetre struct {
	debut time.Time
	n     int
}

func newLimiteur() *limiteur { return &limiteur{f: map[string]*fenetre{}} }

// autoriser renvoie 0 si la requête passe, sinon le nombre de secondes avant la prochaine fenêtre.
func (l *limiteur) autoriser(now time.Time, k1 string, max1 int, k2 string, max2 int) int {
	l.mu.Lock()
	defer l.mu.Unlock()
	for k, f := range l.f {
		if now.Sub(f.debut) >= time.Minute {
			delete(l.f, k)
		}
	}
	get := func(k string) *fenetre {
		f := l.f[k]
		if f == nil {
			f = &fenetre{debut: now}
			l.f[k] = f
		}
		return f
	}
	f1, f2 := get(k1), get(k2)
	if f1.n >= max1 || f2.n >= max2 {
		reste := time.Minute - now.Sub(f1.debut)
		if r2 := time.Minute - now.Sub(f2.debut); r2 > reste && f2.n >= max2 {
			reste = r2
		}
		s := int(reste.Seconds()) + 1
		if s < 1 {
			s = 1
		}
		return s
	}
	f1.n++
	f2.n++
	return 0
}

func itoa(n int) string { return strconv.Itoa(n) }
