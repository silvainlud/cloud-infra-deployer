package main

import (
	"reflect"
	"testing"
)

func TestProprietaires(t *testing.T) {
	for nom, c := range map[string]struct {
		un, liste string
		want      []string
		ok        bool
	}{
		"un seul":            {"37145433", "", []string{"37145433"}, true},
		"liste seule":        {"", "37145433,362718870", []string{"37145433", "362718870"}, true},
		"cumul sans doublon": {"37145433", " 362718870 , 37145433,", []string{"37145433", "362718870"}, true},
		"vide":               {"", " , ", nil, false},
		"non numérique":      {"silvainlud", "", nil, false},
		"liste invalide":     {"37145433", "12,abc", nil, false},
	} {
		got, err := proprietaires(c.un, c.liste)
		if (err == nil) != c.ok || (c.ok && !reflect.DeepEqual(got, c.want)) {
			t.Errorf("%s: %v %v", nom, got, err)
		}
	}
}
