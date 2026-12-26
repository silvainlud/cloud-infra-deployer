# Pipelines et exécutions simulées (succès, échec, en cours) pour contrôler les pages Pipelines, Exécutions et le détail d'une exécution.
from datetime import datetime, timedelta, timezone
import random
def iso(d): return d.strftime('%Y-%m-%dT%H:%M:%SZ')
NOW=datetime.now(timezone.utc).replace(microsecond=0)  # les fenêtres 24 h / 7 j du tableau de bord sont relatives à l'instant réel
PIPES=[{'id':'coherence','title':'Cohérence cloud-infra','description':'Compare reseau.yaml, les compose et Coolify','launchable':True,'read_only':True},
 {'id':'traefik-sync','title':'Synchronisation Traefik','description':'Applique les routes dynamiques','launchable':True,'read_only':False},
 {'id':'sauvegardes-sync','title':'Synchronisation des sauvegardes','description':'Databasus, Zerobyte, Healthchecks','launchable':True,'read_only':False,'inputs':[{'name':'apply','kind':'boolean','required':False,'description':'Appliquer les écarts ; absent = simulation.'},{'name':'supprimer_orphelins','kind':'boolean','required':False,'description':'Supprimer les orphelins.'}]},
 {'id':'deploiement-application','title':'Déploiement d\'une application','description':'Change la variable de version et déploie','launchable':True,'read_only':False,'inputs':[{'name':'ressource','kind':'string','required':True,'description':'Alias dans ressources.yaml.'},{'name':'valeur','kind':'string','required':True,'description':'Nouvelle valeur de la variable.'}]}]
def mk(i,pipe,status,mins,actor,kind):
    start=NOW-timedelta(minutes=mins)
    return {'id':'run-%03d'%i,'pipeline':pipe,'trigger':{'kind':kind,'actor':actor},'status':status,'started_at':iso(start),'finished_at':None if status=='running' else iso(start+timedelta(seconds=42)),'summary':{'succeeded':'3 étapes, aucun écart','failed':'2 constats : project/bield (erreur)','running':None,'interrupted':None}[status]}
RUNS=[mk(1,'coherence','succeeded',5,'Ludwig','manual'),mk(2,'traefik-sync','failed',30,'github-actions','webhook'),mk(3,'sauvegardes-sync','running',1,'Ludwig','manual'),mk(4,'coherence','succeeded',240,'planificateur','schedule'),mk(5,'coherence','failed',900,'Ludwig','manual')]
# Historique varié pour les filtres, la pagination et le bilan : 7 jours de tâches (pipelines, acteurs, origines, états, ressources).
random.seed(7)
_P=['coherence','traefik-sync','sauvegardes-sync','deploiement-application','crons-synchronisation']
_A=[('Ludwig','manual'),('Alice','manual'),('github-actions','github'),('planificateur','schedule'),('silvainlud/api','github')]
for _i in range(6,50):
    _pipe=random.choice(_P); _a,_k=random.choice(_A); _st=random.choices(['succeeded','failed','interrupted'],[7,2,1])[0]
    _r=mk(_i,_pipe,_st,random.randint(10,7*24*60-60),_a,_k)
    if _pipe=='deploiement-application':
        _r['params']={'ressource':random.choice(['api-prod','hub','keycloak']),'valeur':'1.%d'%_i}; _r['summary']='déploiement de %s'%_r['params']['ressource']
    if _st=='interrupted': _r['summary']='interrompue par un redémarrage'
    RUNS.append(_r)
RUNS.sort(key=lambda r:r['started_at'],reverse=True)
def search(q):
    """GET /api/tasks : mêmes filtres que le serveur (pipeline, exclure, statut, ressource, origine, acteur, q, depuis, avant, tri, ordre, limit, offset)."""
    g=lambda k:(q.get(k) or [''])[0]
    csv=lambda k:[x for x in g(k).split(',') if x]
    out=[]
    for r in RUNS:
        if csv('pipeline') and r['pipeline'] not in csv('pipeline'): continue
        if r['pipeline'] in csv('exclure'): continue
        if csv('statut') and r['status'] not in csv('statut'): continue
        if g('ressource') and (r.get('params') or {}).get('ressource')!=g('ressource'): continue
        if g('origine') and r['trigger']['kind']!=g('origine'): continue
        if g('acteur') and r['trigger']['actor']!=g('acteur'): continue
        if g('depuis') and r['started_at'][:19]<g('depuis')[:19]: continue
        if g('avant') and r['started_at'][:19]>=g('avant')[:19]: continue
        if g('q'):
            t=g('q').lower(); hay=[r['id'],r['pipeline'],r['trigger']['actor'],(r.get('params') or {}).get('ressource') or '',r.get('summary') or '']
            if not any(t in h.lower() for h in hay): continue
        out.append(r)
    key={'debut':lambda r:r['started_at'],'fin':lambda r:r['finished_at'] or '9','pipeline':lambda r:r['pipeline'],'statut':lambda r:r['status']}[g('tri') or 'debut']
    out.sort(key=key,reverse=(g('ordre') or 'desc')=='desc')
    lim=int(g('limit') or 50); off=int(g('offset') or 0)
    return {'total':len(out),'limit':lim,'offset':off,'taches':out[off:off+lim]}
