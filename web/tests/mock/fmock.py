# API simulée du menu Conformité : sert web/dist. Usage : python3 web/tests/mock/fmock.py 8765 [operator|viewer|sans-jeton]
import http.server, json, os, sys, time, copy
sys.path.insert(0,os.path.dirname(__file__))
import cmock
DIST=os.path.join(os.path.dirname(__file__),'..','..','dist')
SC=sys.argv[2] if len(sys.argv)>2 else 'operator'
HUB='version: 1\nserveur: project\ncoolify: projet\nprojet: { nom: Hub, uuid: proj-hub-0001 }\nenvironnement: { nom: production, uuid: env-hub-00001 }\nressources:\n  .: { uuid: uuid-hub-0001, type: application, nom: hub }\n'
def new(path,uuid,nom,team='projet',srv='project'):
    return 'version: 1\nserveur: %s\ncoolify: %s\nprojet: { nom: Deployer, uuid: proj-uuid-0001 }\nenvironnement: { nom: production, uuid: env-uuid-00001 }\nressources:\n  .: { uuid: %s, type: application, nom: %s }\n'%(srv,team,uuid,nom)
def stack(s,srv,etat,**k):
    d={'stack':s,'serveur':srv,'etat':etat,'fichier':None,'cle':'.','equipe':None,'ressource':None,'anomalies':[],'candidats':[],'proposition':None,'brouillon':None,'pr':None}; d.update(k); return d
OLD_PEL='version: 1\nserveur: data2\ncoolify: infra\nprojet: { nom: Pelican, uuid: proj-pel-0001 }\nenvironnement: { nom: production, uuid: env-pel-00001 }\nressources:\n  .: { uuid: uuid-pel-0001, type: application, nom: ancien-nom }\n'
NEW_PEL=OLD_PEL.replace('ancien-nom','pelican')
S={
 'data2/immich':stack('data2/immich','data2','lie',fichier='src/data2/immich/.coolify.yaml',equipe='infra',ressource={'uuid':'nbwg3pgawe6jivmv6zgwuftw','type':'application','nom':'immich'}),
 'data2/pelican':stack('data2/pelican','data2','incoherent',fichier='src/data2/pelican/.coolify.yaml',equipe='infra',ressource={'uuid':'uuid-pel-0001','type':'application','nom':'ancien-nom'},
   anomalies=[{'code':'nom-different','message':'nom « ancien-nom » dans le fichier, « pelican » dans Coolify','gravite':'erreur'},{'code':'base-directory-different','message':'Coolify déploie /src/data2/pelicanx (Base Directory + Docker Compose Location) au lieu de /src/data2/pelican','gravite':'erreur'}],
   proposition={'fichier':'src/data2/pelican/.coolify.yaml','avant':OLD_PEL,'apres':NEW_PEL,'explication':"aligner l'entrée « . » sur la ressource Coolify « pelican » (uuid-pel-0001)"}),
 'project/deployer/api':stack('project/deployer/api','project','lie',fichier='src/project/deployer/api/.coolify.yaml',equipe='projet',ressource={'uuid':'o7vyqephpfmxoacozkntvoph','type':'application','nom':'project-deployer'}),
 'project/deployer/ui':stack('project/deployer/ui','project','manquant',anomalies=[{'code':'liaison-manquante','message':'aucun .coolify.yaml ne couvre cette stack','gravite':'erreur'}],
   candidats=[{'equipe':'projet','uuid':'uuid-ui-00001','nom':'project-deployer-ui','type':'application','score':100,'raison':'Base Directory et Docker Compose Location pointent /src/project/deployer/ui'}],
   proposition={'fichier':'src/project/deployer/ui/.coolify.yaml','avant':None,'apres':new('project/deployer/ui','uuid-ui-00001','project-deployer-ui'),'explication':'créer le fichier avec la ressource « project-deployer-ui » (application) de l\'équipe projet'}),
 'data2/warpgate':stack('data2/warpgate','data2','illisible',fichier='src/data2/warpgate/.coolify.yaml',anomalies=[{'code':'fichier-illisible','message':".coolify.yaml illisible : missing field `projet`",'gravite':'erreur'}]),
 'project/hub':stack('project/hub','project','non_verifiable',fichier='src/project/hub/.coolify.yaml',equipe='projet',ressource={'uuid':'uuid-hub-0001','type':'application','nom':'hub'},anomalies=[{'code':'coolify-injoignable','message':'équipe « projet » illisible : équipe non configurée','gravite':'avertissement'}]),
}
DRAFT=[]; PR=[None]; CALLS_429=[]
def view():
    st=list(S.values())
    for s in st:
        if s['stack'] in DRAFT: s['brouillon']='en_attente'
    r=lambda e:sum(1 for s in st if s['etat']==e)
    return {'stacks':st,'equipes_illisibles':{'projet':'équipe non configurée (variables COOLIFY_<NOM>_URL / _TOKEN)'},'resume':{'total':len(st),'lies':r('lie'),'manquants':r('manquant'),'incoherents':r('incoherent'),'illisibles':r('illisible'),'non_verifiables':r('non_verifiable'),'brouillons':len(DRAFT)}}
