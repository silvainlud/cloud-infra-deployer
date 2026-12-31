# API simulée pour les tests de bout en bout : sert web/dist et construit /api/diagram depuis cloud-infra (chemins du poste de dev). Usage : python3 web/tests/mock/mock.py 8765
import http.server, json, os, sys, yaml, glob, random
sys.path.insert(0, os.path.dirname(__file__))
import bmock, rmock, cmock
import re
import urllib.parse
def acces(p):
    mw=['private-app@file'] if p=='data2/dozzle' else []
    return {'etat':'connu','cause':None,'routeur':None,'middlewares':mw,'reseau':'restreint_vpn' if mw else 'public','auth':'aucune','middlewares_inconnus':[]}
def expo(p):
    # Domaines simulés d'après le nom de la stack (la source réelle est Coolify, plus aucun Markdown).
    if p.endswith(('backups-agent','dozzle-agent','beeper','backups')):
        return []
    port=':8080' if 'headscale' in p else ''
    return [{'url':'https://%s.silvain.eu'%p.split('/')[-1],'port':port[1:] or None,'service':None,'source':'coolify','acces':acces(p),'fichier':'src/%s/compose.yaml'%p}]
ROOT='/home/ludwig/Documents/Dev/Silvain.EU/cloud-infra'
DIST='/home/ludwig/Documents/Dev/Silvain.EU/cloud-infra-deployer/web/dist'
d=yaml.safe_load(open(f'{ROOT}/diagrammes/reseau.yaml'))
for f in d['flux']:
    f.setdefault('ports',[]); f.setdefault('usage',''); f.setdefault('a_confirmer',False); f.setdefault('sans_proxy',False); f.setdefault('ports_internes',[])
nodes={}
dirs=set()
for c in glob.glob(f'{ROOT}/src/*/*/**/compose.yaml',recursive=True):
    dirs.add(os.path.dirname(c)[len(ROOT)+5:])
for p in sorted(dirs):
    svcs=sorted((yaml.safe_load(open(f'{ROOT}/src/{p}/compose.yaml')) or {}).get('services',{}).keys())
    nodes[p]={'path':p,'server':p.split('/')[0],'has_compose':True,'own_services':svcs,'all_services':svcs,'link':None}
# agrège all_services sur parents
for p in list(nodes):
    parts=p.split('/')
    for i in range(2,len(parts)):
        par='/'.join(parts[:i])
        nodes.setdefault(par,{'path':par,'server':parts[0],'has_compose':False,'own_services':[],'all_services':[],'link':None})
        nodes[par]['all_services']=sorted(set(nodes[par]['all_services'])|set(nodes[p]['all_services']))
random.seed(3)
res=[]
for p,n in nodes.items():
    if n['has_compose'] and p.count('/')==1 or p.count('/')==2 and not nodes.get('/'.join(p.split('/')[:2]),{}).get('has_compose',False) is False and False:
        pass
for p in sorted(nodes):
    if nodes[p]['has_compose'] and len(p.split('/'))>=2:
        st=random.choices(['running','running','running','running','degraded','stopped','unknown'])[0]
        res.append({'path':p,'team':p.split('/')[0],'uuid':'u-'+p.replace('/','-'),'kind':'service','name':p.split('/')[-1],'state':st,'health':{'running':'healthy','degraded':'unhealthy','stopped':'unknown','unknown':'unknown'}[st],'raw_status':st+':x','updated_at':'2026-12-24T09:12:00Z','last_online_at':'2026-12-25T13:50:00Z','url':'https://coolify.example/project/x/environment/y/service/'+p,'exposures':expo(p),'domaines_lecture':{'etat':'complete'},'domains':([] if p.endswith(('beeper','backups','dozzle-agent')) else ['https://%s.silvain.eu%s'%(p.split('/')[-1], ':8080' if 'headscale' in p else '')])})
