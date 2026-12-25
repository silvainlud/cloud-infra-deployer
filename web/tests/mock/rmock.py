# Pipelines et exécutions simulées (succès, échec, en cours) pour contrôler les pages Pipelines, Exécutions et le détail d'une exécution.
from datetime import datetime, timedelta, timezone
def iso(d): return d.strftime('%Y-%m-%dT%H:%M:%SZ')
NOW=datetime(2026,12,25,14,0,0,tzinfo=timezone.utc)
PIPES=[{'id':'coherence','title':'Cohérence cloud-infra','description':'Compare reseau.yaml, les compose et Coolify','launchable':True,'read_only':True},
 {'id':'traefik-sync','title':'Synchronisation Traefik','description':'Applique les routes dynamiques','launchable':True,'read_only':False},
 {'id':'sauvegardes-sync','title':'Synchronisation des sauvegardes','description':'Databasus, Zerobyte, Healthchecks','launchable':True,'read_only':False}]
def mk(i,pipe,status,mins,actor,kind):
    start=NOW-timedelta(minutes=mins)
    return {'id':'run-%03d'%i,'pipeline':pipe,'trigger':{'kind':kind,'actor':actor},'status':status,'started_at':iso(start),'finished_at':None if status=='running' else iso(start+timedelta(seconds=42)),'summary':{'succeeded':'3 étapes, aucun écart','failed':'2 constats : project/bield (erreur)','running':None}[status]}
RUNS=[mk(1,'coherence','succeeded',5,'Ludwig','manual'),mk(2,'traefik-sync','failed',30,'github-actions','webhook'),mk(3,'sauvegardes-sync','running',1,'Ludwig','manual'),mk(4,'coherence','succeeded',240,'planificateur','schedule'),mk(5,'coherence','failed',900,'Ludwig','manual')]
def detail(id):
    r=next((x for x in RUNS if x['id']==id),None)
    if not r: return None
    ev=[{'at':iso(NOW),'level':l,'step':s,'message':m} for l,s,m in [('info','charger','Lecture de reseau.yaml (57 flux)'),('debug','charger','12 stacks data2, 9 stacks project'),('info','coolify','Inventaire Coolify : 2 équipes'),('warn','coolify','Équipe « project » : 2 ressources arrêtées'),('error','coherence','project/bield : flux vers un conteneur inconnu')]]
    rep={'summary':r['summary'] or 'en cours','steps':[{'name':'Charger le dépôt','status':'ok','duration_ms':120,'detail':'57 flux, 21 stacks'},{'name':'Inventaire Coolify','status':'warning','duration_ms':1840,'detail':'2 ressources arrêtées'},{'name':'Cohérence','status':'failed' if r['status']=='failed' else 'ok','duration_ms':310,'detail':'constats listés ci-dessous'}],'findings':[{'code':'FLUX_INCONNU','severity':'error','subject':'project/bield','message':'conteneur inexistant dans le compose'},{'code':'PORT_NON_PUBLIE','severity':'warning','subject':'data2/dozzle','message':'port 8080 non publié'},{'code':'INFO','severity':'info','subject':'data2/immich','message':'stack sans endpoint.md'}]} if r['status']!='running' else None
    return {k:v for k,v in r.items() if k!='summary'}|{'events':ev,'report':rep}
