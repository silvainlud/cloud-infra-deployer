# Contrat simulé de /api/confirmations (onglet « Confirmations ») : éléments, brouillon, aperçu du diff, pull request.
# Variables : ROLE=viewer (mock.py), NOTOKEN=1 (publication indisponible), FAILPR=1 (GitHub refuse), EMPTY=1 (rien à confirmer).
import os
ITEMS=[
 {'id':'flux:aa11bb22cc:0','kind':'flux','file':'diagrammes/reseau.yaml','line':129,'title':'project/keycloak/tailscale-keycloak → project/headscale',
  'excerpt':'  - de: project/keycloak/tailscale-keycloak\n    vers: project/headscale\n    ports: [443]\n    via: public\n    usage: Coordination Tailscale (nœud avec le tag keycloak)\n    ports_internes: ["headscale 8080"]\n    a_confirmer: true',
  'detail':'Coordination Tailscale (nœud avec le tag keycloak) · via public, ports [443]'},
 {'id':'flux:dd33ee44ff:0','kind':'flux','file':'diagrammes/reseau.yaml','line':177,'title':'data2/dozzle/dozzle → project/dozzle-agent/dozzle-agent',
  'excerpt':'  - de: data2/dozzle/dozzle\n    vers: project/dozzle-agent/dozzle-agent\n    ports: [7007]\n    via: tailnet\n    usage: Journaux de project (gRPC, ACL tag:dozzle-hub vers tag:dozzle-agent)\n    a_confirmer: true',
  'detail':'Journaux de project (gRPC, ACL tag:dozzle-hub vers tag:dozzle-agent) · via tailnet, ports [7007]'},
 {'id':'mention:BACKUPS.md:11aa22bb33:0','kind':'mention','file':'BACKUPS.md','line':34,'title':'immich | `/mnt/hdd/app-data/immich/library` | photos et vidéos | fichiers | ZB | …',
  'excerpt':'| immich | `/mnt/hdd/app-data/immich/library` | photos et vidéos | fichiers | ZB | `0 4 * * *`, grâce 4 h | le plus critique : un job dédié et une copie hors site sont à confirmer |','detail':None},
 {'id':'mention:BACKUPS.md:44cc55dd66:0','kind':'mention','file':'BACKUPS.md','line':43,'title':'paperless | `/mnt/hdd/app-data/paperless/pgdata-18` | base PostgreSQL 18 | DB (à confirmer)',
  'excerpt':'| paperless | `/mnt/hdd/app-data/paperless/pgdata-18` | base PostgreSQL 18 | base de données | DB (à confirmer) | `0 2 * * *` + `0 14 * * *`, grâce 2 h |','detail':None},
 {'id':'mention:MIGRATION.md:77ee88ff99:0','kind':'mention','file':'MIGRATION.md','line':773,'title':'Healthcheck absent : à ajouter (à confirmer).',
  'excerpt':'- Healthcheck absent : à ajouter (à confirmer).','detail':None},
 {'id':'mention:src/data2/informaniak-discord-bot/compose.yaml:99aabbccdd:0','kind':'mention','file':'src/data2/informaniak-discord-bot/compose.yaml','line':38,'title':'Healthcheck DE PURE FORME, à confirmer : l\'image (privée) n\'a pas pu être inspectée et on ne',
  'excerpt':'    # Healthcheck DE PURE FORME, à confirmer : l\'image (privée) n\'a pas pu être inspectée et on ne','detail':None},
]
STATE={}   # id -> {'d':decision,'by':..,'pr':url|None}
PRS=[]
def view():
    items=[] if os.environ.get('EMPTY') else ITEMS
    out=[]; n=dict(confirmes=0,infirmes=0,en_attente=0,a_proposer=0)
    for i in items:
        s=STATE.get(i['id']); e=dict(i,etat=(s['d'] if s else 'en_attente'),decide_par=(s['by'] if s else None),decide_le=('2026-12-25T14:00:00Z' if s else None),proposee=(s['pr'] if s else None))
        out.append(e)
        if not s: n['en_attente']+=1
        elif s['d']=='confirme': n['confirmes']+=1
        else: n['infirmes']+=1
        if s and not s['pr']: n['a_proposer']+=1
    apercu=[]
    for f in sorted({i['file'] for i in items}):
        pend=[i for i in items if i['file']==f and STATE.get(i['id']) and not STATE[i['id']]['pr']]
        if not pend: continue
        lines=['--- a/%s'%f,'+++ b/%s'%f,'@@ -%d,3 +%d,2 @@'%(pend[0]['line']-1,pend[0]['line']-1)]
        for i in pend:
            lines+=[' '+i['excerpt'].split('\n')[0], '-'+i['excerpt'].split('\n')[-1], '+'+i['excerpt'].split('\n')[-1].replace('à confirmer','').rstrip()]
        apercu.append({'fichier':f,'decisions':len(pend),'diff':'\n'.join(lines)+'\n'})
    ok=not os.environ.get('NOTOKEN')
    return {'elements':out,'brouillon':dict(n,total=len(out),obsoletes=0),'apercu':apercu,'apercu_erreur':None,
      'publication':{'disponible':ok,'raison':None if ok else "DEPLOY_GITHUB_TOKEN n'est pas défini (jeton fine-grained avec Contents et Pull requests en écriture sur le dépôt)",'depot':'silvainlud/cloud-infra','base':'main'}}
def decide(body):
    i=body.get('id'); d=body.get('decision')
    if i not in {x['id'] for x in ITEMS}: return 404,{'code':'introuvable','message':'élément '+str(i)}
    if d=='attente': STATE.pop(i,None)
    elif d in('confirme','infirme'): STATE[i]={'d':d,'by':'Dev','pr':None}
    else: return 400,{'code':'demande_invalide','message':'decision attendue : confirme, infirme ou attente'}
    return 200,{'ok':True}
def propose():
    if os.environ.get('NOTOKEN'): return 409,{'code':'proposition_impossible','message':"DEPLOY_GITHUB_TOKEN n'est pas défini"}
    pend=[k for k,s in STATE.items() if not s['pr']]
    if not pend: return 409,{'code':'proposition_impossible','message':'aucune décision à proposer'}
    if os.environ.get('FAILPR'): return 502,{'code':'github_indisponible','message':'pull request : GitHub a répondu 403 (jeton refusé : droits Contents et Pull requests en écriture requis sur le dépôt)'}
    PRS.append(1); url='https://github.com/silvainlud/cloud-infra/pull/%d'%(40+len(PRS))
    for k in pend: STATE[k]['pr']=url
    return 201,{'url':url,'numero':40+len(PRS),'branche':'confirmations/20261225-140000'}