view={'diagram':d,'catalog':{'nodes':nodes,'revision':'abc123'},'findings':[{'code':'x','severity':'warning','subject':'data2/dozzle','message':'constat de démonstration'},{'code':'y','severity':'error','subject':'project/bield','message':'exemple'}],'findings_run':'run-1'}
status={'generated_at':'2026-12-25T13:55:00Z','unreachable':{},'resources':res,'domaines':{'lu_a':'2026-12-25T13:55:00Z','indisponibles':{},'revision':'abc123'}}
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(s,*a,**k): super().__init__(*a,directory=DIST,**k)
    def log_message(s,*a): pass
    def j(s,o,code=200):
        b=json.dumps(o).encode(); s.send_response(code); s.send_header('Content-Type','application/json'); s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b)
    def do_GET(s):
        if s.path=='/avatar.svg':
            b=b'<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#e11d48"/></svg>'
            s.send_response(200); s.send_header('Content-Type','image/svg+xml'); s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b); return
        if s.path=='/api/me':
            pic={'ok':'/avatar.svg','casse':'/absent.png'}.get(os.environ.get('PICTURE',''))
            return s.j({'identity':{'subject':'dev','name':'Dev','email':None,'picture':pic,'groups':[]},'role':os.environ.get('ROLE','operator')})
        if s.path=='/api/confirmations': return s.j(cmock.view())
        if s.path=='/api/depot': return s.j({'revision':{'sha':'abc1234567','court':'abc1234','sujet':'feat','date':None,'date_source':'commit','cible':None},'age_secondes':os.environ.get('DEPOT_AGE') and int(os.environ['DEPOT_AGE']) or 600,'age_source':'synchronisation','derniere_synchro':None,'seuil_secondes':3600,'perime':bool(os.environ.get('DEPOT_AGE')),'synchro':{'disponible':True,'raison':None,'cible':None}})
        if s.path=='/api/conformite/coolify': return s.j({'stacks':[],'equipes_illisibles':{},'resume':{'total':5,'lies':3,'manquants':1,'incoherents':1,'illisibles':0,'non_verifiables':0,'brouillons':0}})
        if s.path=='/api/conformite/coolify/suivi': return s.j({'sources':[],'total':2,'apercu':[],'publication':{'disponible':False,'raison':'x','depot':'','base':''},'derniere_pr':None,'blocage':None})
        if s.path=='/api/confirmations/suivi': return s.j({'sources':[],'total':1,'apercu':[],'publication':{'disponible':False,'raison':'x','depot':'','base':''},'derniere_pr':None,'blocage':None})
        if s.path=='/api/pipelines': return s.j(rmock.PIPES)
        if s.path.startswith('/api/tasks?') and 'pipeline=sauvegardes-sync' in s.path: return s.j(bmock.syncs())
        if s.path.startswith('/api/tasks?'):
            m=os.environ.get('RUNSERR')
            if m=='erreur': return s.j({'code':'interne','message':'base indisponible'},500)
            if m=='forme': return s.j({'runs':[]})
            return s.j(rmock.search(urllib.parse.parse_qs(urllib.parse.urlparse(s.path).query)))
        if s.path.startswith('/api/tasks/') and s.path.endswith('/result'): return _result(s,s.path.split('/')[3])
        if s.path.startswith('/api/tasks/'):
            o=rmock.detail(s.path.rsplit('/',1)[1]); return s.j(o) if o else s.j({'message':'inconnu'},404)
        if s.path=='/api/diagram': return s.j(view)
        if s.path=='/api/diagram/status':
            if os.environ.get('NOSTATUS'): return s.j({'code':'x','message':'down'},502)
            return s.j(status)
        if '.' not in s.path.split('/')[-1] and not s.path.startswith('/assets'): s.path='/index.html'
        return super().do_GET()
