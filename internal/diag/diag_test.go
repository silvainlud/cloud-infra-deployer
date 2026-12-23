package diag

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
)

func TestReduit(t *testing.T) {
	cas := []struct {
		err         error
		code, garde string
		absent      string
	}{
		{fmt.Errorf("databasus : %w", fmt.Errorf("Post https://x/api: %w", context.DeadlineExceeded)), DelaiDepasse, "délai dépassé", "https://x"},
		{&databasus.ErreurAPI{Status: 500, Detail: "boom secret"}, EchecDatabasus, "Databasus", "boom"},
		{&coolify.ErreurHTTP{Code: 403, Op: "x", Methode: "GET", Chemin: "/a"}, EchecCoolify, "Coolify", "/a"},
		{&Annotee{Err: context.DeadlineExceeded, Note: "ancienne configuration restaurée"}, DelaiDepasse, "restaurée", ""},
	}
	for _, c := range cas {
		code, _, tech := Classer(c.err)
		r := Reduit(c.err, "op1")
		if code != c.code || !tech || !strings.Contains(r, c.garde) || !strings.Contains(r, "opération op1") || (c.absent != "" && strings.Contains(r, c.absent)) {
			t.Errorf("%v : %q %q", c.err, code, r)
		}
	}
	// erreur de configuration : détail conservé
	if r := Reduit(errors.New("variable introuvable : X"), "op1"); r != "variable introuvable : X" {
		t.Errorf("config : %q", r)
	}
}

func TestJournaliserDelai(t *testing.T) {
	var b bytes.Buffer
	Journaliser(slog.New(slog.NewJSONHandler(&b, nil)), "op9", "phase", "res", fmt.Errorf("x : %w", context.DeadlineExceeded), "delai_secondes", 30)
	for _, w := range []string{"⏱️", "op9", "delai_depasse", "delai_secondes", "x : context deadline exceeded"} {
		if !strings.Contains(b.String(), w) {
			t.Errorf("%q absent : %s", w, b.String())
		}
	}
}