def _pub(): return {'disponible':SC!='sans-jeton','raison':None,'depot':'silvainlud/cloud-infra','base':'main'}
def _bloc(total,vide):
    if SC=='sans-jeton': return "DEPLOY_GITHUB_TOKEN n'est pas défini : la proposition de pull request est désactivée"
    return None if total else vide
def suivi_liens():
    ap=[]
    for k in DRAFT:
        p=S[k]['proposition']; ap.append({'fichier':p['fichier'],'source':'coolify','diff':'--- a/%s\n+++ b/%s\n@@ -1 +1 @@\n-ancien\n+%s'%(p['fichier'],p['fichier'],p['apres'].splitlines()[0])})
    n=len(DRAFT)
    return {'sources':[{'id':'coolify','libelle':'Liaisons .coolify.yaml','nombre':n,'erreur':None}],'total':n,'apercu':ap,'publication':_pub(),'derniere_pr':PR[0],'blocage':_bloc(n,'aucune liaison au brouillon : ajoutez au moins une stack')}
def suivi_conf():
    cv=cmock.view(); n=cv['brouillon']['a_proposer']
    ap=[{'fichier':f['fichier'],'source':'confirmations','diff':f['diff']} for f in cv['apercu']]
    last=[s['pr'] for s in cmock.STATE.values() if s['pr']]
    return {'sources':[{'id':'confirmations','libelle':'Confirmations','nombre':n,'erreur':None}],'total':n,'apercu':ap,'publication':_pub(),'derniere_pr':last[-1] if last else None,'blocage':_bloc(n,'aucune décision au brouillon : confirmez ou infirmez au moins un élément')}
