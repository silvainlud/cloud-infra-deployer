# API simulée de la page Applications (tâche applications-lecture, recherche de tâches deploiement) : sert web/dist. Usage : python3 web/tests/mock/amock.py 8766 [operateur|lecteur|inactif|refus]
import http.server, json, os, sys
DIST=os.path.join(os.path.dirname(__file__),'..','..','dist')
SC=sys.argv[2] if len(sys.argv)>2 else 'operateur'

APPS=[
 {'alias':'api-prod','uuid':'aaaaaaaa','serveur':'project','coolify':'PROJECT','variable':'IMAGE_TAG','motif':'^[0-9]+\\.[0-9]+\\.[0-9]+$','rollback':True,
  'depots':[{'nom':'silvainlud/api','url':'https://github.com/silvainlud/api'}],'coolify_url':'https://coolify.example.eu','valeur_courante':'1.4.1',
  },
 {'alias':'web-prod','uuid':'bbbbbbbb','serveur':'data2','coolify':'DATA2','variable':'IMAGE_TAG','motif':'^v[0-9]+$','rollback':False,
  'depots':[{'nom':'silvainlud/web','url':'https://github.com/silvainlud/web'}],'coolify_url':None,'valeur_courante':None,'erreur':'Coolify a répondu HTTP 401'},
]
DEPOT={'revision':{'sha':'e54139c0a1b2c3d4e5f60718293a4b5c6d7e8f90','court':'e54139c','sujet':'feat','date':'2026-01-01T00:00:00+00:00','date_source':'commit','cible':'6f1c2a'},
 'age_secondes':240,'seuil_secondes':900,'perime':False,'synchro':{'disponible':True,'raison':None,'cible':None}}
if SC.startswith('verrou'):  # api-prod : un déploiement tient le verrou (tâche run-tient)
    APPS[0]['verrou']={'deploiement':'dep_abc','tache':'run-tient','depuis':'2026-01-02T09:00:00Z','acteur':'Ludwig','statut':'en_cours'}
RUNS={
 'run-tient':{'id':'run-tient','pipeline':'deploiement','status':'running','params':{'ressource':'api-prod','valeur':'1.5.0'},'resume':None,'events':[],'report':None},
 'run-reprise':{'id':'run-reprise','pipeline':'deploiement','status':'running','params':{'ressource':'deployer','valeur':'v1.1.0'},
   'resume':{'kind':'redeploiement','step':'redeploiement-declenche','deployment_id':'dep_x','resource':'deployer','expected_version':'v1.1.0','at':'2026-01-02T09:00:00Z','deadline':'2026-01-02T09:30:00Z'},'events':[],'report':None},
 'run-interrompue':{'id':'run-interrompue','pipeline':'deploiement','status':'interrupted','params':{'ressource':'deployer','valeur':'v1.1.0'},'resume':None,
   'events':[{'at':'2026-01-02T09:05:00Z','level':'error','step':'reprise','message':'interrompue manuellement par Ludwig (déblocage de deployer)'}],
   'report':{'summary':'interrompue : interrompue manuellement par Ludwig (déblocage de deployer)','steps':[],'findings':[]}},
}
CALLS=[]
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(s,*a,**k): super().__init__(*a,directory=DIST,**k)
    def log_message(s,*a): pass
    def j(s,o,code=200):
        b=json.dumps(o).encode(); s.send_response(code); s.send_header('Content-Type','application/json'); s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b)
    def do_POST(s):
        n=int(s.headers.get('Content-Length') or 0); body=json.loads(s.rfile.read(n) or b'{}')
        if s.path=='/api/tasks' and s.headers.get('X-Requested-With')=='deployer':
            if body.get('pipeline')=='applications-lecture': return s.j({'id':'read-apps-1','pipeline':'applications-lecture','statut':'running'},202)  # ouverte au rôle lecteur
            if SC=='refus': return s.j({'code':'entrees_invalides','message':'entrées invalides : la valeur ne respecte pas le motif'},422)
            CALLS.append(body); return s.j({'id':'run-20260102-000000-000','pipeline':body['pipeline'],'statut':'running'},202)
        s.j({'code':'x','message':'refusé'},400)
    def do_GET(s):
        if s.path=='/api/me': return s.j({'identity':{'subject':'dev','name':'Dev','email':None,'groups':[]},'role':'viewer' if SC in ('lecteur','verrou-lecteur') else 'operator'})
        if s.path=='/api/tasks/read-apps-1/result':
            r={'actif':False,'raison':'/data/repo/current/src/project/deployer/config/ressources.yaml est absent du dépôt lu','applications':[]} if SC=='inactif' else {'actif':True,'applications':APPS}
            return s.j({'id':'read-apps-1','pipeline':'applications-lecture','statut':'succeeded','termine':True,'resultat':r})
        if s.path.startswith('/api/tasks?'):
            t=[] if SC=='inactif' else [{'id':'run-20260101-000001-000','pipeline':'deploiement','trigger':{'kind':'manual','actor':'Ludwig'},'status':'succeeded','started_at':'2026-01-01T10:00:00Z','finished_at':'2026-01-01T10:03:00Z','summary':'api-prod déployée en 1.4.1','params':{'ressource':'api-prod','valeur':'1.4.1'}}]
            return s.j({'total':len(t),'limit':200,'offset':0,'taches':t})
        if s.path=='/api/diagram': return s.j({'diagram':{'serveurs':{},'proxy':'','bases':{},'externes':{},'flux':[]},'catalog':{'nodes':{},'revision':None},'findings':[],'findings_run':None})
        if s.path=='/api/diagram/status': return s.j({'generated_at':'2026-01-01T00:00:00Z','unreachable':{},'resources':[{'path':'project/api','team':'PROJECT','uuid':'aaaaaaaa','kind':'application','name':'api','state':'running','health':'healthy','raw_status':'running:healthy','updated_at':None,'last_online_at':None,'url':None,'domains':['https://api.example.eu'],'exposures':[{'url':'https://api.example.eu','port':None,'service':None,'source':'coolify','acces':{'etat':'inconnu','cause':'application hors compose','routeur':None,'middlewares':[],'reseau':None,'auth':None,'middlewares_inconnus':[]},'fichier':None}],'domaines_lecture':{'etat':'complete'}}]})
        if s.path=='/api/depot': return s.j(DEPOT)
        if s.path.startswith('/api/tasks/') and s.path.split('/')[-1] in RUNS:
            r=RUNS[s.path.split('/')[-1]]; return s.j({**r,'trigger':{'kind':'manual','actor':'Ludwig'},'started_at':'2026-01-02T09:00:00Z','finished_at':None if r['status']=='running' else '2026-01-02T09:05:00Z'})
        if s.path.startswith('/api/tasks/'): return s.j({'id':s.path.split('/')[-1],'pipeline':'deploiement','trigger':{'kind':'manual','actor':'Dev'},'status':'running','started_at':'2026-01-02T00:00:00Z','finished_at':None,'events':[],'report':None,'params':{'ressource':'api-prod','valeur':'1.5.0'}})
        if s.path=='/_calls': return s.j(CALLS)
        if s.path.startswith('/api/'): return s.j([],200)
        if '.' not in s.path.split('/')[-1] and not s.path.startswith('/assets'): s.path='/index.html'
        return super().do_GET()
http.server.ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