def _el(kind,key,action,status='ok',ns='',detail=None,liens=None):
    e={'kind':kind,'key':key,'action':action,'status':status}
    if ns: e['namespace']=ns
    if detail: e['detail']=detail
    if liens: e['liens']=liens
    return e
DB={'libelle':'Ouvrir dans Databasus','url':'https://databasus.example/','type':'databasus'}
HC={'libelle':'Ouvrir dans Healthchecks','url':'https://hc.example/','type':'healthchecks'}
def sync_run():
    st=lambda n,s,d,items,els,ms=300:{'name':n,'status':s,'duration_ms':ms,'detail':d,'items':items,'elements':els,'started_at':iso(NOW)}
    steps=[st('Lecture de jobs.yaml et des stacks','ok','12 jobs, 21 stacks',0,[],40),st('Contrôle de la configuration des outils','ok','Databasus, Zerobyte, Healthchecks',0,[],10),st('Connexion à Databasus','ok','',0,[],220),st('Version de Databasus','ok','3.86.0',0,[],30),st('Lecture des espaces de travail Databasus','ok','2 espaces',2,[],150)]
    for ns,n in [('files',3),('multimedia',2)]:
        st_hc=[_el('check','%s-%d'%(ns,i),'inchangé','ok',ns,None,[HC]) for i in range(n)]+([_el('check','files-watcharr','orphelin','warning',ns,'marqué cloud-infra-deployer mais sans job dans jobs.yaml',[HC])] if ns=='multimedia' else [])
        steps.append(st('Healthchecks · '+ns,'warning' if ns=='multimedia' else 'ok','1 orphelin' if ns=='multimedia' else '',len(st_hc),st_hc,420))
        db=[_el('base','immich','mis à jour' if ns=='files' else 'inchangé','ok',ns,None,[DB]),_el('planning','immich','créé' if ns=='files' else 'inchangé','ok',ns,None,[DB])]
        steps.append(st('Databasus · '+ns,'ok','',len(db),db,610))
    steps.append(st('Zerobyte (fichiers)','failed','1 élément(s) en échec',1,[_el('volume','(liste)','synchronisation','failed','','zerobyte : décodage de la liste des volumes impossible (HTTP 200, text/html) : le service a répondu une page HTML et non du JSON ; extrait : <!doctype html>…',[{'libelle':'Volumes Zerobyte','url':'https://zerobyte.example/volumes','type':'zerobyte'}])],900))
    steps.append(st('Bilan de la synchronisation','failed','1 échec, 2 orphelins',3,[],5))
    ev=[{'at':iso(NOW),'level':'error' if x['status']=='failed' else 'info','step':x['name'],'message':(x['detail'] or 'terminé')} for x in steps]
    return {'id':'run-sync','pipeline':'sauvegardes-sync','trigger':{'kind':'manual','actor':'Ludwig'},'status':'failed','started_at':iso(NOW-timedelta(minutes=2)),'finished_at':iso(NOW),'params':{'apply':True,'supprimer_orphelins':'oui','jeton_api':'abc123','inconnue':1},'events':ev,'report':{'summary':'synchronisation en échec : 1 élément(s)','steps':steps,'findings':[]}}
def detail(id):
    if id=='run-sync': return sync_run()
    r=next((x for x in RUNS if x['id']==id),None)
    if not r: return None
    ev=[{'at':iso(NOW),'level':l,'step':s,'message':m} for l,s,m in [('info','charger','Lecture de reseau.yaml (57 flux)'),('debug','charger','12 stacks data2, 9 stacks project'),('info','coolify','Inventaire Coolify : 2 équipes'),('warn','coolify','Équipe « project » : 2 ressources arrêtées'),('error','coherence','project/bield : flux vers un conteneur inconnu')]]
    rep={'summary':r['summary'] or 'en cours','steps':[{'name':'Charger le dépôt','status':'ok','duration_ms':120,'detail':'57 flux, 21 stacks'},{'name':'Inventaire Coolify','status':'warning','duration_ms':1840,'detail':'2 ressources arrêtées'},{'name':'Cohérence','status':'failed' if r['status']=='failed' else 'ok','duration_ms':310,'detail':'constats listés ci-dessous'}],'findings':[{'code':'FLUX_INCONNU','severity':'error','subject':'project/bield','message':'conteneur inexistant dans le compose'},{'code':'PORT_NON_PUBLIE','severity':'warning','subject':'data2/dozzle','message':'port 8080 non publié'},{'code':'INFO','severity':'info','subject':'data2/immich','message':'stack sans endpoint.md'}]} if r['status']!='running' else None
    return {k:v for k,v in r.items() if k!='summary'}|{'events':ev,'report':rep}