CALLS=[]
RES={}
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(s,*a,**k): super().__init__(*a,directory=DIST,**k)
    def log_message(s,*a): pass
    def j(s,o,code=200):
        b=json.dumps(o).encode(); s.send_response(code); s.send_header('Content-Type','application/json'); s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b)
    def body(s):
        n=int(s.headers.get('Content-Length') or 0); return json.loads(s.rfile.read(n) or b'{}')
    def csrf(s):
        if s.headers.get('X-Requested-With')!='deployer': s.j({'code':'en_tete_manquant','message':'en-tête requis'},400); return False
        return True
    def do_PUT(s):
        if s.path=='/api/confirmations/decision' and s.csrf():
            if SC=='viewer': return s.j({'message':'rôle opérateur requis'},403)
            c,o=cmock.decide(s.body()); return s.j(o,c)
        if s.path=='/api/conformite/coolify/brouillon' and s.csrf():
            b=s.body(); k=b['stack']
            if SC=='viewer': return s.j({'message':'rôle opérateur requis'},403)
            if b['action']=='ajouter':
                if not S[k]['proposition']: return s.j({'message':'aucune correction'},409)
                if k not in DRAFT: DRAFT.append(k)
            else:
                if k in DRAFT: DRAFT.remove(k)
                S[k]['brouillon']=None
            CALLS.append(('put',k,b['action'])); return s.j({'ok':True})
        s.j({'message':'x'},404)
    def do_POST(s):
        if s.path=='/api/tasks' and s.csrf():
            if SC=='viewer': return s.j({'code':'role_insuffisant','message':'rôle opérateur requis'},403)
            pipe=s.body().get('pipeline')
            if pipe=='confirmations-pull-request':
                c,o=cmock.propose(); RES['conf']=(c,o); return s.j({'id':'task-pr-conf','pipeline':pipe,'statut':'running'},202)
            if pipe!='liens-coolify-pull-request': return s.j({'code':'pipeline_inconnue','message':'pipeline inconnue'},404)
            if not DRAFT: RES['liens']={'erreur':{'code':'proposition_impossible','statut':409,'message':'aucune liaison au brouillon'}}; return s.j({'id':'task-pr-liens','pipeline':pipe,'statut':'running'},202)
            PR[0]='https://github.com/silvainlud/cloud-infra/pull/42'
            for k in list(DRAFT): S[k]['brouillon']='propose'; S[k]['pr']=PR[0]
            DRAFT.clear(); CALLS.append(('pr',)); RES['liens']={'url':PR[0],'numero':42,'branche':'liens-coolify/20261225-210000'}
            return s.j({'id':'task-pr-liens','pipeline':pipe,'statut':'running'},202)
        s.j({'message':'x'},404)
    def do_GET(s):
        if s.path=='/api/tasks/task-pr-conf/result':
            c,o=RES['conf']; r={'erreur':{'code':o.get('code'),'statut':c,'message':o.get('message')}} if c>=400 else o
            return s.j({'id':'task-pr-conf','pipeline':'confirmations-pull-request','statut':'failed' if c>=400 else 'succeeded','termine':True,'resultat':r})
        if s.path=='/api/tasks/task-pr-liens/result':
            r=RES['liens']; return s.j({'id':'task-pr-liens','pipeline':'liens-coolify-pull-request','statut':'failed' if 'erreur' in r else 'succeeded','termine':True,'resultat':r})
        if s.path=='/api/me': return s.j({'identity':{'subject':'dev','name':'Dev','email':None,'groups':[]},'role':'viewer' if SC=='viewer' else 'operator'})
        if s.path=='/api/conformite/coolify/suivi': return s.j(suivi_liens())
        if s.path=='/api/confirmations/suivi': return s.j(suivi_conf())
        if s.path=='/api/conformite/coolify/local':
            v=view(); st=[]
            for x in copy.deepcopy(v['stacks']):
                if x['etat']=='illisible': pass
                elif x['equipe']: x['attente']=x['equipe']
                else: x['attente']='*'
                x['anomalies']=[a for a in x['anomalies'] if a['code']!='coolify-injoignable']; x['candidats']=[]; x['proposition']=None
                st.append(x)
            return s.j({'stacks':st,'equipes':['infra','projet'],'manquantes':True,'toutes_equipes':['infra','projet']})
        if s.path.startswith('/api/conformite/coolify/etape'):
            t=s.path.split('equipe=')[1] if 'equipe=' in s.path else None
            time.sleep(0.6 if t=='infra' else 0.2)
            v=view(); sel=[x for x in v['stacks'] if (x['equipe']==t if t else (not x['equipe'] and x['etat']!='illisible'))]
            ill={'projet':'GET /api/v1/applications : HTTP 429 : Coolify limite le débit des requêtes, attendez quelques secondes avant de réessayer'} if t=='projet' else {}
            return s.j({'stacks':sel,'equipes_illisibles':ill})
        if s.path.startswith('/api/conformite/coolify/ressources'):
            t=s.path.split('equipe=')[1] if 'equipe=' in s.path else None
            R=lambda e,u,n,ty,pr,en,sv,li=None:{'equipe':e,'uuid':u,'nom':n,'type':ty,'serveur':sv,'projet':pr,'environnement':en,'liee_a':li}
            L=[R('infra','nbwg3pgawe6jivmv6zgwuftw','immich','application','Immich','production','data2.silvain.eu','data2/immich'),
               R('infra','uuid-libre-001','libre','service','Divers','production','data2.silvain.eu'),
               R('infra','uuid-libre-002','libre-staging','service','Divers','staging','data2.silvain.eu'),
               R('projet','uuid-ui-00001','project-deployer-ui','application','Deployer','production','project.silvain.eu'),
               R('projet','uuid-hub-0001','hub','application','Deployer','production','project.silvain.eu','project/hub')]+[R('projet','uuid-x-%03d'%k,'service-%03d'%k,'service','Deployer','production','project.silvain.eu') for k in range(60)]
            if t=='projet' and not CALLS_429:
                CALLS_429.append(1); return s.j({'code':'limite','message':'GET /api/v1/applications : HTTP 429 : Coolify limite le débit des requêtes, attendez quelques secondes avant de réessayer'},429)
            return s.j({'ressources':[x for x in L if not t or x['equipe']==t],'equipes_illisibles':{}})
        if s.path.startswith('/api/conformite/coolify/apercu?'):
            return s.j({'fichier':'src/data2/immich/.coolify.yaml','avant':HUB,'apres':HUB.replace('uuid-hub-0001','uuid-libre-001'),'explication':'aligner l\'entrée « . » sur la ressource Coolify « libre »'})
        if s.path=='/api/conformite/coolify': return s.j(view())
        if s.path=='/api/confirmations': return s.j(cmock.view())
        if s.path=='/_calls': return s.j({'calls':CALLS})
        if s.path=='/api/depot': return s.j({'message':'non configuré'},404)
        if s.path.startswith('/api/'): return s.j([])
        if '.' not in s.path.split('/')[-1] and not s.path.startswith('/assets'): s.path='/index.html'
        return super().do_GET()
http.server.ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
