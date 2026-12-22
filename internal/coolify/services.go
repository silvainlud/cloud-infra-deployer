package coolify

import (
	"context"
	"encoding/base64"
	"errors"
	"net/http"
	"net/url"
	"strconv"
)

// Surface « services » de l'API Coolify, utilisée seulement par la synchronisation Traefik
// (création d'un service Docker Compose éphémère, lecture de ses logs, suppression).
// Les routes viennent de l'OpenAPI de la branche v4.x : à confirmer sur la version installée.

// ServiceInfo est une entrée de la liste des services.
type ServiceInfo struct {
	UUID   string `json:"uuid"`
	Name   string `json:"name"`
	Status string `json:"status"`
}

// CreationService décrit un service à créer ; tout est fixé par l'appelant (rien ne vient d'un client HTTP).
type CreationService struct {
	Nom         string
	ProjetUUID  string
	Environment string
	ServeurUUID string
	Compose     string // YAML brut, encodé en base64 par le client
}

// CreerService crée et déploie immédiatement un service Docker Compose, renvoie son uuid.
func (c *Client) CreerService(ctx context.Context, s CreationService) (string, error) {
	body := map[string]any{
		"name":               s.Nom,
		"project_uuid":       s.ProjetUUID,
		"environment_name":   s.Environment,
		"server_uuid":        s.ServeurUUID,
		"instant_deploy":     true,
		"docker_compose_raw": base64.StdEncoding.EncodeToString([]byte(s.Compose)),
	}
	var r struct {
		UUID string `json:"uuid"`
	}
	if err := c.do(ctx, "création du service", http.MethodPost, "/api/v1/services", body, &r); err != nil {
		return "", err
	}
	if r.UUID == "" {
		return "", errors.New("coolify: service non créé")
	}
	return r.UUID, nil
}

// EtatService renvoie le champ status du service (ex. « running:healthy », « exited:unhealthy »), vide si absent.
func (c *Client) EtatService(ctx context.Context, uuid string) (string, error) {
	var r struct {
		Status string `json:"status"`
	}
	err := c.do(ctx, "état du service", http.MethodGet, "/api/v1/services/"+url.PathEscape(uuid), nil, &r)
	return r.Status, err
}

// LogsService lit les dernières lignes du sous-service `sous` (nom du service dans le compose).
func (c *Client) LogsService(ctx context.Context, uuid, sous string, lignes int) (string, error) {
	var r struct {
		Logs string `json:"logs"`
	}
	q := url.Values{"sub_service_name": {sous}, "lines": {strconv.Itoa(lignes)}}
	err := c.do(ctx, "logs du service", http.MethodGet, "/api/v1/services/"+url.PathEscape(uuid)+"/logs?"+q.Encode(), nil, &r)
	return r.Logs, err
}

// SupprimerService supprime le service, ses volumes et ses configurations. Le dossier hôte monté en bind n'est jamais ciblé.
func (c *Client) SupprimerService(ctx context.Context, uuid string) error {
	q := url.Values{"delete_configurations": {"true"}, "delete_volumes": {"true"}, "docker_cleanup": {"true"}, "delete_connected_networks": {"true"}}
	return c.do(ctx, "suppression du service", http.MethodDelete, "/api/v1/services/"+url.PathEscape(uuid)+"?"+q.Encode(), nil, nil)
}

// ListerServices liste les services de l'équipe (pour le balayage des orphelins).
func (c *Client) ListerServices(ctx context.Context) ([]ServiceInfo, error) {
	var l []ServiceInfo
	err := c.do(ctx, "liste des services", http.MethodGet, "/api/v1/services", nil, &l)
	return l, err
}

// ---- proxy d'un serveur (GET/PUT /servers/{uuid}/proxy…) ----

// EtatProxy est la configuration en base et l'état du proxy d'un serveur.
type EtatProxy struct {
	Type          string `json:"proxy_type"`
	Statut        string `json:"status"`
	Configuration string `json:"configuration"`
}

// LireProxy renvoie l'état du proxy et sa configuration brute (jeton read:sensitive requis pour la configuration).
func (c *Client) LireProxy(ctx context.Context, serveur string) (EtatProxy, error) {
	var e EtatProxy
	err := c.do(ctx, "lecture du proxy", http.MethodGet, "/api/v1/servers/"+url.PathEscape(serveur)+"/proxy", nil, &e)
	return e, err
}

// EcrireConfigurationProxy remplace le docker-compose du proxy (encodé en base64 comme les autres compose de l'API).
func (c *Client) EcrireConfigurationProxy(ctx context.Context, serveur, compose string) error {
	body := map[string]string{"configuration": base64.StdEncoding.EncodeToString([]byte(compose))}
	return c.do(ctx, "écriture de la configuration du proxy", http.MethodPut, "/api/v1/servers/"+url.PathEscape(serveur)+"/proxy/configuration", body, nil)
}

// RedemarrerProxy recrée le conteneur du proxy avec la configuration enregistrée.
func (c *Client) RedemarrerProxy(ctx context.Context, serveur string) error {
	return c.do(ctx, "redémarrage du proxy", http.MethodPost, "/api/v1/servers/"+url.PathEscape(serveur)+"/proxy/restart", nil, nil)
}
