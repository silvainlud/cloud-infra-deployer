# API simulée de la page Traefik (contrat de /api/traefik) : sert web/dist. Usage : python3 web/tests/mock/tmock.py 8765 [vide]
import http.server, json, os, sys
DIST=os.path.join(os.path.dirname(__file__),'..','..','dist')
EMPTY=len(sys.argv)>2 and sys.argv[2]=='vide'
def r(stack,service,domaine,port,mw,expo,dns=None,auth='aucune',inc=None): return {'stack':stack,'service':service,'domaine':domaine,'port':port,'middlewares':mw,'reseau':'restreint_vpn' if 'private-app' in expo else 'public','auth':auth,'middlewares_inconnus':inc or [],'dns_headscale':dns,'etat':'url' if domaine else 'aucun_domaine','acces':'connu','acces_cause':None,'routeur':None,'source':'coolify','ressource':stack,'equipe':'data2','fichier':'src/'+stack+'/compose.yaml'}
DEPOT={'domaines':{'etat':'lu','lu_a':'2026-12-25T13:55:00Z','indisponibles':{},'revision':'abc123','composes_illisibles':{},'provenance':''},'headscale':{'etat':'lu','fichier':'commun/headscale/ips-tailnet.yaml'},'serveurs':[
 {'serveur':'data2','routes':[r('immich','immich-server','https://immich.silvain.eu','2283',[],['public']),r('paperless','webserver','https://paperless.silvain.eu','8000',['private-app@file'],['private-app'],False),r('keycloak','keycloak','https://auth.silvain.eu','8080',['proxy-auth@file','compress@file'],['public'],None,'oidc_forward_auth',['compress@file']),r('dozzle','dozzle','https://logs.silvain.eu','8080',['private-app@file'],['private-app'],True)]},
 {'serveur':'project','routes':[r('sans-url',None,None,None,[],['public']),r('deployer/api','deploy-gateway','https://api.deploy.project.silvain.eu','8080',[],['public']),r('deployer/ui','deployer-ui','https://deploy.project.silvain.eu','8080',['private-app@file'],['private-app'],True,'oidc_forward_auth'),r('bield','bield','https://bield.silvain.eu','3000',[],[]),r('headscale','headscale','https://hs.silvain.eu','8080',[],['public'])]}],
 'synchronisation':{'fichier':'src/project/deployer/api/config/traefik.yaml','cibles':['data2','project'],'depots':['silvainlud/cloud-infra'],'refs':['refs/heads/main'],'environnements':['infra-traefik'],'workflows':['.github/workflows/sync-traefik.yml@refs/heads/main'],'historique':10},
 'dynamique':{'present':True,'racine':'commun/traefik/dynamic','lots':[
  {'lot':'commun','fichiers':[
   {'fichier':'private-app.yaml','genre':'yaml','taille':512,'routeurs':[],'services':[],'middlewares':[{'nom':'private-app','protocole':'http','type':'ipAllowList','parametres':{'sourceRange':['127.0.0.1','100.64.0.0/10','172.16.0.0/12']}}],'autres':[]},
   {'fichier':'https-redirect.yaml','genre':'yaml','taille':300,'routeurs':[{'nom':'http-catchall','protocole':'http','regle':'HostRegexp(`{host:.+}`)','service':'noop@internal','points_entree':['web'],'middlewares':['redirect-https'],'tls':False}],'services':[],'middlewares':[{'nom':'redirect-https','protocole':'http','type':'redirectScheme','parametres':{'scheme':'https','permanent':True}}],'autres':[]}]},
  {'lot':'data2','fichiers':[
   {'fichier':'homeassistant.silvain.eu.yml','genre':'yaml','taille':700,'routeurs':[{'nom':'homeassistant','protocole':'http','regle':'Host(`homeassistant.silvain.eu`)','service':'homeassistant','points_entree':['websecure'],'middlewares':[],'tls':True}],'services':[{'nom':'homeassistant','protocole':'http','serveurs':['http://192.168.1.20:8123']}],'middlewares':[],'autres':[]},
   {'fichier':'auth.silvain.eu.yml','genre':'yaml','taille':650,'routeurs':[{'nom':'auth','protocole':'http','regle':'Host(`auth.silvain.eu`)','service':'auth','points_entree':['websecure'],'middlewares':['sso-headers'],'tls':True}],'services':[{'nom':'auth','protocole':'http','serveurs':['https://100.64.0.23:8443'],'transport':'insecure@file'}],'middlewares':[{'nom':'sso-headers','protocole':'http','type':'basicAuth','parametres':{'users':'(masqué)','realm':'sso'}}],'autres':[]},
   {'fichier':'insecure-http-transport.yaml','genre':'yaml','taille':120,'routeurs':[],'services':[],'middlewares':[],'autres':[{'section':'serversTransports','nom':'insecure'}]},
   {'fichier':'ca-pc-perco.crt','genre':'autre','taille':1800},
   {'fichier':'casse.yaml','genre':'yaml','taille':20,'erreur':'did not find expected node content at line 2 column 1'}]},
  {'lot':'project','fichiers':[{'fichier':'bield.silvain.eu.yaml','genre':'yaml','taille':400,'routeurs':[{'nom':'bield','protocole':'http','regle':'Host(`bield.silvain.eu`)','service':'bield','points_entree':['websecure'],'middlewares':[],'tls':True}],'services':[{'nom':'bield','protocole':'http','serveurs':['http://bield:3000']}],'middlewares':[],'autres':[]}]}]}}
