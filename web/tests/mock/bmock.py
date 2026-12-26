# Contrat simulé de la tâche sauvegardes-lecture (résultat = vue), des tâches sauvegardes-sync et de leur historique (GET /api/tasks?pipeline=sauvegardes-sync&avec=resultat), bâti sur le vrai jobs.yaml de cloud-infra. Variables : HCDOWN ZBDOWN BKDOWN EMPTY NOLOCK ; ROLE=viewer (mock.py).
import yaml, os, re, json, time, random
from datetime import datetime, timedelta, timezone
JOBS='/home/ludwig/Documents/Dev/Silvain.EU/cloud-infra/src/data2/backups/jobs.yaml'
def iso(dt): return dt.strftime('%Y-%m-%dT%H:%M:%SZ')
def build():
    d=yaml.safe_load(open(JOBS)); now=datetime.now(timezone.utc); random.seed(7)
    nss=[{'id':k,'nom':v.get('nom',k)} for k,v in d['namespaces'].items()]
    out=[]; i=0
    def ret(r):
        if not r: return 'défaut'
        m={'horaires':'h','quotidiennes':'j','hebdomadaires':'sem.','mensuelles':'mois','annuelles':'an'}
        return ' · '.join(f"{v} {m[k]}" for k,v in r.items() if v)
    for kind,tool in (('database','databasus'),('files','zerobyte')):
        for jid,j in (d['jobs'].get(kind) or {}).items():
            i+=1
            srcs=[j['source']] if kind=='database' else list(j.get('sources',[]))
            stack='/'.join(srcs[0].split('#')[0].split('/')[:2])
            grace=2*3600 if kind=='database' else 3*3600
            slug=j['check']['slug']
            # scénarios déterministes pour les captures
            state=('up','ok'); last=now-timedelta(hours=random.randint(2,20))
            if jid=='pelican': state=('late','ok'); last=now-timedelta(days=8)
            if jid=='riftbound-mongodb': state=('down','echec')
            if jid=='garage': state=('new','unknown'); last=None
            if jid=='warpgate-data': state=('paused','ok')
            if jid=='keycloak-secondary': state=('unknown','unknown'); last=None
            if os.environ.get('HCDOWN'): state=('unknown',state[1])
            active=j.get('actif',True)
            out.append({'id':kind+'/'+jid,'nom':j.get('nom',jid),'namespace':j['namespace'],'tool':tool,'kind':'base' if kind=='database' else 'fichiers',
              'db_type':j.get('type'),'sources':srcs,'stack':stack,'cron':j['cron'],'tz':'UTC' if tool=='databasus' else 'Europe/Paris','retention':ret(j.get('retention')),'active':active,
              'last_run':{'at':iso(last) if last else None,'state':state[1],'detail':'pg_dump interrompu : connexion refusée' if state[1]=='echec' else None},
              'healthcheck':{'slug':slug,'state':state[0],'last_ping':iso(last) if last and state[0] in('up','late','paused') else None,'period_s':86400,'grace_s':j['check'].get('grace') and 7200 or grace,'url':'https://hc.example/checks/'+slug},
              'tool_url':'https://databasus.example' if tool=='databasus' else 'https://zerobyte.example'})
    if os.environ.get('EMPTY'): out=[]; nss=[]
    tools={'databasus':'ok','zerobyte':'ok','healthchecks':'ok'}
    if os.environ.get('HCDOWN'): tools['healthchecks']='injoignable'
    if os.environ.get('ZBDOWN'): tools['zerobyte']='injoignable'
    v={'generated_at':iso(now),'namespaces':nss,'tools':tools,'jobs':out,
       'orphelins':[{'type':'base','cle':'ancien-test','namespace':'multimedia'}] if out else []}
    if os.environ.get('ZBDOWN'): v['indisponible']={'zerobyte':'connexion refusée'}
    return v
OPS={}; RUNNING={'id':None}
def view():
    """Résultat de la tâche `sauvegardes-lecture` : l'état courant, sans les synchronisations (elles se lisent dans les tâches)."""
    return build()
def _task(o):
    fin=o['etat']!='en_cours'
    return {'id':o['id'],'pipeline':'sauvegardes-sync','trigger':{'kind':'manual','actor':'Dev'},'status':{'en_cours':'running','reussi':'succeeded','echec':'failed'}[o['etat']],
      'started_at':o['debut'],'finished_at':o.get('fin'),'summary':None if not fin else 'synchronisation terminée','params':{'apply':not o['dry_run']},
      'resultat':{k:x for k,x in o.items() if not k.startswith('_')} if fin else None}
def syncs():
    """Résultat de GET /api/tasks?pipeline=sauvegardes-sync&avec=resultat : les plus récentes d'abord."""
    for oid in list(OPS): get(oid)
    ops=sorted(OPS.values(),key=lambda o:o['debut'],reverse=True)
    if not ops: ops=[{'id':'h0','etat':'reussi','dry_run':True,'debut':iso(datetime.now(timezone.utc)-timedelta(days=1)),'fin':iso(datetime.now(timezone.utc)-timedelta(days=1)+timedelta(seconds=9)),'run_id':'run-h0'}]
    t=[_task(o) for o in ops]
    return {'total':len(t),'limit':10,'offset':0,'taches':t}
def start(dry):
    if RUNNING['id'] and not os.environ.get('NOLOCK'): return None
    oid='op%d'%(len(OPS)+1); now=datetime.now(timezone.utc)
    OPS[oid]={'id':oid,'etat':'en_cours','dry_run':dry,'debut':iso(now),'run_id':'run-'+oid,'_t':time.time()}
    RUNNING['id']=oid; return OPS[oid]
def get(oid):
    o=OPS.get(oid)
    if not o: return None
    if o['etat']=='en_cours' and time.time()-o['_t']>2.5:
        o['etat']='reussi'; o['fin']=iso(datetime.now(timezone.utc)); RUNNING['id']=None
        o['rapport']={'elements':[
          {'type':'check','cle':'db-pelican-database','namespace':'silvain-eu-cloud-provider','action':'mis_a_jour (simulation)','detail':'grâce 2 h → 3 h'},
          {'type':'tache','cle':'files-garage','namespace':'silvain-eu-cloud-provider','action':'cree (simulation)','detail':'cron 30 4 * * *'},
          {'type':'check','cle':'files-garage','namespace':'silvain-eu-cloud-provider','action':'cree (simulation)'},
          {'type':'check','cle':'db-ancien-test','namespace':'multimedia','action':'orphelin','detail':'orphelin marqué cloud-infra-deployer'},
          {'type':'base','cle':'immich','namespace':'multimedia','action':'inchange'}]}
    return {k:v for k,v in o.items() if not k.startswith('_')}