def _put(s):
    if s.path=='/api/confirmations/decision':
        if os.environ.get('ROLE')=='viewer': return s.j({'code':'role_insuffisant','message':'le rôle opérateur est requis'},403)
        n=int(s.headers.get('Content-Length') or 0); c,o=cmock.decide(json.loads(s.rfile.read(n) or b'{}')); return s.j(o,c)
    s.j({'message':'non'},404)
H.do_PUT=_put
TASKS={}
def _result(s,tid):
    """GET /api/tasks/{id}/result : 202 tant que la tâche tourne, 200 une fois finie (refus d'exécution = resultat.erreur)."""
    t=TASKS.get(tid)
    if t:
        code,o=t
        res={'erreur':{'code':o.get('code'),'statut':code,'message':o.get('message')}} if code>=400 else o
        return s.j({'id':tid,'pipeline':'confirmations-pull-request','statut':'failed' if code>=400 else 'succeeded','termine':True,'resultat':res})
    if tid.startswith('read-app'):
        if os.environ.get('NOAPPS'): return s.j({'id':tid,'pipeline':'applications-lecture','statut':'succeeded','termine':True,'resultat':{'actif':False,'raison':'ressources.yaml absent','applications':[]}})
        app=lambda a,v=None:{'alias':a,'uuid':'u-'+a,'serveur':'project','coolify':'projet','variable':'TAG','motif':'^.+$','rollback':True,'depots':[],'coolify_url':None,'valeur_courante':'1.0',**({'verrou':v} if v else {})}
        return s.j({'id':tid,'pipeline':'applications-lecture','statut':'succeeded','termine':True,'resultat':{'actif':True,'applications':[app('api-prod',{'deploiement':'dep_abc','tache':'run-003','depuis':'2026-12-25T09:00:00Z','acteur':'Ludwig','statut':'en_cours'}),app('hub')]}})
    if tid.startswith('read-bk'):
        if os.environ.get('BKDOWN'): return s.j({'id':tid,'pipeline':'sauvegardes-lecture','statut':'failed','termine':True,'resume':'service indisponible','resultat':{'erreur':{'code':'x','statut':502,'message':'service indisponible'}}})
        return s.j({'id':tid,'pipeline':'sauvegardes-lecture','statut':'succeeded','termine':True,'resultat':bmock.view()})
    o=bmock.get(tid)
    if not o: return s.j({'message':'inconnu'},404)
    if o['etat']=='en_cours': return s.j({'id':tid,'pipeline':'sauvegardes-sync','statut':'running','termine':False,'resultat':None},202)
    return s.j({'id':tid,'pipeline':'sauvegardes-sync','statut':'succeeded' if o['etat']=='reussi' else 'failed','termine':True,'resultat':o})
def _post(s):
    if s.path=='/api/tasks':
        n=int(s.headers.get('Content-Length') or 0); b=json.loads(s.rfile.read(n) or b'{}')
        pipe=b.get('pipeline'); par=b.get('params') or {}
        if pipe=='applications-lecture': return s.j({'id':'read-app-1','pipeline':pipe,'statut':'running'},202)
        if pipe=='sauvegardes-lecture': return s.j({'id':'read-bk-%d'%len(TASKS),'pipeline':pipe,'statut':'running'},202)  # ouverte au rôle lecteur
        if os.environ.get('ROLE')=='viewer': return s.j({'code':'role_insuffisant','message':'le rôle opérateur est requis'},403)
        if pipe=='confirmations-pull-request':
            tid='task-pr-%d'%(len(TASKS)+1); TASKS[tid]=cmock.propose(); return s.j({'id':tid,'pipeline':pipe,'statut':'running'},202)
        if pipe=='sauvegardes-sync':
            o=bmock.start(not par.get('apply',False))
            if not o: return s.j({'code':'deja_en_cours','message':'une synchronisation est déjà en cours'},409)
            return s.j({'id':o['id'],'pipeline':pipe,'statut':'running'},202)
        return s.j({'code':'pipeline_inconnue','message':'pipeline inconnue'},404)
    s.j({'message':'non'},404)
H.do_POST=_post
http.server.ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