OPS=[{'id':'op-20261225-101500','type':'synchronisation','etat':'reussi','commit':'e54139c0a1','debut':'2026-12-25T10:15:00Z','fin':'2026-12-25T10:15:20Z','cibles':{'data2':{'etat':'reussi','resultat':{'ok':True,'ecrits':['homeassistant.silvain.eu.yml'],'inchanges':['private-app.yaml','https-redirect.yaml','auth.silvain.eu.yml','insecure-http-transport.yaml','ca-pc-perco.crt']}},'project':{'etat':'reussi','resultat':{'ok':True,'ecrits':[],'inchanges':['private-app.yaml','https-redirect.yaml']}}}},
 {'id':'op-20261224-180000','type':'synchronisation','etat':'echec','commit':'18ce7ab9f2','debut':'2026-12-24T18:00:00Z','fin':'2026-12-24T18:00:10Z','cibles':{'project':{'etat':'echec','erreur':'service éphémère : délai dépassé'}}}]
VIEW={'actif':True,'cibles':['data2','project'],'verrou':{'verrou':False},'operations':OPS,
 'configuration':{'variables':{'DEPLOY_TRAEFIK_COOLIFY':True},'equipe_coolify':'INFRA','manquant':[],'complete':True,'exemple_env':''},
 'depot':DEPOT,'deploye':{'data2':{'operation':'op-20261225-101500','type':'synchronisation','commit':'e54139c0a1','fin':'2026-12-25T10:15:20Z','fichiers':OPS[0]['cibles']['data2']['resultat']['ecrits']+OPS[0]['cibles']['data2']['resultat']['inchanges'],'supprimes':[]},'project':{'operation':'op-20261225-101500','type':'synchronisation','commit':'e54139c0a1','fin':'2026-12-25T10:15:20Z','fichiers':['private-app.yaml','https-redirect.yaml'],'supprimes':[]}},
 'simulation':{'disponible':False,'raison':"le lot de fichiers est construit par le workflow GitHub et comparé par le proxy à la réception : l'interface ne reçoit ni plan ni simulation avant la synchronisation"}}
if EMPTY:
    VIEW={'actif':False,'operations':[],'configuration':{'variables':{'DEPLOY_TRAEFIK_COOLIFY':False},'equipe_coolify':None,'manquant':['DEPLOY_TRAEFIK_COOLIFY'],'complete':False,'exemple_env':'DEPLOY_TRAEFIK_COOLIFY=INFRA'},
      'depot':{'serveurs':[],'domaines':{'etat':'lu','lu_a':'2026-12-25T13:55:00Z','indisponibles':{},'revision':'abc123','composes_illisibles':{},'provenance':''},'headscale':{'etat':'lu','fichier':'commun/headscale/ips-tailnet.yaml'},'synchronisation':None,'dynamique':{'present':False,'racine':'commun/traefik/dynamic','note':'Aucun dossier commun/traefik/dynamic dans le dépôt : les routes ne viennent que des domaines Coolify et des labels des compose.'}},'deploye':{},'simulation':VIEW['simulation']}
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(s,*a,**k): super().__init__(*a,directory=DIST,**k)
    def log_message(s,*a): pass
    def j(s,o,code=200):
        b=json.dumps(o).encode(); s.send_response(code); s.send_header('Content-Type','application/json'); s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b)
    def do_GET(s):
        if s.path=='/api/me': return s.j({'identity':{'subject':'dev','name':'Dev','email':None,'groups':[]},'role':'operator'})
        if s.path=='/api/traefik': return s.j(VIEW)
        if '.' not in s.path.split('/')[-1] and not s.path.startswith('/assets'): s.path='/index.html'
        return super().do_GET()
http.server.ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
